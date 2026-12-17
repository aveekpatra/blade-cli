//! Commands that touch media: add, frame, sheet, export, marker --frames, and
//! the filmstrip jobs that run after an import. The project lock is held only
//! to read the timeline; decoding and encoding run without it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Instant;

use blade_core::edit::Op;
use blade_core::model::{MarkerStatus, Project, Size, Source, SourceStatus};
use blade_core::protocol::Request;
use blade_core::time::{Frame, Span, format_time, parse_delta, parse_time};
use blade_core::{Error, Fps, Result};
use blade_media::{
    Codec, Container, DrawnFrame, ExportEffects, ExportPiece, ExportPlan, FrameRequest, MediaError, Quality, SheetRequest,
    SheetTile, VoicePiece, frames_for,
};
use serde_json::{Value, json};

use crate::commands::{Args, SourceTime, range, source, time};
use crate::engine::{Engine, JobState, Shared, log};
use crate::project::{fingerprint, now_ms};

/// Tiles per contact sheet image. More than this becomes several images.
const SHEET_MAX: usize = 48;

/// The part of a line's gain `points` (timeline seconds) from `a` to `b`,
/// with a point at each end, moved `offset` seconds earlier.
fn gain_between(points: &[(f64, f32)], a: f64, b: f64, offset: f64) -> Vec<(f64, f32)> {
    let at = |t: f64| -> f32 {
        let i = points.partition_point(|p| p.0 <= t);
        match (i.checked_sub(1).and_then(|j| points.get(j)), points.get(i)) {
            (Some(p), Some(q)) if q.0 > p.0 => p.1 + (q.1 - p.1) * ((t - p.0) / (q.0 - p.0)) as f32,
            (Some(p), _) => p.1,
            (None, Some(q)) => q.1,
            (None, None) => 1.0,
        }
    };
    let mut out = vec![(a - offset, at(a))];
    out.extend(points.iter().filter(|p| p.0 > a && p.0 < b).map(|&(t, g)| (t - offset, g)));
    out.push((b - offset, at(b)));
    out
}

pub fn media_error(error: MediaError) -> Error {
    match error {
        MediaError::Offline(path) => Error::coded(
            "source_offline",
            format!("file not found: {}", path.display()),
        ),
        MediaError::NotImplemented(what) => {
            Error::coded("not_implemented", format!("{what} is not implemented yet"))
        }
        MediaError::Cancelled => Error::coded("cancelled", "cancelled"),
        MediaError::Media(message) => Error::coded("media_error", message),
    }
}

/// Seconds after the source's first frame for a frame at the project rate.
fn seconds(frame: Frame, fps: Fps) -> f64 {
    frame as f64 * fps.den as f64 / fps.num as f64
}

/// The source frame under a timeline frame: (source, frame in it, clip id).
fn footage_at(p: &Project, t: Frame) -> Result<(&Source, Frame, String)> {
    let (i, offset) = p.timeline.locate(t).ok_or_else(|| {
        Error::OutOfRange(format!("{} is past the last frame", format_time(t, p.fps)))
    })?;
    let clip = &p.timeline.clips[i];
    Ok((
        source(p, &clip.source)?,
        clip.source_at(offset),
        clip.id.clone(),
    ))
}

pub fn check_online(s: &Source) -> Result<PathBuf> {
    let path = PathBuf::from(&s.path);
    if path.exists() {
        Ok(path)
    } else {
        Err(Error::coded(
            "source_offline",
            format!(
                "{} is missing. Fix it: blade relink {} <new path>",
                s.path, s.id
            ),
        ))
    }
}

// MARK: add

pub fn add(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let files: Vec<PathBuf> = a.list("files").into_iter().map(PathBuf::from).collect();
    add_files(engine, req, &shared, &files, a.str("at"), a.bool("bin"))
}

