//! `blade serve`: the engine. Owns every open project, applies edits one at a
//! time per project, runs media jobs, and pushes state to subscribers.
//! See docs/spec/02-architecture.md and docs/spec/08-protocol.md.

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
/// The binary's file time when the engine started; read once, because the
/// file may be replaced by a newer build while the engine runs.
static BUILT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

use blade_core::model::Project;
use blade_core::protocol::{ClientHello, EngineHello, EngineInfo, PROTOCOL, Request, Response};
use blade_core::{Error, Result};
use blade_media::MediaBackend;
use serde::Serialize;
use serde_json::{Value, json};

use crate::client::VERSION;
use crate::paths;
use crate::project::OpenProject;

/// Most parsed results kept in memory: a few per source of the projects open.
const MEMO_ENTRIES: usize = 64;

/// The engine quits after this long with no clients and no running export.
const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

pub type Shared = Arc<Mutex<OpenProject>>;

/// Folders the engine writes to. Tests point them at a temp dir.
#[derive(Clone, Debug)]
pub struct Dirs {
    pub projects: PathBuf,
    pub cache: PathBuf,
}

impl Default for Dirs {
    fn default() -> Dirs {
        Dirs {
            projects: paths::projects_dir(),
            cache: paths::cache_dir(),
        }
    }
}

/// A client that asked for events.
struct Subscriber {
    project: String,
    outbox: Arc<Outbox>,
}

/// Most events waiting for one subscriber. A client this far behind is
/// stuck, and is dropped.
const MOST_QUEUED: usize = 10_000;
/// A subscriber that takes longer than this to read one event is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Events waiting to be written to one subscriber. Its own thread writes
/// them, so a client that reads slowly never holds up the engine or the
/// project. A newer event with the same key, like the state of the same
/// project, replaces one still waiting: a client that falls behind skips
/// straight to the newest state.
#[derive(Default)]
pub struct Outbox {
    queue: Mutex<Queue>,
    ready: Condvar,
}

#[derive(Default)]
struct Queue {
    events: VecDeque<(Option<String>, Arc<Vec<u8>>)>,
    closed: bool,
}

impl Outbox {
    /// Queues one encoded line. False once the subscriber is gone.
    fn push(&self, key: Option<&str>, line: &Arc<Vec<u8>>) -> bool {
        let mut queue = self.queue.lock().unwrap();
        if queue.closed {
            return false;
        }
        if let Some(key) = key {
            queue.events.retain(|(k, _)| k.as_deref() != Some(key));
        }
        if queue.events.len() >= MOST_QUEUED {
            queue.closed = true;
            self.ready.notify_all();
            return false;
        }
        queue.events.push_back((key.map(String::from), line.clone()));
        self.ready.notify_one();
        true
    }

    pub fn close(&self) {
        self.queue.lock().unwrap().closed = true;
        self.ready.notify_all();
    }

    /// The next line to write, waiting for one. None once closed.
    fn next(&self) -> Option<Arc<Vec<u8>>> {
        let mut queue = self.queue.lock().unwrap();
        loop {
            if queue.closed {
                return None;
            }
            if let Some((_, line)) = queue.events.pop_front() {
                return Some(line);
            }
            queue = self.ready.wait(queue).unwrap();
        }
    }
}

/// One open project, with what requests look it up by, readable without
/// locking the project.
struct Entry {
    shared: Shared,
    path: PathBuf,
    name: Arc<RwLock<String>>,
}

impl Entry {
    fn name(&self) -> String {
        self.name.read().unwrap().clone()
    }
}

/// What a state event carries, written straight to JSON from the project.
#[derive(Serialize)]
struct StateEvent<'a> {
    event: &'static str,
    project: &'a str,
    state: StateBody<'a>,
}

#[derive(Serialize)]
struct StateBody<'a> {
    #[serde(flatten)]
    project: &'a Project,
    filmstrips: serde_json::Map<String, Value>,
    path: String,
    lock: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<Value>,
    /// Zooms and transitions worked out on the timeline, for the app.
    #[serde(skip_serializing_if = "blade_core::effects::Scene::is_empty")]
    scene: blade_core::effects::Scene,
}

