//! Projects, sources, markers. See docs/spec/03-model.md.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::effects::{Look, Zoom, zoom_span};
use crate::subtitles::Subtitle;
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

/// A sound file, or part of one, laid under the picture: a line of a
/// voiceover, music, a sound effect. Pinned to the picture it starts on,
/// like a marker, and always at normal speed. Lines sit on numbered lanes;
/// a line can duck under the lines of other lanes. See docs/spec/03-model.md.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub id: String,
    pub source: String,
    #[serde(rename = "in")]
    pub src_in: Frame,
    #[serde(rename = "out")]
    pub src_out: Frame,
    /// The picture it starts on.
    pub at: Anchor,
    #[serde(default = "first_lane", skip_serializing_if = "is_first_lane")]
    pub lane: u32,
    /// Level in dB; 0 is the file as it is.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub volume: f32,
    /// How many dB it drops while a line on another lane plays.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub duck: f32,
    /// Seconds it takes to come up from silence, and to go back to it.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub fade_in: f64,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub fade_out: f64,
    /// Repeats `in..out` until the end of the picture.
    #[serde(default, rename = "loop", skip_serializing_if = "std::ops::Not::not")]
    pub repeat: bool,
}

fn first_lane() -> u32 {
    1
}
fn is_first_lane(lane: &u32) -> bool {
    *lane == 1
}
fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

/// Seconds a duck takes to come in before a line on another lane starts,
/// and to go after it ends.
pub const DUCK_IN: f64 = 0.3;
pub const DUCK_OUT: f64 = 0.6;

/// Changes to a line's level and lane; `None` keeps what it has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mix {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duck: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<f64>,
    #[serde(default, rename = "loop", skip_serializing_if = "Option::is_none")]
    pub repeat: Option<bool>,
}

impl Mix {
    pub fn is_empty(&self) -> bool {
        *self == Mix::default()
    }

    pub fn apply(&self, v: &mut Voice) {
        v.lane = self.lane.unwrap_or(v.lane);
        v.volume = self.volume.unwrap_or(v.volume);
        v.duck = self.duck.unwrap_or(v.duck);
        v.fade_in = self.fade_in.unwrap_or(v.fade_in);
        v.fade_out = self.fade_out.unwrap_or(v.fade_out);
        v.repeat = self.repeat.unwrap_or(v.repeat);
    }

    /// Lane 1 and up, levels from -60 to 12 dB, fades from 0 to 60 s.
    pub fn check(&self) -> Result<()> {
        if self.lane == Some(0) {
            return Err(Error::BadArgs("lanes count from 1".into()));
        }
        for db in [self.volume, self.duck].into_iter().flatten() {
            if !db.is_finite() || !(-60.0..=12.0).contains(&db) {
                return Err(Error::BadArgs(format!("{db}dB is out of range: use -60 to 12")));
            }
        }
        for s in [self.fade_in, self.fade_out].into_iter().flatten() {
            if !s.is_finite() || !(0.0..=60.0).contains(&s) {
                return Err(Error::BadArgs(format!("a fade of {s}s is out of range: use 0 to 60")));
            }
        }
        Ok(())
    }
}

impl Voice {
    /// Frames of the file it plays, once.
    pub fn len(&self) -> Frame {
        self.src_out - self.src_in
    }

    pub fn is_empty(&self) -> bool {
        self.len() <= 0
    }

    /// Whether it plays the file as it is: no level, no fades, no ducks.
    pub fn is_plain(&self) -> bool {
        self.volume == 0.0 && self.duck == 0.0 && self.fade_in == 0.0 && self.fade_out == 0.0
    }

