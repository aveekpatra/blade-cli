//! Everything that touches media goes through `MediaBackend`, so the rest of
//! Blade never sees AVFoundation. See docs/spec/07-media.md.
//!
//! Times given to a backend are seconds after the source's first video frame
//! (or first audio sample, for a file with no video). The backend adds the
//! track's own start time. Rotation stored in the file is always applied.

use std::path::{Path, PathBuf};

use blade_core::Frame;
use blade_core::model::{Audio, Video};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(target_os = "macos")]
mod avf;
#[cfg(target_os = "macos")]
pub use avf::Avf;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("{0} is not implemented yet")]
    NotImplemented(&'static str),
    #[error("file not found: {0}")]
    Offline(PathBuf),
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Media(String),
}

pub type Result<T> = std::result::Result<T, MediaError>;

/// What a file holds, read from its header only.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    /// Length in seconds, of the video track if there is one.
    pub duration: f64,
    /// Presentation time of the first video frame, in seconds. Usually 0.
    pub start: f64,
    pub video: Option<Video>,
    pub audio: Option<Audio>,
}

/// Every video frame's time and whether it is a keyframe, from the sample table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameIndex {
    /// Presentation times in seconds after the first frame, in display order.
    pub times: Vec<f64>,
    /// Indexes into `times` of keyframes.
    pub keyframes: Vec<u32>,
}

/// One frame to render to a JPEG.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameRequest {
    pub path: PathBuf,
    pub seconds: f64,
    /// Output width in pixels. Height follows the picture's shape.
    pub width: u32,
    pub out: PathBuf,
}

/// One tile of a contact sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetTile {
    pub path: PathBuf,
    pub seconds: f64,
    /// Printed in the label bar under the tile, like `1:02.563  f1875  c4`.
    pub label: String,
    /// A marker on this frame, like `m3`, drawn as a colored tag in the corner.
    pub tag: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SheetRequest {
    pub tiles: Vec<SheetTile>,
    pub cols: u32,
    /// Width of the whole sheet in pixels.
    pub width: u32,
    /// Shape of a tile: the project's output size.
    pub aspect: (u32, u32),
    pub out: PathBuf,
}

/// Where a filmstrip's thumbnails are.
#[derive(Clone, Debug, PartialEq)]
pub struct Filmstrip {
    /// Seconds between thumbnails.
    pub interval: f64,
    pub tile_width: u32,
    pub tile_height: u32,
    /// Thumbnails, left to right, top to bottom, in a grid this many wide.
    pub cols: u32,
    pub count: u32,
}

/// A piece of a source for an export.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportPiece {
    pub path: PathBuf,
    pub start: f64,
    pub end: f64,
    pub muted: bool,
    /// Seconds it takes in the output: `end - start`, or more or less when
    /// the clip plays at another speed.
    pub duration: f64,
}

/// How the picture changed between two samples: the share of pixels that
/// changed, and the box around them as x, y, w, h from the top left, 0..1,
/// from the 5th to the 95th percentile of their places.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub change: f32,
    pub area: Option<[f32; 4]>,
}

/// One join to compare: the frame before it and the frame after it, each
/// as a file and seconds after its first frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Join {
    pub before: (PathBuf, f64),
    pub after: (PathBuf, f64),
}

/// Part of a sound file played from `at` seconds into the output.
#[derive(Clone, Debug, PartialEq)]
pub struct VoicePiece {
    pub path: PathBuf,
    pub start: f64,
    pub end: f64,
    pub at: f64,
    /// Its level as points (seconds into the output, linear gain) to join
    /// with straight lines. Empty: the file as it is.
    pub gain: Vec<(f64, f32)>,
}

impl ExportPiece {
    /// Whether it plays faster or slower than the source.
    pub fn is_scaled(&self) -> bool {
        (self.duration - (self.end - self.start)).abs() > 1e-6
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    /// Passthrough: no decoding or encoding.
    Copy,
    H264,
    Hevc,
    ProRes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    High,
    Medium,
    Small,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Container {
    Mp4,
    Mov,
    M4v,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportPlan {
    pub pieces: Vec<ExportPiece>,
    /// Sound laid under the picture, mixed with the pieces' sound.
    pub voices: Vec<VoicePiece>,
    pub codec: Codec,
    pub quality: Quality,
    pub width: u32,
    pub height: u32,
    pub audio: bool,
    pub container: Container,
    /// The engine passes `<file>.partial` and renames it when this returns Ok.
    pub out: PathBuf,
    /// Zooms, transitions, the look and subtitles, when there are any.
    pub effects: Option<ExportEffects>,
}

/// One frame drawn with its zooms, transitions, look and subtitles, as a JPEG.
#[derive(Clone, Debug, PartialEq)]
pub struct DrawnFrame {
    pub path: PathBuf,
    /// Seconds into the file.
    pub seconds: f64,
    /// Its timeline frame, for the effects.
    pub frame: Frame,
    pub effects: ExportEffects,
    /// The project's size.
    pub size: (u32, u32),
    /// Width of the JPEG.
    pub width: u32,
    pub out: PathBuf,
}

/// What the export draws over the picture. See docs/spec/12-effects.md.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportEffects {
    /// In timeline frames.
    pub scene: blade_core::effects::Scene,
    /// The timeline frame at the start of the output.
    pub offset: Frame,
    /// The project's frame rate.
    pub fps: f64,
    /// Frames that dissolves hold still: the timeline frame, and the file
    /// and seconds into it that show there.
    pub held: Vec<(Frame, PathBuf, f64)>,
}

/// One line of text read from a frame. The box is measured from the top
/// left, as a share (0..1) of the frame's width and height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextLine {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub confidence: f32,
}

/// The text on one frame, `t` seconds after the start of the source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenText {
    pub t: f64,
    pub lines: Vec<TextLine>,
}

