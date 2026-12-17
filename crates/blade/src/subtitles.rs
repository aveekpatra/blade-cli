//! Subtitles: the commands that make, fix, style and list them. The rules
//! are in blade_core::subtitles. See docs/spec/13-subtitles.md.

use std::sync::Arc;

use blade_core::edit::Op;
use blade_core::model::Project;
use blade_core::protocol::Request;
use blade_core::subtitles::{
    self, Pin, Position, Style, Word, color_of, cues, describe_style, make, pin_footage, srt,
};
use blade_core::time::{Span, format_range};
use blade_core::{Error, Result};
use serde_json::{Value, json};

use crate::commands::{Args, commit, commit_each, range};
use crate::engine::Engine;

/// `t3`.
pub fn is_subtitle_id(text: &str) -> bool {
    text.len() > 1 && text.starts_with('t') && text[1..].bytes().all(|b| b.is_ascii_digit())
}

/// `4.5%`, `48px` or `0.045`: a share of the output's height.
fn size_of(text: &str, height: f64) -> Result<f64> {
    let t = text.trim().to_ascii_lowercase();
    let bad = || Error::BadArgs(format!("`{text}` is not a size. Write it like 4.5% or 48px"));
    if let Some(n) = t.strip_suffix('%') {
        return n.trim().parse::<f64>().map(|v| v / 100.0).map_err(|_| bad());
    }
    let n = t.strip_suffix("px").unwrap_or(&t).trim();
    let v: f64 = n.parse().map_err(|_| bad())?;
    Ok(if v < 1.0 { v } else { v / height.max(1.0) })
}

/// `75%` or `0.75`.
fn opacity_of(text: &str) -> Result<f64> {
    let t = text.trim();
    let value = match t.strip_suffix('%') {
        Some(n) => n.trim().parse::<f64>().map(|v| v / 100.0),
        None => t.parse::<f64>(),
    };
    value.map_err(|_| Error::BadArgs(format!("`{text}` is not an opacity. Use 0 to 1, or 0% to 100%")))
}

/// The style flags `blade subtitles` takes.
const STYLE_FLAGS: [&str; 5] = ["color", "background", "opacity", "position", "size"];

/// Whether `blade subtitles` changes the project, so the lock covers it.
/// Listing and writing an SRT file do not.
pub fn changes(cmd: &str, a: &Args) -> bool {
    cmd == "subtitles" && (a.bool("make") || styling(a))
}

fn styling(a: &Args) -> bool {
    STYLE_FLAGS.iter().any(|f| a.str(f).is_some()) || a.bool("hide") || a.bool("show")
}

/// The style with the flags in `a` applied, or None when there are none.
fn styled(a: &Args, p: &Project) -> Result<Option<Style>> {
    if !styling(a) {
        return Ok(None);
    }
    let mut style = p.subtitle_style.clone().unwrap_or_default();
    if let Some(text) = a.str("color") {
        style.color = color_of(text)?;
    }
    if let Some(text) = a.str("background") {
        style.background = match text.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "no" => None,
            _ => Some(color_of(text)?),
        };
    }
    if let Some(text) = a.str("opacity") {
        style.opacity = opacity_of(text)?;
    }
    if let Some(text) = a.str("position") {
        style.position = Position::parse(text)?;
    }
    if let Some(text) = a.str("size") {
        style.size = size_of(text, p.size.height as f64)?;
    }
    if a.bool("hide") {
        style.hidden = true;
    }
    if a.bool("show") {
        style.hidden = false;
    }
    style.check()?;
    Ok(Some(style))
}

/// The words said in `within`, in clips that are not muted and in voice
/// lines, ready to be grouped into cues.
fn heard(engine: &Arc<Engine>, req: &Request, within: Option<&str>) -> Result<(f64, Vec<Word>)> {
    let (fps, said, _) = crate::see::said(engine, req, within)?;
    let words = said
        .into_iter()
        .filter(|w| !w.muted)
        .map(|w| Word {
            span: w.span,
            text: w.text,
            group: w.sentence,
            voice: w.voice,
        })
        .collect();
    Ok((fps.as_f64(), words))
}

