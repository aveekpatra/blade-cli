//! One track of clips, end to end, no gaps. Every edit splits at some frames,
//! then rearranges whole clips. See docs/spec/04-editing.md.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::effects::Transition;
use crate::time::{Frame, Span};
use crate::{Error, Result};

/// A piece of one source on the timeline: source frames `in` up to, not
/// including, `out`. At another speed than normal it takes `length` frames
/// on the timeline instead of `out - in`.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<Frame>,
    /// What happens at the cut where it starts: a dissolve, or a dip
    /// through black or white. On the first clip, a fade in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    /// A fade out at its end. Counts only while it is the last clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending: Option<Transition>,
}

/// Speeds `speed` accepts: 0.1x to 32x.
pub const SPEEDS: std::ops::RangeInclusive<f64> = 0.1..=32.0;

impl Clip {
    /// Frames on the timeline.
    pub fn len(&self) -> Frame {
        self.length.unwrap_or_else(|| self.src_len())
    }

    /// Source frames used.
    pub fn src_len(&self) -> Frame {
        self.src_out - self.src_in
    }

    pub fn is_empty(&self) -> bool {
        self.len() <= 0
    }

    /// Source frames per timeline frame: 2.0 plays twice as fast.
    pub fn speed(&self) -> f64 {
        self.src_len() as f64 / self.len() as f64
    }

    /// Whether this clip shows frame `frame` of source `source`.
    pub fn shows(&self, source: &str, frame: Frame) -> bool {
        self.source == source && self.src_in <= frame && frame < self.src_out
    }

    /// The source frame shown `offset` frames into the clip.
    pub fn source_at(&self, offset: Frame) -> Frame {
        match self.length {
            None => self.src_in + offset,
            Some(len) => self.src_in + scale(offset, self.src_len(), len),
        }
    }

    /// How far into the clip source frame `frame` shows. In a faster clip
    /// that skips it, the next frame the clip shows, or its last frame.
    pub fn offset_of(&self, frame: Frame) -> Frame {
        offset_in(self.src_in, self.src_out, self.length, frame)
    }

    /// Cuts the clip `t` frames in, keeping the left part and returning the
    /// right one with id `id`. No frame on the timeline moves: at another
    /// speed the two parts share the length, and the source splits at the
    /// frame that shows at `t`.
    fn split_off(&mut self, t: Frame, id: String) -> Clip {
        let mut right = self.clone();
        right.id = id;
        // The transition stays at the left part's start; the ending moves
        // to the right part's end.
        right.transition = None;
        self.ending = None;
        match self.length {
            None => {
                right.src_in += t;
                self.src_out = right.src_in;
            }
            Some(len) => {
                let at = self.source_at(t);
                // In slow motion both sides can show the frame at the cut.
                right.src_in = at.min(self.src_out - 1);
                self.src_out = at.max(self.src_in + 1);
                self.length = Some(t);
                right.length = Some(len - t);
                self.settle();
                right.settle();
            }
        }
        right
    }

    /// Drops `length` when it matches the source frames: normal speed.
    fn settle(&mut self) {
        if self.length == Some(self.src_len()) {
            self.length = None;
        }
    }
}

/// A speed as people write it: `2x`, `0.5x`, `1.33x`.
pub fn format_speed(speed: f64) -> String {
    let text = format!("{speed:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}x")
}

/// Reads `2x`, `0.5x`, `2`, `150%`.
pub fn parse_speed(text: &str) -> Result<f64> {
    let t = text.trim();
    let value = if let Some(n) = t.strip_suffix('%') {
        n.trim().parse::<f64>().map(|v| v / 100.0)
    } else {
        t.strip_suffix(['x', 'X'])
            .unwrap_or(t)
            .trim()
            .parse::<f64>()
    };
    match value {
        Ok(v) if v.is_finite() && SPEEDS.contains(&v) => Ok(v),
        Ok(_) => Err(Error::BadArgs(format!(
            "speed `{text}` is outside {}x to {}x",
            SPEEDS.start(),
            SPEEDS.end()
        ))),
        Err(_) => Err(Error::BadArgs(format!(
            "`{text}` is not a speed. Write it like 2x, 0.5x or 150%"
        ))),
    }
}

