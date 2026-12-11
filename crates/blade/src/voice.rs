//! Voice lines: sound files laid under the picture, like a voiceover. See
//! docs/spec/04-editing.md, "Voiceover".

use std::path::PathBuf;
use std::sync::Arc;

use blade_core::edit::Op;
use blade_core::model::{Mix, Project, Source, Voice};
use blade_core::protocol::Request;
use blade_core::time::{Frame, Span, format_range, format_seconds, format_time, parse_delta};
use blade_core::{Error, Fps, Result};
use serde_json::{Value, json};

use crate::commands::{Args, time};
use crate::engine::{Engine, Shared};
use crate::media_ops::{add_files, check_online};
use crate::see;

/// `v2`.
pub fn is_voice_id(text: &str) -> bool {
    text.len() > 1 && text.starts_with('v') && text[1..].bytes().all(|b| b.is_ascii_digit())
}

/// A length: `8.4s`, `8.4`, `252f`, `f252`, or a voice line's length.
pub fn length(p: &Project, text: &str) -> Result<Frame> {
    let frames = if is_voice_id(text) {
        p.voice(text)
            .ok_or_else(|| Error::NotFound(format!("no voice line `{text}`. List them: blade voices")))?
            .len()
    } else if let Some(n) = text.strip_prefix('f')
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        n.parse().map_err(|_| Error::BadTime(format!("`{text}` is not a length")))?
    } else {
        parse_delta(text, p.fps)?
    };
    if frames < 1 {
        return Err(Error::BadArgs(format!("`{text}` is not a length of at least one frame")));
    }
    Ok(frames)
}

/// `-18dB`, `-18`, `-18 db`.
fn decibels(text: &str) -> Result<f32> {
    let t = text.trim().to_ascii_lowercase();
    let n = t.strip_suffix("db").unwrap_or(&t).trim();
    n.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| Error::BadArgs(format!("`{text}` is not a level. Write it like -18dB")))
}

/// `1s`, `0.5`, `500ms`: seconds.
fn seconds_of(text: &str) -> Result<f64> {
    let t = text.trim().to_ascii_lowercase();
    let (n, scale) = match t.strip_suffix("ms") {
        Some(n) => (n, 0.001),
        None => (t.strip_suffix('s').unwrap_or(&t), 1.0),
    };
    n.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v * scale)
        .ok_or_else(|| Error::BadArgs(format!("`{text}` is not a time. Write it like 1.5s")))
}

/// The lane and level flags of `blade voice`.
fn mix_of(a: &Args) -> Result<Mix> {
    let mix = Mix {
        lane: a.u64("lane").map(|l| l as u32),
        volume: a.str("volume").map(decibels).transpose()?,
        duck: a.str("duck").map(decibels).transpose()?,
        fade_in: a.str("fade_in").map(seconds_of).transpose()?,
        fade_out: a.str("fade_out").map(seconds_of).transpose()?,
        repeat: if a.bool("repeat") {
            Some(true)
        } else if a.bool("no_loop") {
            Some(false)
        } else {
            None
        },
    };
    mix.check()?;
    Ok(mix)
}

/// `blade voice <files>... [--at] [--gap]` lays files under the picture;
/// `blade voice <v> --at <time>` places one line somewhere else.
pub fn voice(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let items = a.list("items");
    let shared = engine.pick(req.project.as_deref())?;
    let mix = mix_of(a)?;
    if items.iter().all(|i| is_voice_id(i)) {
        return change(engine, req, &shared, &items, a.str("at"), mix);
    }
    if items.iter().any(|i| is_voice_id(i)) {
        return Err(Error::BadArgs(
            "give either sound files to lay down, or one voice line to place".into(),
        ));
    }
    let files: Vec<PathBuf> = items.iter().map(PathBuf::from).collect();

    // Import the files the project does not have yet.
    let missing: Vec<PathBuf> = {
        let p = shared.lock().unwrap();
        files
            .iter()
            .filter(|f| !p.project().sources.iter().any(|s| std::path::Path::new(&s.path) == f.as_path()))
            .cloned()
            .collect()
    };
    let mut lines = Vec::new();
    if !missing.is_empty() {
        let imported = add_files(engine, req, &shared, &missing, None, true)?;
        if let Some(text) = imported["text"].as_str() {
            lines.push(text.to_string());
        }
    }

    let mut p = shared.lock().unwrap();
    let project = p.project();
    let fps = project.fps;
    let gap = match a.str("gap") {
        Some(g) => parse_delta(g, fps)?,
        None => 0,
    };
    let lane = mix.lane.unwrap_or(1);
    let mut cursor = match a.str("at") {
        Some(t) => time(project, t)?,
        None => project
            .voices
            .iter()
            .filter(|v| v.lane == lane)
            .filter_map(|v| project.voice_span(v))
            .map(|s| s.end)
            .max()
            .map_or(0, |end| end + gap),
    };
    let mut ops = Vec::new();
    let mut next = project.ids.voice;
    for file in &files {
        let source = project
            .sources
            .iter()
            .rev()
            .find(|s| std::path::Path::new(&s.path) == file.as_path())
            .ok_or_else(|| Error::NotFound(format!("{} did not import", file.display())))?;
        if source.audio.is_none() {
            return Err(Error::BadArgs(format!("{} has no sound", file.display())));
        }
        let at = project.anchor_at(cursor).ok_or_else(|| {
            Error::OutOfRange(format!(
                "{} would start at {}, past the end of the picture. Hold the last frame first (blade hold end 3s), or place it with --at",
                source.name,
                format_time(cursor, fps)
            ))
        })?;
        next += 1;
        let mut voice = Voice {
            id: format!("v{next}"),
            source: source.id.clone(),
            src_in: 0,
            src_out: source.frames,
            at,
            lane: 1,
            volume: 0.0,
            duck: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            repeat: false,
        };
        mix.apply(&mut voice);
        cursor += voice.len() + gap;
        ops.push(Op::Voice { voice });
    }
    for op in ops {
        let change = p.commit(op, req.by, req.agent.clone(), None)?;
        lines.push(format!("rev {}  {}", change.rev, change.summary));
    }
    engine.emit_state(&p);
    drop(p);
    crate::media_ops::start_filmstrips(engine, &shared);
    Ok(json!({ "text": lines.join("\n") }))
}

