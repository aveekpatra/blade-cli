//! Export: an AVMutableComposition of the pieces. Copy and ProRes are
//! written by an AVAssetExportSession. H.264 and HEVC are read back with an
//! AVAssetReader and written by an AVAssetWriter on the hardware encoder, at
//! a bit rate tied to the source's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_av_foundation::{
    AVAssetExportPresetAppleProRes422LPCM, AVAssetExportPresetPassthrough, AVAssetExportSession,
    AVAssetExportSessionStatus, AVAssetReader, AVAssetReaderAudioMixOutput, AVAssetReaderOutput,
    AVAssetReaderStatus, AVAssetReaderTrackOutput, AVAssetReaderVideoCompositionOutput,
    AVAssetTrack, AVAssetWriter, AVAssetWriterInput, AVAssetWriterInputPixelBufferAdaptor,
    AVAssetWriterStatus, AVFileType,
    AVFileTypeAppleM4V, AVFileTypeMPEG4, AVFileTypeQuickTimeMovie, AVMediaType, AVMediaTypeAudio,
    AVAudioMixInputParameters, AVMediaTypeVideo, AVMutableAudioMix, AVMutableAudioMixInputParameters,
    AVMutableComposition,
    AVMutableCompositionTrack, AVMutableVideoComposition,
    AVMutableVideoCompositionInstruction, AVMutableVideoCompositionLayerInstruction,
    AVVideoAllowFrameReorderingKey, AVVideoAverageBitRateKey, AVVideoCodecKey,
    AVVideoCodecTypeAppleProRes422, AVVideoCodecTypeH264, AVVideoCodecTypeHEVC, AVVideoCompositionInstructionProtocol,
    AVVideoCompressionPropertiesKey, AVVideoEncoderSpecificationKey,
    AVVideoExpectedSourceFrameRateKey, AVVideoHeightKey, AVVideoMaxKeyFrameIntervalDurationKey,
    AVVideoProfileLevelH264HighAutoLevel, AVVideoProfileLevelKey, AVVideoWidthKey,
};
use objc2_core_foundation::{CGAffineTransform, CGSize};
use objc2_core_media::{CMTime, CMTimeRange, kCMTimeZero};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString, NSURL, ns_string};

use super::effects;
use super::source::{Source, display_size, ns_error, seconds};
use crate::{Codec, Container, ExportPiece, ExportPlan, MediaError, Quality, Result, VoicePiece};

/// How often progress is reported.
const POLL: Duration = Duration::from_millis(100);
/// Pieces this close (seconds) count as touching.
const TOUCHING: f64 = 1e-6;
/// Audio in re-encodes: AAC, 48 kHz stereo.
const AUDIO_RATE: f64 = 48_000.0;
const AUDIO_CHANNELS: i64 = 2;
const AUDIO_BIT_RATE: i64 = 192_000;
/// 4:2:0 frames, video range and full range.
const VIDEO_RANGE: u32 = u32::from_be_bytes(*b"420v");
const FULL_RANGE: u32 = u32::from_be_bytes(*b"420f");
const FORMAT_LPCM: u32 = u32::from_be_bytes(*b"lpcm");
const FORMAT_AAC: u32 = u32::from_be_bytes(*b"aac ");

/// One piece placed in the composition.
struct Placed<'a> {
    source: &'a Source,
    path: &'a Path,
    /// Where it sits in the output.
    at: CMTimeRange,
}

pub fn export(plan: &ExportPlan, progress: &dyn Fn(f32) -> bool) -> Result<()> {
    if plan.pieces.is_empty() {
        return Err(MediaError::Media("nothing to export".into()));
    }
    if plan.codec == Codec::Copy && plan.pieces.iter().any(ExportPiece::is_scaled) {
        return Err(MediaError::Media(
            "a copy cannot change speed. Export with --codec h264".into(),
        ));
    }
    let draws = plan.effects.as_ref().is_some_and(|e| !e.scene.is_empty());
    if plan.codec == Codec::Copy && draws {
        return Err(MediaError::Media(
            "a copy cannot draw zooms, transitions, a look or subtitles. Export with --codec h264".into(),
        ));
    }
    if plan.codec == Codec::Copy && plan.audio && !plan.voices.is_empty() {
        return Err(MediaError::Media(
            "a copy cannot mix in audio lines. Export with --codec h264".into(),
        ));
    }
    let pieces = merge(&plan.pieces);
    // One Source per file, however many pieces come from it.
    let mut sources: HashMap<PathBuf, Source> = HashMap::new();
    let voice_paths = plan.voices.iter().map(|v| &v.path);
    for path in pieces.iter().map(|p| &p.path).chain(voice_paths) {
        if !sources.contains_key(path) {
            sources.insert(path.clone(), Source::open(path)?);
        }
    }
    let composition = unsafe { AVMutableComposition::composition() };
    let (placed, mix) = build(&composition, plan, &pieces, &sources)?;
    // Neither AVAssetExportSession nor AVAssetWriter overwrites. The engine
    // owns this path (it is the `.partial` file), so a leftover from a failed
    // run can go.
    if plan.out.exists() {
        std::fs::remove_file(&plan.out)
            .map_err(|e| MediaError::Media(format!("{}: {e}", plan.out.display())))?;
    }
    // The writer mixes every audio track into one; the ProRes export session
    // would keep each voice track as a stream of its own.
    let mix_voices = plan.audio && !plan.voices.is_empty();
    // Drawn frames go through the reader and writer, ProRes too.
    if matches!(plan.codec, Codec::H264 | Codec::Hevc) || (plan.codec == Codec::ProRes && (mix_voices || draws)) {
        return encode(&composition, plan, &placed, mix.as_deref(), progress);
    }
    let session = session(&composition, plan, &placed)?;
    let url = file_url(&plan.out)?;
    unsafe {
        session.setOutputURL(Some(&url));
        session.setOutputFileType(Some(file_type(plan.container)?));
    }
    run(&session, progress)
}