/// Imports files and, unless `bin`, inserts them in order at `at` or the end.
pub fn add_files(
    engine: &Arc<Engine>,
    req: &Request,
    shared: &Shared,
    files: &[PathBuf],
    at: Option<&str>,
    bin: bool,
) -> Result<Value> {
    if files.is_empty() {
        return Err(Error::BadArgs(
            "add what? Give one or more media files".into(),
        ));
    }
    // Probe without the project lock: it touches the disk.
    let mut probed = Vec::new();
    for path in files {
        if !path.is_file() {
            return Err(Error::NotFound(format!("no file at {}", path.display())));
        }
        let probe = engine.media.probe(path).map_err(media_error)?;
        if probe.video.is_none() && probe.audio.is_none() {
            return Err(Error::BadArgs(format!(
                "{} has no video or audio",
                path.display()
            )));
        }
        probed.push((path.clone(), probe, fingerprint(path)?));
    }

    let mut lines = Vec::new();
    {
        let mut p = shared.lock().unwrap();
        // The first video sets the frame rate and size of a project made without them.
        if p.project().auto_format
            && p.project().sources.is_empty()
            && let Some(video) = probed.iter().find_map(|(_, probe, _)| probe.video.clone())
        {
            let size = Size {
                width: video.width.max(2) & !1,
                height: video.height.max(2) & !1,
            };
            let op = Op::Conform {
                fps: Fps::nearest_standard(video.rate),
                size,
            };
            let change = p.commit(op, req.by, req.agent.clone(), None)?;
            lines.push(format!("rev {}  {}", change.rev, change.summary));
        }

        let fps = p.project().fps;
        let mut ids = Vec::new();
        for (path, probe, print) in &probed {
            let id = format!("s{}", p.project().ids.source + 1);
            let source = Source {
                id: id.clone(),
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path: path.display().to_string(),
                fingerprint: print.clone(),
                frames: frames_for(probe.duration, fps),
                video: probe.video.clone(),
                audio: probe.audio.clone(),
                status: SourceStatus::Ok,
            };
            let change = p.commit(Op::AddSource { source }, req.by, req.agent.clone(), None)?;
            lines.push(format!("rev {}  {}", change.rev, change.summary));
            ids.push(id);
        }

        if !bin {
            let mut cursor = match at {
                Some(t) => time(p.project(), t)?,
                None => p.project().timeline.len(),
            };
            let mut inserts = Vec::new();
            for id in &ids {
                let frames = p.project().source(id).map(|s| s.frames).unwrap_or(0);
                if frames > 0 {
                    inserts.push(Op::Insert {
                        source: id.clone(),
                        range: Span::new(0, frames),
                        at: cursor,
                    });
                    cursor += frames;
                }
            }
            if !inserts.is_empty() {
                let op = if inserts.len() == 1 {
                    inserts.remove(0)
                } else {
                    Op::Batch { ops: inserts }
                };
                let change = p.commit(op, req.by, req.agent.clone(), req.op_id.clone())?;
                lines.push(format!(
                    "rev {}  {}  length {}",
                    change.rev,
                    change.summary,
                    format_time(change.after, fps)
                ));
            }
        }
        engine.emit_state(&p);
    }
    start_filmstrips(engine, shared);
    Ok(json!({ "text": lines.join("\n") }))
}

// MARK: Filmstrips

/// Loads cached filmstrips for a project's sources and starts jobs for the rest.
pub fn start_filmstrips(engine: &Arc<Engine>, shared: &Shared) {
    let (name, sources) = {
        let p = shared.lock().unwrap();
        (p.name().to_string(), p.project().sources.clone())
    };
    crate::see::warm(
        engine,
        &name,
        sources
            .iter()
            .map(|s| crate::see::Warm {
                path: PathBuf::from(&s.path),
                key: s.fingerprint.hash.clone(),
                video: s.video.is_some(),
                audio: s.audio.is_some(),
            })
            .collect(),
    );
    let dir = engine.dirs.cache.join("filmstrips");
    for s in sources.into_iter().filter(|s| s.video.is_some()) {
        let key = s.fingerprint.hash.clone();
        if engine.filmstrips.lock().unwrap().contains_key(&key) {
            continue;
        }
        let meta = dir.join(format!("{key}.json"));
        if let Some(found) = fs::read(&meta)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        {
            engine.filmstrips.lock().unwrap().insert(key, found);
            continue;
        }
        let running = engine
            .jobs
            .lock()
            .unwrap()
            .iter()
            .any(|j| j.kind == "filmstrip" && j.detail == key && j.is_running());
        if running || !Path::new(&s.path).exists() {
            continue;
        }
        let job = engine.new_job("filmstrip", &name, key.clone());
        // Weak, so a job never keeps a closed project (and its lock) alive.
        let (engine, project, dir) = (engine.clone(), Arc::downgrade(shared), dir.clone());
        thread::spawn(move || {
            let _ = fs::create_dir_all(&dir);
            let image = dir.join(format!("{key}.jpg"));
            match engine.media.filmstrip(Path::new(&s.path), &image) {
                Ok(strip) => {
                    let value = json!({
                        "path": image.display().to_string(),
                        "interval": strip.interval,
                        "tile_width": strip.tile_width,
                        "tile_height": strip.tile_height,
                        "cols": strip.cols,
                        "count": strip.count,
                    });
                    let _ = fs::write(&meta, serde_json::to_vec(&value).unwrap_or_default());
                    engine.filmstrips.lock().unwrap().insert(key, value);
                    job.finish(JobState::Done(String::new()));
                    if let Some(shared) = project.upgrade() {
                        engine.emit_state(&shared.lock().unwrap());
                    }
                }
                Err(error) => {
                    log(&format!("filmstrip for {} failed: {error}", s.path));
                    job.finish(JobState::Failed(error.to_string()));
                }
            }
            engine.emit_job(&job);
        });
    }
}

