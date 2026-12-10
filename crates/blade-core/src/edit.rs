//! Changes to a project. Every change is an `Op` with its times already
//! resolved to frames, so replaying the journal gives the same project.
//! Undo rules are in docs/spec/04-editing.md.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{Marker, MarkerStatus, Project, Reply, Size, Source};
use crate::time::{Fps, Frame, Span, format_range, format_seconds, format_time};
use crate::timeline::Timeline;
use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// First entry of every journal. With `auto`, the first video imported
    /// sets the frame rate and size through `Conform`.
    Create {
        name: String,
        fps: Fps,
        size: Size,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        auto: bool,
    },
    /// Sets the frame rate and size from the first video. Only before any import.
    Conform {
        fps: Fps,
        size: Size,
    },
    Split {
        at: Vec<Frame>,
    },
    Delete {
        ranges: Vec<Span>,
    },
    Keep {
        ranges: Vec<Span>,
    },
    Move {
        range: Span,
        to: Frame,
    },
    Copy {
        range: Span,
        to: Frame,
    },
    Insert {
        source: String,
        range: Span,
        at: Frame,
    },
    Trim {
        clip: String,
        start: Frame,
        end: Frame,
    },
    Mute {
        ranges: Vec<Span>,
        muted: bool,
    },
    /// Several timeline edits as one change and one undo step.
    Batch {
        ops: Vec<Op>,
    },
    /// Sets the timeline back to how it was at revision `to`.
    Undo {
        to: u64,
    },
    Redo {
        to: u64,
    },
    Restore {
        rev: u64,
    },
    AddSource {
        source: Source,
    },
    Mark {
        marker: Marker,
    },
    Reply {
        marker: String,
        reply: Reply,
    },
    SetStatus {
        marker: String,
        status: MarkerStatus,
    },
    Unmark {
        marker: String,
    },
    Rename {
        name: String,
    },
    Resize {
        size: Size,
    },
    Relink {
        source: String,
        path: String,
        fingerprint: crate::model::Fingerprint,
    },
}

impl Op {
    /// Timeline edits are what undo steps through. Markers and sources are not.
    pub fn is_timeline_edit(&self) -> bool {
        matches!(
            self,
            Op::Split { .. }
                | Op::Delete { .. }
                | Op::Keep { .. }
                | Op::Move { .. }
                | Op::Copy { .. }
                | Op::Insert { .. }
                | Op::Trim { .. }
                | Op::Mute { .. }
                | Op::Batch { .. }
                | Op::Undo { .. }
                | Op::Redo { .. }
                | Op::Restore { .. }
        )
    }
}

/// What a change did, for the one-line answer every edit prints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub rev: u64,
    pub summary: String,
    /// Timeline length before and after, in frames.
    pub before: Frame,
    pub after: Frame,
}

/// A project plus its history. The engine has one per open project.
#[derive(Clone, Debug)]
pub struct Editor {
    pub project: Project,
    /// The timeline after every revision that changed it. Keeping all of them
    /// is fine for thousands of edits; past that, keep every 50th and replay
    /// the journal between.
    timelines: BTreeMap<u64, Timeline>,
    /// Revisions that undo returns to, most recent last.
    undo: Vec<u64>,
    redo: Vec<u64>,
}