/// Time scale for stretched pieces: a whole number of units per frame at
/// every project rate, 23.976 to 60.
const SCALE_TIMESCALE: f64 = 240_000.0;

/// The pitch-keeping time stretch for sped-up and slowed sound.
fn spectral() -> Result<&'static objc2_av_foundation::AVAudioTimePitchAlgorithm> {
    unsafe { objc2_av_foundation::AVAudioTimePitchAlgorithmSpectral }
        .ok_or_else(|| MediaError::Media("the spectral time stretch is missing".into()))
}

/// Joins pieces that carry on from each other: same file, same muting, both
/// at normal speed, and the next one starts where the last one ended. One
/// longer insert decodes straight through instead of restarting at the cut.
fn merge(pieces: &[ExportPiece]) -> Vec<ExportPiece> {
    let mut merged: Vec<ExportPiece> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if let Some(last) = merged.last_mut()
            && last.path == piece.path
            && last.muted == piece.muted
            && !last.is_scaled()
            && !piece.is_scaled()
            && (piece.start - last.end).abs() < TOUCHING
        {
            last.end = piece.end;
            last.duration = last.end - last.start;
            continue;
        }
        merged.push(piece.clone());
    }
    merged
}

/// Inserts each piece's video, and audio unless muted, one after another.
fn build<'a>(
    composition: &AVMutableComposition,
    plan: &ExportPlan,
    pieces: &'a [ExportPiece],
    sources: &'a HashMap<PathBuf, Source>,
) -> Result<(Vec<Placed<'a>>, Option<Retained<AVMutableAudioMix>>)> {
    let video = add_track(composition, unsafe { AVMediaTypeVideo })?;
    let audio = if plan.audio {
        Some(add_track(composition, unsafe { AVMediaTypeAudio })?)
    } else {
        None
    };
    let mut cursor = unsafe { CMTime::new(0, 1) };
    let mut placed = Vec::with_capacity(pieces.len());
    let mut any_audio = false;
    for piece in pieces {
        let source = &sources[&piece.path];
        let source_video = source.video(&piece.path)?;
        let from = source.time_at(piece.start);
        let to = source.time_at(piece.end);
        let range = unsafe { CMTimeRange::new(from, to.subtract(from)) };
        unsafe { video.insertTimeRange_ofTrack_atTime_error(range, source_video, cursor) }
            .map_err(|e| ns_error(&e))?;
        if let (Some(audio), Some(source_audio), false) =
            (&audio, source.audio.as_deref(), piece.muted)
        {
            unsafe { audio.insertTimeRange_ofTrack_atTime_error(range, source_audio, cursor) }
                .map_err(|e| ns_error(&e))?;
            any_audio = true;
        }
        // A piece at another speed is stretched or squeezed to its length
        // on the timeline, video and sound together.
        let mut length = range.duration;
        if piece.is_scaled() {
            length = unsafe {
                CMTime::new(
                    (piece.duration * SCALE_TIMESCALE).round() as i64,
                    SCALE_TIMESCALE as i32,
                )
            };
            unsafe {
                composition
                    .scaleTimeRange_toDuration(CMTimeRange::new(cursor, range.duration), length)
            };
        }
        let at = unsafe { CMTimeRange::new(cursor, length) };
        cursor = unsafe { cursor.add(length) };
        placed.push(Placed {
            source,
            path: &piece.path,
            at,
        });
    }
    let mix = if plan.audio {
        lay_voices(composition, &plan.voices, sources, seconds(cursor))?
    } else {
        None
    };
    // An empty audio track can make the export fail; leave it out instead.
    if let (Some(audio), false) = (&audio, any_audio) {
        unsafe { composition.removeTrack(audio) };
    }
    // Passthrough keeps the first piece's rotation as the output's display
    // matrix. Re-encodes apply rotation in the video composition instead.
    if plan.codec == Codec::Copy {
        let first = placed[0].source.video(placed[0].path)?;
        unsafe { video.setPreferredTransform(first.preferredTransform()) };
    }
    Ok((placed, mix))
}

