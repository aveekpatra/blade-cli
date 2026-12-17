//! `blade motion`, `blade still` and `blade scenes`: how much the picture
//! changes, measured per source and laid out along the timeline. Screen
//! recordings and other footage without useful audio are cut with these
//! the way talking heads are cut with `silence`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use blade_core::analysis::{self, Level};
use blade_core::protocol::Request;
use blade_core::time::{Frame, Span, format_range, format_seconds, format_time, parse_delta};
use blade_core::timeline::source_to_offset;
use blade_core::{Error, Fps, Result};
use serde_json::{Value, json};

use crate::commands::{Args, range, source};
use crate::engine::Engine;
use crate::media_ops::{check_online, media_error};

/// Seconds between the samples the picture is compared at.
pub const STEP: f64 = 0.25;

/// Defaults, chosen on screen recordings: a cursor or a few typed letters
/// stay under 0.5%, a new screen or a zoom is well over 20%.
const STILL_BELOW: f32 = 0.005;
const STILL_MIN: f64 = 2.0;
const SCENES_ABOVE: f32 = 0.2;
const SCENES_GAP: f64 = 0.75;
/// Longest wait for the picture to settle after a change, in seconds.
const SCENES_WAIT: f64 = 2.0;

/// One clip of a range, with its source file.
pub struct Placed {
    pub at: Frame,
    pub src_in: Frame,
    pub src_out: Frame,
    /// Timeline frames, when the clip plays at another speed.
    pub length: Option<Frame>,
    pub path: PathBuf,
    pub key: String,
    pub video: bool,
    pub audio: bool,
    pub muted: bool,
}

impl Placed {
    /// The timeline frame where source frame `frame` starts to show, for
    /// `src_in <= frame <= src_out`; `src_out` gives the clip's end.
    pub fn timeline(&self, frame: Frame) -> Frame {
        self.at + source_to_offset(self.src_in, self.src_out, self.length, frame)
    }
}

/// The project's name and rate, the range (the whole timeline when
/// `target` is `None`), and the clips that overlap it. Fails if a clip's
/// file is offline.
pub fn clips(
    engine: &Arc<Engine>,
    req: &Request,
    target: Option<&str>,
) -> Result<(String, Fps, Span, Vec<Placed>)> {
    let shared = engine.pick(req.project.as_deref())?;
    let p = shared.lock().unwrap();
    let project = p.project();
    let span = match target {
        Some(text) => range(project, text)?,
        None => Span::new(0, project.timeline.len()),
    };
    let mut placed = Vec::new();
    // Each source's file is checked once, not once per clip.
    let mut files: HashMap<&str, (PathBuf, &str, bool, bool)> = HashMap::new();
    for (at, clip) in project.timeline.placed() {
        if at >= span.end || at + clip.len() <= span.start {
            continue;
        }
        let (path, key, video, audio) = match files.get(clip.source.as_str()) {
            Some(found) => found.clone(),
            None => {
                let s = source(project, &clip.source)?;
                let found = (
                    check_online(s)?,
                    s.fingerprint.hash.as_str(),
                    s.video.is_some(),
                    s.audio.is_some(),
                );
                files.insert(&clip.source, found.clone());
                found
            }
        };
        placed.push(Placed {
            at,
            src_in: clip.src_in,
            src_out: clip.src_out,
            length: clip.length,
            path,
            key: key.to_string(),
            video,
            audio,
            muted: clip.muted,
        });
    }
    Ok((p.name().to_string(), project.fps, span, placed))
}

/// The measured levels for the timeline frames in `target` (the whole
/// timeline when `None`), in time order.
pub fn levels(
    engine: &Arc<Engine>,
    req: &Request,
    target: Option<&str>,
) -> Result<(Fps, Span, Vec<Level>)> {
    let (name, fps, span, mut placed) = clips(engine, req, target)?;
    placed.retain(|c| c.video);

    // Measuring can take seconds the first time, so the project is not
    // locked while it runs.
    let mut measured: HashMap<String, Arc<Vec<f32>>> = HashMap::new();
    let mut levels = Vec::new();
    let mut previous: Option<(&str, Frame)> = None;
    let frame_at = |seconds: f64| (seconds * fps.as_f64()).round() as Frame;
    for c in &placed {
        let changes = match measured.get(&c.key) {
            Some(found) => found.clone(),
            None => {
                let found = measure(engine, &name, &c.path, &c.key)?;
                measured.insert(c.key.clone(), found.clone());
                found
            }
        };
        // A clip that carries on from the one before it, as after a split,
        // is not a cut. In slow motion both sides of a split can hold the
        // frame at the cut.
        let mut cut = !matches!(previous, Some((key, out))
            if key == c.key && (out == c.src_in || out == c.src_in + 1));
        previous = Some((c.key.as_str(), c.src_out));
        let mut i = (c.src_in as f64 / fps.as_f64() / STEP).floor() as usize;
        loop {
            let start = frame_at(i as f64 * STEP).max(c.src_in);
            if start >= c.src_out {
                break;
            }
            let end = frame_at((i + 1) as f64 * STEP).min(c.src_out);
            let piece = Span::new(
                c.timeline(start).max(span.start),
                c.timeline(end).min(span.end),
            );
            if !piece.is_empty() {
                let value = changes.get(i).or(changes.last()).copied().unwrap_or(0.0);
                levels.push(Level {
                    span: piece,
                    value,
                    cut,
                });
                cut = false;
            }
            i += 1;
        }
    }
    Ok((fps, span, levels))
}

