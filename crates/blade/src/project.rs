//! One open project on disk: its folder, journal, lock and snapshot.
//! Rules in docs/spec/06-storage.md.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use blade_core::edit::{Change, Editor, Op};
use blade_core::journal::{Entry, Journal};
use blade_core::lock::{Gate, Holder};
use blade_core::model::{Author, Fingerprint, Project, Size};
use blade_core::{Error, Fps, Result};
use serde_json::Value;

/// Write project.json after this many changes.
const SNAPSHOT_EVERY: u32 = 100;

/// One line of `blade log`.
#[derive(Clone, Debug)]
pub struct LogEntry {
    pub rev: u64,
    pub at: i64,
    pub by: Author,
    pub agent: Option<String>,
    pub summary: String,
}

pub struct OpenProject {
    /// The `.blade` folder.
    pub path: PathBuf,
    pub editor: Editor,
    pub log: Vec<LogEntry>,
    /// Damage in the middle of the journal: look, but do not change.
    pub read_only: bool,
    /// What opening had to drop after a crash, for the app to show.
    pub recovered: Option<String>,
    /// Who may edit the timeline now. Not saved: a restart frees it.
    pub gate: Gate,
    journal: Journal,
    /// Results of past requests by op_id, so a resent request is not applied twice.
    done: HashMap<String, Value>,
    since_snapshot: u32,
    /// The revision of the newest project.json on disk. Snapshot writers
    /// hold it while they write, so two never race and an older one never
    /// lands after a newer one.
    written: Arc<Mutex<u64>>,
    /// The project's name, readable without locking the project. The
    /// engine looks projects up by name for every request.
    pub label: Arc<RwLock<String>>,
    lock: File,
}

impl OpenProject {
    pub fn name(&self) -> &str {
        &self.editor.project.name
    }

    pub fn project(&self) -> &Project {
        &self.editor.project
    }

    /// Creates `<dir>/<name>.blade` with a journal whose first entry is Create.
    /// Without `fps`, the first video sets the rate and size.
    pub fn create(
        dir: &Path,
        name: &str,
        fps: Option<Fps>,
        size: Option<Size>,
    ) -> Result<OpenProject> {
        let path = dir.join(format!("{name}.blade"));
        if path.exists() {
            return Err(Error::BadArgs(format!("{} already exists", path.display())));
        }
        fs::create_dir_all(&path)?;
        let mut project = OpenProject::open(&path)?;
        let op = Op::Create {
            name: name.into(),
            fps: fps.unwrap_or(Fps::new(30, 1)),
            size: size.unwrap_or(Size {
                width: 1920,
                height: 1080,
            }),
            auto: fps.is_none(),
        };
        project.commit(op, Author::You, None, None)?;
        project.snapshot()?;
        Ok(project)
    }

    /// Opens a `.blade` folder: lock, read the journal, replay it.
    pub fn open(path: &Path) -> Result<OpenProject> {
        if !path.is_dir() {
            return Err(Error::NotFound(format!("no project at {}", path.display())));
        }
        let lock = File::create(path.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(Error::coded(
                    "project_locked",
                    format!("another process has {} open", path.display()),
                ));
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }

        let (journal, loaded) = Journal::open(&path.join("journal.jsonl"))?;
        let blank = Project::new(
            "",
            Fps::new(30, 1),
            Size {
                width: 1920,
                height: 1080,
            },
        );
        let mut editor = Editor::new(blank);
        let mut log = Vec::with_capacity(loaded.entries.len());
        let mut done = HashMap::new();
        for entry in &loaded.entries {
            let change = editor.replay_one(&entry.op).map_err(|e| {
                Error::Io(format!(
                    "journal entry rev {} does not apply: {e}",
                    entry.rev
                ))
            })?;
            if let Some(id) = &entry.op_id {
                done.insert(id.clone(), change_json(&change, &editor.project));
            }
            log.push(LogEntry {
                rev: entry.rev,
                at: entry.at,
                by: entry.by,
                agent: entry.agent.clone(),
                summary: change.summary,
            });
        }

        let recovered = loaded
            .dropped_tail
            .map(|line| format!("dropped a change cut off by a crash ({} bytes)", line.len()));
        if editor.project.name.is_empty() {
            editor.project.name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
        }

        clean_up_exports(path);

        let label = Arc::new(RwLock::new(editor.project.name.clone()));
        Ok(OpenProject {
            path: path.to_path_buf(),
            editor,
            log,
            read_only: loaded.damaged_line.is_some(),
            recovered,
            journal,
            done,
            gate: Gate::default(),
            since_snapshot: 0,
            written: Arc::new(Mutex::new(0)),
            label,
            lock,
        })
    }