/// Lays voice lines on audio tracks of their own, as few as hold them
/// without overlap: a line goes on the first track that has ended by the
/// time it starts, after empty time up to its start. Lines stop at `end`,
/// the end of the picture: past it there is nothing to compose. Returns
/// the audio mix that sets their levels, if any line has one.
fn lay_voices(
    composition: &AVMutableComposition,
    voices: &[VoicePiece],
    sources: &HashMap<PathBuf, Source>,
    end: f64,
) -> Result<Option<Retained<AVMutableAudioMix>>> {
    let at_seconds =
        |s: f64| unsafe { CMTime::new((s * SCALE_TIMESCALE).round() as i64, SCALE_TIMESCALE as i32) };
    let mut tracks: Vec<(Retained<AVMutableCompositionTrack>, CMTime)> = Vec::new();
    // Volume ramps per track, made when a line on it has a level.
    let mut levels: Vec<Option<Retained<AVMutableAudioMixInputParameters>>> = Vec::new();
    for voice in voices {
        let source = &sources[&voice.path];
        let Some(sound) = source.audio.as_deref() else {
            continue;
        };
        let length = (voice.end - voice.start).min(end - voice.at);
        if length <= 0.0 {
            continue;
        }
        let from = source.time_at(voice.start);
        let to = source.time_at(voice.start + length);
        let range = unsafe { CMTimeRange::new(from, to.subtract(from)) };
        let at = unsafe { CMTime::new((voice.at * SCALE_TIMESCALE).round() as i64, SCALE_TIMESCALE as i32) };
        let lane = match tracks.iter().position(|(_, end)| seconds(*end) <= voice.at + 1e-6) {
            Some(i) => i,
            None => {
                tracks.push((add_track(composition, unsafe { AVMediaTypeAudio })?, unsafe { CMTime::new(0, 1) }));
                levels.push(None);
                tracks.len() - 1
            }
        };
        let (track, end) = &mut tracks[lane];
        if seconds(at) > seconds(*end) {
            unsafe { track.insertEmptyTimeRange(CMTimeRange::new(*end, at.subtract(*end))) };
        }
        unsafe { track.insertTimeRange_ofTrack_atTime_error(range, sound, at) }.map_err(|e| ns_error(&e))?;
        *end = unsafe { at.add(range.duration) };
        // A ramp holds its last volume, so once a track has levels every
        // line on it sets its own, full volume when it has none.
        let full = [(voice.at, 1.0), (voice.at + length, 1.0)];
        let gain: &[(f64, f32)] = if !voice.gain.is_empty() {
            &voice.gain
        } else if levels[lane].is_some() {
            &full
        } else {
            continue;
        };
        let params = levels[lane].get_or_insert_with(|| unsafe {
            AVMutableAudioMixInputParameters::audioMixInputParametersWithTrack(Some(track))
        });
        for w in gain.windows(2) {
            let ((t0, g0), (t1, g1)) = (w[0], w[1]);
            if t1 > t0 {
                let span = unsafe { CMTimeRange::new(at_seconds(t0), at_seconds(t1).subtract(at_seconds(t0))) };
                unsafe { params.setVolumeRampFromStartVolume_toEndVolume_timeRange(g0, g1, span) };
            }
        }
    }
    let inputs: Vec<Retained<AVAudioMixInputParameters>> =
        levels.into_iter().flatten().map(Retained::into_super).collect();
    if inputs.is_empty() {
        return Ok(None);
    }
    let mix = unsafe { AVMutableAudioMix::audioMix() };
    unsafe { mix.setInputParameters(&NSArray::from_retained_slice(&inputs)) };
    Ok(Some(mix))
}

fn add_track(
    composition: &AVMutableComposition,
    kind: Option<&'static AVMediaType>,
) -> Result<Retained<AVMutableCompositionTrack>> {
    let kind = kind.ok_or_else(|| MediaError::Media("AVFoundation media type missing".into()))?;
    // Track ID 0 is kCMPersistentTrackID_Invalid: let AVFoundation choose.
    unsafe { composition.addMutableTrackWithMediaType_preferredTrackID(kind, 0) }
        .ok_or_else(|| MediaError::Media("could not add a track to the composition".into()))
}

/// The export session for copy (passthrough) and ProRes.
fn session(
    composition: &AVMutableComposition,
    plan: &ExportPlan,
    placed: &[Placed],
) -> Result<Retained<AVAssetExportSession>> {
    let preset = unsafe {
        if plan.codec == Codec::ProRes {
            AVAssetExportPresetAppleProRes422LPCM
        } else {
            AVAssetExportPresetPassthrough
        }
    };
    let session =
        unsafe { AVAssetExportSession::exportSessionWithAsset_presetName(composition, preset) }
            .ok_or_else(|| {
                MediaError::Media(format!(
                    "this media cannot be exported with preset {preset}"
                ))
            })?;
    if plan.codec != Codec::Copy {
        let video = video_composition(composition, plan, placed)?;
        unsafe { session.setVideoComposition(Some(&video)) };
    }
    unsafe { session.setAudioTimePitchAlgorithm(spectral()?) };
    Ok(session)
}

/// Renders at the project size, each piece rotated upright and scaled to fit
/// with black bars where its shape differs.
fn video_composition(
    composition: &AVMutableComposition,
    plan: &ExportPlan,
    placed: &[Placed],
) -> Result<Retained<AVMutableVideoComposition>> {
    let track = composition_track(composition, unsafe { AVMediaTypeVideo })?
        .ok_or_else(|| MediaError::Media("composition has no video track".into()))?;
    let render = CGSize::new(plan.width as f64, plan.height as f64);
    let mut instructions: Vec<Retained<ProtocolObject<dyn AVVideoCompositionInstructionProtocol>>> =
        Vec::new();
    for place in placed {
        let source_video = place.source.video(place.path)?;
        let layer = unsafe {
            AVMutableVideoCompositionLayerInstruction::videoCompositionLayerInstructionWithAssetTrack(&track)
        };
        let transform = fit(source_video, render);
        unsafe { layer.setTransform_atTime(transform, place.at.start) };
        let instruction =
            unsafe { AVMutableVideoCompositionInstruction::videoCompositionInstruction() };
        let layers = NSArray::from_retained_slice(&[Retained::into_super(layer)]);
        unsafe {
            instruction.setTimeRange(place.at);
            instruction.setLayerInstructions(&layers);
        }
        instructions.push(ProtocolObject::from_retained(instruction));
    }
    let video = unsafe { AVMutableVideoComposition::videoComposition() };
    let first = placed[0].source.video(placed[0].path)?;
    unsafe {
        video.setRenderSize(render);
        video.setFrameDuration(frame_duration(first));
        video.setInstructions(&NSArray::from_retained_slice(&instructions));
    }
    Ok(video)
}