/// `blade voice v3 --at <time>` places a line; `blade voice v3 v4
/// --volume -18dB` and the other lane and level flags change lines.
fn change(
    engine: &Arc<Engine>,
    req: &Request,
    shared: &Shared,
    ids: &[String],
    at: Option<&str>,
    mix: Mix,
) -> Result<Value> {
    if at.is_none() && mix.is_empty() {
        let id = &ids[0];
        return Err(Error::BadArgs(format!(
            "what should change? blade voice {id} --at <time>, or --lane, --volume, --duck, --fade-in, --fade-out, --loop"
        )));
    }
    let mut lines = Vec::new();
    if let Some(at) = at {
        let [id] = ids else {
            return Err(Error::BadArgs("place one voice line at a time".into()));
        };
        let answer = crate::commands::commit(engine, req, shared, |p| {
            p.voice(id)
                .ok_or_else(|| Error::NotFound(format!("no voice line `{id}`. List them: blade voices")))?;
            let t = time(p, at)?;
            let anchor = p
                .anchor_at(t)
                .ok_or_else(|| Error::OutOfRange("a voice line starts on a frame of picture, not past the end".into()))?;
            Ok(Op::Revoice {
                voice: id.clone(),
                at: anchor,
            })
        })?;
        lines.extend(answer["text"].as_str().map(String::from));
    }
    if !mix.is_empty() {
        let answer = crate::commands::commit(engine, req, shared, |_| {
            Ok(Op::Mix {
                voices: ids.to_vec(),
                mix: mix.clone(),
            })
        })?;
        lines.extend(answer["text"].as_str().map(String::from));
    }
    Ok(json!({ "text": lines.join("\n") }))
}

/// `blade unvoice <v>...`.
pub fn unvoice(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let voices = a.words("ids");
    crate::commands::commit(engine, req, &shared, |_| Ok(Op::Unvoice { voices }))
}

/// A voice line with where it plays and its file.
pub struct Placed {
    pub id: String,
    pub lane: u32,
    /// Its lane and level, in words, or empty when it is plain on lane 1.
    pub mix: String,
    /// On the timeline; the end can be past the end of the picture.
    pub span: Span,
    pub src_in: Frame,
    pub source: Source,
    pub path: PathBuf,
}

/// The voice lines on the timeline, in order, and those whose picture was
/// cut. Fails if a placed line's file is offline.
pub fn placed(project: &Project) -> Result<(Vec<Placed>, Vec<&Voice>)> {
    let mut on = Vec::new();
    let mut off = Vec::new();
    for v in &project.voices {
        let Some(span) = project.voice_span(v) else {
            off.push(v);
            continue;
        };
        let source = crate::commands::source(project, &v.source)?.clone();
        on.push(Placed {
            id: v.id.clone(),
            lane: v.lane,
            mix: mix_text(v),
            span,
            src_in: v.src_in,
            path: check_online(&source)?,
            source,
        });
    }
    on.sort_by_key(|v| (v.lane, v.span.start, v.span.end));
    Ok((on, off))
}

/// `lane 2, -18dB, -10dB under other lanes, fades 1s 2s, loops`.
fn mix_text(v: &Voice) -> String {
    let mut parts = Vec::new();
    if v.lane != 1 {
        parts.push(format!("lane {}", v.lane));
    }
    if v.volume != 0.0 {
        parts.push(format!("{}dB", v.volume));
    }
    if v.duck != 0.0 {
        parts.push(format!("{}dB under other lanes", v.duck));
    }
    if v.fade_in != 0.0 || v.fade_out != 0.0 {
        parts.push(format!("fades {}s {}s", v.fade_in, v.fade_out));
    }
    if v.repeat {
        parts.push("loops".into());
    }
    parts.join(", ")
}

