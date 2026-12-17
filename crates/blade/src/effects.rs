//! Zooms, transitions and the look: the commands that make them and list
//! them. The math is in blade_core::effects. See docs/spec/12-effects.md.

use std::collections::HashMap;
use std::sync::Arc;

use blade_core::analysis::{find_words, latin, words};
use blade_core::edit::Op;
use blade_core::effects::{
    self, Activity, Background, DEFAULT_SCALE, DEFAULT_TRANSITION, LONGEST_TRANSITION, Look, Rect, Transition,
    TransitionKind, Zoom, ZoomChange, format_scale,
};
use blade_core::model::{Anchor, Project};
use blade_core::protocol::Request;
use blade_core::time::{Anchors, Frame, Span, format_range, format_seconds, format_time};
use blade_core::{Error, Fps, Result};
use serde_json::{Value, json};

use crate::commands::{Args, agent, commit, commit_each, range, time};
use crate::engine::Engine;
use crate::motion::{self, STEP};

/// `z3`.
pub fn is_zoom_id(text: &str) -> bool {
    text.len() > 1 && text.starts_with('z') && text[1..].bytes().all(|b| b.is_ascii_digit())
}

/// `2`, `2x`, `150%`.
fn scale_of(text: &str) -> Result<f64> {
    let t = text.trim();
    let value = match t.strip_suffix('%') {
        Some(n) => n.trim().parse::<f64>().map(|v| v / 100.0),
        None => t.strip_suffix(['x', 'X']).unwrap_or(t).trim().parse::<f64>(),
    };
    value
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| Error::BadArgs(format!("`{text}` is not a zoom. Write it like 2x")))
}

/// `0.3,0.4`: a point from 0 to 1 across and down.
fn point_of(text: &str) -> Result<(f64, f64)> {
    let bad = || Error::BadArgs(format!("`{text}` is not a point. Write it like 0.3,0.4: across, then down, from 0 to 1"));
    let (x, y) = text.split_once(',').ok_or_else(bad)?;
    let x: f64 = x.trim().parse().map_err(|_| bad())?;
    let y: f64 = y.trim().parse().map_err(|_| bad())?;
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return Err(bad());
    }
    Ok((x, y))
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
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v * scale)
        .ok_or_else(|| Error::BadArgs(format!("`{text}` is not a time. Write it like 1s")))
}

/// The footage at the first and last frame of `span`.
fn anchors(p: &Project, span: Span) -> Result<(Anchor, Anchor)> {
    if span.is_empty() {
        return Err(Error::BadArgs("a zoom needs at least one frame".into()));
    }
    let at = p.anchor_at(span.start);
    let last = p.anchor_at(span.end - 1);
    match (at, last) {
        (Some(a), Some(l)) => Ok((a, l)),
        _ => Err(Error::OutOfRange("that range is not on the timeline".into())),
    }
}

// MARK: Reading the picture

/// How the picture changes over `within`, every 0.25 s, on the timeline.
/// Returns the steps and their length in frames.
fn activity(engine: &Arc<Engine>, req: &Request, within: Span) -> Result<(Fps, Vec<Activity>, Frame)> {
    let target = format!("f{}..f{}", within.start, within.end);
    let (_, fps, span, clips) = motion::clips(engine, req, Some(&target))?;
    let rate = fps.as_f64();
    let frame_at = |seconds: f64| (seconds * rate).round() as Frame;
    let mut steps = Vec::new();
    for c in clips.iter().filter(|c| c.video) {
        // Only the source frames this clip shows inside the range.
        let src_len = (c.src_out - c.src_in).max(1);
        let len = c.length.unwrap_or(src_len).max(1);
        let source_at = |t: Frame| c.src_in + ((t - c.at).clamp(0, len) as i128 * src_len as i128 / len as i128) as Frame;
        let (from, to) = (source_at(span.start), source_at(span.end).min(c.src_out));
        let first = (from as f64 / rate / STEP).floor() as usize;
        let last = (to as f64 / rate / STEP).ceil() as usize + 1;
        let areas = engine
            .media
            .activity(&c.path, STEP, first..last)
            .map_err(crate::media_ops::media_error)?;
        for (k, area) in areas.into_iter().enumerate() {
            let src = frame_at((first + k) as f64 * STEP).max(c.src_in);
            if src >= c.src_out {
                break;
            }
            let at = c.timeline(src);
            if at < span.start || at >= span.end {
                continue;
            }
            steps.push(Activity {
                at,
                change: area.change,
                area: area.area.map(|[x, y, w, h]| Rect {
                    x: x as f64,
                    y: y as f64,
                    w: w as f64,
                    h: h as f64,
                }),
            });
        }
    }
    steps.sort_by_key(|s| s.at);
    Ok((fps, steps, frame_at(STEP).max(1)))
}

