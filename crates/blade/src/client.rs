//! The CLI side of the socket: connect, start the engine if needed, send one
//! request, read one answer.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::Stdio;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use blade_core::model::Author;
use blade_core::protocol::{
    ClientHello, ClientInfo, EngineHello, EngineInfo, PROTOCOL, Request, Response,
};
use serde_json::{Value, json};

use crate::cli::{Cli, Command};
use crate::paths;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct Connection {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    pub engine: EngineInfo,
}

impl Connection {
    pub fn request(&mut self, request: &Request) -> Result<Response> {
        write_line(&mut self.writer, request)?;
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            bail!("the engine closed the connection");
        }
        Ok(serde_json::from_str(&line)?)
    }
}

/// Connects to the running engine, without starting one.
pub fn connect_existing() -> Result<Connection> {
    let stream = UnixStream::connect(paths::socket())?;
    handshake(stream)
}

/// Connects to the engine, starting it if it is not running, and replacing
/// it if it is an older version, or the same version from an older build.
pub fn connect() -> Result<Connection> {
    let connection = match connect_existing() {
        Ok(connection) => connection,
        Err(_) => {
            start_engine()?;
            wait_for_engine()?
        }
    };
    let info = &connection.engine;
    let rebuilt = info.engine == VERSION && paths::built() > info.built;
    if is_newer(VERSION, &info.engine) || rebuilt {
        return replace(connection);
    }
    Ok(connection)
}

/// Replaces a running engine of any other version with this build's, as
/// after `blade update --rollback`. Does nothing when none is running.
pub fn match_engine() -> Result<()> {
    if let Ok(connection) = connect_existing() {
        if connection.engine.engine == VERSION {
            connect()?;
        } else {
            replace(connection)?;
        }
    }
    Ok(())
}

/// Asks `old` to quit and starts this build's engine in its place.
fn replace(mut old: Connection) -> Result<Connection> {
    // The new engine opens the same projects, so the agent's next command
    // finds them where it left them.
    let open: Vec<String> = old
        .request(&request(0, "projects", Value::Null))
        .ok()
        .and_then(|r| r.result)
        .and_then(|r| r.get("open").cloned())
        .and_then(|o| o.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.get("path")?.as_str().map(String::from))
        .collect();
    let _ = old.request(&request(0, "quit", Value::Null));
    wait_for_exit()?;
    start_engine()?;
    let mut fresh = wait_for_engine()?;
    for path in open {
        let _ = fresh.request(&request(0, "open", json!({ "paths": [path] })));
    }
    Ok(fresh)
}

/// Sends the parsed command and returns the engine's answer. If the engine
/// dies mid-request, retries once with the same op_id, which the engine uses
/// to avoid applying an edit twice.
pub fn send(cli: &Cli) -> Result<Response> {
    let value = serde_json::to_value(&cli.command)?;
    let cmd = value["cmd"]
        .as_str()
        .ok_or_else(|| anyhow!("command has no name"))?
        .to_string();
    let mut args = value.get("args").cloned().unwrap_or(Value::Null);
    if let Command::Apply { file } = &cli.command {
        args = json!({ "ops": read_batch(file.as_deref())? });
    }

    let mut req = request(1, &cmd, args);
    req.project = cli.project.clone();
    req.agent = Some(cli.agent.clone());
    req.if_rev = cli.if_rev;
    req.dry_run = cli.dry_run;
    req.op_id = Some(op_id());

    match connect()?.request(&req) {
        Ok(response) => Ok(response),
        Err(_) => connect()?.request(&req),
    }
}

pub(crate) fn request(id: u64, cmd: &str, args: Value) -> Request {
    Request {
        id,
        cmd: cmd.into(),
        project: None,
        by: Author::Agent,
        agent: None,
        op_id: None,
        if_rev: None,
        dry_run: false,
        args,
    }
}

fn handshake(stream: UnixStream) -> Result<Connection> {
    // No read timeout: exports with --wait and `wait` can take minutes.
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let hello = ClientHello {
        hello: ClientInfo {
            client: "cli".into(),
            version: VERSION.into(),
            protocol: PROTOCOL,
        },
    };
    write_line(&mut writer, &hello)?;
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        bail!("the engine closed the connection during hello; it speaks another protocol version");
    }
    let hello: EngineHello = serde_json::from_str(&line).context("bad hello from the engine")?;
    Ok(Connection {
        reader,
        writer,
        engine: hello.hello,
    })
}

fn start_engine() -> Result<()> {
    let exe = std::env::current_exe().context("cannot find the blade binary")?;
    std::process::Command::new(exe)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own process group, so Ctrl-C in the agent's shell does not stop it.
        .process_group(0)
        .spawn()
        .context("could not start the engine")?;
    Ok(())
}

fn wait_for_engine() -> Result<Connection> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match connect_existing() {
            Ok(connection) => return Ok(connection),
            Err(_) if Instant::now() < deadline => sleep(Duration::from_millis(15)),
            Err(error) => {
                return Err(error.context(format!(
                    "engine_unavailable: no engine at {} after 3 s. See ~/Library/Logs/Blade/engine.log",
                    paths::socket().display()
                )));
            }
        }
    }
}

fn wait_for_exit() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if UnixStream::connect(paths::socket()).is_err() {
            return Ok(());
        }
        sleep(Duration::from_millis(20));
    }
    bail!("the old engine did not quit within 5 s")
}

fn write_line(writer: &mut UnixStream, value: &impl serde::Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    Ok(())
}

fn read_batch(file: Option<&std::path::Path>) -> Result<Value> {
    let mut text = String::new();
    match file {
        Some(path) => {
            text = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?
        }
        None => {
            std::io::stdin().read_to_string(&mut text)?;
        }
    }
    let ops: Value = serde_json::from_str(&text).context("the batch is not valid JSON")?;
    if !ops.is_array() {
        bail!(
            "a batch is a JSON list of edits, like [{{\"op\": \"delete\", \"ranges\": [\"0:00..0:02\"]}}]"
        );
    }
    Ok(ops)
}

/// Random enough to tell requests apart within one project's journal.
fn op_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}", nanos as u64, std::process::id())
}

/// Whether version `a` is newer than `b`, comparing dotted numbers.
pub(crate) fn is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| {
        v.split('.')
            .map(|n| n.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    parse(a) > parse(b)
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }
}