fn composition_track(
    composition: &AVMutableComposition,
    kind: Option<&'static AVMediaType>,
) -> Result<Option<Retained<AVMutableCompositionTrack>>> {
    let kind = kind.ok_or_else(|| MediaError::Media("AVFoundation media type missing".into()))?;
    #[allow(deprecated)]
    let tracks = unsafe { composition.tracksWithMediaType(kind) };
    Ok(tracks.firstObject())
}

/// The track's display matrix, then a uniform scale to fit `render`, then a
/// shift to center it.
fn fit(track: &AVAssetTrack, render: CGSize) -> CGAffineTransform {
    let (size, rotate) = unsafe { (track.naturalSize(), track.preferredTransform()) };
    let (width, height) = display_size(size, rotate);
    // Where the rotated picture lands: some files' matrices leave it at a
    // negative offset, so measure the corners rather than trusting tx, ty.
    let corners = [
        (0.0, 0.0),
        (size.width, 0.0),
        (0.0, size.height),
        (size.width, size.height),
    ];
    let xs = corners.map(|(x, y)| rotate.a * x + rotate.c * y + rotate.tx);
    let ys = corners.map(|(x, y)| rotate.b * x + rotate.d * y + rotate.ty);
    let min_x = xs.into_iter().fold(f64::INFINITY, f64::min);
    let min_y = ys.into_iter().fold(f64::INFINITY, f64::min);
    let scale = (render.width / width.max(1.0)).min(render.height / height.max(1.0));
    let offset_x = (render.width - width * scale) / 2.0;
    let offset_y = (render.height - height * scale) / 2.0;
    CGAffineTransform {
        a: rotate.a * scale,
        b: rotate.b * scale,
        c: rotate.c * scale,
        d: rotate.d * scale,
        tx: (rotate.tx - min_x) * scale + offset_x,
        ty: (rotate.ty - min_y) * scale + offset_y,
    }
}

/// The source's frame duration, so a re-encode keeps its frame rate.
fn frame_duration(track: &AVAssetTrack) -> CMTime {
    let shortest = unsafe { track.minFrameDuration() };
    if seconds(shortest) > 0.0 {
        return shortest;
    }
    let rate = unsafe { track.nominalFrameRate() } as f64;
    let rate = if rate > 0.0 { rate } else { 30.0 };
    unsafe { CMTime::new((30_000.0 / rate).round() as i64, 30_000) }
}

fn file_type(container: Container) -> Result<&'static AVFileType> {
    let kind = unsafe {
        match container {
            Container::Mp4 => AVFileTypeMPEG4,
            Container::Mov => AVFileTypeQuickTimeMovie,
            Container::M4v => AVFileTypeAppleM4V,
        }
    };
    kind.ok_or_else(|| MediaError::Media("AVFoundation file type missing".into()))
}

fn file_url(path: &Path) -> Result<Retained<NSURL>> {
    NSURL::from_file_path(path)
        .ok_or_else(|| MediaError::Media(format!("bad path: {}", path.display())))
}

/// Starts the export and blocks until it ends, reporting progress about ten
/// times a second and cancelling when `progress` returns false.
fn run(session: &AVAssetExportSession, progress: &dyn Fn(f32) -> bool) -> Result<()> {
    let (done, finished) = mpsc::channel::<()>();
    let handler = RcBlock::new(move || {
        let _ = done.send(());
    });
    unsafe { session.exportAsynchronouslyWithCompletionHandler(&handler) };
    let mut cancelled = false;
    loop {
        match finished.recv_timeout(POLL) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !cancelled && !progress(unsafe { session.progress() }) {
                    unsafe { session.cancelExport() };
                    cancelled = true;
                }
            }
        }
    }
    let status = unsafe { session.status() };
    if status == AVAssetExportSessionStatus::Completed {
        progress(1.0);
        return Ok(());
    }
    if cancelled || status == AVAssetExportSessionStatus::Cancelled {
        return Err(MediaError::Cancelled);
    }
    Err(match unsafe { session.error() } {
        Some(error) => ns_error(&error),
        None => MediaError::Media("export failed".into()),
    })
}

// H.264 and HEVC: AVAssetReader into AVAssetWriter.

/// Bit rate in bits per second for a re-encode. `source` is the source's
/// own data rate scaled to the output size. `high` gives 1.5x the source,
/// `medium` 1x, `small` 0.6x, never below a floor for the output size, so a
/// near-empty source still looks clean, and never above 15x that floor.
fn bit_rate(source: f64, width: u32, height: u32, quality: Quality) -> f64 {
    let floor = match width.min(height) {
        0..=480 => 800_000.0,
        481..=720 => 1_200_000.0,
        721..=1080 => 1_600_000.0,
        1081..=1440 => 3_000_000.0,
        _ => 6_000_000.0,
    };
    let multiplier = match quality {
        Quality::High => 1.5,
        Quality::Medium => 1.0,
        Quality::Small => 0.6,
    };
    let source = if source.is_finite() { source } else { 0.0 };
    (source.max(floor) * multiplier).min(floor * 15.0)
}

