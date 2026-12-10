//! How much the picture changes between samples, for finding still
//! stretches and screen changes. Frames decode small and compare as gray.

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
        let mut grays: Vec<Vec<u8>> = vec![Vec::new(); times.len()];
        generate(&generator, &times, |i, image| {
            grays[i] = gray(&image, WIDTH, height)?;
            Ok(())
        })?;
        Ok(grays.windows(2).map(|w| changed(&w[0], &w[1])).collect())
    })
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
