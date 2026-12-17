//! Zooms, transitions and the look, and what they do on the timeline: the
//! camera's moves, the covers and the held frames of dissolves. The app and
//! the export draw from the same `Scene`. See docs/spec/12-effects.md.
//!
//! The camera math (rectangles moved edge by edge, eased by a critically
//! damped spring) follows Reframed (MIT) and Screenize (Apache 2.0); see
//! THIRD-PARTY.md.

use serde::{Deserialize, Serialize};

use crate::model::{Anchor, Author, Project};
use crate::time::{Frame, Span};
use crate::timeline::{Timeline, source_to_offset};
use crate::{Error, Result};

/// Scales a zoom can have.
pub const SCALES: std::ops::RangeInclusive<f64> = 1.1..=8.0;
pub const DEFAULT_SCALE: f64 = 2.0;
/// Seconds the camera takes to move in and out.
pub const EASES: std::ops::RangeInclusive<f64> = 0.0..=3.0;
pub const DEFAULT_EASE: f64 = 1.0;
/// Zooms closer together than this many seconds pan from one to the next.
pub const CHAIN: f64 = 1.0;
/// Longest transition, seconds.
pub const LONGEST_TRANSITION: f64 = 5.0;
pub const DEFAULT_TRANSITION: f64 = 0.5;

fn default_ease() -> f64 {
    DEFAULT_EASE
}

/// Part of the picture shown larger for a stretch of footage.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zoom {
    pub id: String,
    /// First and last frame it covers.
    pub at: Anchor,
    pub last: Anchor,
    pub scale: f64,
    /// The point it zooms into, 0..1 across and down from the top left.
    pub x: f64,
    pub y: f64,
    /// Seconds to move in, and to move out.
    #[serde(default = "default_ease")]
    pub ease: f64,
    pub by: Author,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl Zoom {
    /// The camera while it holds.
    pub fn rect(&self) -> Rect {
        Rect::zoomed(self.x, self.y, self.scale)
    }

    pub fn check(&self) -> Result<()> {
        check_scale(self.scale)?;
        check_point(self.x, self.y)?;
        check_ease(self.ease)
    }
}

/// `2x`, `1.5x`, `2.25x`.
pub fn format_scale(scale: f64) -> String {
    let text = format!("{scale:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn check_scale(scale: f64) -> Result<()> {
    if !scale.is_finite() || !SCALES.contains(&scale) {
        return Err(Error::BadArgs(format!(
            "a zoom of {scale}x is out of range: use {}x to {}x",
            SCALES.start(),
            SCALES.end()
        )));
    }
    Ok(())
}

fn check_point(x: f64, y: f64) -> Result<()> {
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return Err(Error::BadArgs(format!(
            "the point {x},{y} is outside the picture: use 0 to 1 across and down"
        )));
    }
    Ok(())
}

fn check_ease(ease: f64) -> Result<()> {
    if !ease.is_finite() || !EASES.contains(&ease) {
        return Err(Error::BadArgs(format!(
            "an ease of {ease}s is out of range: use 0 to {}s",
            EASES.end()
        )));
    }
    Ok(())
}

/// Changes to zooms; `None` keeps what they have.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ZoomChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<f64>,
    /// New footage to cover, first and last frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Anchor>,
}

impl ZoomChange {
    pub fn is_empty(&self) -> bool {
        *self == ZoomChange::default()
    }

    pub fn apply(&self, z: &mut Zoom) {
        z.scale = self.scale.unwrap_or(z.scale);
        z.x = self.x.unwrap_or(z.x);
        z.y = self.y.unwrap_or(z.y);
        z.ease = self.ease.unwrap_or(z.ease);
        if let Some(at) = &self.at {
            z.at = at.clone();
        }
        if let Some(last) = &self.last {
            z.last = last.clone();
        }
    }
}

/// What happens at a cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransitionKind {
    Dissolve,
    Black,
    White,
}