/// The highest data rate among the sources, each scaled down by how much
/// smaller the output is than the source.
fn source_rate(plan: &ExportPlan, placed: &[Placed]) -> Result<f64> {
    let out = plan.width as f64 * plan.height as f64;
    let mut rate: f64 = 0.0;
    for place in placed {
        let track = place.source.video(place.path)?;
        let (bits, size) = unsafe { (track.estimatedDataRate() as f64, track.naturalSize()) };
        let pixels = (size.width * size.height).max(1.0);
        rate = rate.max(bits * (out / pixels).min(1.0));
    }
    Ok(rate)
}

/// Whether any piece needs rotating or scaling, or plays at another speed.
/// If none does, the reader hands over decoded frames as they are, which
/// skips a compositing pass. A piece at another speed is rendered at the
/// frame rate, so a 2x piece drops every other frame instead of writing
/// frames twice as often, and a slow one holds each frame longer.
fn needs_render(plan: &ExportPlan, placed: &[Placed]) -> Result<bool> {
    if plan.pieces.iter().any(ExportPiece::is_scaled) {
        return Ok(true);
    }
    for place in placed {
        let track = place.source.video(place.path)?;
        let (size, t) = unsafe { (track.naturalSize(), track.preferredTransform()) };
        let upright = t.a == 1.0 && t.b == 0.0 && t.c == 0.0 && t.d == 1.0;
        let placed_at_origin = t.tx == 0.0 && t.ty == 0.0;
        let same_size = size.width == plan.width as f64 && size.height == plan.height as f64;
        if !(upright && placed_at_origin && same_size) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn number(value: f64) -> Retained<NSNumber> {
    NSNumber::new_f64(value)
}

fn int(value: i64) -> Retained<NSNumber> {
    NSNumber::new_i64(value)
}

fn yes(value: bool) -> Retained<NSNumber> {
    NSNumber::new_bool(value)
}

fn key(key: Option<&'static NSString>) -> Result<&'static NSString> {
    key.ok_or_else(|| MediaError::Media("AVFoundation settings key missing".into()))
}

/// A settings dictionary from (key, value) pairs.
fn settings(entries: &[(&NSString, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<&NSString> = entries.iter().map(|(k, _)| *k).collect();
    let values: Vec<&AnyObject> = entries.iter().map(|(_, v)| *v).collect();
    NSDictionary::from_slices(&keys, &values)
}

/// Writer settings for the video: hardware encoder required, speed over
/// quality when `fast`, no frame reordering, a bit rate tied to the source.
fn video_settings(
    plan: &ExportPlan,
    placed: &[Placed],
    fast: bool,
) -> Result<Retained<NSDictionary<NSString, AnyObject>>> {
    if plan.codec == Codec::ProRes {
        // ProRes 422 has no bit rate or keyframe settings to tune.
        let (width, height) = (int(plan.width as i64), int(plan.height as i64));
        return Ok(settings(&[
            (key(unsafe { AVVideoCodecKey })?, key(unsafe { AVVideoCodecTypeAppleProRes422 })?),
            (key(unsafe { AVVideoWidthKey })?, &width),
            (key(unsafe { AVVideoHeightKey })?, &height),
        ]));
    }
    let codec = unsafe {
        match plan.codec {
            Codec::Hevc => AVVideoCodecTypeHEVC,
            _ => AVVideoCodecTypeH264,
        }
    };
    let codec = key(codec)?;
    let rate = bit_rate(
        source_rate(plan, placed)?,
        plan.width,
        plan.height,
        plan.quality,
    );
    let first = placed[0].source.video(placed[0].path)?;
    let fps = 1.0 / seconds(frame_duration(first)).max(1e-3);

    let bits = int(rate.round() as i64);
    let (fps, no, keyframes, speed) = (number(fps.round()), yes(false), number(4.0), yes(true));
    let mut compression: Vec<(&NSString, &AnyObject)> = vec![
        (key(unsafe { AVVideoAverageBitRateKey })?, &bits),
        (key(unsafe { AVVideoExpectedSourceFrameRateKey })?, &fps),
        (key(unsafe { AVVideoAllowFrameReorderingKey })?, &no),
        (
            key(unsafe { AVVideoMaxKeyFrameIntervalDurationKey })?,
            &keyframes,
        ),
    ];
    if fast {
        // kVTCompressionPropertyKey_PrioritizeEncodingSpeedOverQuality
        compression.push((ns_string!("PrioritizeEncodingSpeedOverQuality"), &speed));
    }
    if plan.codec == Codec::H264 {
        let profile = key(unsafe { AVVideoProfileLevelH264HighAutoLevel })?;
        compression.push((key(unsafe { AVVideoProfileLevelKey })?, profile));
    }
    let compression = settings(&compression);
    let required = yes(true);
    // kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder
    let encoder = settings(&[(
        ns_string!("RequireHardwareAcceleratedVideoEncoder"),
        &required,
    )]);
    let (width, height) = (int(plan.width as i64), int(plan.height as i64));
    Ok(settings(&[
        (key(unsafe { AVVideoCodecKey })?, codec),
        (key(unsafe { AVVideoWidthKey })?, &width),
        (key(unsafe { AVVideoHeightKey })?, &height),
        (
            key(unsafe { AVVideoCompressionPropertiesKey })?,
            &compression,
        ),
        (key(unsafe { AVVideoEncoderSpecificationKey })?, &encoder),
    ]))
}

/// Decoded frames as 4:2:0 in either range: the decoder picks the one it
/// makes natively, and the hardware encoder takes both. Asking for one
/// range only costs a conversion per frame when the source is in the other
/// (video range from a full-range 1080p60 source decodes about 6x slower).
fn pixel_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    let formats = NSArray::from_retained_slice(&[int(VIDEO_RANGE as i64), int(FULL_RANGE as i64)]);
    // kCVPixelBufferPixelFormatTypeKey
    settings(&[(ns_string!("PixelFormatType"), &formats)])
}

/// Decoded audio: 16-bit interleaved PCM, 48 kHz stereo, mixed by the reader.
fn pcm_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    let (format, rate, channels) = (
        int(FORMAT_LPCM as i64),
        number(AUDIO_RATE),
        int(AUDIO_CHANNELS),
    );
    let (depth, no) = (int(16), yes(false));
    settings(&[
        (ns_string!("AVFormatIDKey"), &format),
        (ns_string!("AVSampleRateKey"), &rate),
        (ns_string!("AVNumberOfChannelsKey"), &channels),
        (ns_string!("AVLinearPCMBitDepthKey"), &depth),
        (ns_string!("AVLinearPCMIsFloatKey"), &no),
        (ns_string!("AVLinearPCMIsBigEndianKey"), &no),
        (ns_string!("AVLinearPCMIsNonInterleaved"), &no),
    ])
}

fn aac_settings() -> Retained<NSDictionary<NSString, AnyObject>> {
    let (format, rate, channels) = (
        int(FORMAT_AAC as i64),
        number(AUDIO_RATE),
        int(AUDIO_CHANNELS),
    );
    let bits = int(AUDIO_BIT_RATE);
    settings(&[
        (ns_string!("AVFormatIDKey"), &format),
        (ns_string!("AVSampleRateKey"), &rate),
        (ns_string!("AVNumberOfChannelsKey"), &channels),
        (ns_string!("AVEncoderBitRateKey"), &bits),
    ])
}

/// Reads the composition and writes it with the hardware encoder. Video
/// and audio each run on their own thread; this one reports progress about
/// ten times a second and cancels when `progress` returns false.
fn encode(
    composition: &AVMutableComposition,
    plan: &ExportPlan,
    placed: &[Placed],
    mix: Option<&AVMutableAudioMix>,
    progress: &dyn Fn(f32) -> bool,
) -> Result<()> {
    let reader = unsafe { AVAssetReader::assetReaderWithAsset_error(composition) }
        .map_err(|e| ns_error(&e))?;
    let video_track = composition_track(composition, unsafe { AVMediaTypeVideo })?
        .ok_or_else(|| MediaError::Media("composition has no video track".into()))?;
    let pixels = pixel_settings();
    let video_output: Retained<AVAssetReaderOutput> = if needs_render(plan, placed)? {
        let tracks = NSArray::from_slice(&[&**video_track as &AVAssetTrack]);
        let output = unsafe {
            AVAssetReaderVideoCompositionOutput::assetReaderVideoCompositionOutputWithVideoTracks_videoSettings(
                &tracks,
                Some(&pixels),
            )
        };
        let video = video_composition(composition, plan, placed)?;
        unsafe { output.setVideoComposition(Some(&video)) };
        Retained::into_super(output)
    } else {
        let output = unsafe {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                &video_track,
                Some(&pixels),
            )
        };
        Retained::into_super(output)
    };
    // Every audio track: the clips' sound and the voice lines, mixed.
    let audio_tracks: Vec<Retained<AVMutableCompositionTrack>> = if plan.audio {
        let kind = unsafe { AVMediaTypeAudio }
            .ok_or_else(|| MediaError::Media("AVFoundation media type missing".into()))?;
        #[allow(deprecated)]
        unsafe { composition.tracksWithMediaType(kind) }.to_vec()
    } else {
        Vec::new()
    };
    let audio_output: Option<Retained<AVAssetReaderOutput>> = (!audio_tracks.is_empty()).then(|| {
        let refs: Vec<&AVAssetTrack> = audio_tracks.iter().map(|t| &****t).collect();
        let tracks = NSArray::from_slice(&refs);
        let output = unsafe {
            AVAssetReaderAudioMixOutput::assetReaderAudioMixOutputWithAudioTracks_audioSettings(
                &tracks,
                Some(&pcm_settings()),
            )
        };
        // Sound in a sped-up or slowed piece keeps its pitch.
        if let Ok(spectral) = spectral() {
            unsafe { output.setAudioTimePitchAlgorithm(spectral) };
        }
        if let Some(mix) = mix {
            unsafe { output.setAudioMix(Some(mix)) };
        }
        Retained::into_super(output)
    });

    let url = file_url(&plan.out)?;
    let writer = unsafe {
        AVAssetWriter::assetWriterWithURL_fileType_error(&url, file_type(plan.container)?)
    }
    .map_err(|e| ns_error(&e))?;
    let video_kind = key(unsafe { AVMediaTypeVideo })?;
    // AVAssetWriterInput throws (which aborts) on settings the encoder
    // refuses, so ask first. Some encoders refuse the speed hint; go on
    // without it rather than fail.
    let can_apply = |settings: &NSDictionary<NSString, AnyObject>| unsafe {
        writer.canApplyOutputSettings_forMediaType(Some(settings), video_kind)
    };
    let video_settings = match video_settings(plan, placed, true)? {
        fast if can_apply(&fast) => fast,
        _ => video_settings(plan, placed, false)?,
    };
    if !can_apply(&video_settings) {
        return Err(MediaError::Media(
            "this Mac's hardware encoder cannot write these settings".into(),
        ));
    }
    let video_input = unsafe {
        AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
            video_kind,
            Some(&video_settings),
        )
    };
    // Zooms, transitions and the look: frames go through Core Image and
    // into the encoder through a pixel buffer adaptor.
    let mut draw = match &plan.effects {
        Some(effects) if !effects.scene.is_empty() => {
            let renderer = effects::Renderer::new(effects, plan.width, plan.height)?;
            let adaptor = unsafe {
                AVAssetWriterInputPixelBufferAdaptor::assetWriterInputPixelBufferAdaptorWithAssetWriterInput_sourcePixelBufferAttributes(
                    &video_input,
                    None,
                )
            };
            Some(Draw { renderer, adaptor })
        }
        _ => None,
    };
    let mut pumps = vec![(video_output, video_input, true)];
    if let Some(output) = audio_output {
        // ProRes keeps its sound uncompressed, like the ProRes preset.
        let sound = if plan.codec == Codec::ProRes { pcm_settings() } else { aac_settings() };
        let input = unsafe {
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                key(AVMediaTypeAudio)?,
                Some(&sound),
            )
        };
        pumps.push((output, input, false));
    }
    for (output, input, _) in &pumps {
        unsafe {
            output.setAlwaysCopiesSampleData(false);
            input.setExpectsMediaDataInRealTime(false);
            if !reader.canAddOutput(output) || !writer.canAddInput(input) {
                return Err(MediaError::Media("could not set up the encoder".into()));
            }
            reader.addOutput(output);
            writer.addInput(input);
        }
    }

    if !unsafe { reader.startReading() } {
        return Err(failure(
            unsafe { reader.error() },
            "could not read the timeline",
        ));
    }
    if !unsafe { writer.startWriting() } {
        unsafe { reader.cancelReading() };
        return Err(failure(
            unsafe { writer.error() },
            "could not start the encoder",
        ));
    }
    unsafe { writer.startSessionAtSourceTime(kCMTimeZero) };

    let total = placed.last().map_or(0.0, |last| {
        seconds(last.at.start) + seconds(last.at.duration)
    });
    let stop = AtomicBool::new(false);
    let at = AtomicU64::new(0f64.to_bits());
    let mut cancelled = false;
    let all_ok = thread::scope(|scope| {
        let handles: Vec<_> = pumps
            .iter()
            .map(|(output, input, is_video)| {
                let pump = Pump {
                    output,
                    input,
                    at: is_video.then_some(&at),
                    stop: &stop,
                    draw: if *is_video { draw.take() } else { None },
                };
                scope.spawn(move || autoreleasepool(|_| pump.run()))
            })
            .collect();
        let mut last = Instant::now();
        while !handles.iter().all(|h| h.is_finished()) {
            thread::sleep(Duration::from_millis(10));
            if last.elapsed() >= POLL {
                last = Instant::now();
                let share = (f64::from_bits(at.load(Ordering::Relaxed)) / total.max(1e-3)) as f32;
                if !cancelled && !progress(share.clamp(0.0, 1.0)) {
                    cancelled = true;
                    stop.store(true, Ordering::Relaxed);
                }
            }
        }
        handles.into_iter().all(|h| h.join().unwrap_or(false))
    });

    let reader_failed = unsafe { reader.status() } == AVAssetReaderStatus::Failed;
    if cancelled || !all_ok || reader_failed {
        let error = if cancelled {
            MediaError::Cancelled
        } else if unsafe { writer.status() } == AVAssetWriterStatus::Failed {
            failure(unsafe { writer.error() }, "the encoder failed")
        } else {
            failure(unsafe { reader.error() }, "reading the timeline failed")
        };
        unsafe {
            reader.cancelReading();
            writer.cancelWriting();
        }
        let _ = std::fs::remove_file(&plan.out);
        return Err(error);
    }

    // Stretching sound for a piece at another speed leaves a short tail past
    // the end. The output ends where the timeline does.
    if plan.pieces.iter().any(ExportPiece::is_scaled) || !plan.voices.is_empty() {
        let video = composition_track(composition, unsafe { AVMediaTypeVideo })?;
        let end = video.map_or(unsafe { composition.duration() }, |t| unsafe {
            let range = t.timeRange();
            range.start.add(range.duration)
        });
        unsafe { writer.endSessionAtSourceTime(end) };
    }
    let (done, finished) = mpsc::channel::<()>();
    let handler = RcBlock::new(move || {
        let _ = done.send(());
    });
    unsafe { writer.finishWritingWithCompletionHandler(&handler) };
    let _ = finished.recv();
    if unsafe { writer.status() } != AVAssetWriterStatus::Completed {
        return Err(failure(unsafe { writer.error() }, "the encoder failed"));
    }
    progress(1.0);
    Ok(())
}