/// Where words show on screen inside `within`: the box of the first line
/// that holds them.
fn text_box(engine: &Arc<Engine>, req: &Request, within: Span, query: &str) -> Result<Rect> {
    let wanted = words(&latin(query));
    if wanted.is_empty() {
        return Err(Error::BadArgs("--on needs some words".into()));
    }
    let target = format!("f{}..f{}", within.start, within.end);
    let (project, fps, span, clips) = motion::clips(engine, req, Some(&target))?;
    let rate = fps.as_f64();
    for c in clips.iter().filter(|c| c.video) {
        let texts = crate::see::screen_text(engine, &project, &c.path, &c.key)?;
        for (i, entry) in texts.iter().enumerate() {
            let from = (entry.t * rate).round() as Frame;
            let to = texts.get(i + 1).map_or(Frame::MAX, |n| (n.t * rate).round() as Frame);
            // Readings that show inside the range on this clip.
            if to <= c.src_in || from >= c.src_out {
                continue;
            }
            let (a, b) = (c.timeline(from.max(c.src_in)), c.timeline(to.min(c.src_out)));
            if b <= span.start || a >= span.end {
                continue;
            }
            for line in &entry.lines {
                let have = words(&latin(&line.text));
                if !find_words(&have, &wanted).is_empty() {
                    return Ok(Rect {
                        x: line.x as f64,
                        y: line.y as f64,
                        w: line.w as f64,
                        h: line.h as f64,
                    });
                }
            }
        }
    }
    Err(Error::NotFound(format!(
        "\"{query}\" is not on screen in {}. Look: blade text {}",
        format_range(within, fps),
        format_range(within, fps)
    )))
}

// MARK: Zooms

