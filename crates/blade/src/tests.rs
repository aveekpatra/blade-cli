//! Engine tests: requests in, answers out, with a fake media backend so they
//! run anywhere. Real decoding is tested in blade-media.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blade_core::model::{Audio, Author, Video};
use blade_core::protocol::{Request, Response};
use blade_media::{ScreenText, Sentence, TextLine, Word, 
    ExportPlan, Filmstrip, FrameIndex, FrameRequest, MediaBackend, MediaError, Probe, SheetRequest,
};
use serde_json::{Value, json};

use crate::commands::handle;
use crate::engine::{Dirs, Engine};

/// Every file is 10 s of 1080p 29.97 H.264 with stereo AAC.
struct FakeMedia;

impl MediaBackend for FakeMedia {
    fn probe(&self, path: &Path) -> blade_media::Result<Probe> {
        if !path.exists() {
            return Err(MediaError::Offline(path.into()));
        }
        // An .mp3 is three seconds of sound, like one line of a voiceover.
        if path.extension().is_some_and(|e| e == "mp3") {
            return Ok(Probe {
                duration: 3.0,
                start: 0.0,
                video: None,
                audio: Some(Audio {
                    codec: "mp3".into(),
                    sample_rate: 44100,
                    channels: 1,
                }),
            });
        }
        Ok(Probe {
            duration: 10.0,
            start: 0.0,
            video: Some(Video {
                codec: "avc1".into(),
                width: 1920,
                height: 1080,
                rate: 29.97,
                rotation: 0,
                variable_rate: false,
            }),
            audio: Some(Audio {
                codec: "aac".into(),
                sample_rate: 48000,
                channels: 2,
            }),
        })
    }
    fn frame_index(&self, _: &Path) -> blade_media::Result<FrameIndex> {
        Ok(FrameIndex::default())
    }
    fn frames(&self, requests: &[FrameRequest]) -> blade_media::Result<()> {
        for r in requests {
            fs::write(&r.out, format!("frame {} {}", r.path.display(), r.seconds)).unwrap();
        }
        Ok(())
    }
    fn sheet(&self, request: &SheetRequest) -> blade_media::Result<()> {
        fs::write(&request.out, format!("{} tiles", request.tiles.len())).unwrap();
        Ok(())
    }
    fn motion(&self, _: &Path, step: f64) -> blade_media::Result<Vec<f32>> {
        // Ten seconds: still for four, a new screen, still again, a zoom.
        let count = (10.0 / step) as usize;
        Ok((0..count.saturating_sub(1))
            .map(|i| match i as f64 * step {
                t if (4.0..4.25).contains(&t) => 0.6,
                t if (7.0..8.0).contains(&t) => 0.3,
                t if (4.25..7.0).contains(&t) => 0.02,
                _ => 0.0,
            })
            .collect())
    }
    fn activity(&self, _: &Path, step: f64, samples: std::ops::Range<usize>) -> blade_media::Result<Vec<blade_media::Area>> {
        // Typing in a small field near the bottom left from 2 s to 4 s.
        Ok(samples
            .take_while(|&i| (i as f64 + 1.0) * step < 10.0)
            .map(|i| match i as f64 * step {
                t if (2.0..4.0).contains(&t) => blade_media::Area {
                    change: 0.003,
                    area: Some([0.1, 0.7, 0.2, 0.05]),
                },
                _ => blade_media::Area { change: 0.0, area: None },
            })
            .collect())
    }
    fn read_text(
        &self,
        _: &Path,
        times: &[f64],
        progress: &dyn Fn(f32) -> bool,
    ) -> blade_media::Result<Vec<ScreenText>> {
        progress(1.0);
        Ok(times
            .iter()
            .map(|&t| ScreenText {
                t,
                lines: vec![TextLine {
                    text: match t {
                        t if t < 4.0 => "Google hasn't verified this app",
                        t if t < 7.5 => "Mail - Jane Doe - Outlook",
                        _ => "Select what Aturno can access",
                    }
                    .into(),
                    x: 0.1,
                    y: 0.1,
                    w: 0.5,
                    h: 0.05,
                    confidence: 1.0,
                }],
            })
            .collect())
    }
    fn transcribe(
        &self,
        _: &Path,
        _: &dyn Fn(f32) -> bool,
    ) -> blade_media::Result<Vec<Sentence>> {
        let word = |start: f64, end: f64, text: &str| Word {
            start,
            end,
            text: text.into(),
        };
        Ok(vec![
            Sentence {
                start: 1.0,
                end: 2.0,
                text: "Hello, this is a test.".into(),
                words: vec![
                    word(1.0, 1.3, "Hello,"),
                    word(1.3, 1.5, "this"),
                    word(1.5, 1.6, "is"),
                    word(1.6, 1.7, "a"),
                    word(1.7, 2.0, "test."),
                ],
            },
            Sentence {
                start: 5.0,
                end: 6.0,
                text: "Please cut Outlook.".into(),
                words: vec![
                    word(5.0, 5.3, "Please"),
                    word(5.3, 5.5, "cut"),
                    word(5.5, 6.0, "Outlook."),
                ],
            },
        ])
    }
    fn filmstrip(&self, _: &Path, out: &Path) -> blade_media::Result<Filmstrip> {
        fs::write(out, "strip").unwrap();
        Ok(Filmstrip {
            interval: 1.0,
            tile_width: 160,
            tile_height: 90,
            cols: 10,
            count: 10,
        })
    }
    fn peaks(&self, _: &Path, _: &Path) -> blade_media::Result<()> {
        Err(MediaError::NotImplemented("peaks"))
    }
    /// Close frames of one file barely change; far ones jump; another
    /// file is a new screen.
    fn jumps(&self, joins: &[blade_media::Join]) -> blade_media::Result<Vec<f32>> {
        Ok(joins
            .iter()
            .map(|j| match (j.before.0 == j.after.0, (j.before.1 - j.after.1).abs()) {
                (true, d) if d < 0.1 => 0.0005,
                (true, _) => 0.05,
                (false, _) => 0.5,
            })
            .collect())
    }
    fn export(&self, plan: &ExportPlan, progress: &dyn Fn(f32) -> bool) -> blade_media::Result<()> {
        if !progress(0.5) {
            return Err(MediaError::Cancelled);
        }
        fs::write(
            &plan.out,
            format!("{} pieces {:?}\n{:?}", plan.pieces.len(), plan.codec, plan.voices),
        )
        .unwrap();
        Ok(())
    }
}

