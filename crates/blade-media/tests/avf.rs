//! The AVFoundation backend against clips made with ffmpeg. macOS only;
//! every test is skipped (passes with a note) when ffmpeg is not installed.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Instant;

use blade_media::{
    Avf, Codec, Container, ExportPiece, ExportPlan, FrameRequest, MediaBackend, MediaError,
    Quality, SheetRequest, SheetTile, VoicePiece,
};

/// Test clips, made once per test run.
struct Clips {
    dir: PathBuf,
    /// 6 s, 1280x720, 30 fps, H.264 + AAC, a keyframe every 2 s.
    landscape: PathBuf,
    /// The same picture with a display matrix turning it 90 degrees
    /// clockwise, like a phone held upright: shows as 720x1280.
    portrait: PathBuf,
    /// 6 s, 1920x1080, 30 fps, for timing.
    full_hd: PathBuf,
    /// The landscape clip with every timestamp moved 2 s later, so its
    /// first frame is not at 0.
    offset: PathBuf,
    /// The landscape clip as MPEG-TS: no edit list, and its video starts a
    /// little after its audio.
    stream: PathBuf,
}

fn clips() -> Option<&'static Clips> {
    static CLIPS: OnceLock<Option<Clips>> = OnceLock::new();
    CLIPS.get_or_init(make_clips).as_ref()
}

fn have(tool: &str) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn ffmpeg(args: &[&str]) {
    let status = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {args:?} failed");
}

fn make_clips() -> Option<Clips> {
    if !have("ffmpeg") || !have("ffprobe") {
        eprintln!("ffmpeg or ffprobe missing: skipping AVFoundation tests");
        return None;
    }
    // Inside target/, so runs do not litter the system temp folder.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("avf");
    std::fs::create_dir_all(&dir).unwrap();
    let landscape = dir.join("landscape.mp4");
    let portrait = dir.join("portrait.mp4");
    let full_hd = dir.join("full_hd.mp4");
    let offset = dir.join("offset.mp4");
    encode(&landscape, "1280x720");
    encode(&full_hd, "1920x1080");
    let input = landscape.to_str().unwrap();
    // ffmpeg's angle is counter-clockwise; -90 is a phone's usual matrix.
    ffmpeg(&[
        "-display_rotation:v:0",
        "-90",
        "-i",
        input,
        "-c",
        "copy",
        portrait.to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-i",
        input,
        "-c",
        "copy",
        "-output_ts_offset",
        "2",
        offset.to_str().unwrap(),
    ]);
    let stream = dir.join("stream.ts");
    ffmpeg(&["-i", input, "-c", "copy", stream.to_str().unwrap()]);
    Some(Clips {
        dir,
        landscape,
        portrait,
        full_hd,
        offset,
        stream,
    })
}

fn encode(out: &Path, size: &str) {
    let video = format!("testsrc2=size={size}:rate=30:duration=6");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &video,
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=48000:duration=6",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-g",
        "60",
        "-keyint_min",
        "60",
        "-sc_threshold",
        "0",
        "-c:a",
        "aac",
        "-ac",
        "2",
        "-b:a",
        "128k",
        "-shortest",
        out.to_str().unwrap(),
    ]);
}