// MARK: frame and sheet

/// `blade frame <time> --effects`: the frame with its zooms, transitions,
/// look and subtitles drawn on, as the export will draw it.
fn drawn_frame(engine: &Arc<Engine>, req: &Request, a: &Args, width: u32) -> Result<Value> {
    if a.str("source").is_some() {
        return Err(Error::BadArgs("--effects draws timeline frames; leave out --source".into()));
    }
    let shared = engine.pick(req.project.as_deref())?;
    let (request, label) = {
        let p = shared.lock().unwrap();
        let project = p.project();
        let t = time(project, a.need("time")?)?;
        let (s, k, clip) = footage_at(project, t)?;
        let whole = Span::new(0, project.timeline.len());
        let effects = export_effects(project, whole)?.unwrap_or(ExportEffects {
            scene: blade_core::effects::Scene::default(),
            offset: 0,
            fps: project.fps.as_f64(),
            held: Vec::new(),
        });
        let out = match a.str("out") {
            Some(o) => PathBuf::from(o),
            None => engine.dirs.cache.join("frames").join(format!(
                "drawn-{}-r{}-f{t}-{width}.jpg",
                p.name(),
                project.rev
            )),
        };
        let request = DrawnFrame {
            path: check_online(s)?,
            seconds: seconds(k, project.fps),
            frame: t,
            effects,
            size: (project.size.width, project.size.height),
            width,
            out,
        };
        (request, format!("{} f{t} {clip}", format_time(t, project.fps)))
    };
    if let Some(dir) = request.out.parent() {
        fs::create_dir_all(dir)?;
    }
    engine.media.drawn_frame(&request).map_err(media_error)?;
    let path = request.out.display().to_string();
    Ok(json!({ "path": path, "label": label, "text": path }))
}

pub fn frame(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let width = a.u64("width").unwrap_or(960).clamp(16, 8192) as u32;
    let shared = engine.pick(req.project.as_deref())?;
    if a.bool("effects") {
        return drawn_frame(engine, req, a, width);
    }
    let (path, frame, fps, hash, label) = {
        let p = shared.lock().unwrap();
        let project = p.project();
        let text = a.need("time")?;
        if let Some(key) = a.str("source") {
            let s = source(project, key)?;
            let k = parse_time(text, project.fps, &SourceTime(s.frames))?
                .min(s.frames - 1)
                .max(0);
            (
                check_online(s)?,
                k,
                project.fps,
                s.fingerprint.hash.clone(),
                format!("{} f{k}", s.id),
            )
        } else {
            let t = time(project, text)?;
            let (s, k, clip) = footage_at(project, t)?;
            (
                check_online(s)?,
                k,
                project.fps,
                s.fingerprint.hash.clone(),
                format!("{} f{t} {clip}", format_time(t, project.fps)),
            )
        }
    };
    let cached = engine.dirs.cache.join("frames").join(format!(
        "{hash}-{}_{}-{frame}-{width}.jpg",
        fps.num, fps.den
    ));
    let out = a.str("out").map(PathBuf::from).unwrap_or(cached);
    if a.str("out").is_none() && out.exists() {
        return Ok(
            json!({ "path": out.display().to_string(), "cached": true, "label": label, "text": out.display().to_string() }),
        );
    }
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir)?;
    }
    let request = FrameRequest {
        path,
        seconds: seconds(frame, fps),
        width,
        out: out.clone(),
    };
    engine.media.frames(&[request]).map_err(media_error)?;
    Ok(
        json!({ "path": out.display().to_string(), "label": label, "text": out.display().to_string() }),
    )
}

