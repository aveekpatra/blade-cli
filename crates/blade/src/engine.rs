//! `blade serve`: the engine. Owns every open project, applies edits one at a
//! time per project, runs media jobs, and pushes state to subscribers.
//! See docs/spec/02-architecture.md and docs/spec/08-protocol.md.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
/// The binary's file time when the engine started; read once, because the
/// file may be replaced by a newer build while the engine runs.
static BUILT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

use blade_core::protocol::{ClientHello, EngineHello, EngineInfo, PROTOCOL, Request, Response};
use blade_core::{Error, Result};
use blade_media::MediaBackend;
use serde_json::{Value, json};

use crate::client::VERSION;
use crate::paths;
use crate::project::OpenProject;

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

/// A client that asked for events. `sink` returns false once the client is gone.
struct Subscriber {
    project: String,
    sink: Box<dyn Fn(&Value) -> bool + Send>,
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
    projects: Mutex<Vec<Shared>>,
    subscribers: Mutex<Vec<Subscriber>>,
    pub jobs: Mutex<Vec<Arc<Job>>>,
    next_job: AtomicU32,
    /// Filmstrip descriptions by source fingerprint hash, sent with state.
    pub filmstrips: Mutex<HashMap<String, Value>>,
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
            started: Instant::now(),
            clients: AtomicUsize::new(0),
            last_active: Mutex::new(Instant::now()),
        }
    }

    pub fn touch(&self) {
        *self.last_active.lock().unwrap() = Instant::now();
    }

    pub fn open_projects(&self) -> Vec<Shared> {
        self.projects.lock().unwrap().clone()
    }

    /// The project a request is for. See "Conventions" in docs/spec/05-cli.md.
    pub fn pick(self: &Arc<Self>, name: Option<&str>) -> Result<Shared> {
        let open = self.open_projects();
        let Some(name) = name else {
            return match open.len() {
                1 => Ok(open[0].clone()),
                0 => Err(Error::coded(
                    "no_project",
                    "no project is open. Run: blade open <files or project>",
                )),
                _ => {
                    let names: Vec<String> = open
                        .iter()
                        .map(|p| p.lock().unwrap().name().to_string())
                        .collect();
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
        for shared in &open {
            let p = shared.lock().unwrap();
            if p.name() == name || p.path == wanted {
                return Ok(shared.clone());
            }
        }
        self.open(&wanted)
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
        for shared in self.open_projects() {
            if shared.lock().unwrap().path == path {
                return Ok(shared);
            }
        }
        Ok(self.open_checked(path)?.0)
    }

    /// Opens a project and checks its source files, relinking any that
    /// moved. Returns what it relinked, one line each.
    pub fn open_checked(self: &Arc<Self>, path: &Path) -> Result<(Shared, Vec<String>)> {
        for shared in self.open_projects() {
            if shared.lock().unwrap().path == path {
                return Ok((shared, Vec::new()));
            }
        }
        let project = OpenProject::open(path)?;
        let shared = self.register(project);
        let relinked = crate::sources::refresh(self, &shared);
        if !relinked.is_empty() {
            crate::media_ops::start_filmstrips(self, &shared);
        }
        Ok((shared, relinked))
    }

    pub fn register(self: &Arc<Self>, project: OpenProject) -> Shared {
        let recovered = project.recovered.clone();
        let name = project.name().to_string();
        let path = project.path.display().to_string();
        let shared = Arc::new(Mutex::new(project));
        self.projects.lock().unwrap().push(shared.clone());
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
            .retain(|s| !Arc::ptr_eq(s, shared));
        self.emit(&name, json!({"event": "closed", "project": name}));
        Ok(name)
    }

    pub fn subscribe(&self, project: &str, sink: Box<dyn Fn(&Value) -> bool + Send>) {
        self.subscribers.lock().unwrap().push(Subscriber {
            project: project.into(),
            sink,
        });
    }

    /// Sends an event to everyone subscribed to this project or to `*`.
    pub fn emit(&self, project: &str, event: Value) {
        self.subscribers.lock().unwrap().retain(|s| {
            if s.project == "*" || s.project == project {
                (s.sink)(&event)
            } else {
                true
            }
        });
    }

    /// The whole project, plus filmstrips, to every subscriber. See 08-protocol.md.
    pub fn emit_state(&self, p: &OpenProject) {
        let mut state = serde_json::to_value(p.project()).unwrap_or(Value::Null);
        let strips = self.filmstrips.lock().unwrap();
        let mut by_source = serde_json::Map::new();
        for source in &p.project().sources {
            if let Some(strip) = strips.get(&source.fingerprint.hash) {
                by_source.insert(source.id.clone(), strip.clone());
            }
        }
        drop(strips);
        state["filmstrips"] = Value::Object(by_source);
        state["path"] = json!(p.path.display().to_string());
        state["lock"] = p.lock_json();
        // Who made the last change, so the app can show what an agent did.
        if let Some(last) = p.log.last() {
            state["last"] = json!({
                "rev": last.rev,
                "by": last.by,
                "agent": last.agent,
                "summary": last.summary,
                "at": last.at,
            });
        }
        let name = p.name().to_string();
        self.emit(
            &name,
            json!({"event": "state", "project": name, "state": state}),
        );
    }

    pub fn new_job(&self, kind: &str, project: &str, detail: String) -> Arc<Job> {
        let id = format!("j{}", self.next_job.fetch_add(1, Ordering::SeqCst));
        let job = Arc::new(Job::new(id, kind, project, detail));
        self.jobs.lock().unwrap().push(job.clone());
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
        jobs.push(job.clone());
        (job, true)
    }

    /// Sends an event to every subscriber of all projects, which is how the
    /// app listens. Returns how many got it.
    pub fn emit_to_apps(&self, event: &Value) -> usize {
        let mut reached = 0;
        self.subscribers.lock().unwrap().retain(|s| {
            if s.project != "*" {
                return true;
            }
            let alive = (s.sink)(event);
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
            let out = writer.clone();
            engine.subscribe(
                &project,
                Box::new(move |event| write_line(&out, event).is_ok()),
            );
            write_line(
                &writer,
                &serde_json::to_value(Response::ok(request.id, json!({"subscribed": project})))?,
            )?;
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
