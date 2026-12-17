//! Every command from docs/spec/05-cli.md, as the engine runs it. Media
//! commands (add, frame, sheet, export) live in media_ops.rs.

use std::path::PathBuf;
use std::sync::Arc;

use blade_core::edit::{Editor, Op};
use blade_core::model::{Author, Marker, MarkerStatus, Project, Reply, Size, Source};
use blade_core::protocol::{Request, Response};
use blade_core::time::{Anchors, Frame, Span, format_time, parse_delta, parse_range, parse_time};
use blade_core::timeline::parse_speed;
use blade_core::{Error, Fps, Result};
use serde_json::{Value, json};

use crate::client::VERSION;
use crate::engine::{Engine, JobState, Shared};
use crate::project::{OpenProject, change_json};
use crate::{media_ops, render};

pub fn handle(engine: &Arc<Engine>, req: &Request) -> Response {
    match run(engine, req) {
        Ok(result) => Response::ok(req.id, result),
        Err(error) => {
            let hint = match &error {
                Error::RevConflict { expected, .. } => {
                    Some(format!("run: blade log --since {expected}"))
                }
                Error::BadTime(_) => {
                    Some("times look like 12.5, 1:02.5, f1875, m3, c4.end, end-1s".into())
                }
                _ => None,
            };
            Response::error(req.id, error.code(), error.to_string(), hint)
        }
    }
}

fn run(engine: &Arc<Engine>, req: &Request) -> Result<Value> {
    let a = Args(&req.args);
    notice(engine, req, &a);
    gate(engine, req, &a)?;
    match req.cmd.as_str() {
        "ping" | "quit" => Ok(json!({})),
        "version" => Ok(json!({ "engine": VERSION, "text": format!("engine {VERSION}") })),
        "status" => status(engine, req),
        "projects" => projects(engine),
        "new" => new(engine, &a),
        "open" => open(engine, req, &a),
        "close" => {
            let name = engine.close(&engine.pick(req.project.as_deref())?)?;
            Ok(json!({ "text": format!("closed {name}") }))
        }
        "timeline" => {
            let shared = engine.pick(req.project.as_deref())?;
            let p = shared.lock().unwrap();
            let within = a.str("range").map(|r| range(p.project(), r)).transpose()?;
            Ok(
                json!({ "clips": serde_json::to_value(&p.project().timeline).unwrap(),
                       "text": render::timeline(p.project(), within) }),
            )
        }
        "sources" => {
            let shared = engine.pick(req.project.as_deref())?;
            crate::sources::refresh(engine, &shared, false);
            let p = shared.lock().unwrap();
            Ok(
                json!({ "sources": serde_json::to_value(&p.project().sources).unwrap(),
                       "text": render::sources(p.project()) }),
            )
        }
        "log" => {
            let shared = engine.pick(req.project.as_deref())?;
            let p = shared.lock().unwrap();
            let since = a.u64("since").unwrap_or(0);
            let limit = a.u64("limit").unwrap_or(20) as usize;
            // The log is in revision order: take the last entries from the end.
            let mut tail: Vec<_> = p
                .log
                .iter()
                .rev()
                .take_while(|e| e.rev > since)
                .take(limit)
                .cloned()
                .collect();
            tail.reverse();
            Ok(json!({ "text": render::log(&tail) }))
        }
        "markers" => markers(engine, req, &a),
        "voice" => crate::voice::voice(engine, req, &a),
        "unvoice" => crate::voice::unvoice(engine, req, &a),
        "voices" => crate::voice::voices(engine, req, &a),
        "cuts" => crate::cuts::cuts(engine, req, &a),
        "zoom" => crate::effects::zoom(engine, req, &a),
        "unzoom" => crate::effects::unzoom(engine, req, &a),
        "zooms" => crate::effects::zooms(engine, req),
        "transition" => crate::effects::transition(engine, req, &a),
        "transitions" => crate::effects::transitions(engine, req),
        "look" => crate::effects::look(engine, req, &a),
        "subtitles" => crate::subtitles::subtitles(engine, req, &a),
        "subtitle" => crate::subtitles::subtitle(engine, req, &a),
        "unsubtitle" => crate::subtitles::unsubtitle(engine, req, &a),
        "marker" => media_ops::marker(engine, req, &a),
        "mark" => mark(engine, req, &a),
        "reply" => {
            let shared = engine.pick(req.project.as_deref())?;
            let (id, text) = (a.need("id")?.to_string(), a.need("text")?.to_string());
            commit(engine, req, &shared, |_| Ok(reply_op(req, &id, &text)))
        }
        "done" | "reopen" | "unmark" => marker_status(engine, req, &a),
        "add" => media_ops::add(engine, req, &a),
        "split" | "delete" | "rm" | "keep" | "move" | "copy" | "insert" | "trim" | "mute"
        | "unmute" | "speed" | "fit" | "hold" => {
            let shared = engine.pick(req.project.as_deref())?;
            commit(engine, req, &shared, |p| build_edit(&req.cmd, &a, p))
        }
        "restore" => {
            let shared = engine.pick(req.project.as_deref())?;
            let rev = a
                .u64("rev")
                .ok_or_else(|| Error::BadArgs("missing rev".into()))?;
            commit(engine, req, &shared, |_| Ok(Op::Restore { rev }))
        }
        "undo" | "redo" => undo_redo(engine, req, &a),
        "apply" => apply(engine, req, &a),
        "set" => set(engine, req, &a),
        "relink" => relink(engine, req, &a),
        "frame" => media_ops::frame(engine, req, &a),
        "sheet" => media_ops::sheet(engine, req, &a),
        "motion" => crate::motion::motion(engine, req, &a),
        "still" => crate::motion::still(engine, req, &a),
        "text" => crate::see::text(engine, req, &a),
        "transcript" => crate::see::transcript(engine, req, &a),
        "find" => crate::see::find(engine, req, &a),
        "app" => app(engine, req, &a),
        "takeover" | "handback" | "lock" | "unlock" => hold(engine, req, &a),
        "scenes" => crate::motion::scenes(engine, req, &a),
        "export" => media_ops::export(engine, req, &a),
        "jobs" => jobs(engine),
        "cancel" => {
            let id = a.need("job")?;
            let job = engine
                .jobs
                .lock()
                .unwrap()
                .iter()
                .find(|j| j.id == id)
                .cloned();
            let job = job.ok_or_else(|| Error::NotFound(format!("no job `{id}`")))?;
            job.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({ "text": format!("cancelling {id}") }))
        }
        "show" | "play" | "say" | "wait" | "audio" | "silence" => Err(Error::coded(
            "not_implemented",
            format!("`{}` arrives in M2. See docs/spec/11-roadmap.md", req.cmd),
        )),
        other => Err(Error::BadArgs(format!("unknown command `{other}`"))),
    }
}