impl TransitionKind {
    pub fn parse(text: &str) -> Result<Option<TransitionKind>> {
        match text.to_ascii_lowercase().as_str() {
            "dissolve" | "crossfade" | "fade" => Ok(Some(TransitionKind::Dissolve)),
            "black" | "dip" => Ok(Some(TransitionKind::Black)),
            "white" => Ok(Some(TransitionKind::White)),
            "none" | "cut" | "off" => Ok(None),
            _ => Err(Error::BadArgs(format!(
                "`{text}` is not a transition. Use dissolve, black, white or none"
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            TransitionKind::Dissolve => "dissolve",
            TransitionKind::Black => "black",
            TransitionKind::White => "white",
        }
    }

    /// The color it fades through at the start and end of the timeline.
    fn color(self) -> Color {
        match self {
            TransitionKind::White => Color::White,
            _ => Color::Black,
        }
    }
}

/// A transition at the start of a clip, or at the end of the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub frames: Frame,
}

/// A frame around the picture: background, padding, corners, shadow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    pub background: Background,
    /// Shares of the output's shorter side.
    pub padding: f64,
    pub radius: f64,
    /// 0 for none to 1 for strong.
    pub shadow: f64,
}

/// One color, a gradient of two or three from the top left to the bottom
/// right, or an image file that fills the frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Background {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// Named backgrounds.
pub const BACKGROUNDS: &[(&str, &[&str])] = &[
    ("graphite", &["#2b2d31", "#121316"]),
    ("dusk", &["#4b3f9e", "#d9706f"]),
    ("ocean", &["#0f4c81", "#41b3d3"]),
    ("mint", &["#1f6f5c", "#9be0c0"]),
    ("sand", &["#e9d8c2", "#b98b6b"]),
    ("paper", &["#f4f4f2"]),
    ("black", &["#000000"]),
];

impl Background {
    pub fn named(name: &str) -> Option<Background> {
        BACKGROUNDS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, colors)| Background {
                colors: colors.iter().map(|c| c.to_string()).collect(),
                image: None,
            })
    }

    /// A name, `#rrggbb`, up to three of them joined with commas, or an
    /// image file (already made absolute by the caller).
    pub fn parse(text: &str) -> Result<Background> {
        if let Some(named) = Background::named(text) {
            return Ok(named);
        }
        if text.starts_with('#') {
            let colors: Vec<String> = text.split(',').map(|c| c.trim().to_ascii_lowercase()).collect();
            if colors.len() > 3 {
                return Err(Error::BadArgs("a gradient takes at most three colors".into()));
            }
            for c in &colors {
                if parse_hex(c).is_none() {
                    return Err(Error::BadArgs(format!(
                        "`{c}` is not a color. Write it like #1d1d1f"
                    )));
                }
            }
            return Ok(Background { colors, image: None });
        }
        let names: Vec<&str> = BACKGROUNDS.iter().map(|(n, _)| *n).collect();
        Err(Error::BadArgs(format!(
            "`{text}` is not a background. Use {}, a color like #1d1d1f, two or three joined with commas, or an image file",
            names.join(", ")
        )))
    }

    /// The name it was made from, if any.
    pub fn name(&self) -> Option<&'static str> {
        if self.image.is_some() {
            return None;
        }
        BACKGROUNDS
            .iter()
            .find(|(_, colors)| colors.iter().copied().eq(self.colors.iter().map(String::as_str)))
            .map(|(n, _)| *n)
    }
}

/// `#rrggbb` as 0..1 red, green, blue.
pub fn parse_hex(text: &str) -> Option<[f64; 3]> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(|v| v as f64 / 255.0);
    Some([part(0)?, part(2)?, part(4)?])
}

impl Default for Look {
    fn default() -> Look {
        Look {
            background: Background::named("graphite").unwrap_or(Background {
                colors: vec!["#2b2d31".into()],
                image: None,
            }),
            padding: 0.06,
            radius: 0.015,
            shadow: 0.5,
        }
    }
}

impl Look {
    pub fn check(&self) -> Result<()> {
        let within = |name: &str, v: f64, top: f64| {
            if v.is_finite() && (0.0..=top).contains(&v) {
                Ok(())
            } else {
                Err(Error::BadArgs(format!("{name} {v} is out of range: use 0 to {top}")))
            }
        };
        within("padding", self.padding, 0.3)?;
        within("radius", self.radius, 0.1)?;
        within("shadow", self.shadow, 1.0)?;
        if self.background.colors.is_empty() && self.background.image.is_none() {
            return Err(Error::BadArgs("the background needs a color or an image".into()));
        }
        Ok(())
    }

    /// Where the picture sits in an output of `width` x `height` pixels,
    /// from the top left: inside the padding, its shape kept, centered.
    pub fn picture_rect(&self, width: f64, height: f64) -> Rect {
        let pad = self.padding * width.min(height);
        let (room_w, room_h) = ((width - 2.0 * pad).max(1.0), (height - 2.0 * pad).max(1.0));
        let scale = (room_w / width).min(room_h / height);
        let (w, h) = (width * scale, height * scale);
        Rect {
            x: (width - w) / 2.0,
            y: (height - h) / 2.0,
            w,
            h,
        }
    }
}

/// A rectangle. Camera rectangles are shares of the picture, 0..1 from the
/// top left; sent as `[x, y, w, h]`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f64; 4]", into = "[f64; 4]")]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl From<[f64; 4]> for Rect {
    fn from([x, y, w, h]: [f64; 4]) -> Rect {
        Rect { x, y, w, h }
    }
}

impl From<Rect> for [f64; 4] {
    fn from(r: Rect) -> [f64; 4] {
        // Six places is a millionth of the picture: plenty, and short JSON.
        let round = |v: f64| (v * 1e6).round() / 1e6;
        [round(r.x), round(r.y), round(r.w), round(r.h)]
    }
}