/// What a voice line says, from its transcript, if it has been read.
fn said(engine: &Engine, project: &str, v: &Placed, fps: Fps) -> Option<String> {
    let sentences = see::speech(engine, project, &v.path, &v.source.fingerprint.hash).ok()?;
    let from = v.src_in as f64 / fps.as_f64();
    let to = from + v.span.len() as f64 / fps.as_f64();
    let words: Vec<&str> = sentences
        .iter()
        .flat_map(|s| s.words.iter())
        .filter(|w| w.start >= from - 0.05 && w.start < to)
        .map(|w| w.text.as_str())
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// `blade voices`: each line, where it plays, what it says, and problems.
pub fn voices(engine: &Arc<Engine>, req: &Request, _a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let (name, fps, end, on, off) = {
        let p = shared.lock().unwrap();
        let project = p.project();
        let (on, off) = placed(project)?;
        let off: Vec<(String, Frame, String)> = off
            .iter()
            .map(|v| {
                let file = project.source(&v.source).map_or("?".into(), |s| s.name.clone());
                (v.id.clone(), v.len(), file)
            })
            .collect();
        (p.name().to_string(), project.fps, project.timeline.len(), on, off)
    };
    if on.is_empty() && off.is_empty() {
        return Ok(json!({ "text": "no voice lines. Lay some down: blade voice <files>", "voices": [] }));
    }
    let mut out = Vec::new();
    let mut rows = Vec::new();
    for (i, v) in on.iter().enumerate() {
        let mut notes = Vec::new();
        if let Some(prev) = i.checked_sub(1).map(|j| &on[j])
            && prev.lane == v.lane
            && prev.span.end > v.span.start
        {
            notes.push(format!(
                "overlaps {} by {}s",
                prev.id,
                format_seconds(prev.span.end - v.span.start, fps)
            ));
        }
        if v.span.end > end {
            notes.push(format!("runs {}s past the end", format_seconds(v.span.end - end, fps)));
        }
        let text = said(engine, &name, v, fps);
        out.push(format!(
            "{}  {}  {:>7}  {}{}{}{}",
            v.id,
            format_range(v.span, fps),
            format_seconds(v.span.len(), fps),
            v.source.name,
            if v.mix.is_empty() { String::new() } else { format!("  [{}]", v.mix) },
            text.as_ref().map(|t| format!("  \"{}\"", short(t, 80))).unwrap_or_default(),
            if notes.is_empty() { String::new() } else { format!("  ({})", notes.join(", ")) }
        ));
        rows.push(json!({
            "id": v.id, "range": format_range(v.span, fps), "seconds": format_seconds(v.span.len(), fps),
            "file": v.source.name, "text": text, "problems": notes, "lane": v.lane, "mix": v.mix,
        }));
    }
    for (id, len, file) in &off {
        out.push(format!(
            "{id}  cut  {:>7}  {file}  (the picture it started on was cut. Place it: blade voice {id} --at <time>)",
            format_seconds(*len, fps)
        ));
        rows.push(json!({ "id": id, "range": null, "seconds": format_seconds(*len, fps), "file": file, "problems": ["cut"] }));
    }
    Ok(json!({ "text": out.join("\n"), "voices": rows }))
}

/// At most `max` characters, with an ellipsis of three dots.
fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 3).collect();
    format!("{}...", cut.trim_end())
}

/// One line for `blade status`.
pub fn status_line(project: &Project) -> Option<String> {
    if project.voices.is_empty() {
        return None;
    }
    let fps = project.fps;
    let end = project.timeline.len();
    let mut spans: Vec<(u32, Span)> = project
        .voices
        .iter()
        .filter_map(|v| project.voice_span(v).map(|s| (v.lane, s)))
        .collect();
    spans.sort_by_key(|(lane, s)| (*lane, s.start));
    let cut = project.voices.len() - spans.len();
    let overlaps = spans.windows(2).filter(|w| w[0].0 == w[1].0 && w[0].1.end > w[1].1.start).count();
    let past = spans.iter().filter(|(_, s)| s.end > end).count();
    // A looping line counts for the time it plays, not its file.
    let total: Frame = project
        .voices
        .iter()
        .map(|v| match (v.repeat, project.voice_span(v)) {
            (true, Some(span)) => span.len(),
            _ => v.len(),
        })
        .sum();
    let mut lanes: Vec<u32> = project.voices.iter().map(|v| v.lane).collect();
    lanes.sort_unstable();
    lanes.dedup();
    let mut text = format!(
        "{} line{}, {}s",
        project.voices.len(),
        if project.voices.len() == 1 { "" } else { "s" },
        format_seconds(total, fps)
    );
    if lanes.len() > 1 {
        text.push_str(&format!(" on {} lanes", lanes.len()));
    }
    for (n, what) in [(overlaps, "overlapping"), (past, "past the end"), (cut, "cut")] {
        if n > 0 {
            text.push_str(&format!(", {n} {what}"));
        }
    }
    Some(text)
}