struct Rig {
    engine: Arc<Engine>,
    dir: PathBuf,
}

impl Rig {
    fn new(name: &str) -> Rig {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "blade-engine-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("media")).unwrap();
        let dirs = Dirs {
            projects: dir.join("projects"),
            cache: dir.join("cache"),
        };
        Rig {
            engine: Arc::new(Engine::new(Arc::new(FakeMedia), dirs)),
            dir,
        }
    }

    /// A fake media file. Its bytes do not matter to FakeMedia.
    fn file(&self, name: &str) -> String {
        let path = self.dir.join("media").join(name);
        fs::write(&path, name.repeat(100)).unwrap();
        path.display().to_string()
    }

    fn send(&self, cmd: &str, args: Value) -> Response {
        self.request(Request {
            id: 1,
            cmd: cmd.into(),
            project: None,
            by: Author::Agent,
            agent: Some("claude".into()),
            op_id: None,
            if_rev: None,
            dry_run: false,
            args,
        })
    }

    fn request(&self, request: Request) -> Response {
        handle(&self.engine, &request)
    }

    /// The answer's text, panicking with the error if it failed.
    fn ok(&self, cmd: &str, args: Value) -> String {
        let response = self.send(cmd, args.clone());
        assert!(response.ok, "{cmd} {args} failed: {:?}", response.error);
        response.result.unwrap()["text"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    fn code(&self, cmd: &str, args: Value) -> String {
        let response = self.send(cmd, args);
        assert!(!response.ok, "{cmd} should have failed");
        response.error.unwrap().code
    }

    fn rev(&self) -> u64 {
        self.engine
            .pick(None)
            .unwrap()
            .lock()
            .unwrap()
            .project()
            .rev
    }

    fn length(&self) -> i64 {
        self.engine
            .pick(None)
            .unwrap()
            .lock()
            .unwrap()
            .project()
            .timeline
            .len()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn open_media_creates_a_project_at_the_footage_rate() {
    let rig = Rig::new("open");
    let a = rig.file("IMG_0412.MOV");
    let b = rig.file("IMG_0413.MOV");
    let text = rig.ok("open", json!({ "paths": [a, b] }));
    assert!(text.contains("created IMG_0412"), "{text}");
    let p = rig.engine.pick(None).unwrap();
    let p = p.lock().unwrap();
    assert_eq!(p.project().fps.to_string(), "30000/1001");
    assert_eq!(p.project().sources.len(), 2);
    // 10 s at 29.97 is 299 whole frames per file.
    assert_eq!(p.project().timeline.len(), 598);
}

#[test]
fn edits_answer_with_rev_and_length() {
    let rig = Rig::new("edits");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    assert_eq!(rig.length(), 300);

    let text = rig.ok("delete", json!({ "ranges": ["f10..f20", "f100..f150"] }));
    assert!(
        text.starts_with("rev 4  delete 2 ranges, -2.000s (60 frames)"),
        "{text}"
    );
    assert_eq!(rig.length(), 240);

    rig.ok("split", json!({ "times": ["2"] }));
    rig.ok("move", json!({ "range": "c1", "to": "end" }));
    rig.ok("mute", json!({ "ranges": ["0..1"] }));
    rig.ok("keep", json!({ "ranges": ["0..5"] }));
    assert_eq!(rig.length(), 150);

    let timeline = rig.ok("timeline", json!({}));
    assert!(timeline.contains("muted"), "{timeline}");
}

#[test]
fn dry_run_and_rev_checks_change_nothing() {
    let rig = Rig::new("safety");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    let rev = rig.rev();

    let mut dry = request("delete", json!({ "ranges": ["0..1"] }));
    dry.dry_run = true;
    let response = rig.request(dry);
    assert!(
        response.result.unwrap()["text"]
            .as_str()
            .unwrap()
            .starts_with("dry run")
    );
    assert_eq!(rig.rev(), rev);

    let mut stale = request("delete", json!({ "ranges": ["0..1"] }));
    stale.if_rev = Some(rev - 1);
    let response = rig.request(stale);
    assert_eq!(response.error.unwrap().code, "rev_conflict");
    assert_eq!(rig.rev(), rev);
}

#[test]
fn a_resent_request_is_applied_once() {
    let rig = Rig::new("opid");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    let mut first = request("delete", json!({ "ranges": ["0..1"] }));
    first.op_id = Some("same".into());
    let a = rig.request(first.clone());
    let b = rig.request(first);
    assert_eq!(a.result.unwrap()["rev"], b.result.unwrap()["rev"]);
    assert_eq!(rig.length(), 270);
}

#[test]
fn speed_changes_length_and_undoes() {
    let rig = Rig::new("speed");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    let text = rig.ok("speed", json!({ "speed": "2x", "ranges": ["0..4"] }));
    assert!(text.contains("speed 2x, 1 range, 1 clip changed"), "{text}");
    assert_eq!(rig.length(), 240);
    let timeline = rig.ok("timeline", json!({}));
    assert!(timeline.contains("2x"), "{timeline}");

    // A split inside the faster clip moves nothing.
    rig.ok("split", json!({ "times": ["1"] }));
    assert_eq!(rig.length(), 240);

    // In a batch, speed is a number. 2..3 is 30 frames at normal speed.
    rig.ok(
        "apply",
        json!({ "ops": [{ "op": "speed", "speed": 0.5, "ranges": ["2..3"] }] }),
    );
    assert_eq!(rig.length(), 270);
    assert_eq!(
        rig.code("speed", json!({ "speed": "64x", "ranges": ["0..1"] })),
        "bad_args"
    );
    rig.ok("undo", json!({ "n": 3 }));
    assert_eq!(rig.length(), 300);
}

#[test]
fn voice_lines_fit_and_hold() {
    let rig = Rig::new("voice");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    let text = rig.ok(
        "voice",
        json!({ "items": [rig.file("01.mp3"), rig.file("02.mp3")], "gap": "0.5s" }),
    );
    assert!(text.contains("voice v1") && text.contains("voice v2"), "{text}");
    let list = rig.ok("voices", json!({}));
    assert!(list.contains("v1  0:00.000..0:03.000"), "{list}");
    assert!(list.contains("v2  0:03.500..0:06.500"), "{list}");
    assert!(list.contains("Hello, this is a test."), "{list}");

    // Placed earlier, v2 overlaps v1.
    rig.ok("voice", json!({ "items": ["v2"], "at": "2" }));
    assert!(rig.ok("voices", json!({})).contains("overlaps v1"));

    // Fit the picture from v1 to v2 to v1's length: v2 starts as v1 ends.
    rig.ok("fit", json!({ "range": "v1..v2", "length": "v1" }));
    let list = rig.ok("voices", json!({}));
    assert!(list.contains("v2  0:03.000..0:06.000"), "{list}");
    assert!(!list.contains("overlaps"), "{list}");

    // A line past the end, then a held last frame to make room for it.
    rig.ok("voice", json!({ "items": ["v2"], "at": "end-1s" }));
    assert!(rig.ok("voices", json!({})).contains("past the end"));
    let before = rig.length();
    rig.ok("hold", json!({ "at": "end", "length": "2s" }));
    assert_eq!(rig.length(), before + 60);
    assert!(!rig.ok("voices", json!({})).contains("past the end"));

    assert!(rig.ok("status", json!({})).contains("2 lines, 6.000s"));
    assert!(rig.ok("transcript", json!({})).contains("Hello"));
    assert_eq!(
        rig.code("voice", json!({ "items": ["v1", rig.file("03.mp3")] })),
        "bad_args"
    );
    rig.ok("unvoice", json!({ "ids": ["v1"] }));
    assert_eq!(rig.code("unvoice", json!({ "ids": ["v1"] })), "not_found");
}

#[test]
fn zooms_transitions_and_the_look() {
    let rig = Rig::new("effects");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov"), rig.file("b.mov")] }));
    // A zoom at a point, then one placed from where the picture changes.
    let text = rig.ok("zoom", json!({ "items": ["1..3"], "at": "0.25,0.75", "scale": "2.5x" }));
    assert!(text.contains("zoom z1 2.5x at 0.25,0.75"), "{text}");
    let text = rig.ok("zoom", json!({ "items": ["c2"] }));
    assert!(text.contains("zoom z2 2x at 0.20,0.72"), "{text}");
    let list = rig.ok("zooms", json!({}));
    assert!(list.contains("z1    0:01.000..0:03.000"), "{list}");
    assert!(list.contains("z2    0:10.000..0:20.000"), "{list}");
    // Words on screen.
    let text = rig.ok("zoom", json!({ "items": ["z1"], "on": "verified", "range": "2..3.5" }));
    assert!(text.contains("zoom z1 changed"), "{text}");
    let list = rig.ok("zooms", json!({}));
    assert!(list.contains("z1    0:02.000..0:03.500") && list.contains("1.5x  at 0.35,0.13"), "{list}");
    assert_eq!(rig.code("zoom", json!({ "items": ["z1"], "on": "not there" })), "not_found");
    // A zoom follows its footage: cut a second before it.
    rig.ok("delete", json!({ "ranges": ["0..1"] }));
    assert!(rig.ok("zooms", json!({})).contains("z1    0:01.000..0:02.500"));
    // Zoom ids are ranges.
    assert!(rig.ok("sheet", json!({ "target": ["z1"] })).contains("jpg"));
    rig.ok("unzoom", json!({ "ids": ["all"] }));
    assert!(rig.ok("zooms", json!({})).contains("no zooms"));
    // Auto: the typing in each clip gets a zoom.
    let text = rig.ok("zoom", json!({ "auto": true }));
    assert!(text.contains("added 2 zooms"), "{text}");
    // Run again: those stretches already have zooms.
    assert!(rig.ok("zoom", json!({ "auto": true })).contains("no zooms"));

    // Transitions sit at cuts and go through undo.
    assert_eq!(rig.code("transition", json!({ "kind": "dissolve", "cuts": ["4.5"] })), "bad_args");
    let text = rig.ok("transition", json!({ "kind": "dissolve", "cuts": ["c2"], "length": "1s" }));
    assert!(text.contains("transition dissolve 1.000s at 1 cut"), "{text}");
    rig.ok("transition", json!({ "kind": "black", "cuts": ["start", "end"] }));
    let list = rig.ok("transitions", json!({}));
    assert!(list.contains("cut before c2") && list.contains("dissolve 1.000s"), "{list}");
    assert!(list.contains("end") && list.contains("black 0.500s"), "{list}");
    rig.ok("undo", json!({}));
    assert!(!rig.ok("transitions", json!({})).contains("black"));

    // The look.
    assert!(rig.ok("look", json!({})).contains("no look"));
    let text = rig.ok("look", json!({ "background": "dusk", "padding": "8%" }));
    assert!(text.contains("background  dusk") && text.contains("padding     8%"), "{text}");
    assert_eq!(rig.code("look", json!({ "background": "plaid" })), "bad_args");
    assert_eq!(rig.code("look", json!({ "padding": "90%" })), "bad_args");
    rig.ok("look", json!({ "off": true }));
    assert!(rig.ok("look", json!({})).contains("no look"));
}

#[test]
fn subtitles_come_from_what_is_said() {
    let rig = Rig::new("subtitles");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov"), rig.file("b.mov")] }));
    assert!(rig.ok("subtitles", json!({})).contains("no subtitles"));
    // Each clip says two sentences: four cues.
    let text = rig.ok("subtitles", json!({ "make": true }));
    assert!(text.contains("subtitle 4 cues"), "{text}");
    let list = rig.ok("subtitles", json!({}));
    assert!(list.contains("t1    0:01.000..0:02.300") && list.contains("Hello, this is a test."), "{list}");
    assert!(list.contains("t4    0:15.000..0:16.300"), "{list}");
    assert!(list.contains("style: white on black 75%, bottom, 4.5% high"), "{list}");
    // Fixing the words.
    let text = rig.ok("subtitle", json!({ "target": "t2", "text": "Please cut it." }));
    assert!(text.contains("subtitle t2 changed"), "{text}");
    assert!(rig.ok("subtitles", json!({ "range": "4..7" })).contains("Please cut it."));
    // A muted clip is not heard: making again leaves it out.
    rig.ok("mute", json!({ "ranges": ["c2"] }));
    let text = rig.ok("subtitles", json!({ "make": true }));
    assert!(text.contains("subtitles: 4 cues out, 2 cues in"), "{text}");
    // The style.
    let text = rig.ok("subtitles", json!({ "background": "none", "position": "top", "size": "6%" }));
    assert!(text.contains("style: white with no box, top, 6% high"), "{text}");
    assert_eq!(rig.code("subtitles", json!({ "color": "plaid" })), "bad_args");
    assert_eq!(rig.code("subtitles", json!({ "size": "50%" })), "bad_args");
    // A cue follows its words: cut a second before it.
    rig.ok("delete", json!({ "ranges": ["0..1"] }));
    assert!(rig.ok("subtitles", json!({})).contains("t5    0:00.000..0:01.300"));
    // By hand, and as a range.
    let text = rig.ok("subtitle", json!({ "target": "8..9", "text": "Thanks" }));
    assert!(text.contains("subtitle 1 cue"), "{text}");
    assert_eq!(rig.code("subtitle", json!({ "target": "8..9" })), "bad_args");
    assert!(rig.ok("sheet", json!({ "target": ["t7"] })).contains("jpg"));
    // SRT.
    let srt = rig.dir.join("out.srt");
    let text = rig.ok("subtitles", json!({ "srt": srt.display().to_string() }));
    assert!(text.contains("wrote 3 cues"), "{text}");
    let file = fs::read_to_string(&srt).unwrap();
    assert!(file.starts_with("1\n00:00:00,000 --> 00:00:01,300\nHello, this is a test.\n"), "{file}");
    assert!(rig.ok("subtitles", json!({ "hide": true })).contains(", hidden"));
    rig.ok("unsubtitle", json!({ "ids": ["all"] }));
    assert!(rig.ok("subtitles", json!({})).contains("no subtitles"));
    assert_eq!(rig.code("unsubtitle", json!({ "ids": ["t1"] })), "not_found");
}

#[test]
fn music_is_a_line_on_another_lane() {
    let rig = Rig::new("lanes");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    rig.ok("voice", json!({ "items": [rig.file("01.mp3")], "at": "2" }));
    // A 3 s file on lane 2, looped under the 10 s picture, ducked under v1.
    let text = rig.ok(
        "voice",
        json!({ "items": [rig.file("02.mp3")], "lane": 2, "volume": "-18dB", "duck": "-10dB",
                "fade_in": "1s", "fade_out": "2s", "repeat": true }),
    );
    assert!(text.contains("voice v2"), "{text}");
    let list = rig.ok("voices", json!({}));
    assert!(list.contains("v2  0:00.000..0:10.000"), "{list}");
    assert!(list.contains("[lane 2, -18dB, -10dB under other lanes, fades 1s 2s, loops]"), "{list}");
    assert!(!list.contains("overlaps"), "lanes do not overlap each other: {list}");
    assert!(rig.ok("status", json!({})).contains("on 2 lanes"));

    // Export: v1 plays once at full level; v2 plays its file 4 times (3 + 3
    // + 3 + 1 s), each piece with its levels.
    let out = rig.dir.join("lanes.mp4");
    rig.ok("export", json!({ "file": out, "codec": "h264", "wait": true }));
    let plan = fs::read_to_string(&out).unwrap();
    assert_eq!(plan.matches("VoicePiece").count(), 5, "{plan}");
    assert_eq!(plan.matches("gain: []").count(), 1, "{plan}");

    // Change levels later; stop the loop.
    rig.ok("voice", json!({ "items": ["v2"], "volume": "-24dB", "no_loop": true }));
    let list = rig.ok("voices", json!({}));
    assert!(list.contains("v2  0:00.000..0:03.000") && list.contains("-24dB"), "{list}");
    assert_eq!(rig.code("voice", json!({ "items": ["v2"], "lane": 0 })), "bad_args");
    assert_eq!(rig.code("voice", json!({ "items": ["v2"] })), "bad_args");
}

#[test]
fn cuts_finds_joins_that_jump() {
    let rig = Rig::new("cuts");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov"), rig.file("b.mov")] }));
    // One join where the picture carries on (split only), one jump inside
    // a.mov, and the join into b.mov.
    rig.ok("split", json!({ "times": ["1"] }));
    rig.ok("delete", json!({ "ranges": ["3..5"] }));
    let text = rig.ok("cuts", json!({}));
    assert!(text.starts_with("2 joins: 0 seamless, 1 jump, 1 new screen"), "{text}");
    assert!(text.contains("0:03.000"), "{text}");
}

#[test]
fn undo_redo_and_batches() {
    let rig = Rig::new("undo");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    rig.ok("delete", json!({ "ranges": ["0..1"] }));
    rig.ok("delete", json!({ "ranges": ["0..1"] }));
    assert_eq!(rig.length(), 240);
    rig.ok("undo", json!({ "n": 2 }));
    assert_eq!(rig.length(), 300);
    rig.ok("redo", json!({}));
    assert_eq!(rig.length(), 270);

    let rev = rig.rev();
    rig.ok(
        "apply",
        json!({ "ops": [
            { "op": "delete", "ranges": ["0..1"] },
            { "op": "move", "range": "0..1", "to": "end" },
            { "op": "mute", "ranges": ["0..2"] }
        ]}),
    );
    assert_eq!(rig.rev(), rev + 1, "a batch is one revision");
    rig.ok("undo", json!({}));
    assert_eq!(rig.length(), 270);

    // A bad item fails the whole batch.
    let code = rig.code("apply", json!({ "ops": [{ "op": "delete", "ranges": ["0..1"] }, { "op": "delete", "ranges": ["99..100"] }] }));
    assert_eq!(code, "bad_args");
    assert_eq!(rig.length(), 270);
}

#[test]
fn markers_follow_footage_and_close_with_a_reply() {
    let rig = Rig::new("markers");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    rig.ok("mark", json!({ "target": "5", "text": "cut this" }));
    rig.ok("mark", json!({ "target": "1..2", "text": "too slow" }));
    rig.ok("delete", json!({ "ranges": ["0..1"] }));

    let list = rig.ok("markers", json!({}));
    assert!(list.contains("m1  open  0:04.000"), "{list}");
    assert!(list.contains("m2  open  0:00.000..0:01.000"), "{list}");

    rig.ok("delete", json!({ "ranges": ["m1"] }));
    rig.ok("done", json!({ "ids": ["m1"], "reply": "Cut it" }));
    let all = rig.ok("markers", json!({ "all": true }));
    assert!(
        all.contains("m1  done  off timeline (was 0:04.000)  claude"),
        "{all}"
    );
    assert!(all.contains("[1 reply]"), "{all}");
}

#[test]
fn frames_sheets_and_exports() {
    let rig = Rig::new("media");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok(
        "add",
        json!({ "files": [rig.file("a.mov"), rig.file("b.mov")] }),
    );

    let path = rig.ok("frame", json!({ "time": "12.5" }));
    assert!(
        fs::read_to_string(&path).unwrap().contains("b.mov 2.5"),
        "frame 12.5 s is 2.5 s into b"
    );
    let again = rig.send("frame", json!({ "time": "12.5" }));
    assert_eq!(again.result.unwrap()["cached"], true);

    let sheets = rig.ok("sheet", json!({ "target": "0..20", "count": 60 }));
    assert_eq!(
        sheets.lines().count(),
        2,
        "60 tiles make two sheets of up to 48"
    );
    let around = rig.send("sheet", json!({ "target": "f100", "around": 3 }));
    assert_eq!(
        around.result.unwrap()["frames"],
        json!([97, 98, 99, 100, 101, 102, 103])
    );

    let out = rig.dir.join("out.mp4");
    let text = rig.ok("export", json!({ "file": out, "wait": true }));
    assert!(text.contains("copy"), "{text}");
    assert!(fs::read_to_string(&out).unwrap().contains("2 pieces Copy"));
    assert_eq!(
        rig.code("export", json!({ "file": out, "wait": true })),
        "bad_args",
        "no overwrite without --force"
    );
    rig.ok(
        "export",
        json!({ "file": out, "wait": true, "force": true, "codec": "h264" }),
    );
}

#[test]
fn projects_reopen_with_their_history() {
    let rig = Rig::new("reopen");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));
    rig.ok("delete", json!({ "ranges": ["0..1"] }));
    rig.ok("close", json!({}));
    assert_eq!(rig.code("timeline", json!({})), "no_project");

    let path = rig.dir.join("projects/trip.blade");
    rig.ok("open", json!({ "paths": [path] }));
    assert_eq!(rig.length(), 270);
    rig.ok("undo", json!({}));
    assert_eq!(rig.length(), 300, "undo history survives a restart");
    let log = rig.ok("log", json!({}));
    assert!(log.contains("claude"), "{log}");
}

#[test]
fn several_open_projects_need_a_name() {
    let rig = Rig::new("many");
    rig.ok("new", json!({ "name": "one", "fps": "30" }));
    rig.ok("new", json!({ "name": "two", "fps": "30" }));
    assert_eq!(rig.code("timeline", json!({})), "ambiguous_project");
    let mut named = request("timeline", json!({}));
    named.project = Some("two".into());
    assert!(rig.request(named).ok);
}

fn request(cmd: &str, args: Value) -> Request {
    Request {
        id: 1,
        cmd: cmd.into(),
        project: None,
        by: Author::Agent,
        agent: Some("claude".into()),
        op_id: None,
        if_rev: None,
        dry_run: false,
        args,
    }
}

#[test]
fn still_and_scenes_find_waits_and_changes() {
    // FakeMedia: each 10 s file is still for 4 s, changes a lot at 4 s,
    // moves a little until 7 s, zooms until 8 s, then is still.
    let rig = Rig::new("motion");
    rig.ok("new", json!({ "name": "screen", "fps": "30" }));
    rig.ok(
        "add",
        json!({ "files": [rig.file("a.mov"), rig.file("b.mov")] }),
    );

    let ranges = rig.ok("still", json!({ "ranges": true }));
    assert_eq!(
        ranges,
        "0:00.000..0:04.000 0:08.000..0:10.000 0:10.000..0:14.000 0:18.000..0:20.000",
        "a still stretch never runs across the cut between the files"
    );
    let kept = rig.ok("still", json!({ "ranges": true, "keep": "1s", "min": "3s" }));
    assert_eq!(kept, "0:00.500..0:03.500 0:10.500..0:13.500");
    assert_eq!(
        rig.ok("still", json!({ "below": "5%", "min": "2.5s" })).lines().count(),
        5,
        "at 5% the small movement from 4.25 s to 7 s is still too: a header and four stretches"
    );
    assert_eq!(rig.code("still", json!({ "below": "lots" })), "bad_args");

    let scenes = rig.send("scenes", json!({}));
    let frames: Vec<i64> = scenes.result.unwrap()["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["frame"].as_i64().unwrap())
        .collect();
    assert_eq!(frames, vec![128, 240, 428, 540]);

    let sheet = rig.send("sheet", json!({ "target": ["0..20"], "scenes": true }));
    assert_eq!(sheet.result.unwrap()["frames"], json!([0, 128, 240, 428, 540]));
    let times = rig.send("sheet", json!({ "target": ["1", "2 3"] }));
    assert_eq!(times.result.unwrap()["frames"], json!([30, 60, 90]));

    // One argument with every range in it, as zsh passes "$(...)".
    rig.ok("delete", json!({ "ranges": [ranges] }));
    assert_eq!(rig.length(), 600 - 360);
    assert!(rig.ok("motion", json!({ "every": "2s" })).lines().count() >= 4);
}

#[test]
fn sources_are_checked_and_moved_files_found() {
    let rig = Rig::new("sources");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    let a = rig.file("a.mov");
    let b = rig.file("b.mov");
    rig.ok("add", json!({ "files": [a, b] }));

    // A file that disappears while the project is open shows at once.
    fs::remove_file(&b).unwrap();
    let status = rig.ok("status", json!({}));
    assert!(status.contains("s2 b.mov is missing"), "{status}");
    assert!(rig.ok("sources", json!({})).contains("offline"));

    // A different file in its place is changed, not ok.
    fs::write(&b, "something else entirely").unwrap();
    assert!(rig.ok("sources", json!({})).contains("changed"));

    // A file moved and renamed near the project is found by its fingerprint
    // when the project opens, and relinked in the journal.
    let project = rig.dir.join("projects").join("trip.blade");
    let footage = rig.dir.join("projects").join("footage");
    fs::create_dir_all(&footage).unwrap();
    let moved = footage.join("renamed.mov");
    rig.ok("close", json!({}));
    fs::rename(&a, &moved).unwrap();
    let opened = rig.ok("open", json!({ "paths": [project] }));
    assert!(
        opened.contains("found the moved file: relink s1"),
        "{opened}"
    );
    assert!(opened.contains("s2 b.mov changed on disk"), "{opened}");
    let sources = rig.send("sources", json!({})).result.unwrap();
    assert_eq!(sources["sources"][0]["path"], moved.display().to_string());
    assert_eq!(sources["sources"][0]["status"], "ok");
    assert!(rig.ok("log", json!({})).contains("blade"));
    assert!(rig.ok("frame", json!({ "time": "1" })).ends_with(".jpg"));
}

#[test]
fn text_transcript_and_find() {
    // FakeMedia: each 10 s file shows a Google page, then Outlook from
    // 7.25 s (the first settled read after it appears) to 8 s, then the
    // consent screen. Someone says "Please cut Outlook." at 5 s.
    let rig = Rig::new("see");
    rig.ok("new", json!({ "name": "screen", "fps": "30" }));
    rig.ok(
        "add",
        json!({ "files": [rig.file("a.mov"), rig.file("b.mov")] }),
    );

    let found = rig.send("find", json!({ "words": ["outlook"] })).result.unwrap();
    let hits: Vec<(&str, &str)> = found["found"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["range"].as_str().unwrap(), h["in"].as_str().unwrap()))
        .collect();
    assert_eq!(
        hits,
        vec![
            ("0:05.500..0:06.000", "said"),
            ("0:07.267..0:08.000", "shown"),
            ("0:15.500..0:16.000", "said"),
            ("0:17.267..0:18.000", "shown"),
        ]
    );
    assert_eq!(
        rig.ok("find", json!({ "words": ["Outlook"], "in": "shown", "ranges": true })),
        "0:07.267..0:08.000 0:17.267..0:18.000"
    );
    assert_eq!(
        rig.ok("find", json!({ "words": ["cut out"], "in": "said", "ranges": true })),
        "0:05.300..0:06.000 0:15.300..0:16.000"
    );
    assert!(rig.ok("find", json!({ "words": ["zebra"] })).contains("not on screen or said"));
    assert_eq!(rig.code("find", json!({ "words": ["x"], "in": "heard" })), "bad_args");

    let text = rig.ok("text", json!({ "range": "0..10" }));
    assert_eq!(
        text,
        "0:00.000  Google hasn't verified this app\n\
         0:07.267  Mail - Jane Doe - Outlook\n\
         0:08.000  Select what Aturno can access"
    );

    // A cut inside a sentence drops the cut words and splits the line.
    rig.ok("delete", json!({ "ranges": ["5.45..5.7"] }));
    let transcript = rig.ok("transcript", json!({ "range": "0..9" }));
    assert_eq!(
        transcript,
        "0:01.000..0:02.000  Hello, this is a test.\n0:05.000..0:05.434  Please cut"
    );

    let app = rig.send("app", json!({ "background": true })).result.unwrap();
    assert_eq!(app["connected"], false, "no app is listening in tests");
}

#[test]
fn the_agent_holds_the_timeline_until_the_person_takes_over() {
    let rig = Rig::new("lock");
    let person = |cmd: &str, args: Value| {
        rig.request(Request {
            id: 1,
            cmd: cmd.into(),
            project: None,
            by: Author::You,
            agent: None,
            op_id: None,
            if_rev: None,
            dry_run: false,
            args,
        })
    };
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    rig.ok("add", json!({ "files": [rig.file("a.mov")] }));

    // The agent's add took the timeline: the person's edits wait, notes don't.
    let refused = person("delete", json!({ "ranges": ["0..1"] }));
    assert_eq!(refused.error.unwrap().code, "locked");
    assert!(person("mark", json!({ "target": "2", "text": "keep this" })).ok);
    assert!(person("frame", json!({ "time": "1" })).ok, "looking never waits");
    assert!(rig.ok("status", json!({})).contains("claude holds the timeline"));

    // The person takes over: the agent can read but not edit.
    assert!(person("takeover", json!({})).ok);
    assert_eq!(rig.code("delete", json!({ "ranges": ["0..1"] })), "taken_over");
    rig.ok("timeline", json!({}));
    assert!(person("delete", json!({ "ranges": ["0..1"] })).ok);
    assert!(rig.ok("status", json!({})).contains("the person took over"));

    // Handing back lets the agent in again; unlock lets the person in.
    assert!(person("handback", json!({})).ok);
    rig.ok("delete", json!({ "ranges": ["0..1"] }));
    assert_eq!(rig.ok("unlock", json!({})), "the timeline is free for the person");
    assert!(person("delete", json!({ "ranges": ["0..1"] })).ok);

    // A long hold, and the lock in the state the app gets.
    assert!(rig.ok("lock", json!({ "for": "10m" })).contains("600s"));
    let state = rig.send("status", json!({})).result.unwrap();
    assert_eq!(state["lock"]["holder"], "agent");
    assert!(state["lock"]["expires_in"].as_f64().unwrap() > 590.0);
    assert_eq!(rig.code("lock", json!({ "for": "soon" })), "bad_args");
    assert_eq!(rig.code("takeover", json!({})), "bad_args", "only the person takes over");
}

#[test]
fn subscribers_get_the_whole_project_in_state_events() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixStream;
    use std::sync::Mutex;
    use std::time::Duration;

    let rig = Rig::new("events");
    rig.ok("new", json!({ "name": "trip", "fps": "30" }));
    let a = rig.file("a.mov");
    rig.ok("add", json!({ "files": [a] }));
    let (ours, theirs) = UnixStream::pair().unwrap();
    theirs.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let outbox = rig.engine.subscribe("*", Arc::new(Mutex::new(ours)));
    rig.ok("split", json!({ "times": ["2"] }));

    let mut reader = BufReader::new(theirs);
    let state = loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let event: Value = serde_json::from_str(&line).unwrap();
        if event["event"] == "state" {
            assert_eq!(event["project"], "trip");
            break event["state"].clone();
        }
    };
    let shared = rig.engine.pick(None).unwrap();
    let project = serde_json::to_value(shared.lock().unwrap().project()).unwrap();
    for (key, value) in project.as_object().unwrap() {
        assert_eq!(&state[key], value, "{key}");
    }
    for key in ["filmstrips", "path", "lock", "last"] {
        assert!(state.get(key).is_some(), "{key}");
    }
    assert_eq!(state["timeline"].as_array().unwrap().len(), 2);
    assert_eq!(state["last"]["summary"], "split at 1 point");
    outbox.close();
}
