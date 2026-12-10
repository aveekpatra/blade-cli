//! The append-only journal: one JSON line per change, fsynced before the
//! engine answers. Loading survives a line cut off by a crash.
//! See docs/spec/06-storage.md.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::edit::Op;
use crate::model::Author;
use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub rev: u64,
    /// Unix milliseconds.
    pub at: i64,
    pub by: Author,
    /// The agent's name, like `claude`, when `by` is agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Picked by the client, so a resent request is not applied twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    pub op: Op,
}

/// What loading found.
#[derive(Debug, Default)]
pub struct Loaded {
    pub entries: Vec<Entry>,
    /// A last line cut off by a crash. It was dropped and the file truncated.
    pub dropped_tail: Option<String>,
    /// 1-based line number of a damaged line in the middle. Entries stop
    /// before it and the project must open read-only.
    pub damaged_line: Option<usize>,
}

pub struct Journal {
    file: File,
    path: PathBuf,
}

impl Journal {
    /// Opens or creates a journal and reads every good entry.
    pub fn open(path: &Path) -> Result<(Journal, Loaded)> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;

        let mut loaded = Loaded::default();
        let mut good_len = 0;
        let mut rest = &bytes[..];
        let mut line_number = 0;
        while !rest.is_empty() {
            line_number += 1;
            let (line, complete) = match rest.iter().position(|&b| b == b'\n') {
                Some(i) => (&rest[..i], true),
                None => (rest, false),
            };
            let entry = if complete {
                serde_json::from_slice::<Entry>(line).ok()
            } else {
                None
            };
            match entry {
                Some(entry) => {
                    loaded.entries.push(entry);
                    good_len += line.len() + 1;
                    rest = &rest[line.len() + 1..];
                }
                // A write is the line and its newline in one call, so a crash
                // can only leave a last line with no newline. That change was
                // never confirmed to a client.
                None if !complete => {
                    loaded.dropped_tail = Some(String::from_utf8_lossy(line).into_owned());
                    break;
                }
                None => {
                    loaded.damaged_line = Some(line_number);
                    break;
                }
            }
        }

        if loaded.dropped_tail.is_some() {
            file.set_len(good_len as u64)?;
            file.sync_all()?;
        }
        Ok((
            Journal {
                file,
                path: path.to_path_buf(),
            },
            loaded,
        ))
    }

    /// Writes one entry and waits for it to reach the disk.
    pub fn append(&mut self, entry: &Entry) -> Result<()> {
        let mut line = serde_json::to_vec(entry).map_err(|e| Error::Io(e.to_string()))?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.sync_data()?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::Span;

    fn temp_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "blade-journal-{name}-{}-{nanos}.jsonl",
            std::process::id()
        ))
    }

    fn entry(rev: u64) -> Entry {
        Entry {
            rev,
            at: 1,
            by: Author::Agent,
            agent: Some("claude".into()),
            op_id: None,
            op: Op::Delete {
                ranges: vec![Span::new(0, 10)],
            },
        }
    }

    #[test]
    fn appends_and_reloads() {
        let path = temp_path("reload");
        {
            let (mut journal, loaded) = Journal::open(&path).unwrap();
            assert!(loaded.entries.is_empty());
            journal.append(&entry(1)).unwrap();
            journal.append(&entry(2)).unwrap();
        }
        let (_, loaded) = Journal::open(&path).unwrap();
        assert_eq!(loaded.entries, [entry(1), entry(2)]);
        assert!(loaded.dropped_tail.is_none() && loaded.damaged_line.is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn drops_a_torn_last_line_and_keeps_going() {
        let path = temp_path("torn");
        {
            let (mut journal, _) = Journal::open(&path).unwrap();
            journal.append(&entry(1)).unwrap();
        }
        let good = std::fs::read(&path).unwrap();
        std::fs::write(&path, [&good[..], br#"{"rev":2,"at":1,"by":"age"#].concat()).unwrap();

        let (mut journal, loaded) = Journal::open(&path).unwrap();
        assert_eq!(loaded.entries, [entry(1)]);
        assert!(loaded.dropped_tail.is_some());
        assert_eq!(std::fs::read(&path).unwrap(), good);

        journal.append(&entry(2)).unwrap();
        let (_, loaded) = Journal::open(&path).unwrap();
        assert_eq!(loaded.entries, [entry(1), entry(2)]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn stops_at_damage_in_the_middle() {
        let path = temp_path("damaged");
        let line = |rev| [serde_json::to_vec(&entry(rev)).unwrap(), b"\n".to_vec()].concat();
        std::fs::write(&path, [line(1), b"garbage\n".to_vec(), line(3)].concat()).unwrap();
        let (_, loaded) = Journal::open(&path).unwrap();
        assert_eq!(loaded.entries, [entry(1)]);
        assert_eq!(loaded.damaged_line, Some(2));
        std::fs::remove_file(path).unwrap();
    }
}