/// Events that only matter as their newest copy, keyed so a newer one
/// replaces an older one still queued.
fn event_key(event: &Value) -> Option<String> {
    let kind = event["event"].as_str()?;
    let project = event["project"].as_str().unwrap_or("");
    match kind {
        "state" | "lock" | "activity" => Some(format!("{kind}:{project}")),
        "job" => Some(format!("job:{}", event["job"].as_str().unwrap_or(""))),
        _ => None,
    }
}

fn encode_line(value: &impl Serialize) -> Arc<Vec<u8>> {
    let mut line = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    line.push(b'\n');
    Arc::new(line)
}

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    Running,
    Done(String),
    Failed(String),
    Cancelled,
}

/// An export or an analysis running on its own thread.
pub struct Job {
    pub id: String,
    pub kind: String,
    pub project: String,
    pub detail: String,
    pub progress: Mutex<f32>,
    pub state: Mutex<JobState>,
    pub cancel: AtomicBool,
    finished: Condvar,
}

impl Job {
    pub fn new(id: String, kind: &str, project: &str, detail: String) -> Job {
        Job {
            id,
            kind: kind.into(),
            project: project.into(),
            detail,
            progress: Mutex::new(0.0),
            state: Mutex::new(JobState::Running),
            cancel: AtomicBool::new(false),
            finished: Condvar::new(),
        }
    }

    pub fn finish(&self, state: JobState) {
        *self.state.lock().unwrap() = state;
        self.finished.notify_all();
    }

    /// Blocks until the job is no longer running.
    pub fn wait(&self) -> JobState {
        let mut state = self.state.lock().unwrap();
        while *state == JobState::Running {
            state = self.finished.wait(state).unwrap();
        }
        state.clone()
    }

    pub fn is_running(&self) -> bool {
        *self.state.lock().unwrap() == JobState::Running
    }
}

pub struct Engine {
    pub media: Arc<dyn MediaBackend>,
    pub dirs: Dirs,
    projects: Mutex<Vec<Entry>>,
    subscribers: Mutex<Vec<Subscriber>>,
    pub jobs: Mutex<Vec<Arc<Job>>>,
    next_job: AtomicU32,
    /// Filmstrip descriptions by source fingerprint hash, sent with state.
    pub filmstrips: Mutex<HashMap<String, Value>>,
    /// Results read from the cache folder, parsed, kept in memory. See `remembered`.
    memo: Mutex<HashMap<String, Arc<dyn Any + Send + Sync>>>,
    pub started: Instant,
    pub clients: AtomicUsize,
    last_active: Mutex<Instant>,
}

impl Engine {
    pub fn new(media: Arc<dyn MediaBackend>, dirs: Dirs) -> Engine {
        Engine {
            media,
            dirs,
            projects: Mutex::new(Vec::new()),
            subscribers: Mutex::new(Vec::new()),
            jobs: Mutex::new(Vec::new()),
            next_job: AtomicU32::new(1),
            filmstrips: Mutex::new(HashMap::new()),
            memo: Mutex::new(HashMap::new()),
            started: Instant::now(),
            clients: AtomicUsize::new(0),
            last_active: Mutex::new(Instant::now()),
        }
    }

    /// A parsed result kept under `key`, if it is there and of type `T`.
    /// Text, speech and motion results are read from disk and parsed once,
    /// not on every request.
    pub fn remembered<T: Any + Send + Sync>(&self, key: &str) -> Option<Arc<T>> {
        let found = self.memo.lock().unwrap().get(key).cloned()?;
        found.downcast::<T>().ok()
    }

    /// Keeps a parsed result. Past `MEMO_ENTRIES` the oldest go, roughly:
    /// everything is dropped and read again when next asked for.
    pub fn remember<T: Any + Send + Sync>(&self, key: &str, value: Arc<T>) {
        let mut memo = self.memo.lock().unwrap();
        if memo.len() >= MEMO_ENTRIES && !memo.contains_key(key) {
            memo.clear();
        }
        memo.insert(key.to_string(), value);
    }

    pub fn touch(&self) {
        *self.last_active.lock().unwrap() = Instant::now();
    }

