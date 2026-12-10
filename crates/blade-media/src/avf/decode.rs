//! Decoding frames with AVAssetImageGenerator and writing JPEGs with ImageIO.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::{
    AVAssetImageGenerator, AVAssetImageGeneratorResult, NSValueAVFoundationExtensions,
};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFURL, CGSize};
use objc2_core_graphics::CGImage;
use objc2_core_media::CMTime;
use objc2_foundation::{NSArray, NSError, NSValue};
use objc2_image_io::{CGImageDestination, kCGImageDestinationLossyCompressionQuality};

use super::pool::pool;
use super::source::Source;
use crate::{FrameRequest, MediaError, Result};

/// JPEG quality for every image Blade writes.
const JPEG_QUALITY: f64 = 0.8;

/// How long to wait for one image before giving up on the generator.
const IMAGE_TIMEOUT: Duration = Duration::from_secs(60);
/// Most decoders working on one file's frames at once. Frames far apart
/// each decode from their own keyframe, so several decoders side by side
/// finish sooner than one going through them in turn.
pub const WORKERS: usize = 4;
/// Fewest frames worth giving a decoder of its own.
const SMALLEST_RUN: usize = 2;

/// A generator for `source` that applies the file's rotation, scales to fit
/// `max` while decoding, and accepts frames within `tolerance` seconds of
/// the asked time (zero for exact frames).
pub fn generator(source: &Source, max: CGSize, tolerance: f64) -> Retained<AVAssetImageGenerator> {
    let generator = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(source.asset()) };
    let tolerance = unsafe { CMTime::with_seconds(tolerance, source.timescale()) };
    unsafe {
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(max);
        generator.setRequestedTimeToleranceBefore(tolerance);
        generator.setRequestedTimeToleranceAfter(tolerance);
    }
    generator
}

/// Decodes the images at `times` in one batch and hands each to `each` on
/// this thread, with its index in `times`, as soon as it arrives. Batch mode
/// decodes forward through a keyframe interval once for all the times in
/// it, so `times` should be sorted.
pub fn generate(
    generator: &AVAssetImageGenerator,
    times: &[CMTime],
    mut each: impl FnMut(usize, CFRetained<CGImage>) -> Result<()>,
) -> Result<()> {
    if times.is_empty() {
        return Ok(());
    }
    // Results come back keyed by the requested time's tick value.
    let mut slots: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, time) in times.iter().enumerate() {
        slots.entry(time.value).or_default().push(i);
    }
    let (sender, receiver) = mpsc::channel();
    let handler = RcBlock::new(
        move |asked: CMTime,
              image: *mut CGImage,
              _actual: CMTime,
              result: AVAssetImageGeneratorResult,
              error: *mut NSError| {
            let outcome = image_outcome(image, result, error);
            // The receiver is gone if the caller stopped early; nothing to do.
            let _ = sender.send((asked.value, outcome));
        },
    );
    let values: Vec<Retained<NSValue>> = times
        .iter()
        .map(|&t| unsafe { NSValue::valueWithCMTime(t) })
        .collect();
    let array = NSArray::from_retained_slice(&values);
    let handler_pointer = RcBlock::as_ptr(&handler);
    unsafe {
        generator.generateCGImagesAsynchronouslyForTimes_completionHandler(&array, handler_pointer)
    };

    let result = receive_all(&receiver, times.len(), &mut slots, &mut each);
    if result.is_err() {
        unsafe { generator.cancelAllCGImageGeneration() };
    }
    result
}

type Outcome = std::result::Result<CFRetained<CGImage>, String>;

/// Runs on AVFoundation's queue: keeps the image (the generator releases it
/// after the handler returns) or turns the error into text.
fn image_outcome(
    image: *mut CGImage,
    result: AVAssetImageGeneratorResult,
    error: *mut NSError,
) -> Outcome {
    if let (AVAssetImageGeneratorResult::Succeeded, Some(image)) = (result, NonNull::new(image)) {
        return Ok(unsafe { CFRetained::retain(image) });
    }
    if result == AVAssetImageGeneratorResult::Cancelled {
        return Err("cancelled".into());
    }
    match unsafe { error.as_ref() } {
        Some(error) => Err(match super::source::ns_error(error) {
            MediaError::Media(text) => text,
            other => other.to_string(),
        }),
        None => Err("could not decode the frame".into()),
    }
}

