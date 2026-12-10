//! Where things live. See the table in docs/spec/02-architecture.md.

use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn support_dir() -> PathBuf {
    home().join("Library/Application Support/Blade")
}

/// `BLADE_SOCKET` overrides it, so tests and a second dev build can run their own engine.
pub fn socket() -> PathBuf {
    std::env::var_os("BLADE_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| support_dir().join("engine.sock"))
}

pub fn engine_lock() -> PathBuf {
    socket().with_extension("lock")
}

pub fn logs_dir() -> PathBuf {
    home().join("Library/Logs/Blade")
}

pub fn cache_dir() -> PathBuf {
    home().join("Library/Caches/Blade")
}

pub fn projects_dir() -> PathBuf {
    home().join("Movies/Blade")
}

/// Where the skill for Claude is installed.
pub fn skill_dir() -> PathBuf {
    home().join(".claude/skills/blade")
}

pub fn cli_link() -> PathBuf {
    home().join(".local/bin/blade")
}

/// This binary's file time in Unix seconds, or 0 if it cannot be read.
pub fn built() -> u64 {
    std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// The Blade.app this binary sits in, as Blade.app/Contents/Helpers/blade,
/// following links like ~/.local/bin/blade.
pub fn own_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()?;
    exe.ancestors()
        .nth(3)
        .filter(|bundle| bundle.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

/// Where Blade.app is: the bundle this binary sits in, /Applications,
/// ~/Applications, or the dev build next to the cargo target folder.
pub fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()?;
    let mut candidates: Vec<PathBuf> = own_bundle().into_iter().collect();
    candidates.push(PathBuf::from("/Applications/Blade.app"));
    candidates.push(home().join("Applications/Blade.app"));
    // target/release/blade -> build/Build/Products/Debug/Blade.app
    if let Some(root) = exe.ancestors().nth(3) {
        candidates.push(root.join("build/Build/Products/Debug/Blade.app"));
    }
    candidates.into_iter().find(|path| path.exists())
}