pub fn sheet(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let cols = a.u64("cols").unwrap_or(4).clamp(1, 12) as u32;
    let width = a.u64("width").unwrap_or(1600).clamp(200, 8192) as u32;
    let targets = a.words("target");
    let target = match targets.as_slice() {
        [] => return Err(Error::BadArgs("missing `target`".into())),
        [one] => one.clone(),
        many => many.join(" "),
    };
    // Measuring changes locks the project itself, so it runs first.
    let scenes = if a.bool("scenes") {
        let (_, span, found) = crate::motion::scene_times(engine, req, Some(&target), None)?;
        let mut frames: Vec<Frame> = std::iter::once(span.start)
            .chain(found.into_iter().map(|(t, _)| t))
            .collect();
        frames.dedup();
        Some(frames)
    } else {
        None
    };
    let shared = engine.pick(req.project.as_deref())?;
    let p = shared.lock().unwrap();
    let project = p.project();
    let fps = project.fps;
    let len = project.timeline.len();

    let frames: Vec<Frame> = if let Some(frames) = scenes {
        frames
    } else if targets.len() > 1 {
        targets
            .iter()
            .map(|t| time(project, t))
            .collect::<Result<Vec<_>>>()?
    } else if let Some(n) = a.u64("around") {
        let t = time(project, &target)?;
        let n = n as Frame;
        ((t - n).max(0)..=(t + n).min(len - 1)).collect()
    } else {
        let r = range(project, &target)?;
        if let Some(every) = a.str("every") {
            let step = parse_delta(every, fps)?.max(1) as usize;
            (r.start..r.end).step_by(step).collect()
        } else {
            let count = a.u64("count").unwrap_or(12).max(1) as Frame;
            let mut picked: Vec<Frame> =
                (0..count).map(|i| r.start + i * r.len() / count).collect();
            picked.dedup();
            picked
        }
    };
    if frames.is_empty() {
        return Err(Error::OutOfRange(format!(
            "`{target}` has no frames on the timeline"
        )));
    }

    // Open notes are placed once, not once per tile.
    let open: Vec<(Span, &str)> = project
        .markers
        .iter()
        .filter(|m| m.status == MarkerStatus::Open)
        .filter_map(|m| Some((project.place(m).span()?, m.id.as_str())))
        .collect();
    let mut online: HashMap<&str, PathBuf> = HashMap::new();
    let mut tiles = Vec::new();
    for &t in &frames {
        let (s, k, clip) = footage_at(project, t)?;
        let tag = open
            .iter()
            .find(|(span, _)| span.contains(t))
            .map(|(_, id)| id.to_string());
        let path = match online.get(s.id.as_str()) {
            Some(path) => path.clone(),
            None => {
                let path = check_online(s)?;
                online.insert(&s.id, path.clone());
                path
            }
        };
        tiles.push(SheetTile {
            path,
            seconds: seconds(k, fps),
            label: format!("{}  f{t}  {clip}", format_time(t, fps)),
            tag,
        });
    }
    let aspect = (project.size.width, project.size.height);
    let key = format!(
        "{}-{}-{}",
        project.name,
        project.rev,
        // The frames, not the arguments: `--scenes` can pick other frames
        // for the same arguments when detection changes.
        simple_hash(&format!("{frames:?}{cols}{width}"))
    );
    drop(p);

    let chunks: Vec<&[SheetTile]> = tiles.chunks(SHEET_MAX).collect();
    let mut outs = Vec::new();
    for (i, chunk) in chunks.iter().enumerate() {
        let out = match a.str("out") {
            Some(path) if chunks.len() == 1 => PathBuf::from(path),
            Some(path) => numbered(Path::new(path), i + 1),
            None => engine
                .dirs
                .cache
                .join("sheets")
                .join(format!("{key}-{}.jpg", i + 1)),
        };
        if a.str("out").is_some() || !out.exists() {
            if let Some(dir) = out.parent() {
                fs::create_dir_all(dir)?;
            }
            let request = SheetRequest {
                tiles: chunk.to_vec(),
                cols,
                width,
                aspect,
                out: out.clone(),
            };
            engine.media.sheet(&request).map_err(media_error)?;
        }
        outs.push(out.display().to_string());
    }
    Ok(json!({ "paths": outs, "frames": frames, "text": outs.join("\n") }))
}