/// `blade zoom <range>` makes a zoom; `blade zoom <z>...` changes zooms;
/// `blade zoom --auto [range]` places zooms where the screen changes in
/// one small area.
pub fn zoom(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let items = a.words("items");
    let shared = engine.pick(req.project.as_deref())?;
    let scale = a.str("scale").map(scale_of).transpose()?;
    let ease = a.str("ease").map(seconds_of).transpose()?;
    let at = a.str("at").map(point_of).transpose()?;

    if a.bool("auto") {
        if items.len() > 1 {
            return Err(Error::BadArgs("--auto takes one range at most".into()));
        }
        let (within, taken, len) = {
            let p = shared.lock().unwrap();
            let project = p.project();
            let within = match items.first() {
                Some(r) => range(project, r)?,
                None => Span::new(0, project.timeline.len()),
            };
            let scene = effects::scene(project);
            let taken: Vec<Span> = scene.zooms.iter().map(|z| Span::new(z.start, z.end)).collect();
            (within, taken, project.timeline.len())
        };
        let (fps, steps, step) = activity(engine, req, within)?;
        let proposals = effects::plan(&steps, step, fps.as_f64(), len, &taken, scale);
        if proposals.is_empty() {
            return Ok(json!({ "text": "no zooms: nothing on screen changes in one small area long enough", "zooms": [] }));
        }
        let rows: Vec<String> = proposals
            .iter()
            .map(|z| format!("{}  {}x at {:.2},{:.2}", format_range(z.span, fps), format_scale(z.scale), z.x, z.y))
            .collect();
        if req.dry_run {
            return Ok(json!({ "text": format!("dry run  would add {} zooms\n{}", proposals.len(), rows.join("\n")), "dry_run": true }));
        }
        let ease = ease.unwrap_or(effects::DEFAULT_EASE);
        let by = req.by;
        let who = agent(req);
        let answer = commit_each(engine, req, &shared, proposals.len(), |editor, i| {
            let project = &editor.project;
            let z = &proposals[i];
            let (at, last) = anchors(project, z.span)?;
            Ok(Op::Zoom {
                zoom: Zoom {
                    id: format!("z{}", project.ids.zoom + 1),
                    at,
                    last,
                    scale: z.scale,
                    x: z.x,
                    y: z.y,
                    ease,
                    by,
                    agent: who.clone(),
                },
            })
        })?;
        let mut answer = answer;
        answer["text"] = json!(format!("added {} zooms\n{}", proposals.len(), rows.join("\n")));
        return Ok(answer);
    }

    if items.is_empty() {
        return Err(Error::BadArgs("zoom what? Give a range like 1:02..1:08, zoom ids like z3, or --auto".into()));
    }

    if items.iter().all(|i| is_zoom_id(i)) {
        let span = {
            let p = shared.lock().unwrap();
            a.str("range").map(|r| range(p.project(), r)).transpose()?
        };
        let on = match a.str("on") {
            Some(words) => {
                let within = match span {
                    Some(s) => s,
                    None => {
                        let p = shared.lock().unwrap();
                        p.project()
                            .span(&items[0])
                            .ok_or_else(|| Error::OutOfRange(format!("{} is off the timeline", items[0])))?
                    }
                };
                Some(text_box(engine, req, within, words)?)
            }
            None => None,
        };
        let point = at.or(on.map(|r| r.center()));
        let scale = scale.or(on.map(|r| effects::text_scale(r.w)));
        return commit(engine, req, &shared, |project| {
            let (at_anchor, last) = match span {
                Some(s) => {
                    let (a, l) = anchors(project, s)?;
                    (Some(a), Some(l))
                }
                None => (None, None),
            };
            let change = ZoomChange {
                scale,
                x: point.map(|p| p.0),
                y: point.map(|p| p.1),
                ease,
                at: at_anchor,
                last,
            };
            if change.is_empty() {
                return Err(Error::BadArgs("nothing to change. Use --scale, --at, --on, --ease or --range".into()));
            }
            Ok(Op::Rezoom { zooms: items.clone(), change })
        });
    }
    if items.iter().any(|i| is_zoom_id(i)) {
        return Err(Error::BadArgs("give either ranges to zoom, or zoom ids to change".into()));
    }

    // New zooms, one per range.
    let spans: Vec<Span> = {
        let p = shared.lock().unwrap();
        items.iter().map(|r| range(p.project(), r)).collect::<Result<_>>()?
    };
    let mut made = Vec::new();
    for span in &spans {
        let (point, fitted) = match (at, a.str("on")) {
            (Some(p), _) => (p, None),
            (None, Some(words)) => {
                let r = text_box(engine, req, *span, words)?;
                (r.center(), Some(effects::text_scale(r.w)))
            }
            (None, None) => {
                let (_, steps, _) = activity(engine, req, *span)?;
                (effects::focus(&steps).map_or((0.5, 0.5), |r| r.center()), None)
            }
        };
        made.push((*span, point, scale.or(fitted).unwrap_or(DEFAULT_SCALE)));
    }
    let by = req.by;
    let who = agent(req);
    let ease = ease.unwrap_or(effects::DEFAULT_EASE);
    commit_each(engine, req, &shared, made.len(), |editor, i| {
        let project = &editor.project;
        let (span, (x, y), scale) = made[i];
        let (at, last) = anchors(project, span)?;
        Ok(Op::Zoom {
            zoom: Zoom {
                id: format!("z{}", project.ids.zoom + 1),
                at,
                last,
                scale,
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
                ease,
                by,
                agent: who.clone(),
            },
        })
    })
}

/// `blade unzoom <z>...` or `blade unzoom all`.
pub fn unzoom(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let ids = a.words("ids");
    let shared = engine.pick(req.project.as_deref())?;
    commit(engine, req, &shared, |p| {
        let zooms = if ids.iter().any(|i| i == "all") {
            p.zooms.iter().map(|z| z.id.clone()).collect()
        } else {
            ids.clone()
        };
        if zooms.is_empty() {
            return Err(Error::BadArgs("no zooms to take out".into()));
        }
        Ok(Op::Unzoom { zooms })
    })
}

