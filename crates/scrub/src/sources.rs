//! Keeping sources pointed at their files. Opening a project, `status` and
//! `sources` check each file: size and modification time first, the hash
//! only when those differ. A missing file is looked for near the project and
//! near where it was, matched by fingerprint, and relinked when found.

use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use scrub_core::edit::Op;
use scrub_core::model::{Author, Fingerprint, Source, SourceStatus};

use crate::engine::{Engine, Shared, log};
use crate::project::fingerprint;

/// How many folders deep to look for a moved file.
const DEPTH: usize = 3;
/// Most entries read in one folder tree, so a check never crawls a disk.
const ENTRIES: usize = 5000;
/// The name relinks are logged under.
const AGENT: &str = "scrub";

/// Checks every source, relinks the ones that moved, and tells the app when
/// anything changed. Returns one line per relink.
pub fn refresh(engine: &Engine, shared: &Shared) -> Vec<String> {
    let mut p = shared.lock().unwrap();
    let project_dir = p.path.clone();
    let mut changed = false;
    let mut moved = Vec::new();
    for i in 0..p.project().sources.len() {
        let s = p.project().sources[i].clone();
        let status = status_of(&s);
        if status == SourceStatus::Offline
            && !p.read_only
            && let Some((path, print)) = find_moved(&s, &project_dir)
        {
            moved.push((s.id.clone(), path, print));
            continue;
        }
        if s.status != status {
            p.editor.project.sources[i].status = status;
            changed = true;
        }
    }
    let mut lines = Vec::new();
    for (id, path, print) in moved {
        let op = Op::Relink {
            source: id.clone(),
            path: path.display().to_string(),
            fingerprint: print,
        };
        match p.commit(op, Author::Agent, Some(AGENT.into()), None) {
            Ok(change) => {
                lines.push(format!("found the moved file: {}", change.summary));
                changed = true;
            }
            Err(error) => log(&format!("relinking {id} failed: {error}")),
        }
    }
    if changed {
        engine.emit_state(&p);
    }
    lines
}

/// Whether the source's file is there and is still the same file.
fn status_of(s: &Source) -> SourceStatus {
    let path = Path::new(&s.path);
    let Ok(meta) = fs::metadata(path) else {
        return SourceStatus::Offline;
    };
    if !meta.is_file() {
        return SourceStatus::Offline;
    }
    if meta.len() == s.fingerprint.size && mtime(&meta) == s.fingerprint.mtime {
        return SourceStatus::Ok;
    }
    match fingerprint(path) {
        Ok(found) if same_file(&found, &s.fingerprint) => SourceStatus::Ok,
        Ok(_) => SourceStatus::Changed,
        Err(_) => SourceStatus::Offline,
    }
}

fn same_file(a: &Fingerprint, b: &Fingerprint) -> bool {
    a.size == b.size && a.hash == b.hash
}

fn mtime(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// The file `s` was, now somewhere under the folder that holds the project
/// or the folder the file was in: same size and hash, any name.
fn find_moved(s: &Source, project_dir: &Path) -> Option<(PathBuf, Fingerprint)> {
    let old = Path::new(&s.path);
    let mut roots: Vec<&Path> = Vec::new();
    roots.extend(project_dir.parent());
    roots.extend(old.parent().filter(|dir| dir.is_dir()));

    let mut candidates = Vec::new();
    for root in roots {
        let mut budget = ENTRIES;
        walk(root, DEPTH, &mut budget, s.fingerprint.size, &mut candidates);
    }
    candidates.sort();
    candidates.dedup();
    // Most moves keep the name, so those are hashed first.
    candidates.sort_by_key(|c| c.file_name() != old.file_name());
    candidates.into_iter().find_map(|path| {
        let found = fingerprint(&path).ok()?;
        same_file(&found, &s.fingerprint).then_some((path, found))
    })
}

/// Files of exactly `size` bytes under `dir`, skipping hidden entries,
/// links and other projects.
fn walk(dir: &Path, depth: usize, budget: &mut usize, size: u64, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            let project = path.extension().is_some_and(|e| e == "scrub");
            if depth > 0 && !project {
                walk(&path, depth - 1, budget, size, found);
            }
        } else if kind.is_file() && entry.metadata().is_ok_and(|m| m.len() == size) {
            found.push(path);
        }
    }
}
