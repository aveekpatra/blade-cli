//! `scrub skill`: the agent guide, built into the binary so it always matches
//! the installed version. See docs/spec/10-skill.md.

use std::fs;

use anyhow::Result;

use crate::cli::SkillAction;
use crate::client::VERSION;
use crate::paths;

pub const GUIDE: &str = include_str!("../../../skill/GUIDE.md");
pub const SKILL: &str = include_str!("../../../skill/SKILL.md");

pub fn run(action: Option<SkillAction>) -> Result<()> {
    match action {
        None => {
            println!(
                "[scrub:skill] scrub guide v{VERSION} ({})",
                std::env::consts::OS
            );
            println!();
            println!("{}", GUIDE.trim_end());
            println!();
            println!("[scrub:skill] end of guide");
        }
        Some(SkillAction::Install) => {
            let path = paths::skill_file();
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            fs::write(&path, SKILL)?;
            println!("installed {}", path.display());
        }
        Some(SkillAction::Uninstall) => {
            let path = paths::skill_file();
            match fs::remove_file(&path) {
                Ok(()) => println!("removed {}", path.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("not installed"),
                Err(e) => return Err(e.into()),
            }
            if let Some(dir) = path.parent() {
                let _ = fs::remove_dir(dir);
            }
        }
    }
    Ok(())
}

/// Whether the installed SKILL.md matches this build's.
pub enum Installed {
    Current,
    Outdated,
    Missing,
}

pub fn installed() -> Installed {
    match fs::read_to_string(paths::skill_file()) {
        Ok(text) if text == SKILL => Installed::Current,
        Ok(_) => Installed::Outdated,
        Err(_) => Installed::Missing,
    }
}