    pub fn open_projects(&self) -> Vec<Shared> {
        self.projects
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.shared.clone())
            .collect()
    }

    /// Names of the open projects, without locking any of them.
    pub fn project_names(&self) -> Vec<String> {
        self.projects.lock().unwrap().iter().map(Entry::name).collect()
    }

    /// The name of an open project, without locking it.
    pub fn name_of(&self, shared: &Shared) -> String {
        let found = self
            .projects
            .lock()
            .unwrap()
            .iter()
            .find(|e| Arc::ptr_eq(&e.shared, shared))
            .map(Entry::name);
        found.unwrap_or_else(|| shared.lock().unwrap().name().to_string())
    }

    /// The open project at `path`, if any.
    fn open_at(&self, path: &Path) -> Option<Shared> {
        self.projects
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.path == path)
            .map(|e| e.shared.clone())
    }

    /// The project a request is for. See "Conventions" in docs/spec/05-cli.md.
    /// Looks projects up without locking them, so a busy project never holds
    /// up requests for another.
    pub fn pick(self: &Arc<Self>, name: Option<&str>) -> Result<Shared> {
        let Some(name) = name else {
            let open = self.projects.lock().unwrap();
            return match open.len() {
                1 => Ok(open[0].shared.clone()),
                0 => Err(Error::coded(
                    "no_project",
                    "no project is open. Run: blade open <files or project>",
                )),
                _ => {
                    let names: Vec<String> = open.iter().map(Entry::name).collect();
                    Err(Error::coded(
                        "ambiguous_project",
                        format!(
                            "{} projects are open: {}. Pass -p <name>.",
                            names.len(),
                            names.join(", ")
                        ),
                    ))
                }
            };
        };
        let wanted = self.project_path(name);
        let found = self
            .projects
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.path == wanted || *e.name.read().unwrap() == name)
            .map(|e| e.shared.clone());
        match found {
            Some(shared) => Ok(shared),
            None => self.open(&wanted),
        }
    }

    /// A name means a folder in the projects dir; anything with a slash or a
    /// .blade ending is a path.
    pub fn project_path(&self, name: &str) -> PathBuf {
        if name.contains('/') || name.ends_with(".blade") {
            std::path::absolute(name).unwrap_or_else(|_| PathBuf::from(name))
        } else {
            self.dirs.projects.join(format!("{name}.blade"))
        }
    }

    /// Opens a project folder, or returns it if it is already open.
    pub fn open(self: &Arc<Self>, path: &Path) -> Result<Shared> {
        if let Some(shared) = self.open_at(path) {
            return Ok(shared);
        }
        Ok(self.open_checked(path)?.0)
    }

    /// Opens a project and checks its source files, relinking any that
    /// moved. Returns what it relinked, one line each.
    pub fn open_checked(self: &Arc<Self>, path: &Path) -> Result<(Shared, Vec<String>)> {
        if let Some(shared) = self.open_at(path) {
            return Ok((shared, Vec::new()));
        }
        let project = OpenProject::open(path)?;
        let shared = self.register(project);
        let relinked = crate::sources::refresh(self, &shared, true);
        if !relinked.is_empty() {
            crate::media_ops::start_filmstrips(self, &shared);
        }
        Ok((shared, relinked))
    }

    pub fn register(self: &Arc<Self>, project: OpenProject) -> Shared {
        let recovered = project.recovered.clone();
        let name = project.name().to_string();
        let path = project.path.display().to_string();
        let entry_path = project.path.clone();
        let label = project.label.clone();
        let shared = Arc::new(Mutex::new(project));
        self.projects.lock().unwrap().push(Entry {
            shared: shared.clone(),
            path: entry_path,
            name: label,
        });
        self.emit(
            &name,
            json!({"event": "opened", "project": name, "path": path}),
        );
        if let Some(what) = recovered {
            self.emit(
                &name,
                json!({"event": "recovered", "project": name, "detail": what}),
            );
        }
        self.emit_state(&shared.lock().unwrap());
        crate::media_ops::start_filmstrips(self, &shared);
        shared
    }

    pub fn close(&self, shared: &Shared) -> Result<String> {
        let mut p = shared.lock().unwrap();
        p.snapshot()?;
        p.release();
        let name = p.name().to_string();
        drop(p);
        self.projects
            .lock()
            .unwrap()
            .retain(|e| !Arc::ptr_eq(&e.shared, shared));
        self.emit(&name, json!({"event": "closed", "project": name}));
        Ok(name)
    }

    /// Starts sending events for `project` (or `*` for all) to a client.
    /// Returns its outbox, which the connection closes when the client goes.
    pub fn subscribe(&self, project: &str, writer: Arc<Mutex<UnixStream>>) -> Arc<Outbox> {
        let outbox = Arc::new(Outbox::default());
        let out = outbox.clone();
        if let Ok(stream) = writer.lock() {
            let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
        }
        thread::spawn(move || {
            while let Some(line) = out.next() {
                if writer.lock().unwrap().write_all(&line).is_err() {
                    out.close();
                }
            }
        });
        self.subscribers.lock().unwrap().push(Subscriber {
            project: project.into(),
            outbox: outbox.clone(),
        });
        outbox
    }

    /// Whether anyone listens to this project's events.
    fn heard(&self, project: &str) -> bool {
        self.subscribers
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.project == "*" || s.project == project)
    }

    /// Sends an event to everyone subscribed to this project or to `*`.
    /// Encodes it once and only queues it, so this never waits on a client.
    pub fn emit(&self, project: &str, event: Value) {
        if !self.heard(project) {
            return;
        }
        self.send(project, event_key(&event).as_deref(), &encode_line(&event));
    }

    fn send(&self, project: &str, key: Option<&str>, line: &Arc<Vec<u8>>) {
        self.subscribers.lock().unwrap().retain(|s| {
            if s.project == "*" || s.project == project {
                s.outbox.push(key, line)
            } else {
                true
            }
        });
    }

    /// The whole project, plus filmstrips, to every subscriber. See 08-protocol.md.
    pub fn emit_state(&self, p: &OpenProject) {
        let name = p.name();
        if !self.heard(name) {
            return;
        }
        let strips = self.filmstrips.lock().unwrap();
        let mut filmstrips = serde_json::Map::new();
        for source in &p.project().sources {
            if let Some(strip) = strips.get(&source.fingerprint.hash) {
                filmstrips.insert(source.id.clone(), strip.clone());
            }
        }
        drop(strips);
        // Who made the last change, so the app can show what an agent did.
        let last = p.log.last().map(|last| {
            json!({
                "rev": last.rev,
                "by": last.by,
                "agent": last.agent,
                "summary": last.summary,
                "at": last.at,
            })
        });
        let event = StateEvent {
            event: "state",
            project: name,
            state: StateBody {
                project: p.project(),
                filmstrips,
                path: p.path.display().to_string(),
                lock: p.lock_json(),
                last,
                scene: blade_core::effects::scene(p.project()),
            },
        };
        let key = format!("state:{name}");
        self.send(name, Some(&key), &encode_line(&event));
    }

    pub fn new_job(&self, kind: &str, project: &str, detail: String) -> Arc<Job> {
        let id = format!("j{}", self.next_job.fetch_add(1, Ordering::SeqCst));
        let job = Arc::new(Job::new(id, kind, project, detail));
        let mut jobs = self.jobs.lock().unwrap();
        forget_old_jobs(&mut jobs);
        jobs.push(job.clone());
        job
    }

    /// The running job of this kind for `detail`, or a new one. The bool is
    /// true when the job is new and the caller must run it. Atomic, so two
    /// requests never do the same work twice.
    pub fn job_or_start(&self, kind: &str, project: &str, detail: &str) -> (Arc<Job>, bool) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(job) = jobs
            .iter()
            .find(|j| j.kind == kind && j.detail == detail && j.is_running())
        {
            return (job.clone(), false);
        }
        let id = format!("j{}", self.next_job.fetch_add(1, Ordering::SeqCst));
        let job = Arc::new(Job::new(id, kind, project, detail.to_string()));
        forget_old_jobs(&mut jobs);
        jobs.push(job.clone());
        (job, true)
    }

    /// Sends an event to every subscriber of all projects, which is how the
    /// app listens. Returns how many got it.
    pub fn emit_to_apps(&self, event: &Value) -> usize {
        let line = encode_line(event);
        let mut reached = 0;
        self.subscribers.lock().unwrap().retain(|s| {
            if s.project != "*" {
                return true;
            }
            let alive = s.outbox.push(None, &line);
            reached += usize::from(alive);
            alive
        });
        reached
    }

    /// Tells the app who holds the timeline now.
    pub fn emit_lock(&self, p: &OpenProject) {
        let name = p.name().to_string();
        self.emit(
            &name,
            json!({"event": "lock", "project": name, "lock": p.lock_json()}),
        );
    }

    pub fn emit_job(&self, job: &Job) {
        let state = job.state.lock().unwrap().clone();
        let (status, detail) = match state {
            JobState::Running => ("running", String::new()),
            JobState::Done(d) => ("done", d),
            JobState::Failed(d) => ("failed", d),
            JobState::Cancelled => ("cancelled", String::new()),
        };
        self.emit(
            &job.project,
            json!({"event": "job", "project": job.project, "job": job.id, "kind": job.kind,
                   "progress": *job.progress.lock().unwrap(), "status": status, "detail": detail}),
        );
    }

    /// Snapshots every open project. Called before the engine quits.
    pub fn shutdown(&self) {
        for shared in self.open_projects() {
            let _ = shared.lock().unwrap().snapshot();
        }
    }

    fn busy(&self) -> bool {
        self.jobs
            .lock()
            .unwrap()
            .iter()
            .any(|j| j.kind == "export" && j.is_running())
    }
}