impl Rect {
    pub const FULL: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    /// `1/scale` wide and high, centered on (x, y), moved inside the picture.
    pub fn zoomed(x: f64, y: f64, scale: f64) -> Rect {
        let size = 1.0 / scale.max(1.0);
        Rect {
            x: (x - size / 2.0).clamp(0.0, 1.0 - size),
            y: (y - size / 2.0).clamp(0.0, 1.0 - size),
            w: size,
            h: size,
        }
    }

    /// Each edge moved `p` of the way to `other`'s.
    pub fn lerp(self, other: Rect, p: f64) -> Rect {
        let mix = |a: f64, b: f64| a + (b - a) * p;
        Rect {
            x: mix(self.x, other.x),
            y: mix(self.y, other.y),
            w: mix(self.w, other.w),
            h: mix(self.h, other.h),
        }
    }

    pub fn is_full(&self) -> bool {
        (self.w - 1.0).abs() < 1e-9 && (self.h - 1.0).abs() < 1e-9
    }

    /// The smallest rectangle holding both.
    pub fn union(self, other: Rect) -> Rect {
        let (x0, y0) = (self.x.min(other.x), self.y.min(other.y));
        let (x1, y1) = ((self.x + self.w).max(other.x + other.w), (self.y + self.h).max(other.y + other.h));
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// Share of a camera move done after `u` (0..1) of its time: a critically
/// damped spring, scaled to land exactly at 1.
pub fn spring(u: f64) -> f64 {
    const K: f64 = 6.0;
    if u <= 0.0 {
        return 0.0;
    }
    if u >= 1.0 {
        return 1.0;
    }
    let end = 1.0 - (1.0 + K) * (-K).exp();
    (1.0 - (1.0 + K * u) * (-K * u).exp()) / end
}

/// The camera moving from one rectangle to another over timeline frames
/// `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub start: Frame,
    pub end: Frame,
    pub from: Rect,
    pub to: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    Black,
    White,
}

/// Black or white over the whole frame, its opacity going from `from` at
/// frame `start` to `to` at frame `end` in a straight line.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cover {
    pub start: Frame,
    pub end: Frame,
    pub color: Color,
    pub from: f64,
    pub to: f64,
}

/// Timeline frame `frame` held over the picture for a dissolve, its
/// opacity going from `from` at `start` to `to` at `end`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blend {
    pub start: Frame,
    pub end: Frame,
    pub frame: Frame,
    pub from: f64,
    pub to: f64,
}

/// A zoom where it is on the timeline now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacedZoom {
    pub id: String,
    pub start: Frame,
    pub end: Frame,
    pub scale: f64,
}

/// Everything the zooms, transitions and look do to the timeline, in
/// timeline frames. Sent to the app with every state; the export draws it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<Move>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covers: Vec<Cover>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blends: Vec<Blend>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zooms: Vec<PlacedZoom>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// Subtitle cues on the timeline, in order, when they are shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitles: Vec<crate::subtitles::Placed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_style: Option<crate::subtitles::Style>,
}

/// Linear value from `from` at `start` to `to` at `end`, for `start <= t <= end`.
fn along(start: Frame, end: Frame, from: f64, to: f64, t: f64) -> f64 {
    if end <= start {
        return to;
    }
    let u = ((t - start as f64) / (end - start) as f64).clamp(0.0, 1.0);
    from + (to - from) * u
}

/// The last item starting at or before `t`, by `start`.
fn last_at<T>(items: &[T], t: f64, start: impl Fn(&T) -> Frame) -> Option<&T> {
    let i = items.partition_point(|item| start(item) as f64 <= t);
    i.checked_sub(1).map(|i| &items[i])
}

impl Scene {
    /// Nothing to draw: every frame shows as it is.
    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
            && self.covers.is_empty()
            && self.blends.is_empty()
            && self.look.is_none()
            && self.subtitles.is_empty()
    }

    /// The subtitle cue showing at `t`, if any.
    pub fn subtitle(&self, t: f64) -> Option<&crate::subtitles::Placed> {
        let c = last_at(&self.subtitles, t, |c| c.start)?;
        (t < c.end as f64).then_some(c)
    }

    /// The camera at timeline time `t`, in frames.
    pub fn camera(&self, t: f64) -> Rect {
        let Some(m) = last_at(&self.moves, t, |m| m.start) else {
            return Rect::FULL;
        };
        if t >= m.end as f64 || m.end <= m.start {
            return m.to;
        }
        let u = (t - m.start as f64) / (m.end - m.start) as f64;
        m.from.lerp(m.to, spring(u))
    }

    /// Black or white over the frame at `t`, and how much.
    pub fn cover(&self, t: f64) -> Option<(Color, f64)> {
        let c = last_at(&self.covers, t, |c| c.start)?;
        if t > c.end as f64 {
            return None;
        }
        let alpha = along(c.start, c.end, c.from, c.to, t);
        (alpha > 0.0).then_some((c.color, alpha))
    }

    /// The frame a dissolve holds over the picture at `t`, and how much.
    pub fn blend(&self, t: f64) -> Option<(Frame, f64)> {
        let b = last_at(&self.blends, t, |b| b.start)?;
        if t > b.end as f64 {
            return None;
        }
        let alpha = along(b.start, b.end, b.from, b.to, t);
        (alpha > 0.0).then_some((b.frame, alpha))
    }
}

