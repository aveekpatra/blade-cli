//! `blade text`, `blade transcript` and `blade find`: what is on screen and
//! what is said, read on the device once per source, cached by fingerprint,
//! and laid on the timeline. The agent reads the video as text and looks at
//! frames only to place exact cuts.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use blade_core::analysis::{find_words, latin, reading_times, words};
use blade_core::protocol::Request;
use blade_core::time::{Frame, Span, format_range, format_time};
use blade_core::{Error, Fps, Result};
use blade_media::{ScreenText, Sentence, Word};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::commands::Args;
use crate::engine::{Engine, Job, JobState, log};
use crate::media_ops::media_error;
use crate::motion::{self, Placed};

/// Read the screen again once this share of pixels has changed in all.
const ENOUGH: f32 = 0.01;
/// ...and the picture is this quiet right after, so no frame is mid-zoom.
const QUIET: f32 = 0.005;
/// A picture that never settles is read at least this often, in seconds.
const LONGEST: f64 = 3.0;
/// Lines Vision is less sure of than this are left out.
const SURE: f32 = 0.3;

// MARK: Jobs and the cache

/// The value cached in `file`, or computed by `compute` as a job of `kind`
/// that the app shows. If the same job is already running, for example
/// from the background pass at open, waits for it instead of redoing it.
/// The engine keeps what it read in memory, so only the first request
/// reads and parses the file.
pub fn cached<T: Serialize + DeserializeOwned + Send + Sync + 'static>(
    engine: &Engine,
    project: &str,
    kind: &str,
    key: &str,
    file: &Path,
    compute: impl FnOnce(&Arc<Job>) -> Result<T>,
) -> Result<Arc<T>> {
    let memo = file.display().to_string();
    if let Some(found) = engine.remembered::<T>(&memo) {
        return Ok(found);
    }
    let read = || {
        let value = fs::read(file)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<T>(&bytes).ok())?;
        let value = Arc::new(value);
        engine.remember(&memo, value.clone());
        Some(value)
    };
    if let Some(found) = read() {
        return Ok(found);
    }
    let (job, started) = engine.job_or_start(kind, project, key);
    if !started {
        return match job.wait() {
            JobState::Done(_) => read().ok_or_else(|| Error::Io(format!("{kind} job left no result"))),
            JobState::Failed(why) => Err(Error::coded("media_error", why)),
            _ => Err(Error::coded("cancelled", format!("{kind} was cancelled"))),
        };
    }
    engine.emit_job(&job);
    let result = compute(&job).and_then(|value| {
        write(file, &value)?;
        let value = Arc::new(value);
        engine.remember(&memo, value.clone());
        Ok(value)
    });
    job.finish(match &result {
        Ok(_) => JobState::Done(String::new()),
        Err(error) => JobState::Failed(error.to_string()),
    });
    engine.emit_job(&job);
    result
}

fn write<T: Serialize>(file: &Path, value: &T) -> Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let partial = file.with_extension("partial");
    let bytes = serde_json::to_vec(value).map_err(|e| Error::Io(e.to_string()))?;
    fs::write(&partial, bytes)?;
    fs::rename(&partial, file)?;
    Ok(())
}

/// A progress callback that stores the job's progress, tells the app every
/// 2%, and returns false once someone cancels the job.
pub fn reporter<'a>(engine: &'a Engine, job: &'a Job) -> impl Fn(f32) -> bool + 'a {
    let told = Cell::new(-1.0f32);
    move |share| {
        *job.progress.lock().unwrap() = share;
        if share - told.get() >= 0.02 || share >= 1.0 {
            told.set(share);
            engine.emit_job(job);
        }
        !job.cancel.load(Ordering::SeqCst)
    }
}

/// The text on screen of one source.
pub fn screen_text(engine: &Engine, project: &str, path: &Path, key: &str) -> Result<Arc<Vec<ScreenText>>> {
    let file = engine.dirs.cache.join("text").join(format!("{key}.json"));
    cached(engine, project, "text", key, &file, |job| {
        let changes = motion::measure(engine, project, path, key)?;
        let times = reading_times(&changes, motion::STEP, ENOUGH, QUIET, LONGEST);
        engine
            .media
            .read_text(path, &times, &reporter(engine, job))
            .map_err(media_error)
    })
}

/// What is said in one source.
pub fn speech(engine: &Engine, project: &str, path: &Path, key: &str) -> Result<Arc<Vec<Sentence>>> {
    let file = engine.dirs.cache.join("speech").join(format!("{key}.json"));
    cached(engine, project, "transcript", key, &file, |job| {
        engine
            .media
            .transcribe(path, &reporter(engine, job))
            .map_err(media_error)
    })
}