/// The source's changes, from the cache or measured now as a job.
pub fn measure(engine: &Engine, project: &str, path: &Path, key: &str) -> Result<Arc<Vec<f32>>> {
    let file = engine
        .dirs
        .cache
        .join("motion")
        .join(format!("{key}-{}ms.json", (STEP * 1000.0).round() as u32));
    crate::see::cached(engine, project, "motion", key, &file, |_| {
        engine.media.motion(path, STEP).map_err(media_error)
    })
}

/// `0.5%` or `0.5` (also a percent) as a share, 0..1.
fn percent(text: &str) -> Result<f32> {
    let number = text.trim().trim_end_matches('%');
    match number.parse::<f32>() {
        Ok(value) if (0.0..=100.0).contains(&value) => Ok(value / 100.0),
        _ => Err(Error::BadArgs(format!(
            "`{text}` is not a percent between 0 and 100, like 0.5%"
        ))),
    }
}

fn shown(share: f32) -> String {
    let value = share * 100.0;
    if value < 10.0 {
        format!("{value:.1}%")
    } else {
        format!("{value:.0}%")
    }
}

fn delta(a: &Args, key: &str, fps: Fps, default: f64) -> Result<Frame> {
    match a.str(key) {
        Some(text) => parse_delta(text, fps),
        None => Ok((default * fps.as_f64()).round() as Frame),
    }
}

/// `blade motion [range] [--every 1s]`: the largest change in each step.
pub fn motion(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let (fps, span, levels) = levels(engine, req, a.str("range"))?;
    let every = delta(a, "every", fps, 1.0)?.max(1);
    let mut rows = Vec::new();
    let mut steps = Vec::new();
    let mut start = span.start;
    // Levels are in time order and do not overlap, so one pass walks both.
    let mut first = 0;
    while start < span.end {
        let end = (start + every).min(span.end);
        while first < levels.len() && levels[first].span.end <= start {
            first += 1;
        }
        let peak = levels[first..]
            .iter()
            .take_while(|l| l.span.start < end)
            .filter(|l| l.span.end > start)
            .map(|l| l.value)
            .fold(0.0f32, f32::max);
        let bar = "#".repeat(((peak * 100.0).sqrt() * 4.0).round() as usize);
        rows.push(format!("{}  {:>5}  {bar}", format_time(start, fps), shown(peak)));
        steps.push(json!({ "at": start, "change": peak }));
        start = end;
    }
    Ok(json!({ "text": rows.join("\n"), "steps": steps }))
}

/// `blade still [range] [--below 0.5%] [--min 2s] [--keep 0s] [--ranges]`.
pub fn still(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let (fps, _, levels) = levels(engine, req, a.str("range"))?;
    let below = a.str("below").map(percent).transpose()?.unwrap_or(STILL_BELOW);
    let min = delta(a, "min", fps, STILL_MIN)?;
    let keep = delta(a, "keep", fps, 0.0)?;
    let found = analysis::still(&levels, below, min, keep);
    let ranges: Vec<String> = found.iter().map(|&s| format_range(s, fps)).collect();
    let total: Frame = found.iter().map(|s| s.len()).sum();
    let text = if a.bool("ranges") {
        ranges.join(" ")
    } else if found.is_empty() {
        format!(
            "no still stretches of {} or more below {}",
            format_seconds(min, fps),
            shown(below)
        )
    } else {
        let mut lines = vec![format!(
            "{} still stretches, {}s in all",
            found.len(),
            format_seconds(total, fps)
        )];
        for (span, text) in found.iter().zip(&ranges) {
            lines.push(format!("{text}  {}s", format_seconds(span.len(), fps)));
        }
        lines.join("\n")
    };
    let stretches: Vec<Value> = found
        .iter()
        .zip(&ranges)
        .map(|(s, r)| json!({ "range": r, "start": s.start, "end": s.end }))
        .collect();
    Ok(json!({ "text": text, "stretches": stretches, "ranges": ranges.join(" ") }))
}

/// The project's rate, the range, and each big change with the frame where
/// the picture has settled after it.
pub type Scenes = (Fps, Span, Vec<(Frame, analysis::Change)>);

/// The first frame after each big change in the range settles.
pub fn scene_times(
    engine: &Arc<Engine>,
    req: &Request,
    target: Option<&str>,
    above: Option<&str>,
) -> Result<Scenes> {
    let (fps, span, levels) = levels(engine, req, target)?;
    let above = above.map(percent).transpose()?.unwrap_or(SCENES_ABOVE);
    let gap = (SCENES_GAP * fps.as_f64()).round() as Frame;
    let wait = (SCENES_WAIT * fps.as_f64()).round() as Frame;
    let found = analysis::changes(&levels, above, gap, STILL_BELOW, wait)
        .into_iter()
        .map(|c| (c.settled.min(span.end - 1), c))
        .collect();
    Ok((fps, span, found))
}

/// `blade scenes [range] [--above 20%] [--times]`.
pub fn scenes(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let (fps, _, found) = scene_times(engine, req, a.str("range"), a.str("above"))?;
    let times: Vec<String> = found.iter().map(|(t, _)| format_time(*t, fps)).collect();
    let text = if a.bool("times") {
        times.join(" ")
    } else if found.is_empty() {
        "no big changes".to_string()
    } else {
        let mut lines = vec![format!(
            "{} changes. Each time is the first frame after the picture settles.",
            found.len()
        )];
        for ((_, change), at) in found.iter().zip(&times) {
            lines.push(format!(
                "{at}  {:>4}  changing {}",
                shown(change.peak),
                format_range(change.span, fps)
            ));
        }
        lines.join("\n")
    };
    let changes: Vec<Value> = found
        .iter()
        .zip(&times)
        .map(|((t, c), at)| {
            json!({ "at": at, "frame": t, "peak": c.peak, "changing": format_range(c.span, fps) })
        })
        .collect();
    Ok(json!({ "text": text, "changes": changes, "times": times.join(" ") }))
}