/// Finished jobs kept for `blade jobs`; older ones are forgotten.
const FINISHED_JOBS: usize = 50;

fn forget_old_jobs(jobs: &mut Vec<Arc<Job>>) {
    let finished = jobs.iter().filter(|j| !j.is_running()).count();
    let mut extra = finished.saturating_sub(FINISHED_JOBS);
    jobs.retain(|j| {
        if extra > 0 && !j.is_running() {
            extra -= 1;
            return false;
        }
        true
    });
}

pub fn serve() -> anyhow::Result<()> {
    BUILT.get_or_init(paths::built);
    let socket = paths::socket();
    if let Some(dir) = socket.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::create_dir_all(paths::logs_dir())?;

    // Only one engine at a time. The kernel drops the lock if we die.
    let lock = File::create(paths::engine_lock())?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            log("another engine holds the lock; exiting");
            return Ok(());
        }
        Err(TryLockError::Error(error)) => return Err(error).context("could not lock the engine"),
    }

    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)
        .with_context(|| format!("could not bind {}", socket.display()))?;
    log(&format!(
        "engine {VERSION} listening on {}",
        socket.display()
    ));

    let engine = Arc::new(Engine::new(
        Arc::from(blade_media::backend()),
        Dirs::default(),
    ));
    spawn_idle_watch(engine.clone());

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let engine = engine.clone();
                thread::spawn(move || {
                    if let Err(error) = connection(stream, engine) {
                        log(&format!("connection ended: {error}"));
                    }
                });
            }
            Err(error) => log(&format!("accept failed: {error}")),
        }
    }
    drop(lock);
    Ok(())
}

