//! Projects, sources, markers. See docs/spec/03-model.md.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::time::{Anchors, Fps, Frame, Span};
use crate::timeline::{Ids, Places, Timeline};
use crate::{Error, Result};

/// Where a marker is, given a way to find a source frame's first place.
fn place_by(marker: &Marker, first: impl Fn(&Anchor) -> Option<Frame>) -> Placement {
    let start = first(&marker.at);
    match &marker.last {
        None => start.map_or(Placement::Off, Placement::Point),
        Some(last) => match (start, first(last)) {
            (Some(s), Some(l)) => Placement::Range(Span::new(s.min(l), s.max(l) + 1)),
            (Some(t), None) | (None, Some(t)) => Placement::PartlyCut(t),
            (None, None) => Placement::Off,
        },
    }
}

/// Version of the project.json layout.
pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub name: String,
    pub fps: Fps,
    pub size: Size,
    pub rev: u64,
    pub sources: Vec<Source>,
    pub timeline: Timeline,
    pub markers: Vec<Marker>,
    pub ids: Ids,
    /// No frame rate was given at creation: the first video sets it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_format: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Who made a change: the person in the app, or the agent through the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    You,
    Agent,
}

/// One imported media file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub path: String,
    pub fingerprint: Fingerprint,
    /// Length in project frames.
    pub frames: Frame,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<Video>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<Audio>,
    #[serde(default)]
    pub status: SourceStatus,
}

/// Enough to notice that a file moved or changed without reading all of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    pub size: u64,
    /// Modification time, Unix milliseconds.
    pub mtime: i64,
    /// 64-bit hash of the first and last MiB, as hex.
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Native frame rate, averaged when it varies.
    pub rate: f64,
    /// Degrees clockwise from the file's display matrix: 0, 90, 180 or 270.
    pub rotation: i32,
    pub variable_rate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audio {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceStatus {
    #[default]
    Ok,
    Offline,
    Changed,
}

/// A frame of footage: a source and a frame in it. Markers pin to these.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub source: String,
    pub frame: Frame,
}

/// A comment on a frame, or on a stretch of frames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub id: String,
    /// First frame it covers.
    pub at: Anchor,
    /// Last frame it covers, for a range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Anchor>,
    pub text: String,
    pub by: Author,
    /// The agent's name, like `claude`, when `by` is agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub status: MarkerStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread: Vec<Reply>,
    /// Project revision when it was made.
    pub rev: u64,
    /// Timeline frame where it was last seen, kept for when its footage is cut.
    #[serde(default)]
    pub seen: Frame,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub by: Author,
    /// The agent's name, like `claude`, when `by` is agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub text: String,
    /// Unix milliseconds.
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkerStatus {
    Open,
    Done,
}

/// Where a marker is on the timeline now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    Point(Frame),
    Range(Span),
    /// A range with one end cut. Shown as a point at the end that is left.
    PartlyCut(Frame),
    /// Its footage is not on the timeline.
    Off,
}

impl Placement {
    pub fn span(self) -> Option<Span> {
        match self {
            Placement::Point(t) | Placement::PartlyCut(t) => Some(Span::new(t, t + 1)),
            Placement::Range(span) => Some(span),
            Placement::Off => None,
        }
    }
}

impl Project {
    pub fn new(name: impl Into<String>, fps: Fps, size: Size) -> Project {
        Project {
            format: FORMAT,
            name: name.into(),
            fps,
            size,
            rev: 0,
            sources: Vec::new(),
            timeline: Timeline::default(),
            markers: Vec::new(),
            ids: Ids::default(),
            auto_format: false,
        }
    }

    pub fn source(&self, id: &str) -> Option<&Source> {
        self.sources.iter().find(|s| s.id == id)
    }

    pub fn marker(&self, id: &str) -> Option<&Marker> {
        self.markers.iter().find(|m| m.id == id)
    }

    pub fn marker_mut(&mut self, id: &str) -> Result<&mut Marker> {
        self.markers
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or_else(|| Error::NotFound(format!("no marker `{id}`")))
    }

    /// The footage showing at timeline frame `t`.
    pub fn anchor_at(&self, t: Frame) -> Option<Anchor> {
        let (i, offset) = self.timeline.locate(t)?;
        let clip = &self.timeline.clips[i];
        Some(Anchor {
            source: clip.source.clone(),
            frame: clip.source_at(offset),
        })
    }

    /// Where a marker is now. Copied footage uses its first appearance.
    pub fn place(&self, marker: &Marker) -> Placement {
        place_by(marker, |a| self.timeline.first_position_of(&a.source, a.frame))
    }

