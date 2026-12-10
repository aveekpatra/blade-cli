//! Text on screen and speech, through the `blade-see` helper next to the
//! `blade` binary. The helper is Swift because `SpeechAnalyzer` has no
//! Objective-C API; Vision runs there too so one process loads both. It
//! prints JSON lines; see helper/blade-see.swift.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::{MediaError, Result, ScreenText, Sentence};

pub fn read_text(
    path: &Path,
    times: &[f64],
    progress: &dyn Fn(f32) -> bool,
) -> Result<Vec<ScreenText>> {
    if times.is_empty() {
        return Ok(Vec::new());
    }
    let mut args = vec!["text".to_string(), path.display().to_string()];
    args.extend(times.iter().map(|t| format!("{t:.3}")));
    run(path, &args, progress)
}

pub fn transcribe(path: &Path, progress: &dyn Fn(f32) -> bool) -> Result<Vec<Sentence>> {
    let args = ["transcribe".to_string(), path.display().to_string()];
    run(path, &args, progress)
}

/// Runs the helper and collects every result line it prints.
fn run<T: serde::de::DeserializeOwned>(
    path: &Path,
    args: &[String],
    progress: &dyn Fn(f32) -> bool,
) -> Result<Vec<T>> {
    if !path.exists() {
        return Err(MediaError::Offline(path.into()));
    }
    let helper = helper()?;
    let mut child = Command::new(&helper)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| MediaError::Media(format!("could not start {}: {e}", helper.display())))?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let mut found = Vec::new();
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(share) = value.get("progress").and_then(Value::as_f64) {
            if !progress(share as f32) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(MediaError::Cancelled);
            }
            continue;
        }
        if value.get("done").is_some() {
            continue;
        }
        if let Ok(item) = serde_json::from_value(value) {
            found.push(item);
        }
    }
    let mut errors = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut errors);
    }
    let status = child
        .wait()
        .map_err(|e| MediaError::Media(format!("blade-see: {e}")))?;
    if status.success() {
        Ok(found)
    } else {
        Err(MediaError::Media(match errors.trim() {
            "" => "blade-see failed".to_string(),
            text => text.to_string(),
        }))
    }
}

/// `BLADE_SEE`, or `blade-see` next to this binary, links resolved.
fn helper() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("BLADE_SEE") {
        return Ok(path.into());
    }
    // Resolve links: the CLI usually runs as ~/.local/bin/blade, a link to
    // the real binary, and the helper sits next to the real one.
    let next = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("blade-see")));
    match next {
        Some(path) if path.exists() => Ok(path),
        _ => Err(MediaError::Media(
            "blade-see is missing next to the blade binary. Build it with `make cli`".into(),
        )),
    }
}