/// Counts a client for as long as it is connected.
struct ClientGuard<'a>(&'a Engine);

impl Drop for ClientGuard<'_> {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::SeqCst);
        self.0.touch();
    }
}

fn connection(stream: UnixStream, engine: Arc<Engine>) -> anyhow::Result<()> {
    let engine = &engine;
    engine.clients.fetch_add(1, Ordering::SeqCst);
    let _guard = ClientGuard(engine.as_ref());
    engine.touch();

    let mut reader = BufReader::new(stream.try_clone()?);
    // Responses and events share the stream, so writes take a lock.
    let writer = Arc::new(Mutex::new(stream));
    let mut line = String::new();
    // Event queues this client opened; closed when it goes.
    let outboxes = Outboxes::default();

    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let hello: ClientHello = serde_json::from_str(&line).context("first line was not a hello")?;
    if hello.hello.protocol != PROTOCOL {
        log(&format!(
            "closing {} {}: protocol {}",
            hello.hello.client, hello.hello.version, hello.hello.protocol
        ));
        return Ok(());
    }
    let info = EngineInfo {
        engine: VERSION.into(),
        protocol: PROTOCOL,
        pid: std::process::id(),
        built: *BUILT.get_or_init(paths::built),
    };
    write_line(&writer, &serde_json::to_value(EngineHello { hello: info })?)?;

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        engine.touch();
        let request = match serde_json::from_str::<Request>(&line) {
            Ok(request) => request,
            Err(error) => {
                let response =
                    Response::error(0, "bad_args", format!("not a request: {error}"), None);
                write_line(&writer, &serde_json::to_value(response)?)?;
                continue;
            }
        };

        if request.cmd == "subscribe" {
            let project = request.project.clone().unwrap_or_else(|| "*".into());
            write_line(
                &writer,
                &serde_json::to_value(Response::ok(request.id, json!({"subscribed": project})))?,
            )?;
            let outbox = engine.subscribe(&project, writer.clone());
            outboxes.0.lock().unwrap().push(outbox);
            // A new subscriber gets the current state of every matching project.
            for shared in engine.open_projects() {
                let p = shared.lock().unwrap();
                if project == "*" || p.name() == project {
                    engine.emit_state(&p);
                }
            }
            continue;
        }

        let response = crate::commands::handle(engine, &request);
        write_line(&writer, &serde_json::to_value(response)?)?;
        if request.cmd == "quit" {
            log("quit requested");
            engine.shutdown();
            let _ = fs::remove_file(paths::socket());
            std::process::exit(0);
        }
    }
}

