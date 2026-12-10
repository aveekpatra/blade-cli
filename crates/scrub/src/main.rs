//! `scrub`: the CLI an agent calls, and with `scrub serve`, the engine.

mod cli;
mod client;
mod engine;
mod output;
mod paths;
mod skill;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};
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
            skill::run(*action)?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Serve => {
            engine::serve()?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Version => {
            println!("scrub   {VERSION}");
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
        _ => {}
    }

    cli.command.absolutize();
    let response = client::send(&cli)?;
    let cmd = serde_json::to_value(&cli.command)?["cmd"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(output::print(&cmd, cli.json, &response))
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
        .map(|path| std::env::split_paths(&path).any(|dir| dir.join("scrub").is_file()))
        .unwrap_or(false);
    report(
        on_path,
        if on_path {
            "scrub is on PATH".into()
        } else {
            format!(
                "scrub is not on PATH. Link it: ln -s <path to scrub> {}",
                paths::cli_link().display()
            )
        },
    );

    match skill::installed() {
        skill::Installed::Current => report(
            true,
            format!("skill installed at {}", paths::skill_file().display()),
        ),
        skill::Installed::Outdated => report(
            false,
            "skill is from another version. Run: scrub skill install".into(),
        ),
        skill::Installed::Missing => report(
            false,
            "skill not installed. Run: scrub skill install".into(),
        ),
    }

    let app = std::path::Path::new("/Applications/Scrub.app").exists();
    report(
        true,
        if app {
            "Scrub.app in /Applications".into()
        } else {
            "Scrub.app not installed (optional)".into()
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