/// Where a zoom is on the timeline now.
pub fn zoom_span(timeline: &Timeline, z: &Zoom) -> Option<Span> {
    footage_span(timeline, &z.at, &z.last)
}

/// Where footage from `at` to `last` is on the timeline now. Ends in one
/// source: the first run of clips showing footage between them. Ends in
/// two: both must be on.
pub fn footage_span(timeline: &Timeline, at: &Anchor, last: &Anchor) -> Option<Span> {
    if at.source != last.source {
        let a = timeline.first_position_of(&at.source, at.frame)?;
        let b = timeline.first_position_of(&last.source, last.frame)?;
        return Some(Span::new(a.min(b), a.max(b) + 1));
    }
    let (lo, hi) = (at.frame.min(last.frame), at.frame.max(last.frame));
    let mut span: Option<Span> = None;
    for (start, clip) in timeline.placed() {
        let shows = clip.source == at.source && clip.src_in <= hi && lo < clip.src_out;
        if !shows {
            if span.is_some() {
                break;
            }
            continue;
        }
        let from = lo.max(clip.src_in);
        let to = (hi + 1).min(clip.src_out);
        let s = start + clip.offset_of(from);
        let e = start + source_to_offset(clip.src_in, clip.src_out, clip.length, to);
        match &mut span {
            None => span = Some(Span::new(s, e.max(s + 1))),
            Some(sp) if sp.end == s => sp.end = e.max(s + 1),
            Some(_) => break,
        }
    }
    span
}

/// Works out the scene for a project.
pub fn scene(p: &Project) -> Scene {
    let fps = p.fps.as_f64();
    let frames = |seconds: f64| (seconds * fps).round() as Frame;
    let mut placed: Vec<(Span, &Zoom)> = p
        .zooms
        .iter()
        .filter_map(|z| zoom_span(&p.timeline, z).map(|s| (s, z)))
        .collect();
    placed.sort_by_key(|(s, z)| (s.start, z.id.clone()));
    // Overlaps: the later one starts where it starts, the earlier ends there.
    for i in 1..placed.len() {
        let next = placed[i].0.start;
        let prev = &mut placed[i - 1].0;
        prev.end = prev.end.min(next);
    }
    placed.retain(|(s, _)| !s.is_empty());

    let chain = frames(CHAIN);
    let mut moves = Vec::new();
    for (i, (span, z)) in placed.iter().enumerate() {
        let rect = z.rect();
        let ease = frames(z.ease);
        let (into, out) = if span.len() < 2 * ease {
            (span.len() / 2, span.len() - span.len() / 2)
        } else {
            (ease, ease)
        };
        match i.checked_sub(1).map(|j| &placed[j]) {
            Some((before, prev)) if span.start - before.end < chain => moves.push(Move {
                start: before.end,
                end: span.start + into,
                from: prev.rect(),
                to: rect,
            }),
            _ => moves.push(Move {
                start: span.start,
                end: span.start + into,
                from: Rect::FULL,
                to: rect,
            }),
        }
        let chained = placed.get(i + 1).is_some_and(|(next, _)| next.start - span.end < chain);
        if !chained {
            moves.push(Move {
                start: span.end - out,
                end: span.end,
                from: rect,
                to: Rect::FULL,
            });
        }
    }

    let (covers, blends) = transitions(&p.timeline);
    Scene {
        moves,
        covers,
        blends,
        zooms: placed
            .iter()
            .map(|(s, z)| PlacedZoom {
                id: z.id.clone(),
                start: s.start,
                end: s.end,
                scale: z.scale,
            })
            .collect(),
        look: p.look.clone(),
        ..subtitle_scene(p)
    }
}

/// The subtitles part of a scene: nothing when hidden or when there are none.
fn subtitle_scene(p: &Project) -> Scene {
    let style = p.subtitle_style.clone().unwrap_or_default();
    if style.hidden || p.subtitles.is_empty() {
        return Scene::default();
    }
    let subtitles = crate::subtitles::placed(p);
    if subtitles.is_empty() {
        return Scene::default();
    }
    Scene {
        subtitles,
        subtitle_style: Some(style),
        ..Scene::default()
    }
}