/// One source to read in the background.
pub struct Warm {
    pub path: PathBuf,
    pub key: String,
    pub video: bool,
    pub audio: bool,
}

/// Measures motion, reads the screen and transcribes every source of a
/// project in the background, so `still`, `find` and the rest answer at
/// once. Started when a project opens. Each step is a job, so the app
/// shows it. Pictures and sound are read side by side, since speech needs
/// neither motion nor screen text. Motion runs for every source before any
/// screen reading, so `still` and `scenes` are ready first.
pub fn warm(engine: &Arc<Engine>, project: &str, sources: Vec<Warm>) {
    let sources = Arc::new(sources);
    let pass = |steps: Vec<Step>| {
        let engine = Arc::downgrade(engine);
        let project = project.to_string();
        let sources = sources.clone();
        std::thread::spawn(move || {
            for step in steps {
                for s in sources.iter() {
                    // Stop if the engine is shutting down.
                    let Some(engine) = engine.upgrade() else { return };
                    let wanted = if step == Step::Speech { s.audio } else { s.video };
                    if !wanted || !s.path.exists() {
                        continue;
                    }
                    let outcome = match step {
                        Step::Motion => motion::measure(&engine, &project, &s.path, &s.key).map(drop),
                        Step::Text => screen_text(&engine, &project, &s.path, &s.key).map(drop),
                        Step::Speech => speech(&engine, &project, &s.path, &s.key).map(drop),
                    };
                    if let Err(error) = outcome {
                        log(&format!("reading {} failed: {error}", s.path.display()));
                    }
                }
            }
        });
    };
    pass(vec![Step::Motion, Step::Text]);
    pass(vec![Step::Speech]);
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Motion,
    Text,
    Speech,
}

/// One source's screen text, ready to lay on the timeline and search:
/// sure lines only, with lookalike letters made Latin, each split into
/// words once.
struct Screen {
    entries: Vec<(f64, Arc<Lines>)>,
}

/// The lines on screen at one reading, and their words.
struct Lines {
    text: Vec<String>,
    words: Vec<Vec<String>>,
}

fn screen(engine: &Engine, project: &str, path: &Path, key: &str) -> Result<Arc<Screen>> {
    let memo = format!("screen:{key}");
    if let Some(found) = engine.remembered::<Screen>(&memo) {
        return Ok(found);
    }
    let texts = screen_text(engine, project, path, key)?;
    let entries = texts
        .iter()
        .map(|entry| {
            let text: Vec<String> = entry
                .lines
                .iter()
                .filter(|l| l.confidence >= SURE)
                .map(|l| latin(&l.text).into_owned())
                .collect();
            let words = text.iter().map(|l| words(l)).collect();
            (entry.t, Arc::new(Lines { text, words }))
        })
        .collect();
    let found = Arc::new(Screen { entries });
    engine.remember(&memo, found.clone());
    Ok(found)
}

/// One source's spoken words in time order, each with its sentence.
struct Speech {
    words: Vec<(usize, Word)>,
}

fn spoken(engine: &Engine, project: &str, path: &Path, key: &str) -> Result<Arc<Speech>> {
    let memo = format!("spoken:{key}");
    if let Some(found) = engine.remembered::<Speech>(&memo) {
        return Ok(found);
    }
    let sentences = speech(engine, project, path, key)?;
    let mut words: Vec<(usize, Word)> = sentences
        .iter()
        .enumerate()
        .flat_map(|(si, s)| s.words.iter().map(move |w| (si, w.clone())))
        .collect();
    // Transcripts come in time order; sort, in case one does not, so the
    // lookup below can search by time. Stable, so ties keep their order.
    if words.windows(2).any(|w| w[0].1.start > w[1].1.start) {
        words.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
    }
    let found = Arc::new(Speech { words });
    engine.remember(&memo, found.clone());
    Ok(found)
}

// MARK: On the timeline

/// Text on screen for a stretch of the timeline.
struct Shown {
    span: Span,
    lines: Arc<Lines>,
}

/// One spoken word on the timeline. `sentence` tells sentences apart, and
/// a cut inside a sentence makes two.
pub(crate) struct Said {
    pub span: Span,
    pub text: String,
    pub sentence: (usize, usize),
    /// From a muted clip: in the transcript, but not heard.
    pub muted: bool,
    /// The voice line it is from.
    pub voice: Option<String>,
}

fn frame_at(seconds: f64, fps: Fps) -> Frame {
    (seconds * fps.as_f64()).round() as Frame
}