    /// The lock as the app and `status` see it, or null when free.
    pub fn lock_json(&self) -> Value {
        let now = now_ms();
        match self.gate.current(now) {
            None => Value::Null,
            Some(lock) => {
                let mut value = serde_json::json!({
                    "holder": match lock.holder { Holder::Agent(_) => "agent", Holder::Person => "person" },
                    "doing": lock.doing,
                    "expires_in": (lock.until - now) as f64 / 1000.0,
                });
                if let Holder::Agent(name) = &lock.holder {
                    value["agent"] = serde_json::json!(name);
                }
                value
            }
        }
    }

    /// The earlier result of a request with this op_id, if it was applied.
    pub fn already_done(&self, op_id: &str) -> Option<Value> {
        self.done.get(op_id).cloned()
    }

    /// Applies an op, writes it to the journal and fsyncs before returning.
    pub fn commit(
        &mut self,
        op: Op,
        by: Author,
        agent: Option<String>,
        op_id: Option<String>,
    ) -> Result<Change> {
        if self.read_only {
            return Err(Error::coded(
                "read_only",
                "the journal is damaged, so the project opened read-only",
            ));
        }
        // Work the change out on a copy, write it to disk, then keep the
        // copy. If the op or the write fails, nothing changes.
        let staged = self.editor.stage(&op)?;
        let entry = Entry {
            rev: staged.rev(),
            at: now_ms(),
            by,
            agent: agent.clone(),
            op_id: op_id.clone(),
            op,
        };
        self.journal.append(&entry)?;
        let change = self.editor.install(staged);
        if matches!(entry.op, Op::Rename { .. }) {
            *self.label.write().unwrap() = self.editor.project.name.clone();
        }
        if let Some(id) = op_id {
            self.done
                .insert(id, change_json(&change, &self.editor.project));
        }
        self.log.push(LogEntry {
            rev: change.rev,
            at: entry.at,
            by,
            agent,
            summary: change.summary.clone(),
        });
        self.since_snapshot += 1;
        if self.since_snapshot >= SNAPSHOT_EVERY {
            self.snapshot_soon();
        }
        Ok(change)
    }

    /// Writes project.json now and waits for the disk. For closing and
    /// quitting.
    pub fn snapshot(&mut self) -> Result<()> {
        let json = serde_json::to_vec_pretty(&self.editor.project)
            .map_err(|e| Error::Io(e.to_string()))?;
        let mut written = self.written.lock().unwrap();
        write_snapshot(&self.path, &json)?;
        *written = self.editor.project.rev;
        self.since_snapshot = 0;
        Ok(())
    }

    /// Writes project.json on another thread, so the edit that triggers it
    /// does not wait for the disk. The journal already holds the change;
    /// the snapshot is a convenience copy.
    fn snapshot_soon(&mut self) {
        let Ok(json) = serde_json::to_vec_pretty(&self.editor.project) else {
            return;
        };
        self.since_snapshot = 0;
        let (rev, path, written) = (self.editor.project.rev, self.path.clone(), self.written.clone());
        std::thread::spawn(move || {
            let mut newest = written.lock().unwrap();
            if *newest >= rev {
                return;
            }
            match write_snapshot(&path, &json) {
                Ok(()) => *newest = rev,
                Err(error) => crate::engine::log(&format!("snapshot of {} failed: {error}", path.display())),
            }
        });
    }

    /// Lets another process open the project. Called when it closes, in case
    /// something still holds this value for a moment.
    pub fn release(&self) {
        let _ = self.lock.unlock();
    }

    /// Appends one line to exports.jsonl.
    pub fn record_export(&self, record: &Value) -> Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path.join("exports.jsonl"))?;
        let mut line = serde_json::to_vec(record).map_err(|e| Error::Io(e.to_string()))?;
        line.push(b'\n');
        file.write_all(&line)?;
        Ok(())
    }
}

