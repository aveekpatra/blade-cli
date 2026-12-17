//! The macOS backend: AVFoundation, Core Media, Core Graphics, Core Text and
//! ImageIO through the objc2 crates. See docs/spec/07-media.md.
//!
//! Every call builds its own AVFoundation objects on the calling thread and
//! drops them before returning, so `Avf` holds no state and is Send + Sync.
//! Each call runs inside an autorelease pool because the engine's threads
//! have none of their own.

mod caption;
mod decode;
mod draw;
mod effects;
mod export;
mod motion;
mod pool;
mod probe;
mod see;
mod source;

use std::path::Path;

use objc2::rc::autoreleasepool;

use crate::{
    ExportPlan, Filmstrip, FrameIndex, FrameRequest, MediaBackend, MediaError, Probe, Result,
    ScreenText, Sentence, SheetRequest,
};

/// The AVFoundation backend.
pub struct Avf;

impl MediaBackend for Avf {
    fn probe(&self, path: &Path) -> Result<Probe> {
        autoreleasepool(|_| probe::probe(path))
    }

    fn frame_index(&self, path: &Path) -> Result<FrameIndex> {
        autoreleasepool(|_| probe::frame_index(path))
    }

    fn frames(&self, requests: &[FrameRequest]) -> Result<()> {
        decode::frames(requests)
    }

    fn sheet(&self, request: &SheetRequest) -> Result<()> {
        draw::sheet(request)
    }

    fn filmstrip(&self, path: &Path, out: &Path) -> Result<Filmstrip> {
        autoreleasepool(|_| draw::filmstrip(path, out))
    }

    fn motion(&self, path: &Path, step: f64) -> Result<Vec<f32>> {
        motion::motion(path, step)
    }

    fn activity(&self, path: &Path, step: f64, samples: std::ops::Range<usize>) -> Result<Vec<crate::Area>> {
        motion::activity(path, step, samples)
    }

    fn drawn_frame(&self, request: &crate::DrawnFrame) -> Result<()> {
        autoreleasepool(|_| effects::drawn_frame(request))
    }

    fn jumps(&self, joins: &[crate::Join]) -> Result<Vec<f32>> {
        motion::jumps(joins)
    }

    fn peaks(&self, _: &Path, _: &Path) -> Result<()> {
        // Milestone M2.
        Err(MediaError::NotImplemented("peaks"))
    }

    fn read_text(
        &self,
        path: &Path,
        times: &[f64],
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Vec<ScreenText>> {
        see::read_text(path, times, progress)
    }

    fn transcribe(&self, path: &Path, progress: &dyn Fn(f32) -> bool) -> Result<Vec<Sentence>> {
        see::transcribe(path, progress)
    }

    fn export(&self, plan: &ExportPlan, progress: &dyn Fn(f32) -> bool) -> Result<()> {
        autoreleasepool(|_| export::export(plan, progress))
    }
}
