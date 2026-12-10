//! Keeping sources pointed at their files. Opening a project, `status` and
//! `sources` check each file: size and modification time first, the hash
//! only when those differ. A missing file is looked for near the project and
//! near where it was, matched by fingerprint, and relinked when found.

use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use blade_core::edit::Op;
use blade_core::model::{Author, Fingerprint, Source, SourceStatus};

use crate::engine::{Engine, Shared, log};
use crate::project::fingerprint;

/// How many folders deep to look for a moved file.
const DEPTH: usize = 3;
/// Most entries read in one folder tree, so a check never crawls a disk.
const ENTRIES: usize = 5000;
/// The name relinks are logged under.
const AGENT: &str = "blade";
/// A search for a missing file that found nothing is not repeated for this
/// long by `status` and `sources`. Opening a project always searches.
const MISS_FOR: Duration = Duration::from_secs(15);

/// Searches that found nothing, by the missing file's path and hash.
fn misses() -> &'static Mutex<HashMap<String, Instant>> {
    static MISSES: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    MISSES.get_or_init(Default::default)
}

/// Checks every source, relinks the ones that moved, and tells the app when
/// anything changed. Returns one line per relink. Looks at the disk without
/// holding the project, so a slow disk or a search never holds up edits.
/// With `fresh`, searches for missing files even if one just found nothing.
pub fn refresh(engine: &Engine, shared: &Shared, fresh: bool) -> Vec<String> {
    let (sources, project_dir, read_only) = {
        let p = shared.lock().unwrap();
        (p.project().sources.clone(), p.path.clone(), p.read_only)
    };
    let mut statuses = Vec::new();
    let mut moved = Vec::new();
    for s in &sources {
        let status = status_of(s);
        if status == SourceStatus::Offline
            && !read_only
            && let Some((path, print)) = search(s, &project_dir, fresh)
        {
            moved.push((s.id.clone(), path, print));
            continue;
        }
        statuses.push((s.id.clone(), s.path.clone(), status));
    }

    let mut p = shared.lock().unwrap();
    let mut changed = false;
    for (id, path, status) in statuses {
        // Skip a source relinked while the disk was being checked.
        if let Some(s) = p.editor.project.sources.iter_mut().find(|s| s.id == id)
            && s.path == path
            && s.status != status
        {
            s.status = status;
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

/// `find_moved`, unless a search for the same file just found nothing.
fn search(s: &Source, project_dir: &Path, fresh: bool) -> Option<(PathBuf, Fingerprint)> {
    let key = format!("{}#{}", s.path, s.fingerprint.hash);
    if !fresh
        && let Some(when) = misses().lock().unwrap().get(&key)
        && when.elapsed() < MISS_FOR
    {
        return None;
    }
    let found = find_moved(s, project_dir);
    let mut misses = misses().lock().unwrap();
    match found {
        Some(_) => misses.remove(&key),
        None => misses.insert(key, Instant::now()),
    };
    found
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
            let project = path.extension().is_some_and(|e| e == "blade");
            if depth > 0 && !project {
                walk(&path, depth - 1, budget, size, found);
            }
        } else if kind.is_file() && entry.metadata().is_ok_and(|m| m.len() == size) {
            found.push(path);
        }
    }
}