/// `a.jpg` with n = 2 gives `a-2.jpg`.
fn numbered(path: &Path, n: usize) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "jpg".into());
    path.with_file_name(format!("{stem}-{n}.{ext}"))
}

fn simple_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in text.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// `blade marker <id> [--frames]`.
pub fn marker(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let shared = engine.pick(req.project.as_deref())?;
    let id = a.need("id")?.to_string();
    let (text, span, marker) = {
        let p = shared.lock().unwrap();
        let project = p.project();
        let m = project
            .marker(&id)
            .ok_or_else(|| Error::NotFound(format!("no marker `{id}`")))?;
        (
            crate::render::marker(project, m),
            project.place(m).span(),
            serde_json::to_value(m).unwrap(),
        )
    };
    if !a.bool("frames") {
        return Ok(json!({ "marker": marker, "text": text }));
    }
    let Some(span) = span else {
        return Ok(
            json!({ "marker": marker, "text": format!("{text}\n(no frames: its footage is not on the timeline)") }),
        );
    };
    let pictures = if span.len() > 1 {
        sheet(engine, req, &Args(&json!({ "target": id, "count": 12 })))?
    } else {
        frame(
            engine,
            req,
            &Args(&json!({ "time": format!("f{}", span.start) })),
        )?
    };
    Ok(
        json!({ "marker": marker, "text": format!("{text}\n{}", pictures["text"].as_str().unwrap_or("")) }),
    )
}

// MARK: export