impl Editor {
    pub fn new(project: Project) -> Editor {
        let mut timelines = BTreeMap::new();
        timelines.insert(project.rev, project.timeline.clone());
        Editor {
            project,
            timelines,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Rebuilds a project from its whole journal.
    pub fn replay(ops: impl IntoIterator<Item = Op>) -> Result<Editor> {
        let blank = Project::new(
            "",
            Fps::new(30, 1),
            Size {
                width: 1920,
                height: 1080,
            },
        );
        let mut editor = Editor::new(blank);
        for op in ops {
            editor.apply(op)?;
        }
        Ok(editor)
    }

    pub fn timeline_at(&self, rev: u64) -> Option<&Timeline> {
        self.timelines.range(..=rev).next_back().map(|(_, t)| t)
    }

    /// The op that undoes the last timeline edit.
    pub fn undo_op(&self) -> Result<Op> {
        let to = *self
            .undo
            .last()
            .ok_or_else(|| Error::BadArgs("nothing to undo".into()))?;
        Ok(Op::Undo { to })
    }

    pub fn redo_op(&self) -> Result<Op> {
        let to = *self
            .redo
            .last()
            .ok_or_else(|| Error::BadArgs("nothing to redo".into()))?;
        Ok(Op::Redo { to })
    }

    /// Works out what `op` would do without keeping it. For `--dry-run`.
    pub fn preview(&self, op: &Op) -> Result<Change> {
        let mut next = self.project.clone();
        let before = next.timeline.len();
        let summary = apply_op(&mut next, op, &|rev| self.timeline_at(rev).cloned())?;
        Ok(Change {
            rev: self.project.rev,
            summary,
            before,
            after: next.timeline.len(),
        })
    }

    /// Applies `op` as one new revision. On error nothing changes.
    pub fn apply(&mut self, op: Op) -> Result<Change> {
        let mut next = self.project.clone();
        let before = next.timeline.len();
        let summary = apply_op(&mut next, &op, &|rev| self.timeline_at(rev).cloned())?;
        next.rev += 1;
        next.refresh_seen();

        if op.is_timeline_edit() {
            let current = self.project.rev;
            match op {
                Op::Undo { .. } => {
                    self.undo.pop();
                    self.redo.push(current);
                }
                Op::Redo { .. } => {
                    self.redo.pop();
                    self.undo.push(current);
                }
                _ => {
                    self.undo.push(current);
                    self.redo.clear();
                }
            }
            self.timelines.insert(next.rev, next.timeline.clone());
        }

        self.project = next;
        Ok(Change {
            rev: self.project.rev,
            summary,
            before,
            after: self.project.timeline.len(),
        })
    }
}

/// Applies one op to a project in place. Returns the summary line.
fn apply_op(p: &mut Project, op: &Op, history: &dyn Fn(u64) -> Option<Timeline>) -> Result<String> {
    let fps = p.fps;
    let summary = match op {
        Op::Create {
            name,
            fps,
            size,
            auto,
        } => {
            if p.rev != 0 {
                return Err(Error::BadArgs("create must be the first change".into()));
            }
            p.name = name.clone();
            p.fps = *fps;
            p.size = *size;
            p.auto_format = *auto;
            format!("create {name}, {fps} fps, {size}")
        }
        Op::Conform { fps, size } => {
            if !p.sources.is_empty() {
                return Err(Error::BadArgs(
                    "the frame rate is fixed once footage is in".into(),
                ));
            }
            p.fps = *fps;
            p.size = *size;
            p.auto_format = false;
            format!("conform to {fps} fps, {size}")
        }
        Op::Split { at } => {
            let len = p.timeline.len();
            if let Some(t) = at.iter().find(|&&t| t < 0 || t > len) {
                return Err(Error::OutOfRange(format!(
                    "frame {t} is outside the timeline"
                )));
            }
            for &t in at {
                p.timeline.split(t, &mut p.ids);
            }
            format!("split at {}", count(at.len(), "point"))
        }
        Op::Delete { ranges } => {
            let removed = p.timeline.delete(ranges, &mut p.ids);
            format!(
                "delete {}, -{}s ({removed} frames)",
                count(ranges.len(), "range"),
                format_seconds(removed, fps)
            )
        }
        Op::Keep { ranges } => {
            let removed = p.timeline.keep(ranges, &mut p.ids)?;
            format!(
                "keep {}, -{}s ({removed} frames)",
                count(ranges.len(), "range"),
                format_seconds(removed, fps)
            )
        }
        Op::Move { range, to } => {
            p.timeline.move_range(*range, *to, &mut p.ids)?;
            format!(
                "move {} to {}",
                format_range(*range, fps),
                format_time(*to, fps)
            )
        }
        Op::Copy { range, to } => {
            p.timeline.copy_range(*range, *to, &mut p.ids)?;
            format!(
                "copy {} to {}",
                format_range(*range, fps),
                format_time(*to, fps)
            )
        }
        Op::Insert { source, range, at } => {
            let len = source_frames(p, source)?;
            let id = p.timeline.insert(*at, source, *range, len, &mut p.ids)?;
            format!(
                "insert {id} from {source} at {}, +{}s",
                format_time(*at, fps),
                format_seconds(range.len(), fps)
            )
        }
        Op::Trim { clip, start, end } => {
            let i = p
                .timeline
                .index_of(clip)
                .ok_or_else(|| Error::NotFound(format!("no clip `{clip}`")))?;
            let len = source_frames(p, &p.timeline.clips[i].source.clone())?;
            p.timeline.trim(clip, *start, *end, len)?;
            format!("trim {clip}, start {start:+}f, end {end:+}f")
        }
        Op::Mute { ranges, muted } => {
            let changed = p.timeline.set_muted(ranges, *muted, &mut p.ids);
            let verb = if *muted { "mute" } else { "unmute" };
            format!(
                "{verb} {}, {} changed",
                count(ranges.len(), "range"),
                count(changed, "clip")
            )
        }
        Op::Batch { ops } => {
            if let Some(op) = ops.iter().find(|op| !is_batchable(op)) {
                return Err(Error::BadArgs(format!(
                    "a batch can hold timeline edits only, not {op:?}"
                )));
            }
            for op in ops {
                apply_op(p, op, history)?;
            }
            format!("batch of {}", count(ops.len(), "edit"))
        }
        Op::Undo { to } | Op::Redo { to } | Op::Restore { rev: to } => {
            p.timeline =
                history(*to).ok_or_else(|| Error::NotFound(format!("no revision {to}")))?;
            let verb = match op {
                Op::Undo { .. } => "undo",
                Op::Redo { .. } => "redo",
                _ => "restore",
            };
            format!("{verb} to rev {to}")
        }
        Op::AddSource { source } => {
            if p.source(&source.id).is_some() {
                return Err(Error::BadArgs(format!(
                    "source `{}` already exists",
                    source.id
                )));
            }
            p.ids.source = p.ids.source.max(id_number(&source.id));
            p.sources.push(source.clone());
            format!("add {} {}", source.id, source.name)
        }
        Op::Mark { marker } => {
            if p.marker(&marker.id).is_some() {
                return Err(Error::BadArgs(format!(
                    "marker `{}` already exists",
                    marker.id
                )));
            }
            p.ids.marker = p.ids.marker.max(id_number(&marker.id));
            p.markers.push(marker.clone());
            format!("mark {}", marker.id)
        }
        Op::Reply { marker, reply } => {
            p.marker_mut(marker)?.thread.push(reply.clone());
            format!("reply to {marker}")
        }
        Op::SetStatus { marker, status } => {
            p.marker_mut(marker)?.status = *status;
            match status {
                MarkerStatus::Done => format!("done {marker}"),
                MarkerStatus::Open => format!("reopen {marker}"),
            }
        }
        Op::Unmark { marker } => {
            let i = p.markers.iter().position(|m| &m.id == marker);
            p.markers
                .remove(i.ok_or_else(|| Error::NotFound(format!("no marker `{marker}`")))?);
            format!("unmark {marker}")
        }
        Op::Rename { name } => {
            p.name = name.clone();
            format!("rename to {name}")
        }
        Op::Resize { size } => {
            p.size = *size;
            format!("resize to {size}")
        }
        Op::Relink {
            source,
            path,
            fingerprint,
        } => {
            let s = p
                .sources
                .iter_mut()
                .find(|s| &s.id == source)
                .ok_or_else(|| Error::NotFound(format!("no source `{source}`")))?;
            s.path = path.clone();
            s.fingerprint = fingerprint.clone();
            s.status = crate::model::SourceStatus::Ok;
            format!("relink {source} to {path}")
        }
    };
    Ok(summary)
}

fn is_batchable(op: &Op) -> bool {
    op.is_timeline_edit() && !matches!(op, Op::Batch { .. } | Op::Undo { .. } | Op::Redo { .. })
}

fn source_frames(p: &Project, id: &str) -> Result<Frame> {
    p.source(id)
        .map(|s| s.frames)
        .ok_or_else(|| Error::NotFound(format!("no source `{id}`")))
}

/// `s12` gives 12.
fn id_number(id: &str) -> u32 {
    id.get(1..).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// `1 range`, `3 ranges`.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Fingerprint, SourceStatus};

    fn source(id: &str, frames: Frame) -> Source {
        Source {
            id: id.into(),
            name: format!("{id}.mov"),
            path: format!("/tmp/{id}.mov"),
            fingerprint: Fingerprint {
                size: 1,
                mtime: 0,
                hash: "0".into(),
            },
            frames,
            video: None,
            audio: None,
            status: SourceStatus::Ok,
        }
    }

    /// A project with one 300-frame source on the timeline.
    fn editor() -> Editor {
        let mut e = Editor::replay([Op::Create {
            name: "trip".into(),
            fps: Fps::new(30, 1),
            size: Size {
                width: 1920,
                height: 1080,
            },
            auto: false,
        }])
        .unwrap();
        e.apply(Op::AddSource {
            source: source("s1", 300),
        })
        .unwrap();
        e.apply(Op::Insert {
            source: "s1".into(),
            range: Span::new(0, 300),
            at: 0,
        })
        .unwrap();
        e
    }

    #[test]
    fn every_change_is_a_revision() {
        let mut e = editor();
        assert_eq!(e.project.rev, 3);
        let change = e
            .apply(Op::Delete {
                ranges: vec![Span::new(0, 30)],
            })
            .unwrap();
        assert_eq!(change.rev, 4);
        assert_eq!(change.summary, "delete 1 range, -1.000s (30 frames)");
        assert_eq!((change.before, change.after), (300, 270));
    }

    #[test]
    fn failed_ops_change_nothing() {
        let mut e = editor();
        let before = e.project.clone();
        let batch = Op::Batch {
            ops: vec![
                Op::Delete {
                    ranges: vec![Span::new(0, 30)],
                },
                Op::Move {
                    range: Span::new(0, 100),
                    to: 50,
                },
            ],
        };
        assert!(e.apply(batch).is_err());
        assert_eq!(e.project, before);
    }

    #[test]
    fn undo_redo_and_restore() {
        let mut e = editor();
        e.apply(Op::Delete {
            ranges: vec![Span::new(0, 100)],
        })
        .unwrap();
        e.apply(Op::Delete {
            ranges: vec![Span::new(0, 100)],
        })
        .unwrap();
        assert_eq!(e.project.timeline.len(), 100);

        e.apply(e.undo_op().unwrap()).unwrap();
        assert_eq!(e.project.timeline.len(), 200);
        e.apply(e.undo_op().unwrap()).unwrap();
        assert_eq!(e.project.timeline.len(), 300);
        e.apply(e.redo_op().unwrap()).unwrap();
        assert_eq!(e.project.timeline.len(), 200);

        // A new edit clears redo.
        e.apply(Op::Split { at: vec![50] }).unwrap();
        assert!(e.redo_op().is_err());

        // Restore goes to any revision, and is undoable itself.
        e.apply(Op::Restore { rev: 5 }).unwrap();
        assert_eq!(e.project.timeline.len(), 100);
        e.apply(e.undo_op().unwrap()).unwrap();
        assert_eq!(e.project.timeline.len(), 200);
    }

    #[test]
    fn undo_skips_markers() {
        let mut e = editor();
        e.apply(Op::Delete {
            ranges: vec![Span::new(0, 10)],
        })
        .unwrap();
        let anchor = e.project.anchor_at(100).unwrap();
        let marker = Marker {
            id: "m1".into(),
            at: anchor,
            last: None,
            text: "cut this".into(),
            by: crate::model::Author::You,
            agent: None,
            status: MarkerStatus::Open,
            thread: vec![],
            rev: e.project.rev,
            seen: 100,
        };
        e.apply(Op::Mark { marker }).unwrap();
        e.apply(e.undo_op().unwrap()).unwrap();
        assert_eq!(e.project.timeline.len(), 300);
        assert_eq!(e.project.markers.len(), 1);
        assert_eq!(e.project.markers[0].seen, 110);
    }

    #[test]
    fn replay_gives_the_same_project() {
        let mut e = editor();
        let mut ops = vec![
            Op::Create {
                name: "trip".into(),
                fps: Fps::new(30, 1),
                size: Size {
                    width: 1920,
                    height: 1080,
                },
                auto: false,
            },
            Op::AddSource {
                source: source("s1", 300),
            },
            Op::Insert {
                source: "s1".into(),
                range: Span::new(0, 300),
                at: 0,
            },
        ];
        for op in [
            Op::Split { at: vec![100, 200] },
            Op::Move {
                range: Span::new(200, 300),
                to: 0,
            },
            Op::Mute {
                ranges: vec![Span::new(0, 50)],
                muted: true,
            },
            Op::Delete {
                ranges: vec![Span::new(10, 20)],
            },
        ] {
            e.apply(op.clone()).unwrap();
            ops.push(op);
        }
        ops.push(e.undo_op().unwrap());
        e.apply(e.undo_op().unwrap()).unwrap();

        let replayed = Editor::replay(ops).unwrap();
        assert_eq!(replayed.project, e.project);
    }

    #[test]
    fn ops_serialize_compactly() {
        let op = Op::Delete {
            ranges: vec![Span::new(3000, 3126)],
        };
        assert_eq!(
            serde_json::to_string(&op).unwrap(),
            r#"{"delete":{"ranges":[[3000,3126]]}}"#
        );
    }
}