/// Covers and held frames for every transition on the timeline.
fn transitions(timeline: &Timeline) -> (Vec<Cover>, Vec<Blend>) {
    let mut covers = Vec::new();
    let mut blends = Vec::new();
    let placed: Vec<(Frame, Frame)> = timeline.placed().map(|(s, c)| (s, c.len())).collect();
    let end = timeline.len();
    for (i, clip) in timeline.clips.iter().enumerate() {
        let (cut, len) = placed[i];
        if let Some(t) = clip.transition {
            if i == 0 {
                let d = t.frames.min(len);
                covers.push(Cover {
                    start: 0,
                    end: d,
                    color: t.kind.color(),
                    from: 1.0,
                    to: 0.0,
                });
            } else {
                let before = (t.frames / 2).min(placed[i - 1].1 / 2);
                let after = (t.frames - t.frames / 2).min(len / 2);
                match t.kind {
                    TransitionKind::Dissolve => {
                        if before > 0 {
                            blends.push(Blend {
                                start: cut - before,
                                end: cut,
                                frame: cut,
                                from: 0.0,
                                to: 0.5,
                            });
                        }
                        if after > 0 {
                            blends.push(Blend {
                                start: cut,
                                end: cut + after,
                                frame: cut - 1,
                                from: 0.5,
                                to: 0.0,
                            });
                        }
                    }
                    kind => {
                        let color = kind.color();
                        if before > 0 {
                            covers.push(Cover {
                                start: cut - before,
                                end: cut,
                                color,
                                from: 0.0,
                                to: 1.0,
                            });
                        }
                        covers.push(Cover {
                            start: cut,
                            end: cut + after,
                            color,
                            from: 1.0,
                            to: 0.0,
                        });
                    }
                }
            }
        }
        if i + 1 == timeline.clips.len()
            && let Some(t) = clip.ending
        {
            let d = t.frames.min(len - 1).max(0);
            covers.push(Cover {
                start: end - 1 - d,
                end: end - 1,
                color: t.kind.color(),
                from: 0.0,
                to: 1.0,
            });
        }
    }
    covers.sort_by_key(|c| c.start);
    blends.sort_by_key(|b| b.start);
    (covers, blends)
}

/// How the picture changed over one step of time: the share of pixels that
/// changed, and the box around them (5th to 95th percentile), when any did.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    /// Timeline frame the step starts at.
    pub at: Frame,
    pub change: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Rect>,
}

/// A zoom worked out from the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proposal {
    pub span: Span,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    /// The box the activity covered.
    pub area: Rect,
}

/// Steps count as activity between these shares of changed pixels.
const ACTIVE: std::ops::RangeInclusive<f32> = 0.0005..=0.15;
/// Activity covering more of the picture than this reads better at full size.
const WIDEST: f64 = 0.4;
/// Room around the activity, as a share of the picture on each side.
const MARGIN: f64 = 0.15;

/// The middle and extent of the activity in `steps`, if any.
pub fn focus(steps: &[Activity]) -> Option<Rect> {
    steps
        .iter()
        .filter(|s| ACTIVE.contains(&s.change))
        .filter_map(|s| s.area)
        .reduce(Rect::union)
}

/// A scale that fits `area` with a margin, within `lo..=hi`.
pub fn fit_scale(area: Rect, lo: f64, hi: f64) -> f64 {
    let fit = (1.0 / (area.w + 2.0 * MARGIN)).min(1.0 / (area.h + 2.0 * MARGIN));
    fit.clamp(lo, hi)
}

/// A scale that makes a line of text `width` wide about two thirds of the
/// screen's width, from 1.5 to 3.
pub fn text_scale(width: f64) -> f64 {
    (1.0 / (1.5 * width.max(1e-3))).clamp(1.5, 3.0)
}