/// `blade subtitles [range]`: lists the cues and the style. `--make` makes
/// cues from what is said; the style flags set how they look; `--srt`
/// writes them to a file.
pub fn subtitles(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let within = a.str("range");
    // Reading the transcript can take a while: the project is not locked
    // while it runs.
    let made = if a.bool("make") {
        let (rate, words) = heard(engine, req, within)?;
        Some(cues(&words, rate))
    } else {
        None
    };
    let count = usize::from(made.is_some()) + usize::from(styling(a));
    let mut lines = Vec::new();
    let mut answer = Value::Null;
    if count > 0 {
        answer = commit_each(engine, req, &shared, count, |editor, i| {
            let p = &editor.project;
            match (i, &made) {
                (0, Some(made)) => {
                    let span = within.map(|r| range(p, r)).transpose()?;
                    make(p, made, span)
                }
                _ => Ok(Op::SubtitleStyle {
                    style: styled(a, p)?.unwrap_or_default(),
                }),
            }
        })?;
        if req.dry_run {
            return Ok(answer);
        }
        lines.push(answer["text"].as_str().unwrap_or("").to_string());
    }
    if let Some(file) = a.str("srt") {
        let p = shared.lock().unwrap();
        let project = p.project();
        let placed = subtitles::placed(project);
        if placed.is_empty() {
            return Err(Error::BadArgs("no subtitles to write. Make them: blade subtitles --make".into()));
        }
        std::fs::write(file, srt(&placed, project.fps))
            .map_err(|e| Error::Io(format!("could not write {file}: {e}")))?;
        lines.push(format!("wrote {} to {file}", count_cues(placed.len())));
    }
    let p = shared.lock().unwrap();
    let mut listing = list(p.project(), within)?;
    if !lines.is_empty() {
        // After a change, the change and the style, not every cue.
        let style = p.project().subtitle_style.clone().unwrap_or_default();
        if !p.project().subtitles.is_empty() {
            lines.push(format!("style: {}", describe_style(&style)));
        }
        listing["text"] = json!(lines.join("\n"));
        if let Value::Object(changed) = answer {
            for (k, v) in changed {
                if k != "text" {
                    listing[k] = v;
                }
            }
        }
    }
    Ok(listing)
}

fn count_cues(n: usize) -> String {
    if n == 1 { "1 cue".into() } else { format!("{n} cues") }
}

/// Every cue in `within` (all of them when None), then the style.
fn list(p: &Project, within: Option<&str>) -> Result<Value> {
    let fps = p.fps;
    let span = within.map(|r| range(p, r)).transpose()?;
    let placed = subtitles::placed(p);
    let mut rows = Vec::new();
    let mut items = Vec::new();
    for c in &placed {
        if span.is_some_and(|s| c.end <= s.start || s.end <= c.start) {
            continue;
        }
        let r = format_range(Span::new(c.start, c.end), fps);
        rows.push(format!("{:<5} {:<24} {}", c.id, r, c.text));
        items.push(json!({ "id": c.id, "range": r, "start": c.start, "end": c.end, "text": c.text }));
    }
    // Cues whose words were cut stay in the project, off the timeline.
    let off: Vec<&str> = p
        .subtitles
        .iter()
        .filter(|s| !placed.iter().any(|c| c.id == s.id))
        .map(|s| s.id.as_str())
        .collect();
    let style = p.subtitle_style.clone().unwrap_or_default();
    let mut text = if p.subtitles.is_empty() {
        "no subtitles. Make them from what is said: blade subtitles --make".to_string()
    } else if rows.is_empty() {
        "no subtitles in that range".to_string()
    } else {
        rows.join("\n")
    };
    if !off.is_empty() {
        text.push_str(&format!("\noff, their words were cut: {}", off.join(" ")));
    }
    if !p.subtitles.is_empty() {
        text.push_str(&format!("\nstyle: {}", describe_style(&style)));
    }
    Ok(json!({ "text": text, "subtitles": items, "style": style }))
}

/// `blade subtitle <range> --text "..."` adds a cue over a range;
/// `blade subtitle t3 [--text "..."] [--range <range>]` changes one.
pub fn subtitle(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let target = a.need("target")?.to_string();
    let text = a.str("text").map(str::to_string);
    let shared = engine.pick(req.project.as_deref())?;
    commit(engine, req, &shared, |p| {
        if is_subtitle_id(&target) {
            let on = a.str("range").map(|r| pin_footage(p, range(p, r)?)).transpose()?;
            if text.is_none() && on.is_none() {
                return Err(Error::BadArgs("say what to change: --text \"...\" or --range <range>".into()));
            }
            return Ok(Op::Resubtitle { id: target.clone(), text: text.clone(), on });
        }
        let text = text
            .clone()
            .ok_or_else(|| Error::BadArgs("a new subtitle needs its words: --text \"...\"".into()))?;
        let span = range(p, &target)?;
        let on: Pin = pin_footage(p, span)?;
        Ok(Op::Subtitles {
            remove: Vec::new(),
            add: vec![subtitles::Subtitle {
                id: format!("t{}", p.ids.subtitle + 1),
                text,
                on,
            }],
        })
    })
}

/// `blade unsubtitle <t>...` or `blade unsubtitle all`.
pub fn unsubtitle(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let ids = a.words("ids");
    let shared = engine.pick(req.project.as_deref())?;
    commit(engine, req, &shared, |p| {
        let remove: Vec<String> = if ids.iter().any(|i| i == "all") {
            p.subtitles.iter().map(|s| s.id.clone()).collect()
        } else {
            ids.clone()
        };
        if remove.is_empty() {
            return Err(Error::BadArgs("no subtitles to take out".into()));
        }
        Ok(Op::Subtitles { remove, add: Vec::new() })
    })
}