/// A spoken word, in seconds after the start of the source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A spoken sentence with its words.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sentence {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<Word>,
}

pub trait MediaBackend: Send + Sync {
    fn probe(&self, path: &Path) -> Result<Probe>;
    fn frame_index(&self, path: &Path) -> Result<FrameIndex>;
    /// Writes each request's JPEG. Requests may come from several sources.
    fn frames(&self, requests: &[FrameRequest]) -> Result<()>;
    /// Writes one JPEG with tiles in a grid and a label bar under each.
    fn sheet(&self, request: &SheetRequest) -> Result<()>;
    /// Writes one JPEG sprite of thumbnails, one per second, 90 px high.
    fn filmstrip(&self, path: &Path, out: &Path) -> Result<Filmstrip>;
    /// Samples the picture every `step` seconds from the start. Entry `i` is
    /// the share of pixels (0..1) that clearly changed between sample `i`
    /// and sample `i + 1`.
    fn motion(&self, path: &Path, step: f64) -> Result<Vec<f32>>;
    /// Like `motion` for samples `samples` only, with where the change
    /// was: entry `k` compares sample `samples.start + k` with the next.
    fn activity(&self, path: &Path, step: f64, samples: std::ops::Range<usize>) -> Result<Vec<Area>> {
        let _ = (path, step, samples);
        Err(MediaError::NotImplemented("activity"))
    }
    /// For each join, the share of pixels (0..1) that differ between the
    /// frame before it and the frame after it.
    fn jumps(&self, joins: &[Join]) -> Result<Vec<f32>>;
    fn peaks(&self, path: &Path, out: &Path) -> Result<()>;
    /// Reads the text on screen at each time, in seconds after the start, on
    /// the device. `progress` gets 0..1 and returns false to cancel.
    fn read_text(
        &self,
        path: &Path,
        times: &[f64],
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Vec<ScreenText>>;
    /// Transcribes the first audio track on the device, sentence by
    /// sentence, with word times.
    fn transcribe(&self, path: &Path, progress: &dyn Fn(f32) -> bool) -> Result<Vec<Sentence>>;
    /// One frame with its zooms, transitions, look and subtitles drawn on.
    fn drawn_frame(&self, request: &DrawnFrame) -> Result<()> {
        let _ = request;
        Err(MediaError::NotImplemented("drawn frames"))
    }
    /// `progress` gets 0..1 and returns false to cancel.
    fn export(&self, plan: &ExportPlan, progress: &dyn Fn(f32) -> bool) -> Result<()>;
}

/// The backend for this platform: AVFoundation on macOS, nothing elsewhere.
pub fn backend() -> Box<dyn MediaBackend> {
    #[cfg(target_os = "macos")]
    return Box::new(Avf);
    #[cfg(not(target_os = "macos"))]
    return Box::new(Unavailable);
}

/// Length of a source in project frames, from its duration.
pub fn frames_for(duration_seconds: f64, fps: blade_core::Fps) -> Frame {
    (duration_seconds * fps.as_f64() + 1e-6).floor() as Frame
}

/// Refuses everything. Used where no backend exists yet.
pub struct Unavailable;

impl MediaBackend for Unavailable {
    fn probe(&self, _: &Path) -> Result<Probe> {
        Err(MediaError::NotImplemented("probe"))
    }
    fn frame_index(&self, _: &Path) -> Result<FrameIndex> {
        Err(MediaError::NotImplemented("frame index"))
    }
    fn frames(&self, _: &[FrameRequest]) -> Result<()> {
        Err(MediaError::NotImplemented("frames"))
    }
    fn sheet(&self, _: &SheetRequest) -> Result<()> {
        Err(MediaError::NotImplemented("sheet"))
    }
    fn filmstrip(&self, _: &Path, _: &Path) -> Result<Filmstrip> {
        Err(MediaError::NotImplemented("filmstrip"))
    }
    fn motion(&self, _: &Path, _: f64) -> Result<Vec<f32>> {
        Err(MediaError::NotImplemented("motion"))
    }
    fn jumps(&self, _: &[Join]) -> Result<Vec<f32>> {
        Err(MediaError::NotImplemented("jumps"))
    }
    fn peaks(&self, _: &Path, _: &Path) -> Result<()> {
        Err(MediaError::NotImplemented("peaks"))
    }
    fn read_text(&self, _: &Path, _: &[f64], _: &dyn Fn(f32) -> bool) -> Result<Vec<ScreenText>> {
        Err(MediaError::NotImplemented("screen text"))
    }
    fn transcribe(&self, _: &Path, _: &dyn Fn(f32) -> bool) -> Result<Vec<Sentence>> {
        Err(MediaError::NotImplemented("transcription"))
    }
    fn export(&self, _: &ExportPlan, _: &dyn Fn(f32) -> bool) -> Result<()> {
        Err(MediaError::NotImplemented("export"))
    }
}
