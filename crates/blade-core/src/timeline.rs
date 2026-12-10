//! One track of clips, end to end, no gaps. Every edit splits at some frames,
//! then rearranges whole clips. See docs/spec/04-editing.md.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::time::{Frame, Span};
use crate::{Error, Result};

/// A piece of one source on the timeline: source frames `in` up to, not including, `out`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub id: String,
    pub source: String,
    #[serde(rename = "in")]
    pub src_in: Frame,
    #[serde(rename = "out")]
    pub src_out: Frame,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
}

impl Clip {
    pub fn len(&self) -> Frame {
        self.src_out - self.src_in
    }

    pub fn is_empty(&self) -> bool {
        self.len() <= 0
    }

    /// Whether this clip shows frame `frame` of source `source`.
    pub fn shows(&self, source: &str, frame: Frame) -> bool {
        self.source == source && self.src_in <= frame && frame < self.src_out
    }
}

/// Hands out ids. A project never reuses one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ids {
    pub source: u32,
    pub clip: u32,
    pub marker: u32,
    pub job: u32,
}

impl Ids {
    pub fn next_source(&mut self) -> String {
        self.source += 1;
        format!("s{}", self.source)
    }
    pub fn next_clip(&mut self) -> String {
        self.clip += 1;
        format!("c{}", self.clip)
    }
    pub fn next_marker(&mut self) -> String {
        self.marker += 1;
        format!("m{}", self.marker)
    }
    pub fn next_job(&mut self) -> String {
        self.job += 1;
        format!("j{}", self.job)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Timeline {
    pub clips: Vec<Clip>,
}

impl Timeline {
    /// Length in frames. Positions are never stored, always summed.
    pub fn len(&self) -> Frame {
        self.clips.iter().map(Clip::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    /// Each clip with the frame it starts at.
    pub fn placed(&self) -> impl Iterator<Item = (Frame, &Clip)> {
        self.clips.iter().scan(0, |start, clip| {
            let at = *start;
            *start += clip.len();
            Some((at, clip))
        })
    }

    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.clips.iter().position(|clip| clip.id == id)
    }

    /// Where a clip sits on the timeline.
    pub fn span_of(&self, id: &str) -> Option<Span> {
        self.placed()
            .find(|(_, clip)| clip.id == id)
            .map(|(start, clip)| Span::new(start, start + clip.len()))
    }

    /// The clip showing frame `t`, and how far into it `t` is.
    pub fn locate(&self, t: Frame) -> Option<(usize, Frame)> {
        self.placed()
            .enumerate()
            .find(|(_, (start, clip))| *start <= t && t < start + clip.len())
            .map(|(i, (start, _))| (i, t - start))
    }

    /// Every place a source frame shows on the timeline, in order.
    pub fn positions_of(&self, source: &str, frame: Frame) -> Vec<Frame> {
        self.placed()
            .filter(|(_, clip)| clip.shows(source, frame))
            .map(|(start, clip)| start + frame - clip.src_in)
            .collect()
    }

    /// The first place a source frame shows on the timeline.
    pub fn first_position_of(&self, source: &str, frame: Frame) -> Option<Frame> {
        self.placed()
            .find(|(_, clip)| clip.shows(source, frame))
            .map(|(start, clip)| start + frame - clip.src_in)
    }

    /// Splits at the edges of `ranges`, which `normalize` has sorted and
    /// merged, in one pass. Returns, for each clip after the splits, whether
    /// it lies inside a range. Gives new clips the same ids as calling
    /// `split` at each edge from left to right would.
    fn split_at_edges(&mut self, ranges: &[Span], ids: &mut Ids) -> Vec<bool> {
        let mut edges = ranges.iter().flat_map(|r| [r.start, r.end]).peekable();
        let mut clips = Vec::with_capacity(self.clips.len() + ranges.len() * 2);
        let mut inside = Vec::with_capacity(clips.capacity());
        let mut next_range = 0;
        let mut is_inside = |at: Frame| {
            while next_range < ranges.len() && ranges[next_range].end <= at {
                next_range += 1;
            }
            ranges.get(next_range).is_some_and(|r| r.contains(at))
        };
        let mut start = 0;
        for mut clip in std::mem::take(&mut self.clips) {
            let end = start + clip.len();
            while let Some(&t) = edges.peek() {
                if t <= start {
                    edges.next();
                    continue;
                }
                if t >= end {
                    break;
                }
                let mut right = clip.clone();
                right.id = ids.next_clip();
                right.src_in += t - start;
                clip.src_out = right.src_in;
                inside.push(is_inside(start));
                clips.push(clip);
                clip = right;
                start = t;
                edges.next();
            }
            inside.push(is_inside(start));
            clips.push(clip);
            start = end;
        }
        self.clips = clips;
        inside
    }

    /// Makes `t` a clip boundary and returns the index of the clip that starts
    /// there, or the clip count when `t` is the end. The left part of a split
    /// clip keeps its id. Calling it again at the same frame changes nothing.
    pub fn split(&mut self, t: Frame, ids: &mut Ids) -> usize {
        let mut start = 0;
        for i in 0..self.clips.len() {
            let len = self.clips[i].len();
            if t <= start {
                return i;
            }
            if t < start + len {
                let mut right = self.clips[i].clone();
                right.id = ids.next_clip();
                right.src_in += t - start;
                self.clips[i].src_out = right.src_in;
                self.clips.insert(i + 1, right);
                return i + 1;
            }
            start += len;
        }
        self.clips.len()
    }

    /// Removes the frames in `ranges` and closes the gaps. All ranges refer to
    /// the timeline before the call. Returns the number of frames removed.
    pub fn delete(&mut self, ranges: &[Span], ids: &mut Ids) -> Frame {
        let ranges = normalize(ranges, self.len());
        if ranges.is_empty() {
            return 0;
        }
        let inside = self.split_at_edges(&ranges, ids);
        let mut removed = 0;
        let mut flags = inside.into_iter();
        self.clips.retain(|clip| {
            let cut = flags.next().unwrap_or(false);
            if cut {
                removed += clip.len();
            }
            !cut
        });
        removed
    }

    /// Removes everything outside `ranges`. Fails if no range touches the
    /// timeline, because that would delete everything.
    pub fn keep(&mut self, ranges: &[Span], ids: &mut Ids) -> Result<Frame> {
        let len = self.len();
        let kept = normalize(ranges, len);
        if kept.is_empty() {
            return Err(Error::OutOfRange(
                "none of the ranges to keep are on the timeline".into(),
            ));
        }
        let mut drop = Vec::new();
        let mut at = 0;
        for range in kept {
            if range.start > at {
                drop.push(Span::new(at, range.start));
            }
            at = range.end;
        }
        if at < len {
            drop.push(Span::new(at, len));
        }
        Ok(self.delete(&drop, ids))
    }

    /// Takes the frames in `range` out and puts them back at `to`, where `to`
    /// refers to the timeline before the move.
    pub fn move_range(&mut self, range: Span, to: Frame, ids: &mut Ids) -> Result<()> {
        self.check_range(range)?;
        self.check_point(to)?;
        if range.start < to && to < range.end {
            return Err(Error::BadArgs(
                "--to falls inside the range being moved".into(),
            ));
        }
        if to == range.start || to == range.end {
            return Ok(());
        }
        let (a, b, t) = self.split_three(range, to, ids);
        let moved: Vec<Clip> = self.clips.drain(a..b).collect();
        let at = if t >= b { t - (b - a) } else { t };
        self.clips.splice(at..at, moved);
        Ok(())
    }

    /// Like move, but leaves the original in place. Copies get new ids.
    pub fn copy_range(&mut self, range: Span, to: Frame, ids: &mut Ids) -> Result<()> {
        self.check_range(range)?;
        self.check_point(to)?;
        let (a, b, t) = self.split_three(range, to, ids);
        let copies: Vec<Clip> = self.clips[a..b]
            .iter()
            .map(|clip| Clip {
                id: ids.next_clip(),
                ..clip.clone()
            })
            .collect();
        self.clips.splice(t..t, copies);
        Ok(())
    }

    /// Places source frames `src` at timeline frame `at`. Returns the new clip's id.
    pub fn insert(
        &mut self,
        at: Frame,
        source: &str,
        src: Span,
        source_len: Frame,
        ids: &mut Ids,
    ) -> Result<String> {
        self.check_point(at)?;
        if src.is_empty() || src.start < 0 || src.end > source_len {
            return Err(Error::OutOfRange(format!(
                "source range {}..{} is outside the source, which has {source_len} frames",
                src.start, src.end
            )));
        }
        let i = self.split(at, ids);
        let id = ids.next_clip();
        let clip = Clip {
            id: id.clone(),
            source: source.into(),
            src_in: src.start,
            src_out: src.end,
            muted: false,
        };
        self.clips.insert(i, clip);
        Ok(id)
    }

    /// Moves a clip's edges within its source. Positive deltas move an edge later.
    pub fn trim(&mut self, id: &str, start: Frame, end: Frame, source_len: Frame) -> Result<()> {
        let i = self
            .index_of(id)
            .ok_or_else(|| Error::NotFound(format!("no clip `{id}`")))?;
        let clip = &mut self.clips[i];
        let (new_in, new_out) = (clip.src_in + start, clip.src_out + end);
        if new_in < 0 {
            return Err(Error::OutOfRange(format!(
                "--start can move back at most {} frames",
                clip.src_in
            )));
        }
        if new_out > source_len {
            return Err(Error::OutOfRange(format!(
                "--end can move forward at most {} frames",
                source_len - clip.src_out
            )));
        }
        if new_in >= new_out {
            return Err(Error::OutOfRange(format!(
                "the clip would have no frames left. It has {}.",
                clip.len()
            )));
        }
        clip.src_in = new_in;
        clip.src_out = new_out;
        Ok(())
    }

    /// Sets the muted flag on the frames in `ranges`. Returns how many clips changed.
    pub fn set_muted(&mut self, ranges: &[Span], muted: bool, ids: &mut Ids) -> usize {
        let ranges = normalize(ranges, self.len());
        if ranges.is_empty() {
            return 0;
        }
        let inside = self.split_at_edges(&ranges, ids);
        let mut changed = 0;
        for (clip, inside) in self.clips.iter_mut().zip(inside) {
            if inside && clip.muted != muted {
                clip.muted = muted;
                changed += 1;
            }
        }
        changed
    }

    /// Splits at both range edges and at `to`, then returns their clip indexes.
    fn split_three(&mut self, range: Span, to: Frame, ids: &mut Ids) -> (usize, usize, usize) {
        for t in [range.start, range.end, to] {
            self.split(t, ids);
        }
        // Splits move indexes but not frames, so look them up once all are done.
        (
            self.split(range.start, ids),
            self.split(range.end, ids),
            self.split(to, ids),
        )
    }

    fn check_range(&self, range: Span) -> Result<()> {
        if range.is_empty() || range.start < 0 || range.end > self.len() {
            return Err(Error::OutOfRange(format!(
                "range {}..{} is not inside the timeline, which has {} frames",
                range.start,
                range.end,
                self.len()
            )));
        }
        Ok(())
    }

    fn check_point(&self, t: Frame) -> Result<()> {
        if t < 0 || t > self.len() {
            return Err(Error::OutOfRange(format!(
                "frame {t} is outside the timeline, which has {} frames",
                self.len()
            )));
        }
        Ok(())
    }
}

/// Where each source's frames show on a timeline, built once to look up
/// many source frames, like every marker after an edit.
pub struct Places<'a> {
    by_source: HashMap<&'a str, Runs>,
}

/// One source's clips as (in, out, timeline start), sorted by `in`, and the
/// furthest `out` among each clip and those before it.
#[derive(Default)]
struct Runs {
    clips: Vec<(Frame, Frame, Frame)>,
    reach: Vec<Frame>,
}

impl<'a> Places<'a> {
    pub fn new(timeline: &'a Timeline) -> Places<'a> {
        let mut by_source: HashMap<&str, Runs> = HashMap::new();
        for (start, clip) in timeline.placed() {
            by_source
                .entry(clip.source.as_str())
                .or_default()
                .clips
                .push((clip.src_in, clip.src_out, start));
        }
        for runs in by_source.values_mut() {
            runs.clips.sort_unstable();
            let mut furthest = Frame::MIN;
            runs.reach = runs
                .clips
                .iter()
                .map(|&(_, out, _)| {
                    furthest = furthest.max(out);
                    furthest
                })
                .collect();
        }
        Places { by_source }
    }

    /// The same as `Timeline::first_position_of`.
    pub fn first(&self, source: &str, frame: Frame) -> Option<Frame> {
        let runs = self.by_source.get(source)?;
        let mut j = runs.clips.partition_point(|&(src_in, _, _)| src_in <= frame);
        let mut best: Option<Frame> = None;
        // Walk back through clips that start at or before `frame`, until no
        // earlier clip reaches it. Footage used once stops after one step.
        while j > 0 {
            j -= 1;
            if runs.reach[j] <= frame {
                break;
            }
            let (src_in, src_out, start) = runs.clips[j];
            if frame < src_out {
                let at = start + frame - src_in;
                best = Some(best.map_or(at, |b| b.min(at)));
            }
        }
        best
    }
}

/// Clamps ranges to `0..len`, drops empty ones, sorts them and merges overlaps.
pub fn normalize(ranges: &[Span], len: Frame) -> Vec<Span> {
    let mut spans: Vec<Span> = ranges
        .iter()
        .map(|r| Span::new(r.start.max(0), r.end.min(len)))
        .filter(|r| !r.is_empty())
        .collect();
    spans.sort_by_key(|r| r.start);
    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start <= last.end => last.end = last.end.max(span.end),
            _ => merged.push(span),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A timeline from (source, in, out) triples, with ids c1, c2, ...
    fn timeline(parts: &[(&str, Frame, Frame)]) -> (Timeline, Ids) {
        let mut ids = Ids::default();
        let clips = parts
            .iter()
            .map(|&(source, src_in, src_out)| Clip {
                id: ids.next_clip(),
                source: source.into(),
                src_in,
                src_out,
                muted: false,
            })
            .collect();
        (Timeline { clips }, ids)
    }

    /// The timeline as "id source in..out" strings, for short asserts.
    fn shape(t: &Timeline) -> Vec<String> {
        t.clips
            .iter()
            .map(|c| {
                format!(
                    "{} {} {}..{}{}",
                    c.id,
                    c.source,
                    c.src_in,
                    c.src_out,
                    if c.muted { " muted" } else { "" }
                )
            })
            .collect()
    }

    #[test]
    fn split_keeps_left_id_and_is_idempotent() {
        let (mut t, mut ids) = timeline(&[("s1", 0, 300)]);
        assert_eq!(t.split(100, &mut ids), 1);
        assert_eq!(t.split(100, &mut ids), 1);
        assert_eq!(t.split(0, &mut ids), 0);
        assert_eq!(t.split(300, &mut ids), 2);
        assert_eq!(shape(&t), ["c1 s1 0..100", "c2 s1 100..300"]);
        assert_eq!(t.len(), 300);
    }

    #[test]
    fn delete_matches_the_spec_example() {
        let (mut t, mut ids) = timeline(&[("s1", 0, 300)]);
        let removed = t.delete(&[Span::new(100, 150), Span::new(200, 220)], &mut ids);
        assert_eq!(removed, 70);
        assert_eq!(
            shape(&t),
            ["c1 s1 0..100", "c3 s1 150..200", "c5 s1 220..300"]
        );
        assert_eq!(t.len(), 230);
    }

    #[test]
    fn delete_ranges_refer_to_the_timeline_before_the_call() {
        let (mut t, mut ids) = timeline(&[("s1", 0, 100), ("s2", 0, 100)]);
        // Given in reverse order, overlapping, and partly past the end.
        t.delete(
            &[Span::new(150, 250), Span::new(10, 20), Span::new(15, 30)],
            &mut ids,
        );
        assert_eq!(shape(&t), ["c1 s1 0..10", "c4 s1 30..100", "c2 s2 0..50"]);
    }

    #[test]
    fn delete_whole_clip_and_across_clips() {
        let (mut t, mut ids) = timeline(&[("s1", 0, 100), ("s2", 0, 100), ("s3", 0, 100)]);
        t.delete(&[Span::new(50, 250)], &mut ids);
        assert_eq!(shape(&t), ["c1 s1 0..50", "c5 s3 50..100"]);
    }

    #[test]
    fn keep_deletes_the_complement() {
        let (mut t, mut ids) = timeline(&[("s1", 0, 300)]);
        let removed = t
            .keep(&[Span::new(50, 100), Span::new(200, 250)], &mut ids)
            .unwrap();
        assert_eq!(removed, 200);
        assert_eq!(t.len(), 100);
        assert_eq!(
            t.clips
                .iter()
                .map(|c| (c.src_in, c.src_out))
                .collect::<Vec<_>>(),
            [(50, 100), (200, 250)]
        );
        assert!(t.keep(&[Span::new(500, 600)], &mut ids).is_err());
    }

    #[test]
    fn move_to_start_and_to_end() {
        let (mut t, mut ids) = timeline(&[("a", 0, 10), ("b", 0, 10), ("c", 0, 10)]);
        t.move_range(Span::new(20, 30), 0, &mut ids).unwrap();
        assert_eq!(shape(&t), ["c3 c 0..10", "c1 a 0..10", "c2 b 0..10"]);
        t.move_range(Span::new(0, 10), 30, &mut ids).unwrap();
        assert_eq!(shape(&t), ["c1 a 0..10", "c2 b 0..10", "c3 c 0..10"]);
    }

    #[test]
    fn move_part_of_a_clip() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        t.move_range(Span::new(60, 80), 10, &mut ids).unwrap();
        assert_eq!(t.len(), 100);
        let order: Vec<_> = t.clips.iter().map(|c| (c.src_in, c.src_out)).collect();
        assert_eq!(order, [(0, 10), (60, 80), (10, 60), (80, 100)]);
    }

    #[test]
    fn move_rejects_a_target_inside_the_range() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        assert_eq!(
            t.move_range(Span::new(10, 50), 30, &mut ids)
                .unwrap_err()
                .code(),
            "bad_args"
        );
        let before = t.clone();
        t.move_range(Span::new(10, 50), 50, &mut ids).unwrap();
        assert_eq!(t, before);
    }

    #[test]
    fn copy_adds_new_ids() {
        let (mut t, mut ids) = timeline(&[("a", 0, 10), ("b", 0, 10)]);
        t.copy_range(Span::new(0, 10), 20, &mut ids).unwrap();
        assert_eq!(shape(&t), ["c1 a 0..10", "c2 b 0..10", "c3 a 0..10"]);
        assert_eq!(t.positions_of("a", 5), [5, 25]);
    }

    #[test]
    fn insert_splits_and_checks_the_source() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        let id = t.insert(40, "b", Span::new(0, 30), 50, &mut ids).unwrap();
        assert_eq!(id, "c3");
        assert_eq!(shape(&t), ["c1 a 0..40", "c3 b 0..30", "c2 a 40..100"]);
        assert!(t.insert(0, "b", Span::new(40, 60), 50, &mut ids).is_err());
        assert!(t.insert(500, "b", Span::new(0, 10), 50, &mut ids).is_err());
    }