pub fn export(engine: &Arc<Engine>, req: &Request, a: &Args) -> Result<Value> {
    let file = PathBuf::from(a.need("file")?);
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let container = match ext.as_str() {
        "mp4" => Container::Mp4,
        "mov" => Container::Mov,
        "m4v" => Container::M4v,
        _ => return Err(Error::BadArgs("export to a .mp4, .mov or .m4v file".into())),
    };
    if file.exists() && !a.bool("force") {
        return Err(Error::BadArgs(format!(
            "{} exists. Pass --force to replace it",
            file.display()
        )));
    }
    if engine
        .jobs
        .lock()
        .unwrap()
        .iter()
        .any(|j| j.kind == "export" && j.is_running())
    {
        return Err(Error::coded(
            "busy",
            "an export is already running. See: blade jobs",
        ));
    }
    let shared = engine.pick(req.project.as_deref())?;

    let (plan, name, why) = {
        let p = shared.lock().unwrap();
        let project = p.project();
        let fps = project.fps;
        let within = match a.str("range") {
            Some(r) => range(project, r)?,
            None => Span::new(0, project.timeline.len()),
        };
        let mut pieces = Vec::new();
        let mut used = Vec::new();
        for (start, clip) in project.timeline.placed() {
            let from = within.start.max(start);
            let to = within.end.min(start + clip.len());
            if from >= to {
                continue;
            }
            let s = source(project, &clip.source)?;
            // The source frames under from..to. At another speed the piece
            // is stretched to its length on the timeline.
            let src_end = if to == start + clip.len() {
                clip.src_out
            } else {
                clip.source_at(to - start)
            };
            pieces.push(ExportPiece {
                path: check_online(s)?,
                start: seconds(clip.source_at(from - start), fps),
                end: seconds(src_end, fps),
                muted: clip.muted,
                duration: seconds(to - from, fps),
            });
            used.push(s.clone());
        }
        if pieces.is_empty() {
            return Err(Error::OutOfRange(
                "nothing to export: the timeline is empty".into(),
            ));
        }
        let size = match a.str("size") {
            Some(s) => s.parse::<Size>()?,
            None => project.size,
        };
        // Audio lines under the range, cut to it: one piece per time a
        // looping line plays its file, each with its levels.
        let mut voices = Vec::new();
        if !a.bool("no_audio") {
            let offset = seconds(within.start, fps);
            for v in &project.voices {
                let Some((span, points)) = project.voice_gain(v) else {
                    continue;
                };
                if v.is_empty() {
                    continue;
                }
                let path = check_online(source(project, &v.source)?)?;
                let mut start = span.start;
                while start < span.end {
                    let end = (start + v.len()).min(span.end);
                    let (from, to) = (start.max(within.start), end.min(within.end));
                    if from < to {
                        voices.push(VoicePiece {
                            path: path.clone(),
                            start: seconds(v.src_in + from - start, fps),
                            end: seconds(v.src_in + to - start, fps),
                            at: seconds(from, fps) - offset,
                            gain: if v.is_plain() {
                                Vec::new()
                            } else {
                                gain_between(&points, seconds(from, fps), seconds(to, fps), offset)
                            },
                        });
                    }
                    start = end;
                }
            }
            voices.sort_by(|x, y| x.at.total_cmp(&y.at));
        }
        let scaled = pieces.iter().any(ExportPiece::is_scaled);
        let effects = export_effects(project, within)?;
        let (codec, why) = pick_codec(
            a.str("codec").unwrap_or("auto"),
            &used,
            size,
            scaled,
            !voices.is_empty(),
            effects.is_some(),
        )?;
        let quality = match a.str("quality").unwrap_or("high") {
            "small" => Quality::Small,
            "medium" => Quality::Medium,
            _ => Quality::High,
        };
        let partial = PathBuf::from(format!("{}.partial", file.display()));
        let plan = ExportPlan {
            pieces,
            voices,
            codec,
            quality,
            width: size.width,
            height: size.height,
            audio: !a.bool("no_audio"),
            container,
            out: partial,
            effects,
        };
        (plan, p.name().to_string(), why)
    };

    let job = engine.new_job("export", &name, file.display().to_string());
    let started = json!({ "job": job.id, "status": "started", "file": file.display().to_string(),
                          "partial": plan.out.display().to_string(), "codec": format!("{:?}", plan.codec), "at": now_ms() });
    let _ = shared.lock().unwrap().record_export(&started);

    let codec = format!("{:?}", plan.codec).to_lowercase();
    {
        let (engine, job, shared, file) =
            (engine.clone(), job.clone(), shared.clone(), file.clone());
        thread::spawn(move || {
            let clock = Instant::now();
            let last_emit = std::sync::Mutex::new(Instant::now());
            let result = engine.media.export(&plan, &|progress| {
                *job.progress.lock().unwrap() = progress;
                let mut last = last_emit.lock().unwrap();
                if last.elapsed().as_millis() > 250 {
                    *last = Instant::now();
                    engine.emit_job(&job);
                }
                !job.cancel.load(Ordering::SeqCst)
            });
            let outcome = match result.and_then(|_| {
                fs::rename(&plan.out, &file).map_err(|e| MediaError::Media(e.to_string()))
            }) {
                Ok(()) => {
                    let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
                    let codec = format!("{:?}", plan.codec).to_lowercase();
                    JobState::Done(format!(
                        "exported {} ({codec}, {:.1} MB) in {:.1}s",
                        file.display(),
                        size as f64 / 1e6,
                        clock.elapsed().as_secs_f64()
                    ))
                }
                Err(MediaError::Cancelled) => {
                    let _ = fs::remove_file(&plan.out);
                    JobState::Cancelled
                }
                Err(error) => {
                    let _ = fs::remove_file(&plan.out);
                    JobState::Failed(error.to_string())
                }
            };
            let status = match &outcome {
                JobState::Done(_) => "done",
                JobState::Cancelled => "cancelled",
                _ => "failed",
            };
            let _ = shared
                .lock()
                .unwrap()
                .record_export(&json!({ "job": job.id, "status": status, "at": now_ms() }));
            *job.progress.lock().unwrap() = 1.0;
            job.finish(outcome);
            engine.emit_job(&job);
        });
    }

    if a.bool("wait") {
        return match job.wait() {
            JobState::Done(text) => Ok(
                json!({ "job": job.id, "file": file.display().to_string(), "text": format!("{text}\n{why}") }),
            ),
            JobState::Cancelled => Err(Error::coded(
                "cancelled",
                format!("export {} was cancelled", job.id),
            )),
            JobState::Failed(why) => Err(Error::coded("media_error", why)),
            JobState::Running => unreachable!("wait returns once the job stops"),
        };
    }
    Ok(
        json!({ "job": job.id, "text": format!("export {} started ({codec}). {why}\nFollow it: blade jobs", job.id) }),
    )
}