/// The request's arguments, by name, as the CLI sent them.
pub struct Args<'a>(pub &'a Value);

impl Args<'_> {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.0.get(key)?.as_str()
    }
    pub fn need(&self, key: &str) -> Result<&str> {
        self.str(key)
            .ok_or_else(|| Error::BadArgs(format!("missing `{key}`")))
    }
    pub fn list(&self, key: &str) -> Vec<String> {
        match self.0.get(key) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => Vec::new(),
        }
    }
    /// A list of times or ranges. Neither ever holds a space, so each item
    /// is also split on spaces: `delete "$(blade still --ranges)"` works in
    /// shells that do not split words, like zsh.
    pub fn words(&self, key: &str) -> Vec<String> {
        self.list(key)
            .iter()
            .flat_map(|item| item.split_whitespace().map(String::from).collect::<Vec<_>>())
            .collect()
    }
    pub fn u64(&self, key: &str) -> Option<u64> {
        self.0.get(key)?.as_u64()
    }
    pub fn bool(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
}

// MARK: Times

pub fn time(p: &Project, text: &str) -> Result<Frame> {
    parse_time(text, p.fps, p)
}

pub fn range(p: &Project, text: &str) -> Result<Span> {
    parse_range(text, p.fps, p)
}

/// Times inside one source, counted from its first frame.
pub struct SourceTime(pub Frame);

