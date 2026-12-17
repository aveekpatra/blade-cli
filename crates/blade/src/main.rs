//! `blade`: the CLI an agent calls, and with `blade serve`, the engine.

mod cli;
mod client;
mod commands;
mod cuts;
mod effects;
mod engine;
mod media_ops;
mod motion;
mod output;
mod paths;
mod see;
mod project;
mod render;
mod skill;
mod sources;
mod subtitles;
mod update;
mod voice;
#[cfg(test)]
mod tests;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command, ReleaseAction};
use crate::client::VERSION;

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            if format!("{error:#}").contains("engine_unavailable") {
                ExitCode::from(5)
            } else {
                ExitCode::from(1)
            }
        }
    }
}

fn run(mut cli: Cli) -> anyhow::Result<ExitCode> {
    match &cli.command {
        Command::Skill { action } => {
            return skill::run(*action);
        }
        Command::Serve => {
            engine::serve()?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Version => {
            println!("blade   {VERSION}");
            match client::connect_existing() {
                Ok(connection) => println!(
                    "engine  {}  pid {}",
                    connection.engine.engine, connection.engine.pid
                ),
                Err(_) => println!("engine  not running"),
            }
            return Ok(ExitCode::SUCCESS);
        }
        Command::Doctor => return Ok(doctor()),
        Command::Update { check, rollback, download, wait_pid, started, engine } => {
            return update::run(update::Options {
                check: *check,
                rollback: *rollback,
                download: *download,
                wait_pid: *wait_pid,
                started: *started,
                engine: *engine,
                json: cli.json,
            });
        }
        Command::Release { action } => {
            match action {
                ReleaseAction::Keygen { key } => update::keygen(&update::key_path(key.as_deref()))?,
                ReleaseAction::Sign { zip, version, key } => {
                    update::sign(zip, version, &update::key_path(key.as_deref()))?
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }

    cli.command.absolutize();
    let mut response = client::send(&cli)?;
    if matches!(cli.command, Command::App { .. }) && response.ok {
        // A running app that has not reconnected yet, after the engine was
        // replaced, gets a moment to come back before the CLI gives up on it.
        for _ in 0..15 {
            let connected = response.result.as_ref().and_then(|r| r["connected"].as_bool());
            if connected == Some(true) || !app_running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            response = client::send(&cli)?;
        }
        return app(&response);
    }
    Ok(output::print(cli.json, &response))
}

/// After the engine told a running app what to do: launches or activates
/// the app with Launch Services, which may bring an app forward on behalf
/// of the person, where the app itself may not.
fn app(response: &blade_core::protocol::Response) -> anyhow::Result<ExitCode> {
    let result = response.result.clone().unwrap_or_default();
    let connected = result["connected"].as_bool().unwrap_or(false);
    let text = match result["action"].as_str().unwrap_or("front") {
        "quit" if connected => "Blade quit. The engine and the project stay open.",
        "quit" => "Blade was not running.",
        "background" if connected => "Blade is hidden and keeps up in the background.",
        "background" => {
            launch(&["-g", "-j"])?;
            "Blade started hidden. Click its Dock icon to see it."
        }
        _ => {
            launch(&[])?;
            "Blade is in front."
        }
    };
    println!("{text}");
    Ok(ExitCode::SUCCESS)
}

/// Whether a Blade.app process is running.
fn app_running() -> bool {
    std::process::Command::new("pgrep")
        .args(["-x", "Blade"])
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `open` the app this CLI sits in, or else the app by bundle id, or else
/// from where a build of it sits. Opening by bundle id alone would start
/// the installed copy while a development build is running.
fn launch(flags: &[&str]) -> anyhow::Result<()> {
    if let Some(bundle) = paths::own_bundle() {
        let status = std::process::Command::new("open")
            .args(flags)
            .arg(&bundle)
            .status()?;
        anyhow::ensure!(status.success(), "could not open {}", bundle.display());
        return Ok(());
    }
    let by_id = std::process::Command::new("open")
        .args(flags)
        .args(["-b", "com.aveekpatra.blade"])
        .stderr(std::process::Stdio::null())
        .status()?;
    if by_id.success() {
        return Ok(());
    }
    let bundle = paths::app_bundle().ok_or_else(|| {
        anyhow::anyhow!("Blade.app is not installed. Build it with `make app` or put it in /Applications")
    })?;
    let status = std::process::Command::new("open")
        .args(flags)
        .arg(&bundle)
        .status()?;
    anyhow::ensure!(status.success(), "could not open {}", bundle.display());
    Ok(())
}

/// One line per check. Fails if any check fails.
fn doctor() -> ExitCode {
    let mut ok = true;
    let mut report = |pass: bool, line: String| {
        ok &= pass;
        println!("{}  {line}", if pass { "ok  " } else { "fail" });
    };

    match client::connect() {
        Ok(connection) => report(
            true,
            format!(
                "engine {}, pid {}",
                connection.engine.engine, connection.engine.pid
            ),
        ),
        Err(error) => report(false, format!("engine: {error:#}")),
    }

    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| dir.join("blade").is_file()))
        .unwrap_or(false);
    report(
        on_path,
        if on_path {
            "blade is on PATH".into()
        } else {
            format!(
                "blade is not on PATH. Link it: ln -s <path to blade> {}",
                paths::cli_link().display()
            )
        },
    );

    let states = skill::check(&paths::skill_dir());
    let wrong: Vec<String> = states
        .iter()
        .filter(|(_, s)| *s != skill::State::Ok)
        .map(|(name, s)| format!("{name} {s:?}").to_lowercase())
        .collect();
    report(
        wrong.is_empty(),
        if wrong.is_empty() {
            format!(
                "skill at {} matches this build ({} files, SHA-256)",
                paths::skill_dir().display(),
                states.len()
            )
        } else {
            format!("skill: {}. Fix: blade skill sync", wrong.join(", "))
        },
    );

    report(
        true,
        match paths::app_bundle() {
            Some(bundle) => format!("Blade.app at {}", bundle.display()),
            None => "Blade.app not found (optional)".into(),
        },
    );

    report(true, format!("cache at {}", paths::cache_dir().display()));
    report(
        true,
        format!("projects at {}", paths::projects_dir().display()),
    );

    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
