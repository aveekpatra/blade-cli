//! How much the picture changes between samples, for finding still
//! stretches and screen changes. Frames decode small and compare as gray.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ops::Range;
use std::path::Path;
use std::thread;

use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGInterpolationQuality,
};

use super::decode::{generate, generator};
use super::source::Source;
use crate::{MediaError, Result};

/// Width the frames are compared at. Wide enough that a line of new text
/// in a screen recording changes some pixels.
const WIDTH: usize = 192;
/// Threads sharing one source, each with its own stretch of samples.
const WORKERS: usize = 4;
/// A pixel has changed when its gray level moves by more than this.
const THRESHOLD: u8 = 24;

/// Samples the source every `step` seconds and returns, for each pair of
/// neighboring samples, the share of pixels (0..1) that changed.
pub fn motion(path: &Path, step: f64) -> Result<Vec<f32>> {
    if step <= 0.0 || !step.is_finite() {
        return Err(MediaError::Media("the step must be above zero".into()));
    }
    let (duration, height) = {
        let source = Source::open(path)?;
        let (width, height) = source.display_size(path)?;
        let height = ((WIDTH as f64 * height / width).round() as usize).max(1);
        (source.duration(), height)
    };
    let count = ((duration - 1e-3).max(0.0) / step).floor() as usize + 1;
    if count < 2 {
        return Ok(Vec::new());
    }
    // Each worker also decodes the first sample of the next stretch, so
    // every neighboring pair is compared once.
    let chunk = (count - 1).div_ceil(WORKERS);
    let parts = thread::scope(|scope| {
        let handles: Vec<_> = (0..count - 1)
            .step_by(chunk)
            .map(|first| {
                let samples = first..(first + chunk + 1).min(count);
                scope.spawn(move || worker(path, samples, step, height))
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err(MediaError::Media("a decoding thread panicked".into())))
            })
            .collect::<Result<Vec<_>>>()
    })?;
    Ok(parts.concat())
}

/// Width joins are compared at: big enough that the pointer moving across
/// a join shows.
const JOIN_WIDTH: usize = 640;

/// For each join, the share of pixels that differ between the frame before
/// it and the frame after it, at 640 pixels wide.
pub fn jumps(joins: &[crate::Join]) -> Result<Vec<f32>> {
    autoreleasepool(|_| {
        let mut sources: std::collections::HashMap<&Path, (Source, usize)> = std::collections::HashMap::new();
        let mut out = Vec::with_capacity(joins.len());
        for join in joins {
            let mut frames = Vec::with_capacity(2);
            for (path, seconds) in [&join.before, &join.after] {
                if !sources.contains_key(path.as_path()) {
                    let source = Source::open(path)?;
                    let (width, height) = source.display_size(path)?;
                    let height = ((JOIN_WIDTH as f64 * height / width).round() as usize).max(1);
                    sources.insert(path.as_path(), (source, height));
                }
                let (source, height) = &sources[path.as_path()];
                let generator = generator(source, CGSize::new(JOIN_WIDTH as f64, *height as f64), 0.0);
                let mut gray_frame = None;
                generate(&generator, &[source.time_at(*seconds)], |_, image| {
                    gray_frame = Some(gray(&image, JOIN_WIDTH, *height)?);
                    Ok(())
                })?;
                frames.push(gray_frame.unwrap_or_default());
            }
            out.push(changed(&frames[0], &frames[1]));
        }
        Ok(out)
    })
}

fn worker(path: &Path, samples: Range<usize>, step: f64, height: usize) -> Result<Vec<f32>> {
    autoreleasepool(|_| {
        let source = Source::open(path)?;
        // Just under half a step either way: the generator may use a cheaper
        // nearby frame, but never the same frame for two samples.
        let generator = generator(
            &source,
            CGSize::new(WIDTH as f64, height as f64),
            step * 0.45,
        );
        let times: Vec<_> = samples
            .clone()
            .map(|i| source.time_at(i as f64 * step))
            .collect();
        let mut diffs = Diffs::new(times.len());
        generate(&generator, &times, |i, image| {
            diffs.add(i, gray(&image, WIDTH, height)?);
            Ok(())
        })?;
        Ok(diffs.finish())
    })
}

/// Compares neighboring samples as they arrive, keeping only the last one
/// compared plus any that came early, so memory stays at a few frames
/// however long the stretch is.
struct Diffs {
    /// The sample the next one is compared with, once it has arrived.
    previous: Option<Vec<u8>>,
    /// Index of the next sample to compare.
    next: usize,
    /// Samples that arrived before the ones ahead of them.
    early: BTreeMap<usize, Vec<u8>>,
    out: Vec<f32>,
}

impl Diffs {
    fn new(samples: usize) -> Diffs {
        Diffs {
            previous: None,
            next: 0,
            early: BTreeMap::new(),
            out: Vec::with_capacity(samples.saturating_sub(1)),
        }
    }

    fn add(&mut self, index: usize, gray: Vec<u8>) {
        if index != self.next {
            self.early.insert(index, gray);
            return;
        }
        let mut current = gray;
        loop {
            if let Some(previous) = &self.previous {
                self.out.push(changed(previous, &current));
            }
            self.previous = Some(current);
            self.next += 1;
            match self.early.remove(&self.next) {
                Some(gray) => current = gray,
                None => break,
            }
        }
    }

    fn finish(self) -> Vec<f32> {
        self.out
    }
}

/// `image` scaled to `width` x `height` as 8-bit gray.
fn gray(image: &CGImage, width: usize, height: usize) -> Result<Vec<u8>> {
    let mut pixels = vec![0u8; width * height];
    let space = CGColorSpace::new_device_gray();
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast::<c_void>(),
            width,
            height,
            8,
            width,
            space.as_deref(),
            CGImageAlphaInfo::None.0,
        )
    }
    .ok_or_else(|| MediaError::Media("could not make a gray bitmap".into()))?;
    CGContext::set_interpolation_quality(Some(&context), CGInterpolationQuality::Medium);
    let rect = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(width as f64, height as f64),
    );
    CGContext::draw_image(Some(&context), rect, Some(image));
    drop(context);
    Ok(pixels)
}

/// Share of pixels whose gray level moved by more than `THRESHOLD`.
fn changed(a: &[u8], b: &[u8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 1.0;
    }
    let moved = a
        .iter()
        .zip(b)
        .filter(|(x, y)| x.abs_diff(**y) > THRESHOLD)
        .count();
    moved as f32 / a.len() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames() -> Vec<Vec<u8>> {
        (0..9u8)
            .map(|i| {
                (0..64u8)
                    .map(|p| p.wrapping_mul(i).wrapping_add(i * 30))
                    .collect()
            })
            .collect()
    }

    fn all_at_once(grays: &[Vec<u8>]) -> Vec<f32> {
        grays.windows(2).map(|w| changed(&w[0], &w[1])).collect()
    }

    #[test]
    fn diffs_in_order_match_comparing_all_at_once() {
        let grays = frames();
        let mut diffs = Diffs::new(grays.len());
        for (i, gray) in grays.iter().enumerate() {
            diffs.add(i, gray.clone());
        }
        assert_eq!(diffs.finish(), all_at_once(&grays));
    }

    #[test]
    fn diffs_out_of_order_match_comparing_all_at_once() {
        let grays = frames();
        let order = [2, 0, 1, 5, 3, 4, 8, 7, 6];
        let mut diffs = Diffs::new(grays.len());
        for &i in &order {
            diffs.add(i, grays[i].clone());
        }
        assert!(diffs.early.is_empty());
        assert_eq!(diffs.finish(), all_at_once(&grays));
    }
}