impl Anchors for SourceTime {
    fn end(&self) -> Frame {
        self.0
    }
    fn span(&self, _: &str) -> Option<Span> {
        None
    }
}

/// A source by id (`s2`) or by file name.
pub fn source<'a>(p: &'a Project, key: &str) -> Result<&'a Source> {
    p.sources
        .iter()
        .find(|s| s.id == key || s.name == key)
        .ok_or_else(|| Error::NotFound(format!("no source `{key}`. List them: blade sources")))
}

/// `m3`, `c4` or `v2` on their own are ranges; anything else is a time.
fn is_range_id(text: &str) -> bool {
    text.len() > 1
        && text.starts_with(['m', 'c', 'v', 'z', 't'])
        && text[1..].bytes().all(|b| b.is_ascii_digit())
}

// MARK: Committing

fn check_rev(p: &Project, want: Option<u64>) -> Result<()> {
    match want {
        Some(expected) if expected != p.rev => Err(Error::RevConflict {
            expected,
            actual: p.rev,
        }),
        _ => Ok(()),
    }
}

/// One change: dedupe by op_id, check the revision, dry run or journal, then
/// tell subscribers.
pub fn commit(
    engine: &Engine,
    req: &Request,
    shared: &Shared,
    build: impl FnOnce(&Project) -> Result<Op>,
) -> Result<Value> {
    let mut p = shared.lock().unwrap();
    if let Some(done) = req.op_id.as_deref().and_then(|id| p.already_done(id)) {
        return Ok(done);
    }
    check_rev(p.project(), req.if_rev)?;
    let op = build(p.project())?;
    if req.dry_run {
        let change = p.editor.preview(&op)?;
        let mut answer = change_json(&change, p.project());
        let fps = p.project().fps;
        answer["text"] = json!(format!(
            "dry run  {}  length {} -> {}",
            change.summary,
            format_time(change.before, fps),
            format_time(change.after, fps)
        ));
        answer["dry_run"] = json!(true);
        return Ok(answer);
    }
    let change = p.commit(op, req.by, agent(req), req.op_id.clone())?;
    let answer = change_json(&change, p.project());
    engine.emit_state(&p);
    Ok(answer)
}

/// Several changes in a row, each one built from the project as the last left it.
pub fn commit_each(
    engine: &Engine,
    req: &Request,
    shared: &Shared,
    count: usize,
    mut next: impl FnMut(&Editor, usize) -> Result<Op>,
) -> Result<Value> {
    let mut p = shared.lock().unwrap();
    if let Some(done) = req.op_id.as_deref().and_then(|id| p.already_done(id)) {
        return Ok(done);
    }
    check_rev(p.project(), req.if_rev)?;
    if req.dry_run {
        let op = next(&p.editor, 0)?;
        let change = p.editor.preview(&op)?;
        return Ok(json!({ "dry_run": true, "text": format!("dry run  {}", change.summary) }));
    }
    let mut lines = Vec::new();
    let mut last = Value::Null;
    for i in 0..count {
        let op = next(&p.editor, i)?;
        let op_id = if i + 1 == count {
            req.op_id.clone()
        } else {
            None
        };
        let change = p.commit(op, req.by, agent(req), op_id)?;
        last = change_json(&change, p.project());
        lines.push(last["text"].as_str().unwrap_or("").to_string());
    }
    engine.emit_state(&p);
    last["text"] = json!(lines.join("\n"));
    Ok(last)
}

/// Tells the app what an agent is reading, so the person sees it work.
/// Edits show through their own change events, so only reads count here.
fn notice(engine: &Arc<Engine>, req: &Request, a: &Args) {
    if req.by != Author::Agent {
        return;
    }
    let Some(text) = reading(req, a) else {
        return;
    };
    let Ok(shared) = engine.pick(req.project.as_deref()) else {
        return;
    };
    let project = engine.name_of(&shared);
    engine.emit(
        &project,
        json!({ "event": "activity", "project": project, "agent": agent(req), "text": text }),
    );
}