/// Zooms where the change on screen stays in one small area. `steps` are
/// in timeline order, each `step` frames long; `taken` are stretches that
/// already have a zoom; `scale` overrides the fitted one.
pub fn plan(steps: &[Activity], step: Frame, fps: f64, len: Frame, taken: &[Span], scale: Option<f64>) -> Vec<Proposal> {
    let frames = |seconds: f64| (seconds * fps).round() as Frame;
    let gap = frames(1.0);
    // Stretches of activity: active steps less than a second apart.
    let mut stretches: Vec<(Frame, Frame, Rect)> = Vec::new();
    for s in steps {
        let Some(area) = s.area.filter(|_| ACTIVE.contains(&s.change)) else {
            continue;
        };
        match stretches.last_mut() {
            Some((_, end, rect)) if s.at - *end <= gap => {
                *end = s.at + step;
                *rect = rect.union(area);
            }
            _ => stretches.push((s.at, s.at + step, area)),
        }
    }
    let mut zooms: Vec<Proposal> = Vec::new();
    for (start, end, area) in stretches {
        // Too short, or too wide to show larger: a scroll, a new screen.
        if end - start < gap || area.w * area.h > WIDEST || fit_scale(area, 1.0, 8.0) < 1.5 {
            continue;
        }
        let from = (start - frames(0.5)).max(0);
        let mut to = end + frames(1.5);
        to = to.max(from + frames(2.5)).min(len);
        if to <= from {
            continue;
        }
        let proposal = Proposal {
            span: Span::new(from, to),
            x: 0.0,
            y: 0.0,
            scale: 0.0,
            area,
        };
        match zooms.last_mut() {
            Some(last) if proposal.span.start < last.span.end + gap => {
                last.span.end = last.span.end.max(proposal.span.end);
                last.area = last.area.union(area);
            }
            _ => zooms.push(proposal),
        }
    }
    zooms.retain(|z| !taken.iter().any(|t| t.start < z.span.end && z.span.start < t.end));
    // Joined stretches can grow too wide.
    zooms.retain(|z| fit_scale(z.area, 1.0, 8.0) >= 1.5);
    for z in &mut zooms {
        let (x, y) = z.area.center();
        z.x = x.clamp(0.0, 1.0);
        z.y = y.clamp(0.0, 1.0);
        z.scale = scale.unwrap_or_else(|| fit_scale(z.area, 1.5, 2.0));
    }
    zooms
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Size;
    use crate::time::Fps;
    use crate::timeline::Clip;

    fn clip(id: &str, source: &str, src_in: Frame, src_out: Frame) -> Clip {
        Clip {
            id: id.into(),
            source: source.into(),
            src_in,
            src_out,
            muted: false,
            length: None,
            transition: None,
            ending: None,
        }
    }

    fn project() -> Project {
        let mut p = Project::new(
            "test",
            Fps::new(30, 1),
            Size {
                width: 1920,
                height: 1080,
            },
        );
        p.timeline.clips = vec![clip("c1", "s1", 0, 300), clip("c2", "s2", 0, 300)];
        p.ids.clip = 2;
        p
    }

    fn zoom(id: &str, source: &str, at: Frame, last: Frame) -> Zoom {
        Zoom {
            id: id.into(),
            at: Anchor {
                source: source.into(),
                frame: at,
            },
            last: Anchor {
                source: source.into(),
                frame: last,
            },
            scale: 2.0,
            x: 0.5,
            y: 0.5,
            ease: 1.0,
            by: Author::Agent,
            agent: None,
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn the_spring_starts_gently_and_lands_exactly() {
        assert_eq!(spring(0.0), 0.0);
        assert_eq!(spring(1.0), 1.0);
        assert!(spring(0.05) < 0.05, "starts slower than a straight line");
        assert!(spring(0.5) > 0.78 && spring(0.5) < 0.85, "about 80% there halfway");
        let mut last = 0.0;
        for i in 1..=100 {
            let v = spring(i as f64 / 100.0);
            assert!(v >= last, "never goes back");
            last = v;
        }
    }

    #[test]
    fn a_zoom_rectangle_stays_inside_the_picture() {
        let r = Rect::zoomed(0.5, 0.5, 2.0);
        assert!(close(r.x, 0.25) && close(r.w, 0.5));
        // Near an edge it shows the edge, never past it.
        let r = Rect::zoomed(0.05, 0.97, 4.0);
        assert!(close(r.x, 0.0) && close(r.y, 0.75) && close(r.w, 0.25));
    }

    #[test]
    fn the_camera_moves_in_holds_and_moves_out() {
        let mut p = project();
        // Footage 60..=149 of s1: frames 60..150 on the timeline, 1 s eases.
        p.zooms = vec![zoom("z1", "s1", 60, 149)];
        let s = scene(&p);
        assert_eq!(s.zooms[0].start, 60);
        assert_eq!(s.zooms[0].end, 150);
        assert_eq!(s.moves.len(), 2);
        assert_eq!((s.moves[0].start, s.moves[0].end), (60, 90));
        assert_eq!((s.moves[1].start, s.moves[1].end), (120, 150));
        assert_eq!(s.camera(10.0), Rect::FULL);
        assert_eq!(s.camera(60.0), Rect::FULL);
        let held = Rect::zoomed(0.5, 0.5, 2.0);
        assert_eq!(s.camera(100.0), held);
        let midway = s.camera(75.0);
        assert!(midway.w < 0.6 && midway.w > 0.5, "mostly there halfway: {midway:?}");
        assert_eq!(s.camera(150.0), Rect::FULL);
        assert_eq!(s.camera(299.0), Rect::FULL);
    }

    #[test]
    fn zooms_close_together_pan_instead_of_moving_out() {
        let mut p = project();
        let mut b = zoom("z2", "s1", 170, 259);
        b.x = 0.2;
        p.zooms = vec![zoom("z1", "s1", 60, 149), b.clone()];
        // 20 frames apart, under a second: one pan from z1 to z2.
        let s = scene(&p);
        assert_eq!(s.moves.len(), 3);
        assert_eq!((s.moves[1].start, s.moves[1].end), (150, 200));
        assert_eq!(s.moves[1].from, Rect::zoomed(0.5, 0.5, 2.0));
        assert_eq!(s.moves[1].to, Rect::zoomed(0.2, 0.5, 2.0));
        assert_eq!(s.camera(160.0).w, 0.5, "stays zoomed while it pans");
        // Two seconds apart: out and back in.
        b.at.frame = 210;
        p.zooms = vec![zoom("z1", "s1", 60, 149), b];
        assert_eq!(scene(&p).moves.len(), 4);
    }

    #[test]
    fn short_zooms_split_their_length_between_the_moves() {
        let mut p = project();
        p.zooms = vec![zoom("z1", "s1", 100, 139)];
        let s = scene(&p);
        assert_eq!((s.moves[0].start, s.moves[0].end), (100, 120));
        assert_eq!((s.moves[1].start, s.moves[1].end), (120, 140));
    }

    #[test]
    fn zooms_follow_their_footage() {
        let mut p = project();
        p.zooms = vec![zoom("z1", "s1", 100, 199)];
        let mut ids = p.ids.clone();
        // Cut the middle: it shortens.
        p.timeline.delete(&[Span::new(140, 160)], &mut ids);
        assert_eq!(zoom_span(&p.timeline, &p.zooms[0]), Some(Span::new(100, 180)));
        // Cut before it: it moves left.
        p.timeline.delete(&[Span::new(0, 50)], &mut ids);
        assert_eq!(zoom_span(&p.timeline, &p.zooms[0]), Some(Span::new(50, 130)));
        // Cut its last frames: it ends sooner.
        p.timeline.delete(&[Span::new(120, 130)], &mut ids);
        assert_eq!(zoom_span(&p.timeline, &p.zooms[0]), Some(Span::new(50, 120)));
        // All of it gone: off.
        p.timeline.delete(&[Span::new(50, 120)], &mut ids);
        assert_eq!(zoom_span(&p.timeline, &p.zooms[0]), None);
        assert!(scene(&p).moves.is_empty());
    }

    #[test]
    fn a_zoom_in_a_faster_clip_covers_its_shorter_place() {
        let mut p = project();
        p.zooms = vec![zoom("z1", "s1", 100, 199)];
        let mut ids = p.ids.clone();
        p.timeline.set_speed(&[Span::new(0, 300)], 2.0, &mut ids).unwrap();
        assert_eq!(zoom_span(&p.timeline, &p.zooms[0]), Some(Span::new(50, 100)));
    }

    #[test]
    fn transitions_cover_both_sides_of_a_cut() {
        let mut p = project();
        p.timeline.clips[1].transition = Some(Transition {
            kind: TransitionKind::Black,
            frames: 20,
        });
        let s = scene(&p);
        assert_eq!(s.cover(289.0), None);
        assert_eq!(s.cover(300.0), Some((Color::Black, 1.0)));
        let (_, rising) = s.cover(295.0).unwrap();
        assert!(close(rising, 0.5));
        let (_, falling) = s.cover(305.0).unwrap();
        assert!(close(falling, 0.5));
        assert_eq!(s.cover(310.0), None);
    }

    #[test]
    fn a_dissolve_holds_the_frame_across_the_cut() {
        let mut p = project();
        p.timeline.clips[1].transition = Some(Transition {
            kind: TransitionKind::Dissolve,
            frames: 20,
        });
        let s = scene(&p);
        // Before the cut, the first frame after it fades in.
        let (frame, alpha) = s.blend(295.0).unwrap();
        assert_eq!(frame, 300);
        assert!(close(alpha, 0.25));
        // At the cut the last frame before it is half over the new picture.
        assert_eq!(s.blend(300.0), Some((299, 0.5)));
        assert_eq!(s.blend(310.0), None);
        assert!(s.covers.is_empty());
    }

    #[test]
    fn the_first_clip_fades_in_and_the_last_fades_out() {
        let mut p = project();
        p.timeline.clips[0].transition = Some(Transition {
            kind: TransitionKind::Dissolve,
            frames: 30,
        });
        p.timeline.clips[1].ending = Some(Transition {
            kind: TransitionKind::White,
            frames: 30,
        });
        let s = scene(&p);
        assert_eq!(s.cover(0.0), Some((Color::Black, 1.0)));
        assert_eq!(s.cover(30.0), None);
        assert_eq!(s.cover(599.0), Some((Color::White, 1.0)));
        assert_eq!(s.cover(568.0), None);
        // An ending on a clip that is no longer last counts for nothing.
        p.timeline.clips.swap(0, 1);
        assert!(scene(&p).covers.iter().all(|c| c.color == Color::Black));
    }

    #[test]
    fn transitions_take_at_most_half_of_either_clip() {
        let mut p = project();
        p.timeline.clips[0].src_out = 10;
        p.timeline.clips[1].transition = Some(Transition {
            kind: TransitionKind::Black,
            frames: 60,
        });
        let s = scene(&p);
        assert_eq!((s.covers[0].start, s.covers[0].end), (5, 10));
        assert_eq!((s.covers[1].start, s.covers[1].end), (10, 40));
    }

    #[test]
    fn the_look_fits_the_picture_inside_its_padding() {
        let look = Look::default();
        let r = look.picture_rect(1920.0, 1080.0);
        let pad = 0.06 * 1080.0;
        assert!(close(r.y, pad));
        assert!(close(r.h, 1080.0 - 2.0 * pad));
        assert!(close(r.w / r.h, 1920.0 / 1080.0));
        assert!(close(r.x, (1920.0 - r.w) / 2.0));
    }

    #[test]
    fn backgrounds_have_names_colors_and_gradients() {
        assert_eq!(Background::named("Dusk").unwrap().colors, vec!["#4b3f9e", "#d9706f"]);
        assert_eq!(Background::parse("#FF0000,#00ff00").unwrap().colors, vec!["#ff0000", "#00ff00"]);
        assert!(Background::parse("#ff00").is_err());
        assert!(Background::parse("#1,#2,#3,#4").is_err());
        assert!(Background::parse("plaid").is_err());
        assert_eq!(Background::named("ocean").unwrap().name(), Some("ocean"));
        assert_eq!(parse_hex("#ff8000"), Some([1.0, 128.0 / 255.0, 0.0]));
    }

    fn step(at: Frame, change: f32, area: Option<Rect>) -> Activity {
        Activity { at, change, area }
    }

    #[test]
    fn auto_zooms_go_where_change_stays_small() {
        let field = Rect {
            x: 0.1,
            y: 0.7,
            w: 0.2,
            h: 0.05,
        };
        // 30 fps, 0.25 s steps: typing in a field from 2 s to 4 s.
        let mut steps: Vec<Activity> = (0..40).map(|i| step(i * 7, 0.0, None)).collect();
        for s in steps.iter_mut().filter(|s| (60..120).contains(&s.at)) {
            s.change = 0.002;
            s.area = Some(field);
        }
        let zooms = plan(&steps, 7, 30.0, 300, &[], None);
        assert_eq!(zooms.len(), 1);
        let z = zooms[0];
        assert_eq!(z.span.start, 63 - 15);
        assert!(z.span.len() >= 75);
        assert!(close(z.x, 0.2) && close(z.y, 0.725));
        assert!((1.5..=2.0).contains(&z.scale));
        // A stretch that already has a zoom is left alone.
        assert!(plan(&steps, 7, 30.0, 300, &[Span::new(50, 60)], None).is_empty());
        // Change over most of the picture, like a scroll, gets none.
        for s in steps.iter_mut().filter(|s| s.area.is_some()) {
            s.area = Some(Rect {
                x: 0.0,
                y: 0.0,
                w: 0.9,
                h: 0.8,
            });
        }
        assert!(plan(&steps, 7, 30.0, 300, &[], None).is_empty());
    }

    #[test]
    fn a_new_screen_is_not_activity() {
        let steps = vec![
            step(0, 0.6, Some(Rect::FULL)),
            step(7, 0.6, Some(Rect::FULL)),
        ];
        assert_eq!(focus(&steps), None);
        assert!(plan(&steps, 7, 30.0, 300, &[], None).is_empty());
    }

    #[test]
    fn transitions_sit_at_cuts_and_survive_splits() {
        use crate::edit::{Op, apply_to};
        let mut p = project();
        let dissolve = Some(Transition {
            kind: TransitionKind::Dissolve,
            frames: 15,
        });
        // Only where a clip starts, or at the end.
        assert!(apply_to(&mut p, &Op::Transition { at: vec![150], transition: dissolve }).is_err());
        apply_to(&mut p, &Op::Transition { at: vec![300, 600], transition: dissolve }).unwrap();
        assert_eq!(p.timeline.clips[1].transition, dissolve);
        assert_eq!(p.timeline.clips[1].ending, dissolve);
        // A split keeps the transition on the left and moves the ending right.
        let mut ids = p.ids.clone();
        p.timeline.split(450, &mut ids);
        assert_eq!(p.timeline.clips[1].transition, dissolve);
        assert_eq!(p.timeline.clips[1].ending, None);
        assert_eq!(p.timeline.clips[2].transition, None);
        assert_eq!(p.timeline.clips[2].ending, dissolve);
        apply_to(&mut p, &Op::Transition { at: vec![300], transition: None }).unwrap();
        assert_eq!(p.timeline.clips[1].transition, None);
    }
}