    #[test]
    fn trim_moves_edges_within_the_source() {
        let (mut t, _) = timeline(&[("a", 10, 50), ("b", 0, 10)]);
        t.trim("c1", 5, -5, 100).unwrap();
        assert_eq!(shape(&t), ["c1 a 15..45", "c2 b 0..10"]);
        assert!(
            t.trim("c1", -20, 0, 100)
                .unwrap_err()
                .to_string()
                .contains("at most 15")
        );
        assert!(
            t.trim("c1", 0, 60, 100)
                .unwrap_err()
                .to_string()
                .contains("at most 55")
        );
        assert!(t.trim("c1", 30, 0, 100).is_err());
        assert_eq!(t.trim("c9", 0, 0, 100).unwrap_err().code(), "not_found");
    }

    #[test]
    fn mute_splits_at_edges() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        assert_eq!(t.set_muted(&[Span::new(20, 40)], true, &mut ids), 1);
        assert_eq!(
            shape(&t),
            ["c1 a 0..20", "c2 a 20..40 muted", "c3 a 40..100"]
        );
        assert_eq!(t.set_muted(&[Span::new(0, 100)], false, &mut ids), 1);
    }

    #[test]
    fn locate_and_positions() {
        let (t, _) = timeline(&[("a", 100, 200), ("b", 0, 50)]);
        assert_eq!(t.locate(0), Some((0, 0)));
        assert_eq!(t.locate(99), Some((0, 99)));
        assert_eq!(t.locate(100), Some((1, 0)));
        assert_eq!(t.locate(150), None);
        assert_eq!(t.positions_of("a", 150), [50]);
        assert_eq!(t.positions_of("a", 50), Vec::<Frame>::new());
        assert_eq!(t.span_of("c2"), Some(Span::new(100, 150)));
    }

    /// The plain way to delete and mute: split at each edge, then look at
    /// every clip. The one-pass versions must give the same clips and ids.
    fn delete_slow(t: &mut Timeline, ranges: &[Span], ids: &mut Ids) -> Frame {
        let ranges = normalize(ranges, t.len());
        for range in &ranges {
            t.split(range.start, ids);
            t.split(range.end, ids);
        }
        let before = t.len();
        let mut start = 0;
        t.clips.retain(|clip| {
            let at = start;
            start += clip.len();
            !ranges.iter().any(|range| range.contains(at))
        });
        before - t.len()
    }

    fn mute_slow(t: &mut Timeline, ranges: &[Span], muted: bool, ids: &mut Ids) -> usize {
        let ranges = normalize(ranges, t.len());
        for range in &ranges {
            t.split(range.start, ids);
            t.split(range.end, ids);
        }
        let mut changed = 0;
        let mut start = 0;
        for clip in &mut t.clips {
            if clip.muted != muted && ranges.iter().any(|range| range.contains(start)) {
                clip.muted = muted;
                changed += 1;
            }
            start += clip.len();
        }
        changed
    }

    #[test]
    fn one_pass_edits_match_splitting_at_each_edge() {
        let mut seed: u64 = 7;
        let mut next = |below: i64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % below as u64) as i64
        };
        for _ in 0..2000 {
            let parts: Vec<(&str, Frame, Frame)> = (0..1 + next(12))
                .map(|_| {
                    let start = next(100);
                    (["a", "b"][next(2) as usize], start, start + 1 + next(40))
                })
                .collect();
            let (mut fast, mut fast_ids) = timeline(&parts);
            for clip in fast.clips.iter_mut() {
                clip.muted = next(3) == 0;
            }
            let (mut slow, mut slow_ids) = (fast.clone(), fast_ids.clone());
            let len = fast.len();
            let ranges: Vec<Span> = (0..next(6))
                .map(|_| {
                    let start = next(len + 20) - 10;
                    Span::new(start, start + next(30))
                })
                .collect();
            if next(2) == 0 {
                let muted = next(2) == 0;
                assert_eq!(
                    fast.set_muted(&ranges, muted, &mut fast_ids),
                    mute_slow(&mut slow, &ranges, muted, &mut slow_ids)
                );
            } else {
                assert_eq!(
                    fast.delete(&ranges, &mut fast_ids),
                    delete_slow(&mut slow, &ranges, &mut slow_ids)
                );
            }
            assert_eq!(shape(&fast), shape(&slow), "ranges {ranges:?} on {parts:?}");
            assert_eq!(fast_ids.clip, slow_ids.clip);
        }
    }

    #[test]
    fn serializes_like_the_spec() {
        let (t, _) = timeline(&[("s1", 0, 10)]);
        assert_eq!(
            serde_json::to_string(&t).unwrap(),
            r#"[{"id":"c1","source":"s1","in":0,"out":10}]"#
        );
    }
}