fn failure(error: Option<Retained<NSError>>, fallback: &str) -> MediaError {
    match error {
        Some(error) => ns_error(&error),
        None => MediaError::Media(fallback.into()),
    }
}

/// Draws effects on video frames on their way to the encoder.
struct Draw {
    renderer: effects::Renderer,
    adaptor: Retained<AVAssetWriterInputPixelBufferAdaptor>,
}

impl Draw {
    /// Appends the sample's frame, drawn on when anything shows on it.
    fn append(&mut self, sample: &objc2_core_media::CMSampleBuffer) -> Result<bool> {
        let time = unsafe { sample.presentation_time_stamp() };
        let Some(frame) = (unsafe { sample.image_buffer() }) else {
            return Ok(true);
        };
        let t = self.renderer.frame_at(seconds(time));
        if !self.renderer.draws(t) {
            return Ok(unsafe { self.adaptor.appendPixelBuffer_withPresentationTime(&frame, time) });
        }
        let drawn = self.renderer.render(&frame, t)?;
        Ok(unsafe { self.adaptor.appendPixelBuffer_withPresentationTime(&drawn, time) })
    }
}

/// Moves samples from one reader output to one writer input.
struct Pump<'a> {
    output: &'a AVAssetReaderOutput,
    input: &'a AVAssetWriterInput,
    /// Where the last video sample sat, in seconds, for progress.
    at: Option<&'a AtomicU64>,
    stop: &'a AtomicBool,
    draw: Option<Draw>,
}

