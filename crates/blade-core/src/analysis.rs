//! Finding stretches in measurements laid out along the timeline: still
//! pictures for `blade still`, big changes for `blade scenes`. Pure
//! functions, so the engine only has to measure and map to the timeline.

use crate::time::{Frame, Span};

/// One measured part of the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub span: Span,
    /// Share of pixels that changed during the span, 0..1.
    pub value: f32,
    /// True when the span starts a new clip. A stretch never runs across a
    /// cut, because nothing was measured between the two sides.
    pub cut: bool,
}

/// Stretches where every level is at or below `below`, at least `min`
/// frames long. Each is then shrunk by `keep` frames, half from each end,
/// so that much of it stays on the timeline when the stretches are deleted.
/// Levels must be in time order.
pub fn still(levels: &[Level], below: f32, min: Frame, keep: Frame) -> Vec<Span> {
    let mut found = Vec::new();
    let mut run: Option<Span> = None;
    for level in levels {
        let quiet = level.value <= below;
        let joins = run.is_some_and(|r| r.end == level.span.start && !level.cut);
        run = match (run, quiet) {
            (Some(r), true) if joins => Some(Span::new(r.start, level.span.end)),
            (r, quiet) => {
                if let Some(r) = r {
                    found.push(r);
                }
                quiet.then_some(level.span)
            }
        };
    }
    found.extend(run);
    found
        .into_iter()
        .filter(|r| r.len() >= min.max(1))
        .filter_map(|r| {
            let head = keep / 2;
            let span = Span::new(r.start + head, r.end - (keep - head));
            (!span.is_empty()).then_some(span)
        })
        .collect()
}

/// One change of picture: the levels above the threshold, the largest of
/// them, and the first frame after it where the picture is quiet again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub span: Span,
    pub peak: f32,
    pub settled: Frame,
}

/// Runs of levels above `above`. Runs less than `gap` frames apart merge,
/// so an animated zoom counts once. A change has settled at the first level
/// after it at or below `quiet`, or at a cut, but no more than `wait` frames
/// after its run ends. Levels must be in time order.
pub fn changes(levels: &[Level], above: f32, gap: Frame, quiet: f32, wait: Frame) -> Vec<Change> {
    let mut found: Vec<Change> = Vec::new();
    for level in levels.iter().filter(|l| l.value > above) {
        match found.last_mut() {
            Some(last) if level.span.start - last.span.end < gap.max(1) => {
                last.span = Span::new(last.span.start, level.span.end);
                last.peak = last.peak.max(level.value);
            }
            _ => found.push(Change {
                span: level.span,
                peak: level.value,
                settled: level.span.end,
            }),
        }
    }
    for change in &mut found {
        let limit = change.span.end + wait;
        change.settled = levels
            .iter()
            .filter(|l| l.span.start >= change.span.end && l.span.start <= limit)
            .find(|l| l.value <= quiet || l.cut)
            .map_or(change.span.end, |l| l.span.start);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(values: &[f32]) -> Vec<Level> {
        values
            .iter()
            .enumerate()
            .map(|(i, &value)| Level {
                span: Span::new(i as Frame * 10, i as Frame * 10 + 10),
                value,
                cut: false,
            })
            .collect()
    }

    #[test]
    fn still_finds_quiet_runs_at_least_min_long() {
        let l = levels(&[0.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.5, 0.0, 0.0]);
        assert_eq!(
            still(&l, 0.01, 20, 0),
            vec![Span::new(10, 40), Span::new(70, 90)]
        );
    }

    #[test]
    fn still_leaves_keep_frames_split_over_both_ends() {
        let l = levels(&[0.0, 0.0, 0.0, 0.5]);
        assert_eq!(still(&l, 0.01, 10, 11), vec![Span::new(5, 24)]);
        // Keeping more than the stretch drops it.
        assert!(still(&l, 0.01, 10, 30).is_empty());
    }

    #[test]
    fn still_breaks_at_cuts() {
        let mut l = levels(&[0.0, 0.0, 0.0, 0.0]);
        l[2].cut = true;
        assert_eq!(
            still(&l, 0.01, 20, 0),
            vec![Span::new(0, 20), Span::new(20, 40)]
        );
        assert!(still(&l, 0.01, 30, 0).is_empty());
    }

    #[test]
    fn changes_merge_runs_closer_than_gap() {
        let l = levels(&[0.0, 0.4, 0.6, 0.0, 0.3, 0.0, 0.0, 0.0, 0.9]);
        let found = changes(&l, 0.2, 15, 0.01, 30);
        assert_eq!(
            found,
            vec![
                Change {
                    span: Span::new(10, 50),
                    peak: 0.6,
                    settled: 50,
                },
                Change {
                    span: Span::new(80, 90),
                    peak: 0.9,
                    settled: 90,
                },
            ]
        );
    }

    #[test]
    fn changes_settle_when_the_picture_is_quiet() {
        // A zoom: one big step, then smaller ones, then still.
        let l = levels(&[0.0, 0.5, 0.1, 0.05, 0.0, 0.0]);
        assert_eq!(changes(&l, 0.2, 5, 0.01, 100)[0].settled, 40);
        // Waits no longer than `wait` after the big step.
        assert_eq!(changes(&l, 0.2, 5, 0.01, 10)[0].settled, 20);
    }
}
