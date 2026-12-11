//! Voice lines: sound files laid under the picture, like a voiceover. See
//! docs/spec/04-editing.md, "Voiceover".

use std::path::PathBuf;
use std::sync::Arc;

use blade_core::edit::Op;
use blade_core::model::{Project, Source, Voice};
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

/// `blade voice <files>... [--at] [--gap]` lays files under the picture;
/// `blade voice <v> --at <time>` places one line somewhere else.
pub fn voice(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let items = a.list("items");
    let shared = engine.pick(req.project.as_deref())?;
    if items.iter().all(|i| is_voice_id(i)) {
        return revoice(engine, req, &shared, &items, a.str("at"));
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
    let mut cursor = match a.str("at") {
        Some(t) => time(project, t)?,
        None => project
            .voices
            .iter()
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
        let voice = Voice {
            id: format!("v{next}"),
            source: source.id.clone(),
            src_in: 0,
            src_out: source.frames,
            at,
        };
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

fn revoice(
    engine: &Arc<Engine>,
    req: &Request,
    shared: &Shared,
    ids: &[String],
    at: Option<&str>,
) -> Result<Value> {
    let [id] = ids else {
        return Err(Error::BadArgs("place one voice line at a time".into()));
    };
    let at = at.ok_or_else(|| Error::BadArgs(format!("where to? blade voice {id} --at <time>")))?;
    crate::commands::commit(engine, req, shared, |p| {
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
    })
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
            span,
            src_in: v.src_in,
            path: check_online(&source)?,
            source,
        });
    }
    on.sort_by_key(|v| (v.span.start, v.span.end));
    Ok((on, off))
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
            "{}  {}  {:>7}  {}{}{}",
            v.id,
            format_range(v.span, fps),
            format_seconds(v.span.len(), fps),
            v.source.name,
            text.as_ref().map(|t| format!("  \"{}\"", short(t, 80))).unwrap_or_default(),
            if notes.is_empty() { String::new() } else { format!("  ({})", notes.join(", ")) }
        ));
        rows.push(json!({
            "id": v.id, "range": format_range(v.span, fps), "seconds": format_seconds(v.span.len(), fps),
            "file": v.source.name, "text": text, "problems": notes,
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
    let mut spans: Vec<Span> = project.voices.iter().filter_map(|v| project.voice_span(v)).collect();
    spans.sort_by_key(|s| s.start);
    let cut = project.voices.len() - spans.len();
    let overlaps = spans.windows(2).filter(|w| w[0].end > w[1].start).count();
    let past = spans.iter().filter(|s| s.end > end).count();
    let total: Frame = project.voices.iter().map(Voice::len).sum();
    let mut text = format!(
        "{} line{}, {}s",
        project.voices.len(),
        if project.voices.len() == 1 { "" } else { "s" },
        format_seconds(total, fps)
    );
    for (n, what) in [(overlaps, "overlapping"), (past, "past the end"), (cut, "cut")] {
        if n > 0 {
            text.push_str(&format!(", {n} {what}"));
        }
    }
    Some(text)
}
