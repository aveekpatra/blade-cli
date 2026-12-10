//! `blade skill`: the agent guide, and the skill for Claude. Both are built
//! into the binary, so they always match the installed version. Installing
//! writes the skill's files and a manifest with each file's SHA-256; `check`
//! compares the files on disk with the ones built in, and `sync` puts back
//! any that are missing, changed or out of date. Blade.app runs `sync` each
//! time it starts. See docs/spec/10-skill.md.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cli::SkillAction;
use crate::client::VERSION;
use crate::paths;

pub const GUIDE: &str = include_str!("../../../skill/GUIDE.md");

/// The skill as installed: each file's path inside the skill folder, and
/// its content. The installer is the same file the README's curl runs.
pub const FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../../../skill/blade/SKILL.md")),
    (
        "references/install.md",
        include_str!("../../../skill/blade/references/install.md"),
    ),
    (
        "references/install-macos.md",
        include_str!("../../../skill/blade/references/install-macos.md"),
    ),
    (
        "agents/openai.yaml",
        include_str!("../../../skill/blade/agents/openai.yaml"),
    ),
    ("scripts/install.sh", include_str!("../../../install.sh")),
];

/// Written next to the skill's files. Records what Blade wrote, so `check`
/// can tell a file someone changed from one an older Blade wrote.
const MANIFEST: &str = ".blade-skill.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    version: String,
    /// Path inside the skill folder -> SHA-256 as hex.
    files: BTreeMap<String, String>,
}

/// How one file on disk compares with the one built in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ok,
    /// Not there.
    Missing,
    /// As an older Blade wrote it.
    Outdated,
    /// Changed since Blade wrote it, or never written by Blade.
    Altered,
}

impl State {
    fn word(self) -> &'static str {
        match self {
            State::Ok => "ok",
            State::Missing => "missing",
            State::Outdated => "outdated",
            State::Altered => "altered",
        }
    }
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Each built-in file's state in `dir`.
pub fn check(dir: &Path) -> Vec<(&'static str, State)> {
    let manifest: Manifest = fs::read(dir.join(MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    FILES
        .iter()
        .map(|(name, content)| {
            let state = match fs::read(dir.join(name)) {
                Err(_) => State::Missing,
                Ok(bytes) => {
                    let actual = sha256(&bytes);
                    if actual == sha256(content.as_bytes()) {
                        State::Ok
                    } else if manifest.files.get(*name) == Some(&actual) {
                        State::Outdated
                    } else {
                        State::Altered
                    }
                }
            };
            (*name, state)
        })
        .collect()
}

/// Writes every built-in file and the manifest, and removes files an older
/// Blade wrote that this one no longer has.
pub fn install(dir: &Path) -> Result<()> {
    let old: Manifest = fs::read(dir.join(MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let mut manifest = Manifest {
        version: VERSION.to_string(),
        files: BTreeMap::new(),
    };
    for (name, content) in FILES {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        // Write then rename, so a reader never sees half a file.
        let partial = path.with_extension("partial");
        fs::write(&partial, content)?;
        fs::rename(&partial, &path)?;
        manifest
            .files
            .insert(name.to_string(), sha256(content.as_bytes()));
    }
    for gone in old.files.keys().filter(|k| !manifest.files.contains_key(*k)) {
        let _ = fs::remove_file(dir.join(gone));
    }
    fs::write(dir.join(MANIFEST), serde_json::to_vec_pretty(&manifest)?)?;
    Ok(())
}

pub fn run(action: Option<SkillAction>) -> Result<std::process::ExitCode> {
    let dir = paths::skill_dir();
    let ok = std::process::ExitCode::SUCCESS;
    match action {
        None => {
            println!(
                "[blade:skill] blade guide v{VERSION} ({})",
                std::env::consts::OS
            );
            println!();
            println!("{}", GUIDE.trim_end());
            println!();
            println!("[blade:skill] end of guide");
        }
        Some(SkillAction::Install) => {
            install(&dir)?;
            println!(
                "installed the blade skill {VERSION} at {} ({} files, SHA-256 in {MANIFEST})",
                dir.display(),
                FILES.len()
            );
        }
        Some(SkillAction::Check) => {
            let states = check(&dir);
            for (name, state) in &states {
                println!("{:<8}  {name}", state.word());
            }
            if states.iter().any(|(_, s)| *s != State::Ok) {
                println!("run `blade skill sync` to put back the built-in files");
                return Ok(std::process::ExitCode::from(1));
            }
            println!("the blade skill {VERSION} at {} matches this build", dir.display());
        }
        Some(SkillAction::Sync { quiet }) => {
            let wrong: Vec<_> = check(&dir)
                .into_iter()
                .filter(|(_, s)| *s != State::Ok)
                .collect();
            if wrong.is_empty() {
                if !quiet {
                    println!("the blade skill {VERSION} is up to date");
                }
            } else {
                install(&dir)?;
                for (name, state) in wrong {
                    println!("replaced {name} ({})", state.word());
                }
            }
        }
        Some(SkillAction::Uninstall) => {
            for (name, _) in FILES {
                let _ = fs::remove_file(dir.join(name));
            }
            let _ = fs::remove_file(dir.join(MANIFEST));
            for sub in ["references", "agents", "scripts", ""] {
                let _ = fs::remove_dir(dir.join(sub));
            }
            println!("removed the blade skill from {}", dir.display());
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("blade-skill-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_skill_says_this_version() {
        let skill = FILES[0].1;
        assert!(
            skill.contains(&format!("version: \"{VERSION}\"")),
            "skill/blade/SKILL.md metadata.version must be {VERSION}"
        );
    }

    #[test]
    fn check_tells_missing_outdated_and_altered_apart() {
        let dir = temp("states");
        assert!(check(&dir).iter().all(|(_, s)| *s == State::Missing));

        install(&dir).unwrap();
        assert!(check(&dir).iter().all(|(_, s)| *s == State::Ok));

        // Someone edits a file.
        fs::write(dir.join("SKILL.md"), "my own notes").unwrap();
        // An older Blade wrote this one: the manifest has its hash.
        let old = "an older guide";
        fs::write(dir.join("references/install.md"), old).unwrap();
        let mut manifest: Manifest =
            serde_json::from_slice(&fs::read(dir.join(MANIFEST)).unwrap()).unwrap();
        manifest
            .files
            .insert("references/install.md".into(), sha256(old.as_bytes()));
        fs::write(dir.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        fs::remove_file(dir.join("agents/openai.yaml")).unwrap();

        let states: BTreeMap<_, _> = check(&dir).into_iter().collect();
        assert_eq!(states["SKILL.md"], State::Altered);
        assert_eq!(states["references/install.md"], State::Outdated);
        assert_eq!(states["agents/openai.yaml"], State::Missing);
        assert_eq!(states["scripts/install.sh"], State::Ok);

        install(&dir).unwrap();
        assert!(check(&dir).iter().all(|(_, s)| *s == State::Ok));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_removes_files_an_older_blade_wrote() {
        let dir = temp("stale");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("old.md"), "gone").unwrap();
        let mut manifest = Manifest::default();
        manifest.files.insert("old.md".into(), sha256(b"gone"));
        fs::write(dir.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        install(&dir).unwrap();
        assert!(!dir.join("old.md").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
