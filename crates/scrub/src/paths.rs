//! Where things live. See the table in docs/spec/02-architecture.md.

use std::path::PathBuf;

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn support_dir() -> PathBuf {
    home().join("Library/Application Support/Scrub")
}

/// `SCRUB_SOCKET` overrides it, so tests and a second dev build can run their own engine.
pub fn socket() -> PathBuf {
    std::env::var_os("SCRUB_SOCKET")
        .map(PathBuf::from)
        .unwrap_or_else(|| support_dir().join("engine.sock"))
}

pub fn engine_lock() -> PathBuf {
    socket().with_extension("lock")
}

pub fn logs_dir() -> PathBuf {
    home().join("Library/Logs/Scrub")
}

pub fn cache_dir() -> PathBuf {
    home().join("Library/Caches/Scrub")
}

pub fn projects_dir() -> PathBuf {
    home().join("Movies/Scrub")
}

pub fn skill_file() -> PathBuf {
    home().join(".claude/skills/scrub/SKILL.md")
}

pub fn cli_link() -> PathBuf {
    home().join(".local/bin/scrub")
}