    /// Its gain over the `length` seconds it plays, as points (seconds from
    /// its start, linear gain) to join with straight lines: the volume, the
    /// fades, and a duck around each span in `others` (seconds from its
    /// start) when `duck` is set. Ducks closer than their ramps merge, so
    /// the line does not swell between two others.
    pub fn gain(&self, length: f64, others: &[(f64, f64)]) -> Vec<(f64, f32)> {
        let gain = |db: f32| 10f32.powf(db / 20.0);
        let (base, low) = (gain(self.volume), gain(self.volume + self.duck));
        let mut spans: Vec<(f64, f64)> = if self.duck == 0.0 {
            Vec::new()
        } else {
            others
                .iter()
                .map(|&(a, b)| (a.max(0.0), b.min(length)))
                .filter(|(a, b)| a < b)
                .collect()
        };
        spans.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (a, b) in spans {
            match merged.last_mut() {
                Some(last) if a - DUCK_IN <= last.1 + DUCK_OUT => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        // The ducks alone, then the fades on top.
        let mut points: Vec<(f64, f32)> = vec![(0.0, base)];
        for (a, b) in merged {
            points.push(((a - DUCK_IN).max(0.0), if a - DUCK_IN <= 0.0 { low } else { base }));
            points.push((a, low));
            points.push((b, low));
            points.push(((b + DUCK_OUT).min(length), if b + DUCK_OUT >= length { low } else { base }));
        }
        points.push((length, points.last().map_or(base, |p| p.1)));
        let duck_at = |t: f64| -> f32 {
            let i = points.partition_point(|p| p.0 <= t);
            match (points.get(i.wrapping_sub(1)), points.get(i)) {
                (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * ((t - a.0) / (b.0 - a.0)) as f32,
                (Some(a), _) => a.1,
                (None, Some(b)) => b.1,
                (None, None) => base,
            }
        };
        let ramp = |t: f64, over: f64| if over > 0.0 { (t / over).clamp(0.0, 1.0) } else { 1.0 };
        let fade = |t: f64| ramp(t, self.fade_in).min(ramp(length - t, self.fade_out)) as f32;
        let mut times: Vec<f64> = points.iter().map(|p| p.0).collect();
        times.extend([0.0, self.fade_in.min(length), (length - self.fade_out).max(0.0), length]);
        times.retain(|t| (0.0..=length).contains(t));
        times.sort_by(f64::total_cmp);
        times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        times.into_iter().map(|t| (t, duck_at(t) * fade(t))).collect()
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voices: Vec<Voice>,
    /// Parts of the picture shown larger. See docs/spec/12-effects.md.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zooms: Vec<Zoom>,
    /// A frame around the picture, or none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// Text cues on the picture. See docs/spec/13-subtitles.md.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<Subtitle>,
    /// How they look; none is the default style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_style: Option<crate::subtitles::Style>,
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
            voices: Vec::new(),
            zooms: Vec::new(),
            look: None,
            subtitles: Vec::new(),
            subtitle_style: None,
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

    pub fn zoom(&self, id: &str) -> Option<&Zoom> {
        self.zooms.iter().find(|z| z.id == id)
    }

    pub fn subtitle(&self, id: &str) -> Option<&Subtitle> {
        self.subtitles.iter().find(|s| s.id == id)
    }

    pub fn voice(&self, id: &str) -> Option<&Voice> {
        self.voices.iter().find(|v| v.id == id)
    }

    /// Where a voice line plays on the timeline, or None when the picture it
    /// starts on was cut. The end can be past the end of the timeline; a
    /// line that loops ends with the timeline.
    pub fn voice_span(&self, voice: &Voice) -> Option<Span> {
        let start = self
            .timeline
            .first_position_of(&voice.at.source, voice.at.frame)?;
        let end = if voice.repeat {
            self.timeline.len().max(start + 1)
        } else {
            start + voice.len()
        };
        Some(Span::new(start, end))
    }

    /// A line's gain as it plays, in timeline seconds: its span cut at the
    /// end of the picture, and points as `Voice::gain` gives them. None
    /// when it is off the timeline.
    pub fn voice_gain(&self, voice: &Voice) -> Option<(Span, Vec<(f64, f32)>)> {
        let end = self.timeline.len();
        let span = self.voice_span(voice)?;
        let span = Span::new(span.start, span.end.min(end).max(span.start));
        let fps = self.fps.as_f64();
        let start = span.start as f64 / fps;
        let others: Vec<(f64, f64)> = self
            .voices
            .iter()
            .filter(|o| o.lane != voice.lane)
            .filter_map(|o| self.voice_span(o))
            .map(|o| (o.start as f64 / fps - start, o.end.min(end) as f64 / fps - start))
            .collect();
        let points = voice.gain(span.len() as f64 / fps, &others);
        Some((span, points.into_iter().map(|(t, g)| (t + start, g)).collect()))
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
            Some(b'z') => self.zoom(id).and_then(|z| zoom_span(&self.timeline, z)),
            Some(b't') => self.subtitle(id).and_then(|s| crate::subtitles::span(self, s)),
            // The picture a voice line plays over, up to the end.
            Some(b'v') => self
                .voice(id)
                .and_then(|v| self.voice_span(v))
                .map(|s| Span::new(s.start, s.end.min(self.timeline.len()))),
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
                transition: None,
                ending: None,
                muted: false,
            },
            Clip {
                id: "c2".into(),
                source: "s2".into(),
                src_in: 0,
                src_out: 300,
                length: None,
                transition: None,
                ending: None,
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

    fn voice(id: &str, at: Frame, frames: Frame) -> Voice {
        Voice {
            id: id.into(),
            source: "s9".into(),
            src_in: 0,
            src_out: frames,
            at: Anchor {
                source: "s1".into(),
                frame: at,
            },
            lane: 1,
            volume: 0.0,
            duck: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            repeat: false,
        }
    }

    #[test]
    fn lines_fade_and_duck_under_other_lanes() {
        let mut m = voice("v9", 0, 30);
        m.lane = 2;
        m.volume = -20.0;
        m.duck = -20.0;
        m.fade_in = 1.0;
        m.fade_out = 2.0;
        let at = |points: &[(f64, f32)], t: f64| points.iter().find(|p| (p.0 - t).abs() < 1e-6).map(|p| p.1);
        // Two lines 0.5 s apart merge into one duck; a third stands alone.
        let env = m.gain(30.0, &[(5.0, 8.0), (8.5, 10.0), (20.0, 22.0)]);
        assert_eq!(at(&env, 0.0), Some(0.0));
        assert!((at(&env, 1.0).unwrap() - 0.1).abs() < 1e-6);
        assert!((at(&env, 4.7).unwrap() - 0.1).abs() < 1e-6);
        assert!((at(&env, 5.0).unwrap() - 0.01).abs() < 1e-6);
        assert!((at(&env, 10.0).unwrap() - 0.01).abs() < 1e-6);
        assert_eq!(at(&env, 8.0), None, "no swell between merged lines");
        assert!((at(&env, 10.6).unwrap() - 0.1).abs() < 1e-6);
        assert!((at(&env, 28.0).unwrap() - 0.1).abs() < 1e-6);
        assert_eq!(at(&env, 30.0), Some(0.0));
        assert!(env.windows(2).all(|w| w[0].0 < w[1].0));
        // A line at the very start starts ducked.
        let env = m.gain(10.0, &[(0.0, 2.0)]);
        assert!(env.iter().all(|p| p.1 <= 0.1 + 1e-6));
        // No duck set: others change nothing. A plain line is flat at 1.
        m.duck = 0.0;
        assert!(m.gain(10.0, &[(4.0, 6.0)]).iter().all(|p| p.0 < 1.0 || p.0 > 8.0 || (p.1 - 0.1).abs() < 1e-6));
        assert!(voice("v1", 0, 30).gain(5.0, &[(1.0, 2.0)]).iter().all(|p| p.1 == 1.0));
    }

    #[test]
    fn a_looping_line_ducks_under_the_voice_lane() {
        let mut p = project();
        let mut music = voice("v2", 0, 60);
        music.lane = 2;
        music.duck = -10.0;
        music.repeat = true;
        p.voices = vec![voice("v1", 150, 60), music];
        // It loops to the end of the picture.
        assert_eq!(p.span("v2"), Some(Span::new(0, 600)));
        let (span, points) = p.voice_gain(p.voice("v2").unwrap()).unwrap();
        assert_eq!(span, Span::new(0, 600));
        let low = 10f32.powf(-0.5);
        // v1 plays 5 s to 7 s (30 fps): ducked there, full before the ramp.
        assert!(points.iter().any(|&(t, g)| (t - 5.0).abs() < 1e-6 && (g - low).abs() < 1e-6));
        assert!(points.iter().any(|&(t, g)| (t - 4.7).abs() < 1e-6 && (g - 1.0).abs() < 1e-6));
        // The voice line does not duck under the music.
        let (_, points) = p.voice_gain(p.voice("v1").unwrap()).unwrap();
        assert!(points.iter().all(|p| p.1 == 1.0));
    }

    #[test]
    fn voice_lines_follow_their_picture() {
        let mut p = project();
        p.voices = vec![voice("v1", 60, 90), voice("v2", 200, 120)];
        assert_eq!(p.span("v1"), Some(Span::new(60, 150)));
        // Cut a second before them: both move left with their picture.
        let mut ids = p.ids.clone();
        p.timeline.delete(&[Span::new(0, 30)], &mut ids);
        assert_eq!(p.span("v1"), Some(Span::new(30, 120)));
        assert_eq!(p.span("v2"), Some(Span::new(170, 290)));
        // Fit the picture between them to line 1's length: v2 starts as v1 ends.
        let between = Span::new(p.span("v1").unwrap().start, p.span("v2").unwrap().start);
        p.timeline.fit(between, p.voice("v1").unwrap().len(), &mut ids).unwrap();
        assert_eq!(p.span("v2").unwrap().start, p.span("v1").unwrap().end);
        // Cut the frame a line starts on: it is off the timeline.
        let start = p.span("v1").unwrap().start;
        p.timeline.delete(&[Span::new(start, start + 1)], &mut ids);
        assert_eq!(p.span("v1"), None);
        // A line past the end is cut short as a range, not as a line.
        let mut p = project();
        let mut late = voice("v3", 250, 100);
        late.at.source = "s2".into();
        p.voices = vec![late];
        assert_eq!(p.span("v3"), Some(Span::new(550, 600)));
        assert_eq!(p.voice_span(p.voice("v3").unwrap()), Some(Span::new(550, 650)));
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