// SAFETY: each output and input is used by one thread only, the pattern
// Apple documents for AVAssetReader and AVAssetWriter (one queue per track).
unsafe impl Send for Pump<'_> {}

enum Step {
    More,
    End,
    Failed,
}

impl Pump<'_> {
    /// True when every sample was written, false when stopped or failed.
    fn run(mut self) -> bool {
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return false;
            }
            if !unsafe { self.input.isReadyForMoreMediaData() } {
                thread::sleep(Duration::from_micros(500));
                continue;
            }
            let step = autoreleasepool(|_| {
                let Some(sample) = (unsafe { self.output.copyNextSampleBuffer() }) else {
                    return Step::End;
                };
                if let Some(at) = self.at {
                    let time = seconds(unsafe { sample.presentation_time_stamp() });
                    at.store(time.to_bits(), Ordering::Relaxed);
                }
                let appended = match &mut self.draw {
                    Some(draw) => draw.append(&sample).unwrap_or(false),
                    None => unsafe { self.input.appendSampleBuffer(&sample) },
                };
                if appended { Step::More } else { Step::Failed }
            });
            match step {
                Step::More => {}
                Step::End => {
                    unsafe { self.input.markAsFinished() };
                    return true;
                }
                Step::Failed => {
                    // The other track may be waiting on this one; let it go.
                    self.stop.store(true, Ordering::Relaxed);
                    return false;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(path: &str, start: f64, end: f64, muted: bool) -> ExportPiece {
        ExportPiece {
            path: PathBuf::from(path),
            start,
            end,
            muted,
            duration: end - start,
        }
    }

    #[test]
    fn pieces_at_another_speed_do_not_merge() {
        let fast = ExportPiece {
            duration: 1.0,
            ..piece("a.mp4", 2.0, 4.0, false)
        };
        let pieces = [
            piece("a.mp4", 0.0, 2.0, false),
            fast.clone(),
            piece("a.mp4", 4.0, 5.0, false),
        ];
        assert_eq!(merge(&pieces).len(), 3);
        assert!(fast.is_scaled());
    }

    #[test]
    fn touching_pieces_of_one_file_merge() {
        let pieces = [
            piece("a.mp4", 0.0, 2.0, false),
            piece("a.mp4", 2.0, 5.0, false),
            piece("a.mp4", 7.0, 8.0, false),
            piece("b.mp4", 8.0, 9.0, false),
            piece("b.mp4", 9.0, 10.0, true),
        ];
        let merged = merge(&pieces);
        assert_eq!(
            merged,
            vec![
                piece("a.mp4", 0.0, 5.0, false),
                piece("a.mp4", 7.0, 8.0, false),
                piece("b.mp4", 8.0, 9.0, false),
                piece("b.mp4", 9.0, 10.0, true),
            ]
        );
    }

    #[test]
    fn bit_rate_follows_the_source_with_floors_and_a_ceiling() {
        // A 1.8 Mbps 1080p screen recording.
        assert_eq!(
            bit_rate(1_800_000.0, 1612, 1080, Quality::High),
            2_700_000.0
        );
        assert_eq!(
            bit_rate(1_800_000.0, 1612, 1080, Quality::Medium),
            1_800_000.0
        );
        assert!((bit_rate(1_800_000.0, 1612, 1080, Quality::Small) - 1_080_000.0).abs() < 1.0);
        // A near-empty source gets the floor for its size.
        assert_eq!(
            bit_rate(100_000.0, 1920, 1080, Quality::Medium),
            1_600_000.0
        );
        assert_eq!(bit_rate(0.0, 3840, 2160, Quality::Medium), 6_000_000.0);
        // A ProRes source does not turn into a 200 Mbps H.264.
        assert_eq!(
            bit_rate(150_000_000.0, 1920, 1080, Quality::High),
            24_000_000.0
        );
        assert_eq!(bit_rate(f64::NAN, 1280, 720, Quality::Medium), 1_200_000.0);
    }
}