/// Closes a connection's event queues when it ends, so their writer
/// threads stop and the engine stops queuing for a client that is gone.
#[derive(Default)]
struct Outboxes(Mutex<Vec<Arc<Outbox>>>);

impl Drop for Outboxes {
    fn drop(&mut self) {
        for outbox in self.0.lock().unwrap().iter() {
            outbox.close();
        }
    }
}

fn spawn_idle_watch(engine: Arc<Engine>) {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(60));
            let idle = engine.last_active.lock().unwrap().elapsed();
            if engine.clients.load(Ordering::SeqCst) == 0 && idle > IDLE_LIMIT && !engine.busy() {
                log("idle for 30 minutes; quitting");
                engine.shutdown();
                let _ = fs::remove_file(paths::socket());
                std::process::exit(0);
            }
        }
    });
}

fn write_line(writer: &Mutex<UnixStream>, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.lock().unwrap().write_all(&line)
}

/// Appends one line to ~/Library/Logs/Blade/engine.log.
pub fn log(message: &str) {
    let path = paths::logs_dir().join("engine.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{secs} [{}] {message}", std::process::id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Arc<Vec<u8>> {
        Arc::new(text.as_bytes().to_vec())
    }

    #[test]
    fn a_newer_state_replaces_a_queued_one() {
        let outbox = Outbox::default();
        assert!(outbox.push(Some("state:trip"), &line("state 1")));
        assert!(outbox.push(None, &line("opened")));
        assert!(outbox.push(Some("state:trip"), &line("state 2")));
        assert!(outbox.push(Some("state:other"), &line("other 1")));
        assert_eq!(outbox.next().unwrap().as_slice(), b"opened");
        assert_eq!(outbox.next().unwrap().as_slice(), b"state 2");
        assert_eq!(outbox.next().unwrap().as_slice(), b"other 1");
        outbox.close();
        assert!(outbox.next().is_none());
        assert!(!outbox.push(None, &line("late")), "a closed queue takes nothing");
    }

    #[test]
    fn events_are_keyed_by_project_or_job() {
        let key = |v: Value| event_key(&v);
        assert_eq!(key(json!({"event": "state", "project": "a"})).as_deref(), Some("state:a"));
        assert_eq!(key(json!({"event": "job", "project": "a", "job": "j3"})).as_deref(), Some("job:j3"));
        assert_eq!(key(json!({"event": "opened", "project": "a"})), None);
    }
}
