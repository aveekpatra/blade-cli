//! Opening a file and reading what its video and audio tracks say about
//! themselves. Everything here reads the header only.

use std::path::Path;

use objc2::rc::Retained;
use objc2_av_foundation::{
    AVAsset, AVAssetTrack, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_foundation::{CGAffineTransform, CGSize};
use objc2_core_media::{CMFormatDescription, CMTime, CMTimeFlags, kCMTimeNegativeInfinity};
use objc2_foundation::{NSError, NSURL};

use crate::{MediaError, Result};

/// An opened file with its first video track and first audio track.
pub struct Source {
    pub asset: Retained<AVURLAsset>,
    pub video: Option<Retained<AVAssetTrack>>,
    pub audio: Option<Retained<AVAssetTrack>>,
    /// See `start`. Worked out once, since every time we build needs it.
    start: f64,
}

impl Source {
    /// Opens `path`. A missing file is `Offline`; a file AVFoundation cannot
    /// read has no tracks, which callers report in their own words.
    pub fn open(path: &Path) -> Result<Source> {
        if !path.is_file() {
            return Err(MediaError::Offline(path.to_path_buf()));
        }
        let url = NSURL::from_file_path(path)
            .ok_or_else(|| MediaError::Media(format!("bad path: {}", path.display())))?;
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        let video = first_track(&asset, unsafe { AVMediaTypeVideo });
        let audio = first_track(&asset, unsafe { AVMediaTypeAudio });
        let start = video
            .as_deref()
            .or(audio.as_deref())
            .map_or(0.0, first_shown);
        Ok(Source {
            asset,
            video,
            audio,
            start,
        })
    }

    /// The video track, or an error naming the file.
    pub fn video(&self, path: &Path) -> Result<&AVAssetTrack> {
        self.video
            .as_deref()
            .ok_or_else(|| MediaError::Media(format!("no video track in {}", path.display())))
    }

    /// The track times count from: video, or audio when there is no video.
    fn main_track(&self) -> Option<&AVAssetTrack> {
        self.video.as_deref().or(self.audio.as_deref())
    }

    /// Asset time in seconds of the first video frame (or first audio
    /// sample when there is no video). Usually zero; see `first_shown`.
    pub fn start(&self) -> f64 {
        self.start
    }

    /// Seconds from the first video frame to the end of the video track (or
    /// audio, or the whole asset when it has neither).
    pub fn duration(&self) -> f64 {
        match self.main_track() {
            Some(track) => {
                let range = unsafe { track.timeRange() };
                seconds(range.start) + seconds(range.duration) - self.start
            }
            #[allow(deprecated)]
            None => seconds(unsafe { self.asset.duration() }),
        }
    }

    /// Timescale used to build times for this source: the video track's own,
    /// so a time lands on the tick a frame starts on.
    pub fn timescale(&self) -> i32 {
        let scale = self
            .video
            .as_deref()
            .map(|track| unsafe { track.naturalTimeScale() })
            .unwrap_or(0);
        if scale > 0 { scale } else { 90_000 }
    }

    /// Asset time for `seconds` after the first frame. Rounds up to a whole
    /// tick so a time exactly on a frame boundary picks that frame, not the
    /// one before it.
    pub fn time_at(&self, seconds_after_start: f64) -> CMTime {
        let scale = self.timescale();
        let at = self.start + seconds_after_start.max(0.0);
        let ticks = (at * scale as f64 - 1e-3).ceil().max(0.0) as i64;
        unsafe { CMTime::new(ticks, scale) }
    }

    /// The picture's size after the track's rotation is applied.
    pub fn display_size(&self, path: &Path) -> Result<(f64, f64)> {
        let track = self.video(path)?;
        let (size, transform) = unsafe { (track.naturalSize(), track.preferredTransform()) };
        Ok(display_size(size, transform))
    }

    pub fn asset(&self) -> &AVAsset {
        &self.asset
    }
}

#[allow(deprecated)]
fn first_track(asset: &AVURLAsset, kind: Option<&AVMediaType>) -> Option<Retained<AVAssetTrack>> {
    // The async loadTracksWithMediaType is reachable through block2, but the
    // synchronous call is simpler and we are on a worker thread anyway.
    let kind = kind?;
    unsafe { asset.tracksWithMediaType(kind) }.firstObject()
}

/// Asset time of the first thing `track` shows, in seconds.
///
/// Two cases move it past zero. An MP4 that keeps a stream's timestamps
/// starts with an empty edit, which the track's time range includes, so the
/// start is where the first edit with media begins. A file whose video
/// starts after its audio (common in MPEG-TS) has an earliest frame later
/// than its edit; that frame's own timestamp says so. The later of the two
/// is when the first frame shows.
fn first_shown(track: &AVAssetTrack) -> f64 {
    let segments = unsafe { track.segments() };
    let edit = segments
        .iter()
        .find(|segment| !unsafe { segment.isEmpty() });
    let Some(edit) = edit else {
        return seconds(unsafe { track.timeRange() }.start);
    };
    let mapping = unsafe { edit.timeMapping() };
    let edit_start = seconds(mapping.target.start);
    match first_presentation(track) {
        Some(media) => edit_start.max(edit_start + media - seconds(mapping.source.start)),
        None => edit_start,
    }
}

/// Media time of the track's earliest frame in presentation order, read
/// from the sample table.
fn first_presentation(track: &AVAssetTrack) -> Option<f64> {
    if !unsafe { track.canProvideSampleCursors() } {
        return None;
    }
    let earliest = unsafe { kCMTimeNegativeInfinity };
    let cursor = unsafe { track.makeSampleCursorWithPresentationTimeStamp(earliest) }?;
    Some(seconds(unsafe { cursor.presentationTimeStamp() }))
}

/// Seconds in a CMTime, or 0 for an invalid or indefinite one.
pub fn seconds(time: CMTime) -> f64 {
    if !time.flags.contains(CMTimeFlags::Valid) || time.timescale == 0 {
        return 0.0;
    }
    time.value as f64 / time.timescale as f64
}

/// Width and height after `transform`, so a portrait phone video reports a
/// portrait size.
pub fn display_size(size: CGSize, t: CGAffineTransform) -> (f64, f64) {
    let width = (t.a * size.width + t.c * size.height).abs();
    let height = (t.b * size.width + t.d * size.height).abs();
    (width.round(), height.round())
}

/// Clockwise rotation in degrees from a display matrix, snapped to 0, 90,
/// 180 or 270. Video coordinates point down, so atan2(b, a) is clockwise.
pub fn rotation(t: CGAffineTransform) -> i32 {
    let degrees = t.b.atan2(t.a).to_degrees();
    ((degrees / 90.0).round() as i32 * 90).rem_euclid(360)
}

/// The first format description of a track, which names its codec.
pub fn format(track: &AVAssetTrack) -> Option<Retained<CMFormatDescription>> {
    let list = unsafe { track.formatDescriptions() };
    let first = list.firstObject()?;
    // formatDescriptions holds CMFormatDescriptionRefs bridged as ids.
    let pointer = Retained::into_raw(first).cast::<CMFormatDescription>();
    unsafe { Retained::from_raw(pointer) }
}

/// A four character code as text, like `avc1` or `aac`. Trailing spaces
/// (as in `aac `) are dropped.
pub fn fourcc(code: u32) -> String {
    let bytes = code.to_be_bytes();
    let text: String = bytes
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            }
        })
        .collect();
    text.trim_end().to_string()
}

/// An AVFoundation error as a MediaError: its description, plus the reason
/// when AVFoundation gives one, since descriptions like "Operation Stopped"
/// say little on their own.
pub fn ns_error(error: &NSError) -> MediaError {
    let mut text = error.localizedDescription().to_string();
    if let Some(reason) = error.localizedFailureReason() {
        text.push_str(": ");
        text.push_str(&reason.to_string());
    }
    MediaError::Media(text)
}