    /// Updates where each marker was last seen. Called after every change to
    /// the timeline. Looks clips up by source, so it stays fast with many
    /// markers on many clips.
    pub fn refresh_seen(&mut self) {
        if self.markers.is_empty() {
            return;
        }
        let places = Places::new(&self.timeline);
        let seen: Vec<Option<Frame>> = self
            .markers
            .iter()
            .map(|m| {
                place_by(m, |a| places.first(&a.source, a.frame))
                    .span()
                    .map(|s| s.start)
            })
            .collect();
        for (marker, frame) in self.markers.iter_mut().zip(seen) {
            if let Some(frame) = frame {
                marker.seen = frame;
            }
        }
    }

    /// Updates where the marker at `index` was last seen, after it was added.
    pub fn refresh_seen_of(&mut self, index: usize) {
        let Some(marker) = self.markers.get(index) else {
            return;
        };
        if let Some(span) = self.place(marker).span() {
            self.markers[index].seen = span.start;
        }
    }
}

impl Anchors for Project {
    fn end(&self) -> Frame {
        self.timeline.len()
    }

    fn span(&self, id: &str) -> Option<Span> {
        match id.as_bytes().first() {
            Some(b'c') => self.timeline.span_of(id),
            Some(b'm') => self.marker(id).and_then(|m| self.place(m).span()),
            _ => None,
        }
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl FromStr for Size {
    type Err = Error;

    /// `1920x1080`.
    fn from_str(text: &str) -> Result<Size> {
        let bad = || {
            Error::BadArgs(format!(
                "`{text}` is not a size. Use WIDTHxHEIGHT, like 1920x1080."
            ))
        };
        let (w, h) = text.split_once('x').ok_or_else(bad)?;
        let width: u32 = w.parse().map_err(|_| bad())?;
        let height: u32 = h.parse().map_err(|_| bad())?;
        if width == 0 || height == 0 || width % 2 == 1 || height % 2 == 1 {
            return Err(bad());
        }
        Ok(Size { width, height })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Clip;

    fn project() -> Project {
        let mut p = Project::new(
            "test",
            Fps::new(30, 1),
            Size {
                width: 1920,
                height: 1080,
            },
        );
        p.timeline.clips = vec![
            Clip {
                id: "c1".into(),
                source: "s1".into(),
                src_in: 0,
                src_out: 300,
                length: None,
                muted: false,
            },
            Clip {
                id: "c2".into(),
                source: "s2".into(),
                src_in: 0,
                src_out: 300,
                length: None,
                muted: false,
            },
        ];
        p.ids.clip = 2;
        p
    }

    fn marker(id: &str, at: Frame, last: Option<Frame>) -> Marker {
        Marker {
            id: id.into(),
            at: Anchor {
                source: "s1".into(),
                frame: at,
            },
            last: last.map(|frame| Anchor {
                source: "s1".into(),
                frame,
            }),
            text: "cut this".into(),
            by: Author::You,
            agent: None,
            status: MarkerStatus::Open,
            thread: vec![],
            rev: 0,
            seen: 0,
        }
    }

    #[test]
    fn markers_follow_their_footage() {
        let mut p = project();
        p.markers.push(marker("m1", 200, None));
        assert_eq!(p.place(&p.markers[0]), Placement::Point(200));
        let mut ids = p.ids.clone();
        p.timeline.delete(&[Span::new(0, 50)], &mut ids);
        assert_eq!(p.place(&p.markers[0]), Placement::Point(150));
        assert_eq!(p.span("m1"), Some(Span::new(150, 151)));
        p.timeline.delete(&[Span::new(150, 151)], &mut ids);
        assert_eq!(p.place(&p.markers[0]), Placement::Off);
    }

    #[test]
    fn range_markers_and_partial_cuts() {
        let mut p = project();
        p.markers.push(marker("m2", 100, Some(199)));
        assert_eq!(
            p.place(&p.markers[0]),
            Placement::Range(Span::new(100, 200))
        );
        p.refresh_seen();
        assert_eq!(p.markers[0].seen, 100);
        let mut ids = p.ids.clone();
        p.timeline.delete(&[Span::new(150, 250)], &mut ids);
        assert_eq!(p.place(&p.markers[0]), Placement::PartlyCut(100));
    }

    #[test]
    fn anchors_resolve_clips_and_markers() {
        let mut p = project();
        p.markers.push(marker("m1", 10, None));
        assert_eq!(p.end(), 600);
        assert_eq!(p.span("c2"), Some(Span::new(300, 600)));
        assert_eq!(p.span("m1"), Some(Span::new(10, 11)));
        assert_eq!(p.span("x1"), None);
        assert_eq!(
            p.anchor_at(310),
            Some(Anchor {
                source: "s2".into(),
                frame: 10
            })
        );
    }

    #[test]
    fn sizes() {
        assert_eq!(
            "1920x1080".parse::<Size>().unwrap(),
            Size {
                width: 1920,
                height: 1080
            }
        );
        assert!("1920".parse::<Size>().is_err());
        assert!("1919x1080".parse::<Size>().is_err());
    }
}