/// What an agent is reading, in a few words, or None for other commands.
fn reading(req: &Request, a: &Args) -> Option<String> {
    let range = |key: &str| a.str(key).map_or(String::new(), |r| format!(" {r}"));
    Some(match req.cmd.as_str() {
        "frame" => format!("looking at {}", a.str("time").unwrap_or("a frame")),
        "sheet" => format!("looking at {}", a.words("target").join(" ")),
        "find" => format!("searching for \"{}\"", a.words("words").join(" ")),
        "text" => format!("reading the screen{}", range("range")),
        "transcript" => format!("reading the transcript{}", range("range")),
        "subtitles" if a.bool("make") => format!("making subtitles{}", range("range")),
        "still" => format!("finding still stretches{}", range("range")),
        "scenes" => format!("finding screen changes{}", range("range")),
        "motion" => format!("measuring motion{}", range("range")),
        _ => return None,
    })
}

/// What an edit command does, in a word or two, or None if it is not one.
/// These are the commands the lock keeps from the person or the agent.
fn editing(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "delete" | "keep" => "cutting",
        "split" => "splitting",
        "move" | "copy" => "moving clips",
        "trim" => "trimming",
        "mute" | "unmute" => "changing the sound",
        "speed" => "changing speed",
        "fit" => "fitting to time",
        "hold" => "holding a frame",
        "voice" | "unvoice" => "placing the voiceover",
        "zoom" | "unzoom" => "zooming",
        "transition" => "adding transitions",
        "look" => "changing the look",
        "subtitle" | "unsubtitle" => "changing subtitles",
        "undo" | "redo" | "restore" => "undoing",
        "apply" => "editing",
        "add" | "insert" => "adding footage",
        "set" => "changing settings",
        "relink" => "relinking",
        _ => return None,
    })
}

/// Commands that say nothing about working on the timeline, so they
/// neither take the lock nor wait for it.
fn outside_the_lock(cmd: &str) -> bool {
    matches!(
        cmd,
        "ping" | "quit" | "version" | "status" | "projects" | "new" | "open" | "close"
            | "jobs" | "cancel" | "app" | "takeover" | "handback" | "lock" | "unlock"
    )
}