/// `value * num / den`, rounded down, without overflow. All are positive.
fn scale(value: Frame, num: Frame, den: Frame) -> Frame {
    (value as i128 * num as i128 / den as i128) as Frame
}

/// `Clip::offset_of` for a clip given by its parts.
fn offset_in(src_in: Frame, src_out: Frame, length: Option<Frame>, frame: Frame) -> Frame {
    let at = source_to_offset(src_in, src_out, length, frame);
    match length {
        None => at,
        Some(len) => at.min(len - 1),
    }
}

/// Where source frame `frame` starts to show, counted from the start of a
/// clip of source frames `src_in..src_out`, for `src_in <= frame <= src_out`.
/// `src_out` gives the clip's length, so a span of source frames maps to a
/// span of the timeline. In a faster clip that skips `frame`, where the next
/// frame it shows starts.
pub fn source_to_offset(
    src_in: Frame,
    src_out: Frame,
    length: Option<Frame>,
    frame: Frame,
) -> Frame {
    match length {
        None => frame - src_in,
        Some(len) => {
            let src_len = (src_out - src_in) as i128;
            let ahead = (frame - src_in) as i128 * len as i128;
            ((ahead + src_len - 1).div_euclid(src_len)) as Frame
        }
    }
}

/// Hands out ids. A project never reuses one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ids {
    pub source: u32,
    pub clip: u32,
    pub marker: u32,
    pub job: u32,
    #[serde(default)]
    pub voice: u32,
    #[serde(default)]
    pub zoom: u32,
    #[serde(default)]
    pub subtitle: u32,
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
            .map(|(start, clip)| start + clip.offset_of(frame))
            .collect()
    }

    /// The first place a source frame shows on the timeline.
    pub fn first_position_of(&self, source: &str, frame: Frame) -> Option<Frame> {
        self.placed()
            .find(|(_, clip)| clip.shows(source, frame))
            .map(|(start, clip)| start + clip.offset_of(frame))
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
                let right = clip.split_off(t - start, ids.next_clip());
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
                let right = self.clips[i].split_off(t - start, ids.next_clip());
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
            length: None,
            transition: None,
            ending: None,
        };
        self.clips.insert(i, clip);
        Ok(id)
    }

    /// Moves a clip's edges within its source. Positive deltas move an edge
    /// later. A clip at another speed keeps its speed.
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
        if let Some(len) = clip.length {
            let ratio = len as f64 / clip.src_len() as f64;
            let length = ((new_out - new_in) as f64 * ratio).round().max(1.0) as Frame;
            clip.length = Some(length);
        }
        clip.src_in = new_in;
        clip.src_out = new_out;
        clip.settle();
        Ok(())
    }

    /// Sets one speed for the frames in `range` so they last `length` frames.
    /// Each clip's length is rounded so the range adds up exactly. Returns
    /// the speed.
    pub fn fit(&mut self, range: Span, length: Frame, ids: &mut Ids) -> Result<f64> {
        self.check_range(range)?;
        if length < 1 {
            return Err(Error::BadArgs("fit to what length? It must be at least one frame".into()));
        }
        let inside = self.split_at_edges(&[range], ids);
        let picked: Vec<usize> = (0..self.clips.len()).filter(|&i| inside[i]).collect();
        let source: Frame = picked.iter().map(|&i| self.clips[i].src_len()).sum();
        let speed = source as f64 / length as f64;
        if !SPEEDS.contains(&speed) {
            let advice = if speed > *SPEEDS.end() {
                "Cut some of the range first"
            } else {
                "Hold a frame for the rest, with blade hold"
            };
            return Err(Error::OutOfRange(format!(
                "that needs {}, outside {}x to {}x. {advice}",
                format_speed(speed),
                SPEEDS.start(),
                SPEEDS.end()
            )));
        }
        // Where each clip ends, rounded, so rounding never adds up.
        let mut used = 0;
        let mut placed = 0;
        for &i in &picked {
            used += self.clips[i].src_len();
            let end = ((used as i128 * length as i128 + source as i128 / 2) / source as i128) as Frame;
            let clip = &mut self.clips[i];
            clip.length = Some((end - placed).max(1));
            clip.settle();
            placed = end;
        }
        Ok(speed)
    }

    /// Holds the frame at `t` still for `length` frames, before it, as a
    /// muted clip of that one source frame. At the end it holds the last
    /// frame. Returns the new clip's id.
    pub fn hold(&mut self, t: Frame, length: Frame, ids: &mut Ids) -> Result<String> {
        self.check_point(t)?;
        if length < 1 {
            return Err(Error::BadArgs("hold for how long? It must be at least one frame".into()));
        }
        let shown = if t < self.len() { t } else { t - 1 };
        let (i, offset) = self
            .locate(shown)
            .ok_or_else(|| Error::OutOfRange("the timeline is empty: nothing to hold".into()))?;
        let frame = self.clips[i].source_at(offset);
        let source = self.clips[i].source.clone();
        let at = self.split(t, ids);
        let id = ids.next_clip();
        let mut held = Clip {
            id: id.clone(),
            source,
            src_in: frame,
            src_out: frame + 1,
            muted: true,
            length: Some(length),
            transition: None,
            ending: None,
        };
        held.settle();
        self.clips.insert(at, held);
        Ok(id)
    }

    /// Sets the speed of the frames in `ranges`: 2.0 plays twice as fast.
    /// Each clip inside takes its source frames divided by `speed`, rounded,
    /// at least one frame. Returns how many clips changed.
    pub fn set_speed(&mut self, ranges: &[Span], speed: f64, ids: &mut Ids) -> Result<usize> {
        if !SPEEDS.contains(&speed) {
            return Err(Error::BadArgs(format!(
                "speed {speed}x is outside {}x to {}x",
                SPEEDS.start(),
                SPEEDS.end()
            )));
        }
        let ranges = normalize(ranges, self.len());
        if ranges.is_empty() {
            return Ok(0);
        }
        let inside = self.split_at_edges(&ranges, ids);
        let mut changed = 0;
        for (clip, inside) in self.clips.iter_mut().zip(inside) {
            if !inside {
                continue;
            }
            let len = (clip.src_len() as f64 / speed).round().max(1.0) as Frame;
            let before = clip.length;
            clip.length = Some(len);
            clip.settle();
            if clip.length != before {
                changed += 1;
            }
        }
        Ok(changed)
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

/// One source's clips as (in, out, timeline start, length when not at normal
/// speed), sorted by `in`, and the furthest `out` among each clip and those
/// before it.
#[derive(Default)]
struct Runs {
    clips: Vec<(Frame, Frame, Frame, Option<Frame>)>,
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
                .push((clip.src_in, clip.src_out, start, clip.length));
        }
        for runs in by_source.values_mut() {
            runs.clips.sort_unstable();
            let mut furthest = Frame::MIN;
            runs.reach = runs
                .clips
                .iter()
                .map(|&(_, out, _, _)| {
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
        let mut j = runs.clips.partition_point(|&(src_in, ..)| src_in <= frame);
        let mut best: Option<Frame> = None;
        // Walk back through clips that start at or before `frame`, until no
        // earlier clip reaches it. Footage used once stops after one step.
        while j > 0 {
            j -= 1;
            if runs.reach[j] <= frame {
                break;
            }
            let (src_in, src_out, start, length) = runs.clips[j];
            if frame < src_out {
                let at = start + offset_in(src_in, src_out, length, frame);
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
                length: None,
                transition: None,
                ending: None,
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
                    "{} {} {}..{}{}{}",
                    c.id,
                    c.source,
                    c.src_in,
                    c.src_out,
                    if c.muted { " muted" } else { "" },
                    c.length.map(|l| format!(" length {l}")).unwrap_or_default()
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
                if next(3) == 0 {
                    clip.length = Some(1 + next(60));
                    clip.settle();
                }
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
    fn speed_matches_the_spec_example() {
        let (mut t, mut ids) = timeline(&[("s1", 0, 300)]);
        assert_eq!(
            t.set_speed(&[Span::new(100, 200)], 2.0, &mut ids).unwrap(),
            1
        );
        assert_eq!(
            shape(&t),
            ["c1 s1 0..100", "c2 s1 100..200 length 50", "c3 s1 200..300"]
        );
        assert_eq!(t.len(), 250);
        assert_eq!(t.clips[1].speed(), 2.0);
        // Speed is relative to the footage, and 1x goes back to normal.
        t.set_speed(&[Span::new(100, 150)], 4.0, &mut ids).unwrap();
        assert_eq!(t.clips[1].length, Some(25));
        t.set_speed(&[Span::new(100, 125)], 1.0, &mut ids).unwrap();
        assert_eq!(t.clips[1].length, None);
        assert_eq!(t.len(), 300);
        // Slower, rounding to whole frames, at least one frame.
        let (mut t, mut ids) = timeline(&[("s1", 0, 100)]);
        t.set_speed(&[Span::new(0, 100)], 0.5, &mut ids).unwrap();
        assert_eq!(t.len(), 200);
        let (mut t, mut ids) = timeline(&[("s1", 0, 100)]);
        t.set_speed(&[Span::new(0, 100)], 3.0, &mut ids).unwrap();
        assert_eq!(t.len(), 33);
        let (mut t, mut ids) = timeline(&[("s1", 0, 3)]);
        t.set_speed(&[Span::new(0, 3)], 32.0, &mut ids).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(
            t.set_speed(&[Span::new(0, 1)], 40.0, &mut ids)
                .unwrap_err()
                .code(),
            "bad_args"
        );
    }

    #[test]
    fn frames_map_through_the_speed() {
        let fast = Clip {
            id: "c1".into(),
            source: "s1".into(),
            src_in: 100,
            src_out: 200,
            muted: false,
            length: Some(50),
            transition: None,
            ending: None,
        };
        assert_eq!(fast.source_at(0), 100);
        assert_eq!(fast.source_at(1), 102);
        assert_eq!(fast.source_at(49), 198);
        // Frame 103 is skipped at 2x: it shows at the next frame shown.
        assert_eq!(fast.offset_of(102), 1);
        assert_eq!(fast.offset_of(103), 2);
        // The last source frame is skipped too, and stays inside the clip.
        assert_eq!(fast.offset_of(199), 49);
        let slow = Clip {
            length: Some(200),
            transition: None,
            ending: None,
            ..fast.clone()
        };
        assert_eq!(slow.source_at(0), 100);
        assert_eq!(slow.source_at(1), 100);
        assert_eq!(slow.source_at(3), 101);
        assert_eq!(slow.offset_of(101), 2);
        for clip in [&fast, &slow] {
            for k in 0..clip.len() {
                let shown = clip.source_at(k);
                assert!((100..200).contains(&shown));
                // The first place a frame shows is at or before every place.
                assert!(clip.offset_of(shown) <= k);
                assert_eq!(clip.source_at(clip.offset_of(shown)), shown);
            }
        }
    }

    #[test]
    fn splitting_at_another_speed_moves_no_frame() {
        for (source_frames, length) in [(100, 50), (100, 200), (90, 60), (7, 40), (1, 5)] {
            for t in 1..length {
                let (mut tl, mut ids) = timeline(&[("s1", 0, source_frames)]);
                tl.clips[0].length = Some(length);
                tl.clips[0].settle();
                let before = tl.clips[0].clone();
                tl.split(t, &mut ids);
                let (left, right) = (&tl.clips[0], &tl.clips[1]);
                assert_eq!(left.len(), t);
                assert_eq!(right.len(), length - t);
                assert_eq!(left.src_in, 0);
                assert_eq!(right.src_out, source_frames);
                // Contiguous, or sharing one frame in slow motion.
                assert!(right.src_in == left.src_out || right.src_in + 1 == left.src_out);
                assert!(!left.is_empty() && left.src_len() > 0 && right.src_len() > 0);
                // The frame at the cut is the one that showed there before.
                assert_eq!(right.source_at(0), before.source_at(t));
                // Every frame stays within one source frame of where it was.
                for k in 0..length {
                    let now = if k < t {
                        left.source_at(k)
                    } else {
                        right.source_at(k - t)
                    };
                    assert!(
                        (now - before.source_at(k)).abs() <= 1,
                        "{source_frames}/{length} at {t}, frame {k}"
                    );
                }
            }
        }
    }

    #[test]
    fn trim_keeps_the_speed() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        t.set_speed(&[Span::new(0, 100)], 2.0, &mut ids).unwrap();
        t.trim("c1", 10, -10, 100).unwrap();
        assert_eq!(shape(&t), ["c1 a 10..90 length 40"]);
    }

    #[test]
    fn places_follow_the_speed() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100), ("a", 100, 200)]);
        t.set_speed(&[Span::new(0, 100)], 2.0, &mut ids).unwrap();
        t.set_speed(&[Span::new(50, 150)], 0.5, &mut ids).unwrap();
        let places = Places::new(&t);
        for frame in 0..200 {
            assert_eq!(
                places.first("a", frame),
                t.first_position_of("a", frame),
                "frame {frame}"
            );
        }
        assert_eq!(t.first_position_of("a", 51), Some(26));
        assert_eq!(t.first_position_of("a", 101), Some(52));
    }

    #[test]
    fn fit_lasts_exactly_the_length() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100), ("b", 0, 77), ("a", 200, 333)]);
        // f50..f250 covers parts of all three clips: 200 source frames.
        let speed = t.fit(Span::new(50, 250), 61, &mut ids).unwrap();
        assert!((speed - 200.0 / 61.0).abs() < 1e-9);
        assert_eq!(t.len(), 50 + 61 + 60);
        let inside: Frame = t.clips[1..4].iter().map(Clip::len).sum();
        assert_eq!(inside, 61);
        // Slower works too, down to 0.1x.
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        t.fit(Span::new(0, 100), 300, &mut ids).unwrap();
        assert_eq!(t.len(), 300);
        assert_eq!(t.fit(Span::new(0, 300), 5000, &mut ids).unwrap_err().code(), "out_of_range");
        assert_eq!(t.fit(Span::new(0, 300), 1, &mut ids).unwrap_err().code(), "out_of_range");
    }

    #[test]
    fn hold_adds_a_still_before_the_frame() {
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        let id = t.hold(40, 30, &mut ids).unwrap();
        assert_eq!(
            shape(&t),
            ["c1 a 0..40", &format!("{id} a 40..41 muted length 30"), "c2 a 40..100"]
        );
        assert_eq!(t.len(), 130);
        // At the end it holds the last frame.
        t.hold(130, 10, &mut ids).unwrap();
        assert_eq!(shape(&t).last().unwrap(), "c4 a 99..100 muted length 10");
        // A one-frame hold is just the frame.
        let (mut t, mut ids) = timeline(&[("a", 0, 100)]);
        t.hold(0, 1, &mut ids).unwrap();
        assert_eq!(t.clips[0].length, None);
        assert_eq!(t.len(), 101);
    }

    #[test]
    fn speeds_read_and_print() {
        assert_eq!(parse_speed("2x").unwrap(), 2.0);
        assert_eq!(parse_speed("0.5X").unwrap(), 0.5);
        assert_eq!(parse_speed("150%").unwrap(), 1.5);
        assert_eq!(parse_speed("4").unwrap(), 4.0);
        assert_eq!(parse_speed("fast").unwrap_err().code(), "bad_args");
        assert_eq!(parse_speed("0x").unwrap_err().code(), "bad_args");
        assert_eq!(parse_speed("100x").unwrap_err().code(), "bad_args");
        assert_eq!(format_speed(2.0), "2x");
        assert_eq!(format_speed(0.5), "0.5x");
        assert_eq!(format_speed(4.0 / 3.0), "1.33x");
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