/// The part of the source frames `from..to` that clip `c` shows, on the
/// timeline and inside `within`.
fn on_timeline(c: &Placed, from: Frame, to: Frame, within: Span) -> Option<Span> {
    let a = from.max(c.src_in);
    let b = to.min(c.src_out);
    let span = Span::new(
        c.timeline(a).max(within.start),
        c.timeline(b).min(within.end),
    );
    (a < b && !span.is_empty()).then_some(span)
}

fn shown(engine: &Arc<Engine>, req: &Request, target: Option<&str>) -> Result<(Fps, Vec<Shown>)> {
    let (project, fps, span, clips) = motion::clips(engine, req, target)?;
    let mut found = Vec::new();
    for c in clips.iter().filter(|c| c.video) {
        let entries = &screen(engine, &project, &c.path, &c.key)?.entries;
        // Readings are in time order: start at the last one at or before
        // the clip's first frame, and stop past its last.
        let first = entries
            .partition_point(|(t, _)| frame_at(*t, fps) <= c.src_in)
            .saturating_sub(1);
        for (i, (t, lines)) in entries.iter().enumerate().skip(first) {
            let from = frame_at(*t, fps);
            if from >= c.src_out {
                break;
            }
            let to = entries.get(i + 1).map_or(Frame::MAX, |next| frame_at(next.0, fps));
            if let Some(piece) = on_timeline(c, from, to, span) {
                found.push(Shown {
                    span: piece,
                    lines: lines.clone(),
                });
            }
        }
    }
    Ok((fps, found))
}

/// The spoken words in the range, and whether any clip there has audio.
pub(crate) fn said(engine: &Arc<Engine>, req: &Request, target: Option<&str>) -> Result<(Fps, Vec<Said>, bool)> {
    let (project, fps, span, clips) = motion::clips(engine, req, target)?;
    let audio = clips.iter().any(|c| c.audio);
    let mut found = Vec::new();
    for (ci, c) in clips.iter().enumerate().filter(|(_, c)| c.audio) {
        let words = &spoken(engine, &project, &c.path, &c.key)?.words;
        // Only the words that start inside the clip, found by time.
        let first = words.partition_point(|(_, w)| frame_at(w.start, fps) < c.src_in);
        for (si, word) in &words[first..] {
            let from = frame_at(word.start, fps);
            if from >= c.src_out {
                break;
            }
            let to = frame_at(word.end, fps).max(from + 1);
            if let Some(piece) = on_timeline(c, from, to, span) {
                found.push(Said {
                    span: piece,
                    text: word.text.clone(),
                    sentence: (ci, *si),
                    muted: c.muted,
                    voice: None,
                });
            }
        }
    }
    // Voice lines are said too, where they play.
    let voices = {
        let shared = engine.pick(req.project.as_deref())?;
        let p = shared.lock().unwrap();
        crate::voice::placed(p.project())?.0
    };
    for (vi, v) in voices.iter().enumerate() {
        let words = &spoken(engine, &project, &v.path, &v.source.fingerprint.hash)?.words;
        let end = v.src_in + v.span.len();
        let first = words.partition_point(|(_, w)| frame_at(w.start, fps) < v.src_in);
        for (si, word) in &words[first..] {
            let from = frame_at(word.start, fps);
            if from >= end {
                break;
            }
            let to = frame_at(word.end, fps).max(from + 1).min(end);
            let piece = Span::new(
                (v.span.start + from - v.src_in).max(span.start),
                (v.span.start + to - v.src_in).min(span.end),
            );
            if !piece.is_empty() {
                found.push(Said {
                    span: piece,
                    text: word.text.clone(),
                    sentence: (clips.len() + vi, *si),
                    muted: false,
                    voice: Some(v.id.clone()),
                });
            }
        }
    }
    if !voices.is_empty() {
        found.sort_by_key(|w| w.span.start);
    }
    Ok((fps, found, audio || !voices.is_empty()))
}

// MARK: Commands

/// `blade text [range] [--all]`: the text on screen as it changes. Each
/// time shows the lines that were not there before, or every line with
/// `--all`.
pub fn text(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let (fps, shown) = shown(engine, req, a.str("range"))?;
    let all = a.bool("all");
    let mut before: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    let mut frames = Vec::new();
    for s in &shown {
        let new: Vec<&String> = s
            .lines
            .text
            .iter()
            .filter(|l| all || !before.contains(l.as_str()))
            .collect();
        before = s.lines.text.iter().map(String::as_str).collect();
        let Some((first, rest)) = new.split_first() else {
            continue;
        };
        let at = format_time(s.span.start, fps);
        out.push(format!("{at}  {first}"));
        for line in rest {
            out.push(format!("{:width$}  {line}", "", width = at.len()));
        }
        frames.push(json!({ "range": format_range(s.span, fps), "lines": s.lines.text }));
    }
    let text = if out.is_empty() {
        "no text on screen".to_string()
    } else {
        out.join("\n")
    };
    Ok(json!({ "text": text, "frames": frames }))
}

