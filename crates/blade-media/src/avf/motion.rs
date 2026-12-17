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

/// Like `motion`, for samples `samples` only, with the box around the
/// pixels that changed. Four threads share the samples when there are many.
pub fn activity(path: &Path, step: f64, samples: Range<usize>) -> Result<Vec<crate::Area>> {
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
    let samples = samples.start.min(count)..samples.end.min(count);
    if samples.len() < 2 {
        return Ok(Vec::new());
    }
    let pairs = samples.len() - 1;
    let workers = if pairs > 40 { WORKERS } else { 1 };
    let chunk = pairs.div_ceil(workers);
    let parts = thread::scope(|scope| {
        let handles: Vec<_> = (samples.start..samples.end - 1)
            .step_by(chunk)
            .map(|first| {
                let range = first..(first + chunk + 1).min(samples.end);
                scope.spawn(move || area_worker(path, range, step, height))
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

fn area_worker(path: &Path, samples: Range<usize>, step: f64, height: usize) -> Result<Vec<crate::Area>> {
    autoreleasepool(|_| {
        let source = Source::open(path)?;
        let generator = generator(&source, CGSize::new(WIDTH as f64, height as f64), step * 0.45);
        let times: Vec<_> = samples.clone().map(|i| source.time_at(i as f64 * step)).collect();
        let mut frames: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        let mut out = Vec::with_capacity(times.len().saturating_sub(1));
        let mut next = 0;
        generate(&generator, &times, |i, image| {
            frames.insert(i, gray(&image, WIDTH, height)?);
            // Compare each pair as soon as both have arrived, in order.
            while let (Some(a), Some(b)) = (frames.get(&next), frames.get(&(next + 1))) {
                out.push(changed_area(a, b, WIDTH, height));
                frames.remove(&next);
                next += 1;
            }
            Ok(())
        })?;
        Ok(out)
    })
}

/// The share of pixels that changed and the box around them, from the 5th
/// to the 95th percentile of their columns and rows, so a few stray pixels
/// far away do not stretch it.
fn changed_area(a: &[u8], b: &[u8], width: usize, height: usize) -> crate::Area {
    if a.is_empty() || a.len() != b.len() {
        return crate::Area {
            change: 1.0,
            area: Some([0.0, 0.0, 1.0, 1.0]),
        };
    }
    let mut cols = vec![0u32; width];
    let mut rows = vec![0u32; height];
    let mut moved = 0u32;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x.abs_diff(*y) > THRESHOLD {
            cols[i % width] += 1;
            rows[i / width] += 1;
            moved += 1;
        }
    }
    let change = moved as f32 / a.len() as f32;
    if moved < 3 {
        return crate::Area { change, area: None };
    }
    let spread = |counts: &[u32]| {
        let (lo_at, hi_at) = ((moved as f32 * 0.05).floor() as u32, (moved as f32 * 0.95).ceil() as u32);
        let mut seen = 0;
        let (mut lo, mut hi) = (0, counts.len() - 1);
        let mut found_lo = false;
        for (i, &c) in counts.iter().enumerate() {
            if c == 0 {
                continue;
            }
            seen += c;
            if !found_lo && seen > lo_at {
                lo = i;
                found_lo = true;
            }
            if seen >= hi_at {
                hi = i;
                break;
            }
        }
        (lo as f32 / counts.len() as f32, (hi + 1) as f32 / counts.len() as f32)
    };
    let (x0, x1) = spread(&cols);
    let (y0, y1) = spread(&rows);
    crate::Area {
        change,
        area: Some([x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]),
    }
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
    fn the_change_box_holds_the_change_and_skips_strays() {
        let (w, h) = (100, 50);
        let before = vec![0u8; w * h];
        let mut after = before.clone();
        // Typing: a block from x 20..40, y 10..15.
        for y in 10..15 {
            for x in 20..40 {
                after[y * w + x] = 200;
            }
        }
        // One stray pixel far away, like the pointer.
        after[45 * w + 95] = 200;
        let area = changed_area(&before, &after, w, h);
        let [x, y, bw, bh] = area.area.unwrap();
        assert!((x - 0.2).abs() < 0.02 && (bw - 0.2).abs() < 0.03, "{x} {bw}");
        assert!((y - 0.2).abs() < 0.03 && (bh - 0.1).abs() < 0.03, "{y} {bh}");
        assert!((area.change - 101.0 / 5000.0).abs() < 1e-6);
        // Nothing changed: no box.
        assert_eq!(changed_area(&before, &before, w, h).area, None);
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
