//! Probe and frame index: header and sample table only, no decoding.

use std::path::Path;

use objc2_av_foundation::AVAssetTrack;
use objc2_core_media::{CMAudioFormatDescriptionGetStreamBasicDescription, CMTime};
use blade_core::model::{Audio, Video};

use super::source::{self, Source, seconds};
use crate::{FrameIndex, MediaError, Probe, Result};

pub fn probe(path: &Path) -> Result<Probe> {
    let source = Source::open(path)?;
    if source.video.is_none() && source.audio.is_none() {
        return Err(MediaError::Media(format!(
            "no video or audio AVFoundation can read in {}",
            path.display()
        )));
    }
    Ok(Probe {
        duration: source.duration(),
        start: source.start(),
        video: source.video.as_deref().map(video),
        audio: source.audio.as_deref().and_then(audio),
    })
}

fn video(track: &AVAssetTrack) -> Video {
    let codec = source::format(track)
        .map(|format| source::fourcc(unsafe { format.media_sub_type() }))
        .unwrap_or_default();
    let (size, transform) = unsafe { (track.naturalSize(), track.preferredTransform()) };
    let (width, height) = source::display_size(size, transform);
    let rate = unsafe { track.nominalFrameRate() } as f64;
    Video {
        codec,
        width: width as u32,
        height: height as u32,
        rate,
        rotation: source::rotation(transform),
        variable_rate: variable_rate(rate, unsafe { track.minFrameDuration() }),
    }
}

/// A track is variable rate when its shortest frame is noticeably shorter
/// (or longer) than the average one. 2% allows for rounding in the file's
/// timescale, like 1001/30000 against 1/29.97.
fn variable_rate(rate: f64, min_frame_duration: CMTime) -> bool {
    let shortest = seconds(min_frame_duration);
    if rate <= 0.0 || shortest <= 0.0 {
        return false;
    }
    let average = 1.0 / rate;
    ((shortest - average) / average).abs() > 0.02
}

fn audio(track: &AVAssetTrack) -> Option<Audio> {
    let format = source::format(track)?;
    let codec = source::fourcc(unsafe { format.media_sub_type() });
    let description = unsafe { CMAudioFormatDescriptionGetStreamBasicDescription(&format) };
    // Null for a format that is not audio; report the codec anyway.
    let (sample_rate, channels) = match unsafe { description.as_ref() } {
        Some(d) => (d.mSampleRate.round() as u32, d.mChannelsPerFrame),
        None => (0, 0),
    };
    Some(Audio {
        codec,
        sample_rate,
        channels,
    })
}

/// Every frame's time and keyframe flag from the sample table, through
/// AVSampleCursor, which reads the index and not the sample data.
pub fn frame_index(path: &Path) -> Result<FrameIndex> {
    let source = Source::open(path)?;
    let track = source.video(path)?;
    if !unsafe { track.canProvideSampleCursors() } {
        // Some containers (like MPEG-TS) have no sample table to walk.
        return Ok(FrameIndex::default());
    }
    let mut samples = media_samples(track)?;
    // Cursor times are media times. The track's edit list maps them onto
    // the track timeline (and so the asset timeline); frames outside every
    // edit are never shown and are dropped.
    let segments = edits(track);
    let start = source.start();
    samples.retain_mut(|sample| match to_track_time(&segments, sample.0) {
        Some(time) => {
            sample.0 = time - start;
            true
        }
        None => false,
    });
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut index = FrameIndex::default();
    for (i, (time, key)) in samples.into_iter().enumerate() {
        index.times.push(time);
        if key {
            index.keyframes.push(i as u32);
        }
    }
    Ok(index)
}

/// (presentation time in media seconds, is keyframe) for each sample, in
/// decode order.
fn media_samples(track: &AVAssetTrack) -> Result<Vec<(f64, bool)>> {
    let cursor = unsafe { track.makeSampleCursorAtFirstSampleInDecodeOrder() }
        .ok_or_else(|| MediaError::Media("no sample cursor for the video track".into()))?;
    let mut samples = Vec::new();
    loop {
        let time = seconds(unsafe { cursor.presentationTimeStamp() });
        let key = unsafe { cursor.currentSampleSyncInfo() }
            .sampleIsFullSync
            .as_bool();
        samples.push((time, key));
        if unsafe { cursor.stepInDecodeOrderByCount(1) } != 1 {
            break;
        }
    }
    Ok(samples)
}

/// One edit: media times from `media_start` for `duration` seconds show at
/// track time `track_start`.
struct Edit {
    media_start: f64,
    track_start: f64,
    duration: f64,
}

fn edits(track: &AVAssetTrack) -> Vec<Edit> {
    let segments = unsafe { track.segments() };
    segments
        .iter()
        .filter(|segment| !unsafe { segment.isEmpty() })
        .map(|segment| {
            let mapping = unsafe { segment.timeMapping() };
            Edit {
                media_start: seconds(mapping.source.start),
                track_start: seconds(mapping.target.start),
                duration: seconds(mapping.source.duration),
            }
        })
        .collect()
}

fn to_track_time(edits: &[Edit], media: f64) -> Option<f64> {
    if edits.is_empty() {
        return Some(media);
    }
    // A small allowance so rounding in the edit list does not drop a frame.
    let slack = 1e-6;
    edits
        .iter()
        .find(|e| media >= e.media_start - slack && media < e.media_start + e.duration - slack)
        .map(|e| e.track_start + (media - e.media_start))
}