/// `auto` copies samples when every clip allows it. Returns the codec and why.
/// The zooms, transitions and look the export draws over `within`, with
/// the frames its dissolves hold. None when there is nothing to draw.
fn export_effects(project: &blade_core::model::Project, within: Span) -> Result<Option<ExportEffects>> {
    let scene = blade_core::effects::scene(project);
    if scene.is_empty() {
        return Ok(None);
    }
    let fps = project.fps;
    let mut held = Vec::new();
    for blend in &scene.blends {
        if blend.end < within.start || blend.start >= within.end {
            continue;
        }
        let Some((i, offset)) = project.timeline.locate(blend.frame) else {
            continue;
        };
        let clip = &project.timeline.clips[i];
        let s = source(project, &clip.source)?;
        held.push((blend.frame, check_online(s)?, seconds(clip.source_at(offset), fps)));
    }
    Ok(Some(ExportEffects {
        scene,
        offset: within.start,
        fps: fps.as_f64(),
        held,
    }))
}

fn pick_codec(
    asked: &str,
    sources: &[Source],
    size: Size,
    scaled: bool,
    voices: bool,
    effects: bool,
) -> Result<(Codec, String)> {
    let mismatch = if scaled {
        Some("some clips play at another speed".to_string())
    } else if effects {
        Some("zooms, transitions, a look or subtitles are drawn".to_string())
    } else if voices {
        Some("voice lines are mixed in".to_string())
    } else {
        copy_blocker(sources, size)
    };
    match (asked, &mismatch) {
        ("copy", Some(why)) => Err(Error::BadArgs(format!(
            "cannot copy: {why}. Use --codec h264"
        ))),
        ("copy", None) | ("auto", None) => {
            Ok((Codec::Copy, "Copied samples, no re-encode.".into()))
        }
        ("auto", Some(why)) => Ok((Codec::H264, format!("Re-encoded to H.264: {why}."))),
        ("h264", _) => Ok((Codec::H264, "Re-encoded to H.264.".into())),
        ("hevc", _) => Ok((Codec::Hevc, "Re-encoded to HEVC.".into())),
        ("prores", _) => Ok((Codec::ProRes, "Re-encoded to ProRes.".into())),
        (other, _) => Err(Error::BadArgs(format!(
            "unknown codec `{other}`. Use auto, copy, h264, hevc or prores"
        ))),
    }
}

/// Why the clips cannot be copied into one file, if they cannot.
fn copy_blocker(sources: &[Source], size: Size) -> Option<String> {
    let first = sources.first()?;
    let video = first.video.as_ref();
    if let Some(v) = video
        && (v.width != size.width || v.height != size.height)
    {
        return Some(format!(
            "the output size {size} differs from the footage ({}x{})",
            v.width, v.height
        ));
    }
    for s in &sources[1..] {
        match (video, s.video.as_ref()) {
            (Some(a), Some(b)) if a.codec != b.codec => {
                return Some(format!(
                    "{} is {} and {} is {}",
                    first.name, a.codec, s.name, b.codec
                ));
            }
            (Some(a), Some(b)) if a.width != b.width || a.height != b.height => {
                return Some(format!("{} and {} differ in size", first.name, s.name));
            }
            (Some(a), Some(b)) if (a.rate - b.rate).abs() > 0.05 => {
                return Some(format!(
                    "{} and {} differ in frame rate",
                    first.name, s.name
                ));
            }
            (Some(_), None) | (None, Some(_)) => return Some("some clips have no video".into()),
            _ => {}
        }
        if first.audio != s.audio {
            return Some(format!(
                "{} and {} have different audio",
                first.name, s.name
            ));
        }
    }
    None
}