/// Writes project.json atomically: temp file, fsync, rename, fsync the folder.
fn write_snapshot(path: &Path, json: &[u8]) -> Result<()> {
    let tmp = path.join("project.json.tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(json)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    fs::rename(&tmp, path.join("project.json"))?;
    File::open(path)?.sync_all()?;
    Ok(())
}

/// An export that was running when the engine died left a `.partial` file and
/// a `started` line with no end. Delete the file and record the failure.
fn clean_up_exports(path: &Path) {
    let file = path.join("exports.jsonl");
    let Ok(text) = fs::read_to_string(&file) else {
        return;
    };
    let records: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let mut lines = Vec::new();
    for started in records.iter().filter(|r| r["status"] == "started") {
        let job = &started["job"];
        let ended = records
            .iter()
            .any(|r| &r["job"] == job && r["status"] != "started");
        if !ended {
            if let Some(partial) = started["partial"].as_str() {
                let _ = fs::remove_file(partial);
            }
            lines.push(serde_json::json!({ "job": job, "status": "failed", "detail": "the engine stopped", "at": now_ms() }));
        }
    }
    if let Ok(mut out) = OpenOptions::new().append(true).open(&file) {
        for line in lines {
            let _ = writeln!(out, "{line}");
        }
    }
}

/// What every edit answers with.
pub fn change_json(change: &Change, project: &Project) -> Value {
    let fps = project.fps;
    let text = format!(
        "rev {}  {}  length {} -> {}",
        change.rev,
        change.summary,
        blade_core::time::format_time(change.before, fps),
        blade_core::time::format_time(change.after, fps)
    );
    serde_json::json!({
        "rev": change.rev,
        "summary": change.summary,
        "before": change.before,
        "after": change.after,
        "text": text,
    })
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Size, modification time, and a 64-bit FNV-1a hash of the first and last MiB.
pub fn fingerprint(path: &Path) -> Result<Fingerprint> {
    const CHUNK: u64 = 1 << 20;
    let mut file =
        File::open(path).map_err(|_| Error::NotFound(format!("no file at {}", path.display())))?;
    let meta = file.metadata()?;
    let size = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);

    let mut hash: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    let mut buffer = vec![0u8; CHUNK.min(size) as usize];
    file.read_exact(&mut buffer)?;
    feed(&buffer);
    if size > CHUNK {
        let tail = CHUNK.min(size - CHUNK);
        file.seek(SeekFrom::End(-(tail as i64)))?;
        let mut buffer = vec![0u8; tail as usize];
        file.read_exact(&mut buffer)?;
        feed(&buffer);
    }
    Ok(Fingerprint {
        size,
        mtime,
        hash: format!("{hash:016x}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "blade-project-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn create_reopen_and_lock() {
        let dir = temp_dir("create");
        {
            let project = OpenProject::create(&dir, "trip", None, None).unwrap();
            assert_eq!(project.name(), "trip");
            assert!(project.project().auto_format);
            // A second open of the same folder is refused while the first holds the lock.
            assert!(OpenProject::open(&project.path).is_err());
        }
        let project = OpenProject::open(&dir.join("trip.blade")).unwrap();
        assert_eq!(project.project().rev, 1);
        assert!(dir.join("trip.blade/project.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_torn_last_line_is_dropped_and_reported() {
        let dir = temp_dir("torn");
        let path = dir.join("trip.blade");
        drop(OpenProject::create(&dir, "trip", Some(Fps::new(25, 1)), None).unwrap());
        let mut journal = OpenOptions::new()
            .append(true)
            .open(path.join("journal.jsonl"))
            .unwrap();
        journal
            .write_all(br#"{"rev":2,"at":1,"by":"agent","op":{"spl"#)
            .unwrap();
        drop(journal);
        let project = OpenProject::open(&path).unwrap();
        assert_eq!(project.project().rev, 1);
        assert!(project.recovered.is_some());
        assert!(!project.read_only);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn resent_requests_are_found_by_op_id() {
        let dir = temp_dir("opid");
        let mut project = OpenProject::create(&dir, "trip", Some(Fps::new(30, 1)), None).unwrap();
        project
            .commit(
                Op::Rename {
                    name: "trip2".into(),
                },
                Author::Agent,
                Some("claude".into()),
                Some("abc".into()),
            )
            .unwrap();
        assert_eq!(project.already_done("abc").unwrap()["rev"], 2);
        drop(project);
        let project = OpenProject::open(&dir.join("trip.blade")).unwrap();
        assert_eq!(project.already_done("abc").unwrap()["rev"], 2);
        assert_eq!(project.log.last().unwrap().agent.as_deref(), Some("claude"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_crashed_export_is_cleaned_up_on_open() {
        let dir = temp_dir("exports");
        drop(OpenProject::create(&dir, "trip", Some(Fps::new(30, 1)), None).unwrap());
        let path = dir.join("trip.blade");
        let partial = dir.join("out.mp4.partial");
        fs::write(&partial, "half").unwrap();
        let started = serde_json::json!({ "job": "j1", "status": "started", "partial": partial });
        fs::write(path.join("exports.jsonl"), format!("{started}\n")).unwrap();
        drop(OpenProject::open(&path).unwrap());
        assert!(!partial.exists());
        assert!(
            fs::read_to_string(path.join("exports.jsonl"))
                .unwrap()
                .contains("failed")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    /// Speed target from docs/spec/07-media.md: an edit on a 1,000-clip
    /// timeline, journal fsync included, under 10 ms in a release build.
    #[test]
    fn edits_on_a_thousand_clips_stay_fast() {
        use blade_core::model::{Source, SourceStatus};
        use blade_core::time::Span;
        let dir = temp_dir("speed");
        let mut project = OpenProject::create(&dir, "trip", Some(Fps::new(30, 1)), None).unwrap();
        let source = Source {
            id: "s1".into(),
            name: "a.mov".into(),
            path: "/tmp/a.mov".into(),
            fingerprint: Fingerprint {
                size: 1,
                mtime: 0,
                hash: "0".into(),
            },
            frames: 300_000,
            video: None,
            audio: None,
            status: SourceStatus::Ok,
        };
        let you = |p: &mut OpenProject, op| p.commit(op, Author::You, None, None).unwrap();
        you(&mut project, Op::AddSource { source });
        you(
            &mut project,
            Op::Insert {
                source: "s1".into(),
                range: Span::new(0, 300_000),
                at: 0,
            },
        );
        you(
            &mut project,
            Op::Split {
                at: (1..1000).map(|i| i * 300).collect(),
            },
        );
        // Some history, so a path that copies it would show up.
        for _ in 0..50 {
            you(
                &mut project,
                Op::Mute {
                    ranges: vec![Span::new(0, 10)],
                    muted: true,
                },
            );
        }
        let clock = std::time::Instant::now();
        let ranges = (0..20)
            .map(|i| Span::new(i * 9000 + 10, i * 9000 + 40))
            .collect();
        you(&mut project, Op::Delete { ranges });
        let took = clock.elapsed();
        println!(
            "delete on {} clips: {took:?}",
            project.project().timeline.clips.len()
        );
        assert!(took.as_millis() < 100, "took {took:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Opening replays the whole journal. With 1,000 clips, 100 notes and
    /// 3,000 changes it should still open in well under a second in a
    /// release build. `cargo test --release -p blade long_journals` prints it.
    #[test]
    fn long_journals_open_fast() {
        use blade_core::model::{Anchor, Marker, MarkerStatus, Source, SourceStatus};
        use blade_core::time::Span;
        let dir = temp_dir("replay");
        let mut project = OpenProject::create(&dir, "trip", Some(Fps::new(30, 1)), None).unwrap();
        let source = Source {
            id: "s1".into(),
            name: "a.mov".into(),
            path: "/tmp/a.mov".into(),
            fingerprint: Fingerprint {
                size: 1,
                mtime: 0,
                hash: "0".into(),
            },
            frames: 300_000,
            video: None,
            audio: None,
            status: SourceStatus::Ok,
        };
        let you = |p: &mut OpenProject, op| p.commit(op, Author::You, None, None).unwrap();
        you(&mut project, Op::AddSource { source });
        you(
            &mut project,
            Op::Insert {
                source: "s1".into(),
                range: Span::new(0, 300_000),
                at: 0,
            },
        );
        you(
            &mut project,
            Op::Split {
                at: (1..1000).map(|i| i * 300).collect(),
            },
        );
        for i in 0..100 {
            let marker = Marker {
                id: format!("m{}", i + 1),
                at: Anchor {
                    source: "s1".into(),
                    frame: i * 2900 + 7,
                },
                last: None,
                text: "look here".into(),
                by: Author::You,
                agent: None,
                status: MarkerStatus::Open,
                thread: vec![],
                rev: project.project().rev,
                seen: 0,
            };
            you(&mut project, Op::Mark { marker });
        }
        for i in 0..1500 {
            let at = (i * 137) % 250_000;
            you(
                &mut project,
                Op::Mute {
                    ranges: vec![Span::new(at, at + 40)],
                    muted: i % 2 == 0,
                },
            );
            let undo = project.editor.undo_op().unwrap();
            you(&mut project, undo);
        }
        let rev = project.project().rev;
        drop(project);

        let clock = std::time::Instant::now();
        let project = OpenProject::open(&dir.join("trip.blade")).unwrap();
        let took = clock.elapsed();
        println!(
            "opened {rev} changes on {} clips with {} notes in {took:?}",
            project.project().timeline.clips.len(),
            project.project().markers.len()
        );
        let rss = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        println!("memory after opening: {rss} KB");
        assert_eq!(project.project().rev, rev);
        assert!(took.as_secs() < 20, "took {took:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fingerprints_change_with_content() {
        let dir = temp_dir("fp");
        let file = dir.join("a.bin");
        fs::write(&file, vec![1u8; 3 << 20]).unwrap();
        let a = fingerprint(&file).unwrap();
        fs::write(&file, [vec![1u8; 3 << 20], vec![2u8]].concat()).unwrap();
        let b = fingerprint(&file).unwrap();
        assert_ne!(a.hash, b.hash);
        assert_eq!(a.size, 3 << 20);
        fs::remove_dir_all(dir).unwrap();
    }
}