fn receive_all(
    receiver: &mpsc::Receiver<(i64, Outcome)>,
    count: usize,
    slots: &mut HashMap<i64, Vec<usize>>,
    each: &mut impl FnMut(usize, CFRetained<CGImage>) -> Result<()>,
) -> Result<()> {
    for _ in 0..count {
        let (value, outcome) = receiver
            .recv_timeout(IMAGE_TIMEOUT)
            .map_err(|_| MediaError::Media("timed out waiting for a frame".into()))?;
        let image = outcome.map_err(MediaError::Media)?;
        let index = slots
            .get_mut(&value)
            .and_then(|list| list.pop())
            .ok_or_else(|| MediaError::Media("got a frame nobody asked for".into()))?;
        each(index, image)?;
    }
    Ok(())
}

/// Writes `image` as a JPEG at quality 0.8.
pub fn write_jpeg(image: &CGImage, out: &Path) -> Result<()> {
    let fail = || MediaError::Media(format!("could not write {}", out.display()));
    let url = CFURL::from_file_path(out).ok_or_else(fail)?;
    let kind = CFString::from_static_str("public.jpeg");
    let destination =
        unsafe { CGImageDestination::with_url(&url, &kind, 1, None) }.ok_or_else(fail)?;
    let quality = CFNumber::new_f64(JPEG_QUALITY);
    let key = unsafe { kCGImageDestinationLossyCompressionQuality };
    let properties = CFDictionary::<CFString, CFNumber>::from_slices(&[key], &[&quality]);
    unsafe { destination.add_image(image, Some(properties.as_opaque())) };
    if unsafe { destination.finalize() } {
        Ok(())
    } else {
        Err(fail())
    }
}

/// Exact frames to JPEG files. Each source's frames, in time order, are
/// split into runs that decode side by side, each on a decoder from the
/// pool; within a run, frames decode in time order.
pub fn frames(requests: &[FrameRequest]) -> Result<()> {
    let mut runs: Vec<(&Path, Vec<usize>)> = Vec::new();
    for (path, mut list) in by_source(requests.iter().map(|r| r.path.as_path())) {
        list.sort_by(|&a, &b| requests[a].seconds.total_cmp(&requests[b].seconds));
        runs.extend(split_runs(&list).into_iter().map(|run| (path, run.to_vec())));
    }
    if runs.len() == 1 {
        let (path, list) = runs.pop().expect("one run");
        return autoreleasepool(|_| source_frames(path, &list, requests));
    }
    thread::scope(|scope| {
        let workers: Vec<_> = runs
            .into_iter()
            .map(|(path, list)| {
                scope.spawn(move || autoreleasepool(|_| source_frames(path, &list, requests)))
            })
            .collect();
        workers
            .into_iter()
            .try_for_each(|worker| worker.join().unwrap_or_else(|_| panicked()))
    })
}

/// Splits work sorted by time into up to `WORKERS` runs next to each other.
pub fn split_runs<T>(list: &[T]) -> Vec<&[T]> {
    let count = (list.len() / SMALLEST_RUN).clamp(1, WORKERS);
    list.chunks(list.len().div_ceil(count).max(1)).collect()
}

/// Indexes grouped by the source they come from, sources in path order.
pub fn by_source<'a>(paths: impl Iterator<Item = &'a Path>) -> BTreeMap<&'a Path, Vec<usize>> {
    let mut groups: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (i, path) in paths.enumerate() {
        groups.entry(path).or_default().push(i);
    }
    groups
}

pub fn panicked() -> Result<()> {
    Err(MediaError::Media("a decoding thread panicked".into()))
}

/// The requests `list` all from `path`: one decoder from the pool, one
/// batch per output width (almost always just one), each in time order.
fn source_frames(path: &Path, list: &[usize], requests: &[FrameRequest]) -> Result<()> {
    let lease = pool().take(path)?;
    let (display_width, display_height) = lease.display;
    let mut by_width: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for &i in list {
        by_width
            .entry(requests[i].width.max(1))
            .or_default()
            .push(i);
    }
    for (width, mut batch) in by_width {
        batch.sort_by(|&a, &b| requests[a].seconds.total_cmp(&requests[b].seconds));
        // Height follows the picture's shape; the generator fits inside both.
        let height = (width as f64 * display_height / display_width)
            .round()
            .max(1.0);
        lease.set(CGSize::new(width as f64, height), 0.0);
        let times: Vec<CMTime> = batch
            .iter()
            .map(|&i| lease.source.time_at(requests[i].seconds))
            .collect();
        let written = generate(&lease.generator, &times, |slot, image| {
            write_jpeg(&image, &requests[batch[slot]].out)
        });
        if let Err(error) = written {
            lease.discard();
            return Err(error);
        }
    }
    Ok(())
}