/// One editor at a time. An agent's request takes or renews its hold on
/// the timeline; the person's edits wait while an agent holds it, and an
/// agent's edits wait while the person has taken over. Notes and looking
/// are never held up. See blade_core::lock.
fn gate(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<()> {
    if outside_the_lock(&req.cmd) {
        return Ok(());
    }
    let Ok(shared) = engine.pick(req.project.as_deref()) else {
        return Ok(());
    };
    let edit = (editing(&req.cmd).is_some() || crate::subtitles::changes(&req.cmd, a)) && !req.dry_run;
    let now = crate::project::now_ms();
    let mut p = shared.lock().unwrap();
    match req.by {
        Author::Agent => {
            let name = agent(req).unwrap_or_else(|| "agent".into());
            let doing = reading(req, a).or_else(|| editing(&req.cmd).map(String::from));
            if p.gate.agent(&name, doing.as_deref(), edit, now)? {
                engine.emit_lock(&p);
            }
        }
        Author::You => p.gate.person(edit, now)?,
    }
    Ok(())
}

/// `takeover` and `handback` from the app, `blade lock` and `blade unlock`
/// from an agent.
fn hold(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let now = crate::project::now_ms();
    let mut p = shared.lock().unwrap();
    let person = req.by == Author::You;
    let text = match (req.cmd.as_str(), person) {
        ("takeover", true) => {
            p.gate.take_over(now);
            "you have the timeline".to_string()
        }
        ("handback", true) => {
            p.gate.hand_back();
            "handed the timeline back".to_string()
        }
        ("lock", false) => {
            let name = agent(req).unwrap_or_else(|| "agent".into());
            let ms = match a.str("for") {
                Some(text) => duration_ms(text)?,
                None => blade_core::lock::AGENT_LEASE_MS,
            };
            p.gate.agent_hold(&name, ms, now)?;
            format!("{name} holds the timeline for {}s, or until `blade unlock`", ms / 1000)
        }
        ("unlock", false) => {
            if p.gate.agent_release(now) {
                "the timeline is free for the person".to_string()
            } else if p.gate.current(now).is_some() {
                "the person has the timeline".to_string()
            } else {
                "the timeline was free".to_string()
            }
        }
        (cmd, _) => {
            return Err(Error::BadArgs(format!(
                "`{cmd}` is for {}",
                if person { "agents" } else { "the person, in the app" }
            )));
        }
    };
    engine.emit_lock(&p);
    Ok(json!({ "lock": p.lock_json(), "text": text }))
}

/// `90s`, `10m`, `1h` or plain seconds, in milliseconds.
fn duration_ms(text: &str) -> Result<i64> {
    let t = text.trim();
    let (number, unit) = match t.char_indices().find(|(_, c)| c.is_alphabetic()) {
        Some((i, _)) => t.split_at(i),
        None => (t, "s"),
    };
    let scale = match unit {
        "s" => 1_000.0,
        "m" => 60_000.0,
        "h" => 3_600_000.0,
        _ => 0.0,
    };
    match number.parse::<f64>() {
        Ok(value) if value > 0.0 && scale > 0.0 => Ok((value * scale) as i64),
        _ => Err(Error::BadArgs(format!("`{text}` is not a duration like 90s, 10m or 1h"))),
    }
}

/// `blade app`: brings the app forward, sends it to the background or
/// quits it. The CLI launches the app first when it is not running.
fn app(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let action = if a.bool("quit") {
        "quit"
    } else if a.bool("background") {
        "background"
    } else {
        "front"
    };
    let project = engine
        .pick(req.project.as_deref())
        .ok()
        .map(|shared| engine.name_of(&shared));
    let reached = engine.emit_to_apps(&json!({ "event": "app", "action": action, "project": project }));
    Ok(json!({ "connected": reached > 0, "action": action, "text": "" }))
}

pub fn agent(req: &Request) -> Option<String> {
    match req.by {
        Author::Agent => req.agent.clone(),
        Author::You => None,
    }
}

// MARK: Edits

/// Turns one edit command, or one item of an `apply` batch, into an op.
fn build_edit(cmd: &str, a: &Args, p: &Project) -> Result<Op> {
    let spans = |key: &str| -> Result<Vec<Span>> {
        let texts = a.words(key);
        if texts.is_empty() {
            return Err(Error::BadArgs(format!("`{cmd}` needs at least one range")));
        }
        texts.iter().map(|t| range(p, t)).collect()
    };
    Ok(match cmd {
        "split" => Op::Split {
            at: a
                .words("times")
                .iter()
                .map(|t| time(p, t))
                .collect::<Result<_>>()?,
        },
        "delete" | "rm" => Op::Delete {
            ranges: spans("ranges")?,
        },
        "keep" => Op::Keep {
            ranges: spans("ranges")?,
        },
        "move" => Op::Move {
            range: range(p, a.need("range")?)?,
            to: time(p, a.need("to")?)?,
        },
        "copy" => Op::Copy {
            range: range(p, a.need("range")?)?,
            to: time(p, a.need("to")?)?,
        },
        "insert" => {
            let s = source(p, a.need("source")?)?;
            let within = match a.str("range") {
                Some(r) => parse_range(r, p.fps, &SourceTime(s.frames))?,
                None => Span::new(0, s.frames),
            };
            Op::Insert {
                source: s.id.clone(),
                range: within,
                at: time(p, a.need("at")?)?,
            }
        }
        "trim" => {
            let delta = |key: &str| {
                a.str(key)
                    .map(|d| parse_delta(d, p.fps))
                    .transpose()
                    .map(Option::unwrap_or_default)
            };
            Op::Trim {
                clip: a.need("clip")?.to_string(),
                start: delta("start")?,
                end: delta("end")?,
            }
        }
        "mute" => Op::Mute {
            ranges: spans("ranges")?,
            muted: true,
        },
        "unmute" => Op::Mute {
            ranges: spans("ranges")?,
            muted: false,
        },
        "fit" => Op::Fit {
            range: range(p, a.need("range")?)?,
            length: crate::voice::length(p, a.need("length")?)?,
        },
        "hold" => Op::Hold {
            at: time(p, a.need("at")?)?,
            length: crate::voice::length(p, a.need("length")?)?,
        },
        "transition" => crate::effects::transition_op(a, p)?,
        "speed" => Op::Speed {
            speed: match a.0.get("speed") {
                Some(Value::String(text)) => parse_speed(text)?,
                Some(Value::Number(n)) => parse_speed(&n.to_string())?,
                _ => return Err(Error::BadArgs("`speed` needs a speed, like 2x".into())),
            },
            ranges: spans("ranges")?,
        },
        other => {
            return Err(Error::BadArgs(format!(
                "`{other}` cannot be used in a batch"
            )));
        }
    })
}

fn undo_redo(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let count = a.u64("n").unwrap_or(1).max(1) as usize;
    let undo = req.cmd == "undo";
    commit_each(engine, req, &shared, count, |editor, _| {
        if undo {
            editor.undo_op()
        } else {
            editor.redo_op()
        }
    })
}

/// `blade apply`: every item resolved against the project as the items before
/// it left it, then committed as one Batch, one undo step.
fn apply(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let items = match a.0.get("ops") {
        Some(Value::Array(items)) if !items.is_empty() => items.clone(),
        _ => return Err(Error::BadArgs("a batch is a JSON list of edits".into())),
    };
    commit(engine, req, &shared, move |project| {
        // Each item resolves against a scratch copy of the project as the
        // items before it left it. Only the project is copied, not its history.
        let mut scratch = project.clone();
        let mut ops = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let cmd = item
                .get("op")
                .and_then(Value::as_str)
                .ok_or_else(|| Error::BadArgs(format!("item {} has no \"op\"", i + 1)))?;
            let op = build_edit(cmd, &Args(item), &scratch)
                .map_err(|e| Error::BadArgs(format!("item {} ({cmd}): {e}", i + 1)))?;
            blade_core::edit::apply_to(&mut scratch, &op)
                .map_err(|e| Error::BadArgs(format!("item {} ({cmd}): {e}", i + 1)))?;
            ops.push(op);
        }
        Ok(Op::Batch { ops })
    })
}