/// `blade zooms`: every zoom with where it is, its scale and point.
pub fn zooms(engine: &Arc<Engine>, req: &Request) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let p = shared.lock().unwrap();
    let project = p.project();
    let fps = project.fps;
    let scene = effects::scene(project);
    let placed: HashMap<&str, Span> = scene.zooms.iter().map(|z| (z.id.as_str(), Span::new(z.start, z.end))).collect();
    let mut rows = Vec::new();
    let mut list = Vec::new();
    let mut sorted: Vec<&Zoom> = project.zooms.iter().collect();
    sorted.sort_by_key(|z| placed.get(z.id.as_str()).map_or(Frame::MAX, |s| s.start));
    for z in sorted {
        let span = placed.get(z.id.as_str()).copied();
        let who = match (&z.agent, z.by) {
            (Some(name), _) => name.clone(),
            (None, blade_core::model::Author::You) => "you".into(),
            (None, _) => "agent".into(),
        };
        let place = span.map_or("off: its footage was cut".to_string(), |s| format_range(s, fps));
        rows.push(format!(
            "{:<5} {:<24} {:>5}x  at {:.2},{:.2}  ease {}s  {who}",
            z.id,
            place,
            format_scale(z.scale),
            z.x,
            z.y,
            format_scale(z.ease)
        ));
        list.push(json!({
            "id": z.id, "range": span.map(|s| format_range(s, fps)), "start": span.map(|s| s.start),
            "end": span.map(|s| s.end), "scale": z.scale, "x": z.x, "y": z.y, "ease": z.ease,
        }));
    }
    let text = if rows.is_empty() {
        "no zooms. Add one: blade zoom <range>, or blade zoom --auto".to_string()
    } else {
        rows.join("\n")
    };
    Ok(json!({ "text": text, "zooms": list }))
}

// MARK: Transitions

/// The cut frames a transition goes at: clip starts, `start`, `end`, or
/// `all` for every cut between clips.
fn cuts(p: &Project, items: &[String]) -> Result<Vec<Frame>> {
    let starts: Vec<Frame> = p.timeline.placed().map(|(s, _)| s).collect();
    let end = p.timeline.len();
    let mut out = Vec::new();
    for item in items {
        if item == "all" {
            out.extend(starts.iter().copied().filter(|&s| s > 0));
            continue;
        }
        let t = if item.starts_with('c') && item[1..].bytes().all(|b| b.is_ascii_digit()) && item.len() > 1 {
            p.timeline
                .span_of(item)
                .ok_or_else(|| Error::NotFound(format!("no clip `{item}`")))?
                .start
        } else {
            time(p, item)?
        };
        if t != end && starts.binary_search(&t).is_err() {
            let nearest = starts.iter().copied().filter(|&s| s > 0).min_by_key(|s| (s - t).abs());
            let hint = nearest.map_or(String::new(), |n| format!(" The nearest cut is {}.", format_time(n, p.fps)));
            return Err(Error::BadArgs(format!(
                "{} is not a cut: a transition goes where a clip starts, at start or at end.{hint} List the cuts: blade transitions",
                format_time(t, p.fps)
            )));
        }
        out.push(t);
    }
    out.sort_unstable();
    out.dedup();
    if out.is_empty() {
        return Err(Error::BadArgs("no cuts on the timeline".into()));
    }
    Ok(out)
}

/// The transition `blade transition <kind> <cuts>... [--length]` sets, for
/// `build_edit` and batches.
pub fn transition_op(a: &Args, p: &Project) -> Result<Op> {
    let kind = TransitionKind::parse(a.need("kind")?)?;
    let length = match a.str("length") {
        Some(text) => seconds_of(text)?,
        None => DEFAULT_TRANSITION,
    };
    if !(0.0..=LONGEST_TRANSITION).contains(&length) || length * p.fps.as_f64() < 1.0 {
        return Err(Error::BadArgs(format!(
            "a transition of {length}s is out of range: use one frame to {LONGEST_TRANSITION}s"
        )));
    }
    let frames = (length * p.fps.as_f64()).round() as Frame;
    Ok(Op::Transition {
        at: cuts(p, &a.words("cuts"))?,
        transition: kind.map(|kind| Transition { kind, frames }),
    })
}

