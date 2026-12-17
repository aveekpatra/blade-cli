//! Changes to a project. Every change is an `Op` with its times already
//! resolved to frames, so replaying the journal gives the same project.
//! Undo rules are in docs/spec/04-editing.md.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::effects::{Look, Transition, Zoom, ZoomChange};
use crate::subtitles::{Pin, Style as SubtitleStyle, Subtitle};
use crate::model::{Anchor, Marker, MarkerStatus, Mix, Project, Reply, Size, Source, Voice};
use crate::time::{Fps, Frame, Span, format_range, format_seconds, format_time};
use crate::timeline::{Clip, Timeline, format_speed};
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
    /// Plays the frames in `ranges` at `speed`: 2.0 is twice as fast.
    Speed {
        ranges: Vec<Span>,
        speed: f64,
    },
    /// One speed for `range` so it lasts `length` frames.
    Fit {
        range: Span,
        length: Frame,
    },
    /// Holds the frame at `at` still for `length` frames, before it.
    Hold {
        at: Frame,
        length: Frame,
    },
    /// Lays a voice line under the picture.
    Voice {
        voice: Voice,
    },
    /// Places a voice line on other picture.
    Revoice {
        voice: String,
        at: Anchor,
    },
    Unvoice {
        voices: Vec<String>,
    },
    /// Changes the lane and level of voice lines.
    Mix {
        voices: Vec<String>,
        mix: Mix,
    },
    /// Shows part of the picture larger. See docs/spec/12-effects.md.
    Zoom {
        zoom: Zoom,
    },
    /// Changes zooms.
    Rezoom {
        zooms: Vec<String>,
        change: ZoomChange,
    },
    Unzoom {
        zooms: Vec<String>,
    },
    /// Sets the transition at the cuts at frames `at`, each the start of a
    /// clip or the end of the timeline. None takes it away.
    Transition {
        at: Vec<Frame>,
        transition: Option<Transition>,
    },
    /// Sets the frame around the picture, or takes it away.
    Look {
        look: Option<Look>,
    },
    /// Takes subtitle cues out and adds others, as one change.
    Subtitles {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add: Vec<Subtitle>,
    },
    /// Changes one cue's words, or what it is pinned to.
    Resubtitle {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<Pin>,
    },
    /// Sets how subtitles look.
    SubtitleStyle {
        style: SubtitleStyle,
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
                | Op::Speed { .. }
                | Op::Fit { .. }
                | Op::Hold { .. }
                | Op::Transition { .. }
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

/// Keep a whole timeline every this many timeline changes; store the ones
/// between as what changed from the one before.
const CHECKPOINT: usize = 32;

/// The timeline after every revision that changed it. Most edits touch a
/// few clips, so each is kept as the clips it replaced, with a whole copy
/// every `CHECKPOINT` steps. A 1,000-clip timeline costs a few hundred
/// bytes per edit instead of a whole copy, and rebuilding any revision
/// replays at most `CHECKPOINT` small changes.
#[derive(Clone, Debug, Default)]
struct History {
    /// Revisions, in order, each with how to get its timeline.
    revs: Vec<u64>,
    steps: Vec<Step>,
}

#[derive(Clone, Debug)]
enum Step {
    Whole(Arc<Timeline>),
    /// Replace `removed` clips at index `at` of the timeline before with `added`.
    Change {
        at: usize,
        removed: usize,
        added: Vec<Clip>,
    },
}

impl History {
    /// Records the timeline of revision `rev`, which came from `before`.
    fn push(&mut self, rev: u64, before: &Timeline, after: &Timeline) {
        let step = if self.steps.len().is_multiple_of(CHECKPOINT) {
            Step::Whole(Arc::new(after.clone()))
        } else {
            let (old, new) = (&before.clips, &after.clips);
            let same_start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
            let most_end = old.len().min(new.len()) - same_start;
            let same_end = old
                .iter()
                .rev()
                .zip(new.iter().rev())
                .take(most_end)
                .take_while(|(a, b)| a == b)
                .count();
            Step::Change {
                at: same_start,
                removed: old.len() - same_start - same_end,
                added: new[same_start..new.len() - same_end].to_vec(),
            }
        };
        self.revs.push(rev);
        self.steps.push(step);
    }

    /// The timeline at `rev`: the one from the last revision at or before it.
    fn at(&self, rev: u64) -> Option<Timeline> {
        let last = self.revs.partition_point(|&r| r <= rev).checked_sub(1)?;
        let whole = (0..=last)
            .rev()
            .find(|&i| matches!(self.steps[i], Step::Whole(_)))?;
        let Step::Whole(base) = &self.steps[whole] else {
            unreachable!("found a whole timeline");
        };
        let mut timeline = Timeline::clone(base);
        for step in &self.steps[whole + 1..=last] {
            if let Step::Change { at, removed, added } = step {
                timeline
                    .clips
                    .splice(*at..*at + *removed, added.iter().cloned());
            }
        }
        Some(timeline)
    }
}

/// An op worked out against the project but not kept yet. See `Editor::stage`.
pub struct Staged {
    next: Project,
    summary: String,
    before: Frame,
    kind: Kind,
}

impl Staged {
    /// The revision this change will be.
    pub fn rev(&self) -> u64 {
        self.next.rev
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Undo,
    Redo,
    Timeline,
    Other,
}

/// A project plus its history. The engine has one per open project.
#[derive(Clone, Debug)]
pub struct Editor {
    pub project: Project,
    history: History,
    /// Revisions that undo returns to, most recent last.
    undo: Vec<u64>,
    redo: Vec<u64>,
}

impl Editor {
    pub fn new(project: Project) -> Editor {
        let mut history = History::default();
        history.push(project.rev, &project.timeline, &project.timeline);
        Editor {
            project,
            history,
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
            editor.replay_one(&op)?;
        }
        Ok(editor)
    }

    /// The timeline as it was at revision `rev`.
    pub fn timeline_at(&self, rev: u64) -> Option<Timeline> {
        self.history.at(rev)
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
        let staged = self.stage(op)?;
        Ok(Change {
            rev: self.project.rev,
            summary: staged.summary,
            before: staged.before,
            after: staged.next.timeline.len(),
        })
    }

    /// Applies `op` as one new revision. On error nothing changes.
    pub fn apply(&mut self, op: Op) -> Result<Change> {
        let staged = self.stage(&op)?;
        Ok(self.install(staged))
    }

    /// Works out the project after `op` on a copy, so a failed op changes
    /// nothing. `install` keeps it; dropping it throws it away. The engine
    /// writes the journal in between.
    pub fn stage(&self, op: &Op) -> Result<Staged> {
        let mut next = self.project.clone();
        let before = next.timeline.len();
        let summary = apply_op(&mut next, op, &|rev| self.history.at(rev))?;
        next.rev += 1;
        let kind = kind_of(op);
        refresh_markers(&mut next, op, kind);
        Ok(Staged {
            next,
            summary,
            before,
            kind,
        })
    }

    /// Keeps a staged change as the new revision.
    pub fn install(&mut self, staged: Staged) -> Change {
        let Staged {
            next,
            summary,
            before,
            kind,
        } = staged;
        self.step_undo(kind, &next.timeline);
        self.project = next;
        Change {
            rev: self.project.rev,
            summary,
            before,
            after: self.project.timeline.len(),
        }
    }

    /// Applies an op read back from the journal, changing the project in
    /// place instead of on a copy. Only for opening: on an error the editor
    /// is left half changed, and opening fails.
    pub fn replay_one(&mut self, op: &Op) -> Result<Change> {
        let kind = kind_of(op);
        let before_timeline = (kind != Kind::Other).then(|| self.project.timeline.clone());
        let before = self.project.timeline.len();
        let summary = apply_op(&mut self.project, op, &|rev| self.history.at(rev))?;
        if let Some(before_timeline) = before_timeline {
            let after = std::mem::take(&mut self.project.timeline);
            // Undo bookkeeping works from the revision before, so put back
            // its timeline for a moment.
            self.project.timeline = before_timeline;
            self.step_undo(kind, &after);
            self.project.timeline = after;
        }
        self.project.rev += 1;
        refresh_markers(&mut self.project, op, kind);
        Ok(Change {
            rev: self.project.rev,
            summary,
            before,
            after: self.project.timeline.len(),
        })
    }

    /// Moves the undo and redo stacks for a change of `kind` and records the
    /// new timeline. `self.project` is still the revision before.
    fn step_undo(&mut self, kind: Kind, after: &Timeline) {
        if kind == Kind::Other {
            return;
        }
        let current = self.project.rev;
        match kind {
            Kind::Undo => {
                self.undo.pop();
                self.redo.push(current);
            }
            Kind::Redo => {
                self.redo.pop();
                self.undo.push(current);
            }
            _ => {
                self.undo.push(current);
                self.redo.clear();
            }
        }
        self.history.push(current + 1, &self.project.timeline, after);
    }
}

fn kind_of(op: &Op) -> Kind {
    match op {
        Op::Undo { .. } => Kind::Undo,
        Op::Redo { .. } => Kind::Redo,
        op if op.is_timeline_edit() => Kind::Timeline,
        _ => Kind::Other,
    }
}

/// Markers only move when the timeline does. A new marker gets its own
/// place; other changes leave every marker where it was.
fn refresh_markers(p: &mut Project, op: &Op, kind: Kind) {
    if kind != Kind::Other {
        p.refresh_seen();
    } else if let Op::Mark { marker } = op
        && let Some(i) = p.markers.iter().position(|m| m.id == marker.id)
    {
        p.refresh_seen_of(i);
    }
}

/// Applies a timeline edit to a scratch copy of a project, to resolve the
/// items of a batch one after another. Undo, redo and restore need the
/// history, so they fail here.
pub fn apply_to(p: &mut Project, op: &Op) -> Result<String> {
    apply_op(p, op, &|_| None)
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
        Op::Speed { ranges, speed } => {
            let changed = p.timeline.set_speed(ranges, *speed, &mut p.ids)?;
            format!(
                "speed {}, {}, {} changed",
                format_speed(*speed),
                count(ranges.len(), "range"),
                count(changed, "clip")
            )
        }
        Op::Fit { range, length } => {
            let speed = p.timeline.fit(*range, *length, &mut p.ids)?;
            format!(
                "fit {} to {}s, {}",
                format_range(*range, fps),
                format_seconds(*length, fps),
                format_speed(speed)
            )
        }
        Op::Hold { at, length } => {
            let id = p.timeline.hold(*at, *length, &mut p.ids)?;
            format!(
                "hold {id} at {}, +{}s",
                format_time(*at, fps),
                format_seconds(*length, fps)
            )
        }
        Op::Voice { voice } => {
            if p.voice(&voice.id).is_some() {
                return Err(Error::BadArgs(format!("voice line `{}` already exists", voice.id)));
            }
            if voice.is_empty() {
                return Err(Error::BadArgs(format!("voice line `{}` has no sound", voice.id)));
            }
            p.ids.voice = p.ids.voice.max(id_number(&voice.id));
            p.voices.push(voice.clone());
            format!("voice {} from {}, {}s", voice.id, voice.source, format_seconds(voice.len(), fps))
        }
        Op::Revoice { voice, at } => {
            let v = p
                .voices
                .iter_mut()
                .find(|v| &v.id == voice)
                .ok_or_else(|| Error::NotFound(format!("no voice line `{voice}`")))?;
            v.at = at.clone();
            format!("voice {voice} moved")
        }
        Op::Unvoice { voices } => {
            for id in voices {
                if p.voice(id).is_none() {
                    return Err(Error::NotFound(format!("no voice line `{id}`")));
                }
            }
            p.voices.retain(|v| !voices.contains(&v.id));
            format!("unvoice {}", voices.join(" "))
        }
        Op::Mix { voices, mix } => {
            mix.check()?;
            for id in voices {
                if p.voice(id).is_none() {
                    return Err(Error::NotFound(format!("no voice line `{id}`")));
                }
            }
            for v in p.voices.iter_mut().filter(|v| voices.contains(&v.id)) {
                mix.apply(v);
            }
            format!("mix {}", voices.join(" "))
        }
        Op::Zoom { zoom } => {
            if p.zoom(&zoom.id).is_some() {
                return Err(Error::BadArgs(format!("zoom `{}` already exists", zoom.id)));
            }
            zoom.check()?;
            p.ids.zoom = p.ids.zoom.max(id_number(&zoom.id));
            p.zooms.push(zoom.clone());
            format!(
                "zoom {} {}x at {:.2},{:.2}",
                zoom.id,
                crate::effects::format_scale(zoom.scale),
                zoom.x,
                zoom.y
            )
        }
        Op::Rezoom { zooms, change } => {
            for id in zooms {
                if p.zoom(id).is_none() {
                    return Err(Error::NotFound(format!("no zoom `{id}`")));
                }
            }
            for z in p.zooms.iter_mut().filter(|z| zooms.contains(&z.id)) {
                change.apply(z);
                z.check()?;
            }
            format!("zoom {} changed", zooms.join(" "))
        }
        Op::Unzoom { zooms } => {
            for id in zooms {
                if p.zoom(id).is_none() {
                    return Err(Error::NotFound(format!("no zoom `{id}`")));
                }
            }
            p.zooms.retain(|z| !zooms.contains(&z.id));
            format!("unzoom {}", zooms.join(" "))
        }
        Op::Transition { at, transition } => {
            if let Some(t) = transition
                && t.frames < 1
            {
                return Err(Error::BadArgs("a transition needs at least one frame".into()));
            }
            let end = p.timeline.len();
            let starts: Vec<Frame> = p.timeline.placed().map(|(s, _)| s).collect();
            for &t in at {
                if t != end && starts.binary_search(&t).is_err() {
                    return Err(Error::BadArgs(format!(
                        "{} is not a cut. A transition goes where a clip starts, or at the end",
                        format_time(t, fps)
                    )));
                }
            }
            for &t in at {
                if t == end
                    && let Some(last) = p.timeline.clips.last_mut()
                {
                    last.ending = *transition;
                }
                if let Ok(i) = starts.binary_search(&t) {
                    p.timeline.clips[i].transition = *transition;
                }
            }
            let what = transition.map_or("none".to_string(), |t| {
                format!("{} {}s", t.kind.name(), format_seconds(t.frames, fps))
            });
            format!("transition {what} at {}", count(at.len(), "cut"))
        }
        Op::Look { look } => {
            if let Some(look) = look {
                look.check()?;
            }
            p.look = look.clone();
            match look {
                Some(_) => "look set".to_string(),
                None => "look off".to_string(),
            }
        }
        Op::Subtitles { remove, add } => {
            for id in remove {
                if p.subtitle(id).is_none() {
                    return Err(Error::NotFound(format!("no subtitle `{id}`")));
                }
            }
            p.subtitles.retain(|s| !remove.contains(&s.id));
            for s in add {
                if p.subtitle(&s.id).is_some() {
                    return Err(Error::BadArgs(format!("subtitle `{}` already exists", s.id)));
                }
                if s.text.trim().is_empty() {
                    return Err(Error::BadArgs("a subtitle needs some words".into()));
                }
                p.ids.subtitle = p.ids.subtitle.max(id_number(&s.id));
                p.subtitles.push(s.clone());
            }
            match (remove.len(), add.len()) {
                (0, n) => format!("subtitle {}", count(n, "cue")),
                (n, 0) => format!("unsubtitle {}", count(n, "cue")),
                (r, a) => format!("subtitles: {} out, {} in", count(r, "cue"), count(a, "cue")),
            }
        }
        Op::Resubtitle { id, text, on } => {
            let s = p
                .subtitles
                .iter_mut()
                .find(|s| &s.id == id)
                .ok_or_else(|| Error::NotFound(format!("no subtitle `{id}`")))?;
            if let Some(text) = text {
                if text.trim().is_empty() {
                    return Err(Error::BadArgs("a subtitle needs some words".into()));
                }
                s.text = text.clone();
            }
            if let Some(on) = on {
                s.on = on.clone();
            }
            format!("subtitle {id} changed")
        }
        Op::SubtitleStyle { style } => {
            style.check()?;
            p.subtitle_style = Some(style.clone());
            "subtitle style set".to_string()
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
    fn history_gives_back_every_revision() {
        let mut e = editor();
        e.apply(Op::Split {
            at: (1..30).map(|i| i * 10).collect(),
        })
        .unwrap();
        let mut seen = vec![(e.project.rev, e.project.timeline.clone())];
        let mut seed: u64 = 11;
        let mut next = |below: i64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % below as u64) as i64
        };
        // Enough edits to cross several whole copies, with marker changes
        // between that leave the timeline alone.
        for i in 0..150 {
            let len = e.project.timeline.len();
            let op = match next(4) {
                0 if len > 20 => Op::Delete {
                    ranges: vec![Span::new(next(len - 10), len)],
                },
                1 if len > 20 => Op::Move {
                    range: Span::new(0, 10),
                    to: len,
                },
                2 => Op::Mute {
                    ranges: vec![Span::new(next(len.max(1)), len)],
                    muted: i % 2 == 0,
                },
                _ => Op::Insert {
                    source: "s1".into(),
                    range: Span::new(next(250), 290),
                    at: next(len + 1),
                },
            };
            e.apply(op).unwrap();
            seen.push((e.project.rev, e.project.timeline.clone()));
            if i % 7 == 0 {
                e.apply(Op::Rename {
                    name: format!("trip {i}"),
                })
                .unwrap();
            }
        }
        for (rev, timeline) in &seen {
            assert_eq!(e.timeline_at(*rev).as_ref(), Some(timeline), "rev {rev}");
            // A revision that only renamed shows the timeline before it.
            assert!(e.timeline_at(*rev + 1).is_some());
        }
        // Undo all the way back still works through the stored changes.
        for _ in 0..20 {
            e.apply(e.undo_op().unwrap()).unwrap();
        }
        let back = &seen[seen.len() - 21].1;
        assert_eq!(&e.project.timeline, back);
    }

    #[test]
    fn markers_are_placed_the_same_as_before() {
        let mut e = editor();
        e.apply(Op::Split { at: vec![50, 120, 200] }).unwrap();
        e.apply(Op::Copy {
            range: Span::new(40, 130),
            to: 0,
        })
        .unwrap();
        for (i, frame) in [0, 45, 60, 125, 250, 299].into_iter().enumerate() {
            let marker = Marker {
                id: format!("m{}", i + 1),
                at: crate::model::Anchor {
                    source: "s1".into(),
                    frame,
                },
                last: None,
                text: "x".into(),
                by: crate::model::Author::You,
                agent: None,
                status: MarkerStatus::Open,
                thread: vec![],
                rev: e.project.rev,
                seen: 0,
            };
            e.apply(Op::Mark { marker }).unwrap();
        }
        e.apply(Op::Delete {
            ranges: vec![Span::new(100, 140)],
        })
        .unwrap();
        let places = crate::timeline::Places::new(&e.project.timeline);
        for frame in 0..300 {
            assert_eq!(
                places.first("s1", frame),
                e.project.timeline.first_position_of("s1", frame),
                "frame {frame}"
            );
        }
        for m in &e.project.markers {
            if let Some(span) = e.project.place(m).span() {
                assert_eq!(m.seen, span.start, "{}", m.id);
            }
        }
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