fn set(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let mut ops = Vec::new();
    if let Some(name) = a.str("name") {
        ops.push(Op::Rename { name: name.into() });
    }
    if let Some(size) = a.str("size") {
        ops.push(Op::Resize {
            size: size.parse::<Size>()?,
        });
    }
    if ops.is_empty() {
        return Err(Error::BadArgs(
            "nothing to set. Use --name or --size".into(),
        ));
    }
    let count = ops.len();
    commit_each(engine, req, &shared, count, |_, i| Ok(ops[i].clone()))
}

fn relink(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let path = PathBuf::from(a.need("path")?);
    let fingerprint = crate::project::fingerprint(&path)?;
    let force = a.bool("force");
    let key = a.need("source")?.to_string();
    commit(engine, req, &shared, |p| {
        let s = source(p, &key)?;
        if !force
            && (s.fingerprint.size != fingerprint.size || s.fingerprint.hash != fingerprint.hash)
        {
            return Err(Error::BadArgs(format!(
                "{} is not the same file as {}. Pass --force to use it anyway",
                path.display(),
                s.name
            )));
        }
        Ok(Op::Relink {
            source: s.id.clone(),
            path: path.display().to_string(),
            fingerprint,
        })
    })
}

// MARK: Markers

fn reply_op(req: &Request, id: &str, text: &str) -> Op {
    Op::Reply {
        marker: id.into(),
        reply: Reply {
            by: req.by,
            agent: agent(req),
            text: text.into(),
            at: crate::project::now_ms(),
        },
    }
}

fn mark(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let target = a.need("target")?.to_string();
    let text = a.need("text")?.to_string();
    commit(engine, req, &shared, |p| {
        let span = if target.contains("..") || is_range_id(&target) {
            range(p, &target)?
        } else {
            let t = time(p, &target)?;
            Span::new(t, t + 1)
        };
        let at = p
            .anchor_at(span.start)
            .ok_or_else(|| Error::OutOfRange(format!("`{target}` is past the last frame")))?;
        let last = if span.len() > 1 {
            p.anchor_at(span.end - 1)
        } else {
            None
        };
        Ok(Op::Mark {
            marker: Marker {
                id: format!("m{}", p.ids.marker + 1),
                at,
                last,
                text,
                by: req.by,
                agent: agent(req),
                status: MarkerStatus::Open,
                thread: Vec::new(),
                rev: p.rev,
                seen: span.start,
            },
        })
    })
}