/// `blade transitions`: every cut with its transition.
pub fn transitions(engine: &Arc<Engine>, req: &Request) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let p = shared.lock().unwrap();
    let project = p.project();
    let fps = project.fps;
    let mut rows = Vec::new();
    let mut list = Vec::new();
    let count = project.timeline.clips.len();
    for (i, (start, clip)) in project.timeline.placed().enumerate() {
        let describe = |t: &Transition| format!("{} {}s", t.kind.name(), format_seconds(t.frames, fps));
        let label = if i == 0 { "start".to_string() } else { format!("cut before {}", clip.id) };
        let shown = clip.transition.as_ref().map_or("cut".to_string(), describe);
        if i == 0 && clip.transition.is_none() {
            // The start shows only when it fades.
        } else {
            rows.push(format!("{:<12} {:<20} {shown}", format_time(start, fps), label));
        }
        list.push(json!({ "at": start, "time": format_time(start, fps), "clip": clip.id,
                          "transition": clip.transition.map(|t| json!({"kind": t.kind.name(), "seconds": t.frames as f64 / fps.as_f64()})) }));
        if i + 1 == count
            && let Some(t) = &clip.ending
        {
            rows.push(format!("{:<12} {:<20} {}", format_time(project.timeline.len(), fps), "end", describe(t)));
        }
    }
    let text = if rows.is_empty() { "one clip, no transitions".to_string() } else { rows.join("\n") };
    Ok(json!({ "text": text, "cuts": list }))
}

pub fn transition(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    commit(engine, req, &shared, |p| transition_op(a, p))
}

// MARK: The look

/// A padding or radius: `6%`, `0.06`, or pixels at the project size, `48`.
fn share_of(text: &str, short_side: f64) -> Result<f64> {
    let t = text.trim().to_ascii_lowercase();
    let bad = || Error::BadArgs(format!("`{text}` is not a size. Write it like 6% or 48px"));
    if let Some(n) = t.strip_suffix('%') {
        return n.trim().parse::<f64>().map(|v| v / 100.0).map_err(|_| bad());
    }
    let n = t.strip_suffix("px").unwrap_or(&t).trim();
    let v: f64 = n.parse().map_err(|_| bad())?;
    Ok(if v < 1.0 { v } else { v / short_side.max(1.0) })
}

fn describe_look(look: &Look, p: &Project) -> String {
    let short = p.size.width.min(p.size.height) as f64;
    let background = match (&look.background.image, look.background.name()) {
        (Some(path), _) => path.clone(),
        (None, Some(name)) => name.to_string(),
        (None, None) => look.background.colors.join(","),
    };
    format!(
        "background  {background}\npadding     {}% ({}px)\nradius      {}% ({}px)\nshadow      {}",
        format_scale(look.padding * 100.0),
        (look.padding * short).round(),
        format_scale(look.radius * 100.0),
        (look.radius * short).round(),
        format_scale(look.shadow)
    )
}

/// `blade look` prints the look; with flags it sets it; `--off` takes it away.
pub fn look(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let flags = ["background", "padding", "radius", "shadow"];
    let setting = flags.iter().any(|f| a.str(f).is_some()) || a.bool("off");
    if !setting {
        let p = shared.lock().unwrap();
        let project = p.project();
        let text = match &project.look {
            Some(look) => describe_look(look, project),
            None => "no look: the picture fills the frame. Set one: blade look --background dusk".to_string(),
        };
        return Ok(json!({ "text": text, "look": project.look }));
    }
    let answer = commit(engine, req, &shared, |p| {
        if a.bool("off") {
            return Ok(Op::Look { look: None });
        }
        let short = p.size.width.min(p.size.height) as f64;
        let mut look = p.look.clone().unwrap_or_default();
        if let Some(text) = a.str("background") {
            look.background = if text.starts_with('#') || Background::named(text).is_some() {
                Background::parse(text)?
            } else if std::path::Path::new(text).is_file() {
                Background {
                    colors: Vec::new(),
                    image: Some(text.to_string()),
                }
            } else {
                Background::parse(text)?
            };
        }
        if let Some(text) = a.str("padding") {
            look.padding = share_of(text, short)?;
        }
        if let Some(text) = a.str("radius") {
            look.radius = share_of(text, short)?;
        }
        if let Some(text) = a.str("shadow") {
            look.shadow = text.trim().trim_end_matches('%').parse::<f64>().map_err(|_| {
                Error::BadArgs(format!("`{text}` is not a shadow. Use 0 for none to 1 for strong"))
            })?;
        }
        Ok(Op::Look { look: Some(look) })
    })?;
    let p = shared.lock().unwrap();
    let mut answer = answer;
    if let (Some(look), false) = (&p.project().look, req.dry_run) {
        let text = answer["text"].as_str().unwrap_or("").to_string();
        answer["text"] = json!(format!("{text}\n{}", describe_look(look, p.project())));
    }
    Ok(answer)
}