/// Spoken words grouped into lines: one per sentence, split at cuts.
fn lines_of(said: &[Said]) -> Vec<(Span, String)> {
    let mut lines: Vec<(Span, String, (usize, usize))> = Vec::new();
    for w in said {
        match lines.last_mut() {
            Some((span, text, sentence))
                if *sentence == w.sentence && w.span.start - span.end <= 1 =>
            {
                *span = Span::new(span.start, w.span.end);
                text.push(' ');
                text.push_str(&w.text);
            }
            _ => lines.push((w.span, w.text.clone(), w.sentence)),
        }
    }
    lines.into_iter().map(|(span, text, _)| (span, text)).collect()
}

/// `blade transcript [range]`: what is said, a line per sentence.
pub fn transcript(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let (fps, said, audio) = said(engine, req, a.str("range"))?;
    let lines = lines_of(&said);
    let text = if !audio {
        "no audio in this range".to_string()
    } else if lines.is_empty() {
        "no speech found".to_string()
    } else {
        lines
            .iter()
            .map(|(span, text)| format!("{}  {text}", format_range(*span, fps)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let json_lines: Vec<Value> = lines
        .iter()
        .map(|(span, text)| json!({ "range": format_range(*span, fps), "text": text }))
        .collect();
    Ok(json!({ "text": text, "lines": json_lines }))
}

/// `blade find <words>... [--in shown|said] [--ranges]`: every stretch
/// where the words are on screen or said, with the line they are in.
pub fn find(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let asked = a.words("words").join(" ");
    let query = words(&asked);
    if query.is_empty() {
        return Err(Error::BadArgs("find what? Give some words".into()));
    }
    let only = a.str("in");
    if let Some(other) = only.filter(|w| !matches!(*w, "shown" | "said")) {
        return Err(Error::BadArgs(format!("--in takes shown or said, not `{other}`")));
    }
    let range = a.str("range");
    let mut hits: Vec<(Span, &str, String)> = Vec::new();
    let mut fps = None;

    if only != Some("said") {
        let (rate, shown) = shown(engine, req, range)?;
        fps = Some(rate);
        for s in &shown {
            let Some((line, _)) = s
                .lines
                .text
                .iter()
                .zip(&s.lines.words)
                .find(|(_, w)| !find_words(w, &query).is_empty())
            else {
                continue;
            };
            match hits.last_mut() {
                Some((span, "shown", _)) if span.end == s.span.start => {
                    *span = Span::new(span.start, s.span.end);
                }
                _ => hits.push((s.span, "shown", line.clone())),
            }
        }
    }
    if only != Some("shown") {
        let (rate, said, _) = said(engine, req, range)?;
        fps = Some(rate);
        // One entry per word Blade cut the spoken words into.
        let mut tokens = Vec::new();
        let mut owner = Vec::new();
        for (i, w) in said.iter().enumerate() {
            for token in words(&w.text) {
                tokens.push(token);
                owner.push(i);
            }
        }
        // Each sentence's words, joined once however many hits it has.
        let mut sentences: HashMap<(usize, usize), String> = HashMap::new();
        for found in find_words(&tokens, &query) {
            let first = &said[owner[found.start]];
            let last = &said[owner[found.end - 1]];
            let sentence = sentences
                .entry(first.sentence)
                .or_insert_with(|| {
                    said.iter()
                        .filter(|w| w.sentence == first.sentence)
                        .map(|w| w.text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .clone();
            hits.push((Span::new(first.span.start, last.span.end), "said", sentence));
        }
    }

    let fps = fps.expect("one of the two ran");
    hits.sort_by_key(|(span, _, _)| span.start);
    let ranges: Vec<String> = hits.iter().map(|(s, _, _)| format_range(*s, fps)).collect();
    let text = if a.bool("ranges") {
        ranges.join(" ")
    } else if hits.is_empty() {
        format!("\"{asked}\" is not on screen or said")
    } else {
        let mut lines = vec![format!(
            "{} {} for \"{asked}\"",
            hits.len(),
            if hits.len() == 1 { "place" } else { "places" }
        )];
        for ((_, how, line), range) in hits.iter().zip(&ranges) {
            lines.push(format!("{range}  {how:<5}  {line}"));
        }
        lines.join("\n")
    };
    let found: Vec<Value> = hits
        .iter()
        .zip(&ranges)
        .map(|((s, how, line), range)| {
            json!({ "range": range, "start": s.start, "end": s.end, "in": how, "line": line })
        })
        .collect();
    Ok(json!({ "text": text, "found": found, "ranges": ranges.join(" ") }))
}