fn marker_status(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let ids = match req.cmd.as_str() {
        "done" => a.list("ids"),
        _ => vec![a.need("id")?.to_string()],
    };
    let mut ops = Vec::new();
    for id in &ids {
        if let Some(text) = a.str("reply") {
            ops.push(reply_op(req, id, text));
        }
        ops.push(match req.cmd.as_str() {
            "done" => Op::SetStatus {
                marker: id.clone(),
                status: MarkerStatus::Done,
            },
            "reopen" => Op::SetStatus {
                marker: id.clone(),
                status: MarkerStatus::Open,
            },
            _ => Op::Unmark { marker: id.clone() },
        });
    }
    let count = ops.len();
    commit_each(engine, req, &shared, count, |_, i| Ok(ops[i].clone()))
}

fn markers(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let p = shared.lock().unwrap();
    let project = p.project();
    let by = a.str("by");
    let list: Vec<&Marker> = project
        .markers
        .iter()
        .filter(|m| {
            if a.bool("all") {
                true
            } else if a.bool("done") {
                m.status == MarkerStatus::Done
            } else {
                m.status == MarkerStatus::Open
            }
        })
        .filter(|m| match by {
            Some("you") => m.by == Author::You,
            Some("agent") => m.by == Author::Agent,
            _ => true,
        })
        .collect();
    let places: Vec<Value> = list
        .iter()
        .map(|m| json!({ "id": m.id, "span": project.place(m).span().map(|s| [s.start, s.end]) }))
        .collect();
    Ok(json!({
        "markers": serde_json::to_value(&list).unwrap(),
        "places": places,
        "text": render::markers(project, &list),
    }))
}

// MARK: Projects

fn status(engine: &Arc<Engine>, req: &Request) -> Result<Value> {
    let names = engine.project_names();
    let engine_line = format!(
        "engine {VERSION}, pid {}, up {}s",
        std::process::id(),
        engine.started.elapsed().as_secs()
    );
    if req.project.is_none() && names.len() != 1 {
        let text = if names.is_empty() {
            format!("{engine_line}\nno project open. Run: blade open <files or project>")
        } else {
            format!(
                "{engine_line}\n{} projects open: {}. Pass -p <name>.",
                names.len(),
                names.join(", ")
            )
        };
        return Ok(json!({ "engine": VERSION, "projects": names, "text": text }));
    }
    let shared = engine.pick(req.project.as_deref())?;
    crate::sources::refresh(engine, &shared, false);
    let p = shared.lock().unwrap();
    let jobs: Vec<String> = engine
        .jobs
        .lock()
        .unwrap()
        .iter()
        .filter(|j| j.project == p.name() && j.is_running())
        .map(|j| {
            format!(
                "{} {} {:.0}%",
                j.kind,
                j.id,
                *j.progress.lock().unwrap() * 100.0
            )
        })
        .collect();
    let mut text = render::status(
        p.project(),
        &p.path.display().to_string(),
        p.log.last(),
        &jobs,
    );
    let lock = p.lock_json();
    if !lock.is_null() {
        let left = lock["expires_in"].as_f64().unwrap_or(0.0).ceil();
        let line = match lock["agent"].as_str() {
            Some(name) => format!("{name} holds the timeline, {left}s left. blade unlock gives it back"),
            None => format!("the person took over the timeline, {left}s left. Edits wait; reading works"),
        };
        text.push_str(&format!("\nlock     {line}"));
    }
    Ok(json!({
        "lock": lock,
        "engine": VERSION,
        "project": p.name(),
        "path": p.path.display().to_string(),
        "rev": p.project().rev,
        "length": p.project().timeline.len(),
        "read_only": p.read_only,
        "text": text,
    }))
}

