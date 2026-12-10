//! Everything that touches media goes through `MediaBackend`, so the rest of
//! Scrub never sees AVFoundation. See docs/spec/07-media.md.

use std::path::{Path, PathBuf};

use scrub_core::Frame;
use scrub_core::model::{Audio, Video};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("{0} is not implemented yet")]
    NotImplemented(&'static str),
    #[error("file not found: {0}")]
    Offline(PathBuf),
    #[error("{0}")]
    Media(String),
}

pub type Result<T> = std::result::Result<T, MediaError>;

/// What a file holds, read from its header only.
#[derive(Clone, Debug)]
pub struct Probe {
    pub duration_seconds: f64,
    pub video: Option<Video>,
    pub audio: Option<Audio>,
}

/// Every video frame's time and whether it is a keyframe, from the sample table.
#[derive(Clone, Debug, Default)]
pub struct FrameIndex {
    /// Presentation times in seconds, in display order.
    pub times: Vec<f64>,
    /// Indexes into `times` of keyframes.
    pub keyframes: Vec<u32>,
}

/// One frame to render to a JPEG.
#[derive(Clone, Debug)]
pub struct FrameRequest {
    pub path: PathBuf,
    /// Seconds after the first video frame.
    pub seconds: f64,
    pub width: u32,
    pub out: PathBuf,
}

/// A piece of a source for an export.
#[derive(Clone, Debug)]
pub struct ExportPiece {
    pub path: PathBuf,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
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

#[derive(Clone, Debug)]
pub struct ExportPlan {
    pub pieces: Vec<ExportPiece>,
    pub codec: Codec,
    pub quality: Quality,
    pub width: u32,
    pub height: u32,
    pub audio: bool,
    /// Written as `<out>.partial` first, then renamed.
    pub out: PathBuf,
}

pub trait MediaBackend: Send + Sync {
    fn probe(&self, path: &Path) -> Result<Probe>;
    fn frame_index(&self, path: &Path) -> Result<FrameIndex>;
    fn frames(&self, requests: &[FrameRequest]) -> Result<Vec<PathBuf>>;
    fn filmstrip(&self, path: &Path, out: &Path) -> Result<()>;
    fn peaks(&self, path: &Path, out: &Path) -> Result<()>;
    fn export(&self, plan: &ExportPlan, progress: &dyn Fn(f32)) -> Result<()>;
}

/// The backend for this platform. Until M1 it refuses everything.
pub fn backend() -> Box<dyn MediaBackend> {
    Box::new(Unavailable)
}

/// Length of a source in project frames, from its duration.
pub fn frames_for(duration_seconds: f64, fps: scrub_core::Fps) -> Frame {
    (duration_seconds * fps.as_f64()).floor() as Frame
}

struct Unavailable;

impl MediaBackend for Unavailable {
    fn probe(&self, _: &Path) -> Result<Probe> {
        Err(MediaError::NotImplemented("probe"))
    }
    fn frame_index(&self, _: &Path) -> Result<FrameIndex> {
        Err(MediaError::NotImplemented("frame index"))
    }
    fn frames(&self, _: &[FrameRequest]) -> Result<Vec<PathBuf>> {
        Err(MediaError::NotImplemented("frames"))
    }
    fn filmstrip(&self, _: &Path, _: &Path) -> Result<()> {
        Err(MediaError::NotImplemented("filmstrip"))
    }
    fn peaks(&self, _: &Path, _: &Path) -> Result<()> {
        Err(MediaError::NotImplemented("peaks"))
    }
    fn export(&self, _: &ExportPlan, _: &dyn Fn(f32)) -> Result<()> {
        Err(MediaError::NotImplemented("export"))
    }
}