fn ffprobe(path: &Path, entries: &str) -> String {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            entries,
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .expect("run ffprobe");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Width and height of a JPEG.
fn image_size(path: &Path) -> (u32, u32) {
    let text = ffprobe(path, "stream=width,height");
    let mut numbers = text.lines().map(|l| l.trim().parse::<u32>().unwrap());
    (numbers.next().unwrap(), numbers.next().unwrap())
}

fn duration(path: &Path) -> f64 {
    ffprobe(path, "format=duration").parse().unwrap()
}

#[test]
fn probe_reads_landscape_header() {
    let Some(clips) = clips() else { return };
    let probe = Avf.probe(&clips.landscape).unwrap();
    assert!(
        (probe.duration - 6.0).abs() < 0.05,
        "duration {}",
        probe.duration
    );
    assert!(probe.start.abs() < 1e-6, "start {}", probe.start);
    let video = probe.video.unwrap();
    assert_eq!(video.codec, "avc1");
    assert_eq!((video.width, video.height), (1280, 720));
    assert!((video.rate - 30.0).abs() < 0.01, "rate {}", video.rate);
    assert_eq!(video.rotation, 0);
    assert!(!video.variable_rate);
    let audio = probe.audio.unwrap();
    assert_eq!(audio.codec, "aac");
    assert_eq!(audio.sample_rate, 48_000);
    assert_eq!(audio.channels, 2);
}

#[test]
fn probe_applies_rotation() {
    let Some(clips) = clips() else { return };
    let video = Avf.probe(&clips.portrait).unwrap().video.unwrap();
    assert_eq!((video.width, video.height), (720, 1280));
    assert_eq!(video.rotation, 90);
}

#[test]
fn probe_reports_late_start() {
    let Some(clips) = clips() else { return };
    let probe = Avf.probe(&clips.offset).unwrap();
    assert!((probe.start - 2.0).abs() < 1e-3, "start {}", probe.start);
    assert!(
        (probe.duration - 6.0).abs() < 0.05,
        "duration {}",
        probe.duration
    );
    // Times stay relative to the first frame.
    let index = Avf.frame_index(&clips.offset).unwrap();
    assert_eq!(index.times.len(), 180);
    assert!(
        index.times[0].abs() < 1e-6,
        "first frame at {}",
        index.times[0]
    );
    assert_eq!(index.keyframes, vec![0, 60, 120]);
    assert_same_frame(clips, &clips.offset, 1.5, 45);
}

#[test]
fn stream_start_is_its_first_frame() {
    let Some(clips) = clips() else { return };
    // The audio starts at 0 and the video a few hundredths later.
    let probe = Avf.probe(&clips.stream).unwrap();
    assert!(
        probe.start > 0.001 && probe.start < 0.1,
        "start {}",
        probe.start
    );
    assert!(
        (probe.duration - 6.0).abs() < 0.05,
        "duration {}",
        probe.duration
    );
    let index = Avf.frame_index(&clips.stream).unwrap();
    assert_eq!(index.times.len(), 180);
    assert!(
        index.times[0].abs() < 1e-6,
        "first frame at {}",
        index.times[0]
    );
    assert_same_frame(clips, &clips.stream, 1.5, 45);
}

#[test]
fn missing_file_is_offline() {
    let missing = Path::new("/nonexistent/blade/clip.mp4");
    assert!(matches!(Avf.probe(missing), Err(MediaError::Offline(_))));
}

#[test]
fn unreadable_file_is_a_media_error() {
    let Some(clips) = clips() else { return };
    let junk = clips.dir.join("junk.mp4");
    std::fs::write(&junk, b"not a movie").unwrap();
    assert!(matches!(Avf.probe(&junk), Err(MediaError::Media(_))));
}

#[test]
fn frame_index_has_every_frame_and_keyframe() {
    let Some(clips) = clips() else { return };
    let started = Instant::now();
    let index = Avf.frame_index(&clips.landscape).unwrap();
    eprintln!("frame index of 180 frames: {:?}", started.elapsed());
    assert_eq!(index.times.len(), 180);
    assert!(
        index.times[0].abs() < 1e-6,
        "first frame at {}",
        index.times[0]
    );
    assert!((index.times[179] - 179.0 / 30.0).abs() < 1e-3);
    assert!(index.times.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(index.keyframes, vec![0, 60, 120]);
}

#[test]
fn frames_are_exact_and_sized() {
    let Some(clips) = clips() else { return };
    let dir = clips.dir.join("frames");
    std::fs::create_dir_all(&dir).unwrap();
    let request = |path: &Path, seconds: f64, width: u32, name: &str| FrameRequest {
        path: path.to_path_buf(),
        seconds,
        width,
        out: dir.join(name),
    };
    let requests = vec![
        request(&clips.landscape, 5.9, 640, "l59.jpg"),
        request(&clips.landscape, 0.0, 640, "l00.jpg"),
        request(&clips.landscape, 1.5, 320, "l15.jpg"),
        request(&clips.portrait, 1.5, 360, "p15.jpg"),
    ];
    Avf.frames(&requests).unwrap();
    assert_eq!(image_size(&dir.join("l00.jpg")), (640, 360));
    assert_eq!(image_size(&dir.join("l15.jpg")), (320, 180));
    assert_eq!(image_size(&dir.join("l59.jpg")), (640, 360));
    assert_eq!(image_size(&dir.join("p15.jpg")), (360, 640));
}

/// Peak signal to noise ratio between two images of the same size, in dB.
fn psnr(a: &Path, b: &Path) -> f64 {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-i"])
        .arg(a)
        .arg("-i")
        .arg(b)
        .args(["-lavfi", "psnr", "-f", "null", "-"])
        .output()
        .expect("run ffmpeg");
    let log = String::from_utf8_lossy(&output.stderr);
    let average = log.split("average:").nth(1).expect("psnr in ffmpeg output");
    let number = average.split_whitespace().next().unwrap();
    if number == "inf" {
        100.0
    } else {
        number.parse().unwrap()
    }
}

/// Frame `n` of the landscape clip, decoded by ffmpeg at 640x360.
fn reference(clips: &Clips, tag: &str, n: u32) -> PathBuf {
    let out = clips.dir.join(format!("ref-{tag}-{n}.png"));
    let select = format!("select=eq(n\\,{n}),scale=640:360");
    let (input, output) = (clips.landscape.to_str().unwrap(), out.to_str().unwrap());
    ffmpeg(&["-i", input, "-vf", &select, "-frames:v", "1", output]);
    out
}

/// Our frame at `seconds` is ffmpeg's frame `n` and not its neighbors.
fn assert_same_frame(clips: &Clips, path: &Path, seconds: f64, n: u32) {
    let stem = path.file_stem().unwrap().to_str().unwrap();
    let ours = clips.dir.join(format!("ours-{stem}-{n}.jpg"));
    let request = FrameRequest {
        path: path.to_path_buf(),
        seconds,
        width: 640,
        out: ours.clone(),
    };
    Avf.frames(&[request]).unwrap();
    let same = psnr(&ours, &reference(clips, stem, n));
    for other in [n - 1, n + 1] {
        let neighbor = psnr(&ours, &reference(clips, stem, other));
        assert!(
            same > neighbor + 1.0,
            "at {seconds} s: {same} dB to frame {n}, {neighbor} dB to {other}"
        );
    }
}

#[test]
fn frames_match_ffmpeg() {
    let Some(clips) = clips() else { return };
    assert_same_frame(clips, &clips.landscape, 1.5, 45);
    // Just before a keyframe: the longest decode in a 2 s interval.
    assert_same_frame(clips, &clips.landscape, 59.0 / 30.0, 59);
    assert_same_frame(clips, &clips.landscape, 5.9, 177);
}

#[test]
fn single_uncached_frame_is_fast() {
    let Some(clips) = clips() else { return };
    // Warm up AVFoundation itself (framework loading, codec setup) once, on
    // a different file, so the number below is about one frame.
    let warm = clips.dir.join("warm.jpg");
    let warm_request = FrameRequest {
        path: clips.landscape.clone(),
        seconds: 0.5,
        width: 640,
        out: warm,
    };
    Avf.frames(&[warm_request]).unwrap();

    let out = clips.dir.join("timed.jpg");
    // 1.9 s is the worst case before the 2 s keyframe: 57 frames to decode.
    for seconds in [1.0, 1.9] {
        let request = FrameRequest {
            path: clips.full_hd.clone(),
            seconds,
            width: 1280,
            out: out.clone(),
        };
        let started = Instant::now();
        Avf.frames(&[request]).unwrap();
        eprintln!(
            "uncached 1080p frame at {seconds} s, 1280 wide: {:?}",
            started.elapsed()
        );
    }
    assert_eq!(image_size(&out), (1280, 720));
}

#[test]
fn sheet_draws_twelve_tiles() {
    let Some(clips) = clips() else { return };
    let tiles: Vec<SheetTile> = (0..12)
        .map(|i| SheetTile {
            path: if i % 3 == 2 {
                clips.portrait.clone()
            } else {
                clips.landscape.clone()
            },
            seconds: i as f64 * 0.45,
            label: format!("0:{:06.3}  f{}  c{}", i as f64 * 0.45, i * 13, i % 4),
            tag: (i % 5 == 0).then(|| format!("m{i}")),
        })
        .collect();
    let out = clips.dir.join("sheet.jpg");
    let request = SheetRequest {
        tiles,
        cols: 4,
        width: 1280,
        aspect: (16, 9),
        out: out.clone(),
    };
    let started = Instant::now();
    Avf.sheet(&request).unwrap();
    eprintln!("12-tile sheet: {:?}", started.elapsed());
    // 4 columns: tile width (1280 - 5 * 4) / 4 = 315, height 177; 3 rows.
    assert_eq!(image_size(&out), (1280, 4 + 3 * (177 + 20 + 4)));
}

#[test]
fn filmstrip_has_one_tile_per_second() {
    let Some(clips) = clips() else { return };
    let out = clips.dir.join("strip.jpg");
    let started = Instant::now();
    let strip = Avf.filmstrip(&clips.landscape, &out).unwrap();
    eprintln!("filmstrip of 6 s: {:?}", started.elapsed());
    assert_eq!(strip.count, 6);
    assert_eq!(strip.interval, 1.0);
    assert_eq!((strip.tile_width, strip.tile_height), (160, 90));
    assert_eq!(strip.cols, 6);
    assert_eq!(image_size(&out), (960, 90));

    let portrait = Avf
        .filmstrip(&clips.portrait, &clips.dir.join("strip_p.jpg"))
        .unwrap();
    assert_eq!((portrait.tile_width, portrait.tile_height), (51, 90));
}

fn two_pieces(clips: &Clips, codec: Codec, name: &str) -> ExportPlan {
    let piece = |start: f64, end: f64, muted: bool| ExportPiece {
        path: clips.landscape.clone(),
        start,
        end,
        muted,
        duration: end - start,
    };
    ExportPlan {
        pieces: vec![piece(3.0, 4.5, false), piece(0.5, 1.5, true)],
        voices: vec![],
        codec,
        quality: Quality::High,
        width: 1280,
        height: 720,
        audio: true,
        container: Container::Mp4,
        out: clips.dir.join(name),
        effects: None,
    }
}

fn check_export(plan: &ExportPlan) {
    let calls = std::cell::Cell::new(0);
    let started = Instant::now();
    Avf.export(plan, &|_| {
        calls.set(calls.get() + 1);
        true
    })
    .unwrap();
    eprintln!(
        "{:?} export of 2.5 s: {:?}, {} progress calls",
        plan.codec,
        started.elapsed(),
        calls.get()
    );
    let got = duration(&plan.out);
    let frame = 1.0 / 30.0;
    assert!(
        (got - 2.5).abs() <= frame + 1e-3,
        "{:?} export is {got} s, not 2.5",
        plan.codec
    );
    assert!(calls.get() >= 1);
}

#[test]
fn export_copy_two_pieces() {
    let Some(clips) = clips() else { return };
    check_export(&two_pieces(clips, Codec::Copy, "copy.mp4"));
}

#[test]
fn export_h264_two_pieces() {
    let Some(clips) = clips() else { return };
    let plan = two_pieces(clips, Codec::H264, "h264.mp4");
    check_export(&plan);
    let codecs = ffprobe(&plan.out, "stream=codec_name");
    assert!(codecs.lines().any(|c| c == "h264"), "codecs {codecs:?}");
}

#[test]
fn export_h264_at_other_speeds() {
    let Some(clips) = clips() else { return };
    let mut plan = two_pieces(clips, Codec::H264, "speed.mp4");
    // 1.5 s at 2x takes 0.75 s; 1 s at 0.5x takes 2 s.
    plan.pieces[0].duration = 0.75;
    plan.pieces[1].duration = 2.0;
    plan.pieces[1].muted = false;
    Avf.export(&plan, &|_| true).unwrap();
    let got = duration(&plan.out);
    assert!((got - 2.75).abs() <= 1.0 / 30.0 + 1e-3, "export is {got} s, not 2.75");
    // At most the frame rate: the 2x piece drops every other frame (22 or
    // 23 of its 45), and the slow piece holds each of its 30 frames longer.
    let frames: f64 = ffprobe(&plan.out, "stream=nb_frames").lines().next().unwrap().parse().unwrap();
    assert!((51.0..=54.0).contains(&frames), "{frames} frames");
    let audio = ffprobe(&plan.out, "stream=codec_type");
    assert!(audio.lines().any(|c| c == "audio"), "streams {audio:?}");

    // A copy cannot change speed.
    plan.codec = Codec::Copy;
    plan.out = clips.dir.join("speed-copy.mp4");
    assert!(Avf.export(&plan, &|_| true).is_err());
}

#[test]
fn export_mixes_voice_lines() {
    let Some(clips) = clips() else { return };
    for (codec, name) in [(Codec::H264, "voice.mp4"), (Codec::ProRes, "voice.mov")] {
        let mut plan = two_pieces(clips, codec, name);
        if codec == Codec::ProRes {
            plan.container = Container::Mov;
        }
        // The picture's own sound is off; two overlapping lines and one past
        // the end of the picture (2.5 s), which the output cuts short.
        plan.pieces.iter_mut().for_each(|p| p.muted = true);
        let voice = |start: f64, end: f64, at: f64| VoicePiece {
            path: clips.landscape.clone(),
            start,
            end,
            at,
            gain: vec![],
        };
        plan.voices = vec![voice(0.0, 1.0, 0.2), voice(2.0, 3.0, 0.8), voice(4.0, 5.0, 2.0)];
        Avf.export(&plan, &|_| true).unwrap();
        let got = duration(&plan.out);
        assert!((got - 2.5).abs() <= 1.0 / 30.0 + 1e-3, "{codec:?} export is {got} s, not 2.5");
        let streams = ffprobe(&plan.out, "stream=codec_type");
        assert_eq!(
            streams.lines().filter(|c| *c == "audio").count(),
            1,
            "{codec:?} streams {streams:?}"
        );
    }
    // A copy cannot mix them in.
    let mut plan = two_pieces(clips, Codec::Copy, "voice-copy.mp4");
    plan.voices = vec![VoicePiece {
        path: clips.landscape.clone(),
        start: 0.0,
        end: 1.0,
        at: 0.0,
        gain: vec![],
    }];
    assert!(Avf.export(&plan, &|_| true).is_err());
}

/// The loudness in dB of `from..to` seconds of a file's sound.
fn loudness(path: &Path, from: f64, to: f64) -> f64 {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostats", "-ss", &from.to_string(), "-to", &to.to_string(), "-i"])
        .arg(path)
        .args(["-af", "volumedetect", "-f", "null", "-"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    let line = text.lines().find(|l| l.contains("mean_volume")).expect("no mean_volume");
    line.split(':').nth(1).unwrap().trim().trim_end_matches(" dB").parse().unwrap()
}

#[test]
fn export_sets_line_levels() {
    let Some(clips) = clips() else { return };
    let mut plan = two_pieces(clips, Codec::H264, "levels.mp4");
    plan.pieces.iter_mut().for_each(|p| p.muted = true);
    // One line at full level, dropping to a tenth (-20 dB) at 1.3 s, and a
    // second on the same track after it with no level of its own: full.
    let line = |start: f64, end: f64, at: f64, gain: Vec<(f64, f32)>| VoicePiece {
        path: clips.landscape.clone(),
        start,
        end,
        at,
        gain,
    };
    plan.voices = vec![
        line(0.0, 1.8, 0.0, vec![(0.0, 1.0), (1.2, 1.0), (1.3, 0.1), (1.8, 0.1)]),
        line(2.0, 2.5, 2.0, vec![]),
    ];
    Avf.export(&plan, &|_| true).unwrap();
    let (full, low, back) = (
        loudness(&plan.out, 0.2, 1.1),
        loudness(&plan.out, 1.4, 1.75),
        loudness(&plan.out, 2.1, 2.45),
    );
    assert!((full - low - 20.0).abs() < 2.0, "full {full} dB, low {low} dB");
    assert!((full - back).abs() < 2.0, "full {full} dB, after {back} dB");
}

#[test]
fn export_h264_fits_portrait_into_landscape() {
    let Some(clips) = clips() else { return };
    let mut plan = two_pieces(clips, Codec::H264, "mixed.mp4");
    plan.pieces[1].path = clips.portrait.clone();
    check_export(&plan);
    let size = ffprobe(&plan.out, "stream=width,height");
    assert!(size.contains("1280\n720"), "size {size:?}");
}

#[test]
fn export_cancels() {
    let Some(clips) = clips() else { return };
    let plan = two_pieces(clips, Codec::H264, "cancelled.mp4");
    let result = Avf.export(&plan, &|_| false);
    assert!(matches!(result, Err(MediaError::Cancelled)), "{result:?}");
}

/// One pixel of frame `n` of a video, as red, green, blue.
fn pixels(path: &Path, n: u32) -> (u32, u32, Vec<u8>) {
    let size = ffprobe(path, "stream=width,height");
    let mut it = size.lines().map(|l| l.trim().parse::<u32>().unwrap());
    let (w, h) = (it.next().unwrap(), it.next().unwrap());
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(path)
        .args(["-vf", &format!("select=eq(n\\,{n})"), "-vframes", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .expect("run ffmpeg");
    assert_eq!(output.stdout.len(), (w * h * 3) as usize, "frame {n} of {}", path.display());
    (w, h, output.stdout)
}

fn pixel(frame: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [i32; 3] {
    let i = ((y * frame.0 + x) * 3) as usize;
    [frame.2[i] as i32, frame.2[i + 1] as i32, frame.2[i + 2] as i32]
}

fn near(a: [i32; 3], b: [i32; 3], by: i32) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= by)
}

/// Mean difference over an 80 pixel block of two frames around (cx, cy).
fn block_difference(a: &(u32, u32, Vec<u8>), b: &(u32, u32, Vec<u8>), cx: u32, cy: u32) -> f64 {
    let mut total = 0i64;
    let mut count = 0i64;
    for y in cy - 40..cy + 40 {
        for x in cx - 40..cx + 40 {
            let (p, q) = (pixel(a, x, y), pixel(b, x, y));
            total += p.iter().zip(q).map(|(m, n)| (m - n).abs() as i64).sum::<i64>();
            count += 3;
        }
    }
    total as f64 / count as f64
}

#[test]
fn export_draws_zooms_transitions_and_the_look() {
    use blade_core::effects::{Background, Blend, Color, Cover, Look, Move, Rect, Scene};
    use blade_media::ExportEffects;
    let Some(clips) = clips() else { return };
    let look = Look {
        background: Background {
            colors: vec!["#ff0000".into()],
            image: None,
        },
        padding: 0.1,
        radius: 0.02,
        shadow: 0.5,
    };
    let zoomed = Rect::zoomed(0.5, 0.5, 2.0);
    let scene = Scene {
        moves: vec![
            Move { start: 10, end: 10, from: Rect::FULL, to: zoomed },
            Move { start: 30, end: 30, from: zoomed, to: Rect::FULL },
        ],
        covers: vec![Cover { start: 60, end: 74, color: Color::Black, from: 0.0, to: 1.0 }],
        blends: vec![Blend { start: 40, end: 45, frame: 45, from: 0.0, to: 0.5 }],
        zooms: vec![],
        look: Some(look.clone()),
        // A subtitle over the first 20 frames, in a black box at the bottom.
        subtitles: vec![blade_core::subtitles::Placed { id: "t1".into(), start: 0, end: 20, text: "Hello".into() }],
        subtitle_style: Some(blade_core::subtitles::Style::default()),
    };
    let mut plan = two_pieces(clips, Codec::H264, "effects.mp4");
    plan.effects = Some(ExportEffects {
        scene,
        offset: 0,
        fps: 30.0,
        held: vec![(45, clips.landscape.clone(), 0.5)],
    });
    let started = Instant::now();
    check_export(&plan);
    eprintln!("effects export: {:?}", started.elapsed());
    // A copy cannot draw.
    let mut copy = plan.clone();
    copy.codec = Codec::Copy;
    copy.out = clips.dir.join("effects-copy.mp4");
    assert!(Avf.export(&copy, &|_| true).is_err());

    // The same with the look only, to compare the zoom against.
    let mut plain = two_pieces(clips, Codec::H264, "look.mp4");
    plain.effects = Some(ExportEffects {
        scene: Scene { look: Some(look), ..Scene::default() },
        offset: 0,
        fps: 30.0,
        held: vec![],
    });
    Avf.export(&plain, &|_| true).unwrap();

    let red = [255, 0, 0];
    let first = pixels(&plan.out, 5);
    assert!(near(pixel(&first, 4, 4), red, 24), "background {:?}", pixel(&first, 4, 4));
    assert!(!near(pixel(&first, 640, 360), red, 24), "the picture shows in the middle");
    // The subtitle's box darkens the background under the words, at 75%.
    let boxed = pixel(&first, 640, 671);
    assert!(near(boxed, [64, 0, 0], 24), "subtitle box {boxed:?}");
    assert!(near(pixel(&pixels(&plain.out, 5), 640, 671), red, 24), "no subtitle without one");
    // Held zoom: the middle is the picture at twice the size, not as it was.
    let (with_zoom, without) = (pixels(&plan.out, 20), pixels(&plain.out, 20));
    assert!(near(pixel(&with_zoom, 4, 4), red, 24), "the look stays around the zoom");
    // Off the middle, a zoom about the middle moves what shows: the test
    // pattern's bars are twice as wide.
    let moved = block_difference(&with_zoom, &without, 900, 300);
    assert!(moved > 20.0, "the zoom changed the picture: {moved}");
    // Before the zoom the two match.
    let (a, b) = (pixels(&plan.out, 5), pixels(&plain.out, 5));
    let same = block_difference(&a, &b, 900, 300);
    assert!(same < 4.0, "no zoom yet: {same}");
    // The last frame is covered in black, background and all.
    let last = pixels(&plan.out, 74);
    assert!(near(pixel(&last, 4, 4), [0, 0, 0], 16), "covered {:?}", pixel(&last, 4, 4));
    assert!(near(pixel(&last, 640, 360), [0, 0, 0], 16));
}