fn projects(engine: &Engine) -> Result<Value> {
    let open: Vec<(String, String)> = engine
        .open_projects()
        .iter()
        .map(|s| {
            let p = s.lock().unwrap();
            (p.name().to_string(), p.path.display().to_string())
        })
        .collect();
    let mut recent: Vec<(std::time::SystemTime, PathBuf)> =
        std::fs::read_dir(&engine.dirs.projects)
            .map(|dir| {
                dir.filter_map(|e| e.ok())
                    .filter(|e| e.path().extension().is_some_and(|x| x == "blade"))
                    .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                    .collect()
            })
            .unwrap_or_default();
    recent.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let mut rows = Vec::new();
    for (name, path) in &open {
        rows.push(vec![name.clone(), "open".into(), path.clone()]);
    }
    for (_, path) in recent.iter().take(10) {
        let path = path.display().to_string();
        if open.iter().all(|(_, p)| *p != path) {
            let name = PathBuf::from(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            rows.push(vec![name, "".into(), path]);
        }
    }
    let text = if rows.is_empty() {
        "no projects yet".into()
    } else {
        render::table(&rows)
    };
    Ok(
        json!({ "open": open.iter().map(|(n, p)| json!({"name": n, "path": p})).collect::<Vec<_>>(), "text": text }),
    )
}

fn new(engine: &Arc<Engine>, a: &Args) -> Result<Value> {
    let name = a.need("name")?;
    let fps = a.str("fps").map(str::parse::<Fps>).transpose()?;
    let size = a.str("size").map(str::parse::<Size>).transpose()?;
    let dir = a
        .str("dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| engine.dirs.projects.clone());
    std::fs::create_dir_all(&dir)?;
    let project = OpenProject::create(&dir, name, fps, size)?;
    let path = project.path.display().to_string();
    engine.register(project);
    Ok(json!({ "project": name, "path": path, "text": format!("created {name} at {path}") }))
}

/// `blade open project.blade`, or `blade open <media files>` to start a project from them.
fn open(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let paths: Vec<PathBuf> = a.list("paths").into_iter().map(PathBuf::from).collect();
    let first = paths
        .first()
        .ok_or_else(|| Error::BadArgs("open what? Give a .blade folder or media files".into()))?;
    if paths.len() == 1 && (first.is_dir() || first.extension().is_some_and(|x| x == "blade")) {
        let (shared, relinked) = engine.open_checked(first)?;
        let p = shared.lock().unwrap();
        let mut lines = vec![format!("opened {} at {}", p.name(), p.path.display())];
        lines.extend(relinked);
        lines.extend(render::source_problems(p.project()));
        return Ok(json!({ "project": p.name(), "text": lines.join("\n") }));
    }
    let stem = first
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "untitled".into());
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    std::fs::create_dir_all(&engine.dirs.projects)?;
    let mut name = clean.clone();
    let mut n = 2;
    while engine.dirs.projects.join(format!("{name}.blade")).exists() {
        name = format!("{clean}-{n}");
        n += 1;
    }
    let project = OpenProject::create(&engine.dirs.projects, &name, None, None)?;
    let path = project.path.display().to_string();
    let shared = engine.register(project);
    let added = media_ops::add_files(engine, req, &shared, &paths, None, false)?;
    let text = format!(
        "created {name} at {path}\n{}",
        added["text"].as_str().unwrap_or("")
    );
    Ok(json!({ "project": name, "path": path, "text": text }))
}

fn jobs(engine: &Engine) -> Result<Value> {
    let rows: Vec<Vec<String>> = engine
        .jobs
        .lock()
        .unwrap()
        .iter()
        .map(|j| {
            let state = match &*j.state.lock().unwrap() {
                JobState::Running => format!("{:.0}%", *j.progress.lock().unwrap() * 100.0),
                JobState::Done(_) => "done".into(),
                JobState::Failed(why) => format!("failed: {why}"),
                JobState::Cancelled => "cancelled".into(),
            };
            vec![
                j.id.clone(),
                j.kind.clone(),
                j.project.clone(),
                state,
                j.detail.clone(),
            ]
        })
        .collect();
    let text = if rows.is_empty() {
        "no jobs".into()
    } else {
        render::table(&rows)
    };
    let running = engine.jobs.lock().unwrap().iter().filter(|j| j.is_running()).count();
    Ok(json!({ "text": text, "running": running }))
}
