//! `scrub serve`: the engine. In M0 it answers hello, status, version, ping,
//! projects, subscribe and quit, and `not_implemented` for every other command.
//! See docs/spec/02-architecture.md.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use scrub_core::protocol::{ClientHello, EngineHello, EngineInfo, PROTOCOL, Request, Response};
use serde_json::json;

use crate::client::VERSION;
use crate::paths;

/// The engine quits after this long with no clients.
const IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

struct State {
    started: Instant,
    clients: AtomicUsize,
    last_active: Mutex<Instant>,
}

impl State {
    fn touch(&self) {
        *self.last_active.lock().unwrap() = Instant::now();
    }
}

pub fn serve() -> Result<()> {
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

    let state = Arc::new(State {
        started: Instant::now(),
        clients: AtomicUsize::new(0),
        last_active: Mutex::new(Instant::now()),
    });
    spawn_idle_watch(state.clone());

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let state = state.clone();
                thread::spawn(move || {
                    if let Err(error) = handle(stream, &state) {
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
struct ClientGuard<'a>(&'a State);

impl Drop for ClientGuard<'_> {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::SeqCst);
        self.0.touch();
    }
}

fn handle(stream: UnixStream, state: &State) -> Result<()> {
    state.clients.fetch_add(1, Ordering::SeqCst);
    let _guard = ClientGuard(state);
    state.touch();

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;
    let mut line = String::new();

    if reader.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let hello: ClientHello = serde_json::from_str(&line).context("first line was not a hello")?;
    if hello.hello.protocol != PROTOCOL {
        log(&format!(
            "closing {} {}: protocol {} is not {PROTOCOL}",
            hello.hello.client, hello.hello.version, hello.hello.protocol
        ));
        return Ok(());
    }
    let info = EngineInfo {
        engine: VERSION.into(),
        protocol: PROTOCOL,
        pid: std::process::id(),
    };
    write_line(&mut writer, &EngineHello { hello: info })?;

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        state.touch();
        let (response, quit) = match serde_json::from_str::<Request>(&line) {
            Ok(request) => (dispatch(&request, state), request.cmd == "quit"),
            Err(error) => (
                Response::error(0, "bad_args", format!("not a request: {error}"), None),
                false,
            ),
        };
        write_line(&mut writer, &response)?;
        if quit {
            log("quit requested");
            let _ = fs::remove_file(paths::socket());
            std::process::exit(0);
        }
    }
}

fn dispatch(request: &Request, state: &State) -> Response {
    let id = request.id;
    match request.cmd.as_str() {
        "status" => Response::ok(
            id,
            json!({
                "engine": VERSION,
                "pid": std::process::id(),
                "uptime_seconds": state.started.elapsed().as_secs(),
                "clients": state.clients.load(Ordering::SeqCst),
                "project": null,
            }),
        ),
        "version" => Response::ok(id, json!({ "engine": VERSION })),
        "ping" | "quit" => Response::ok(id, json!({})),
        "projects" => Response::ok(id, json!({ "open": [], "recent": [] })),
        "subscribe" => Response::ok(
            id,
            json!({ "subscribed": request.project.as_deref().unwrap_or("*") }),
        ),
        other => Response::error(
            id,
            "not_implemented",
            format!("`{other}` is in the spec but not built yet"),
            Some("see docs/spec/11-roadmap.md".into()),
        ),
    }
}

fn spawn_idle_watch(state: Arc<State>) {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(60));
            let idle = state.last_active.lock().unwrap().elapsed();
            if state.clients.load(Ordering::SeqCst) == 0 && idle > IDLE_LIMIT {
                log("idle for 30 minutes; quitting");
                let _ = fs::remove_file(paths::socket());
                std::process::exit(0);
            }
        }
    });
}

fn write_line(writer: &mut UnixStream, value: &impl serde::Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    Ok(())
}

/// Appends one line to ~/Library/Logs/Scrub/engine.log.
fn log(message: &str) {
    let path = paths::logs_dir().join("engine.log");
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{secs} [{}] {message}", std::process::id());
    }
}
