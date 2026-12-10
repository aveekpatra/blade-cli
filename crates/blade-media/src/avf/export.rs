//! Export: an AVMutableComposition of the pieces, written by an
//! AVAssetExportSession, either passed through or re-encoded.

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_av_foundation::{
    AVAssetExportPreset640x480, AVAssetExportPreset960x540, AVAssetExportPreset1280x720,
    AVAssetExportPreset1920x1080, AVAssetExportPresetAppleProRes422LPCM,
    AVAssetExportPresetHEVC1920x1080, AVAssetExportPresetHEVCHighestQuality,
    AVAssetExportPresetHighestQuality, AVAssetExportPresetPassthrough, AVAssetExportSession,
    AVAssetExportSessionStatus, AVAssetTrack, AVFileType, AVFileTypeAppleM4V, AVFileTypeMPEG4,
    AVFileTypeQuickTimeMovie, AVMediaType, AVMediaTypeAudio, AVMediaTypeVideo,
    AVMutableComposition, AVMutableCompositionTrack, AVMutableVideoComposition,
    AVMutableVideoCompositionInstruction, AVMutableVideoCompositionLayerInstruction,
    AVVideoCompositionInstructionProtocol,
};
use objc2_core_foundation::{CGAffineTransform, CGSize};
use objc2_core_media::{CMTime, CMTimeRange};
use objc2_foundation::{NSArray, NSString, NSURL};

use super::source::{Source, display_size, ns_error, seconds};
use crate::{Codec, Container, ExportPlan, MediaError, Quality, Result};

/// How often progress is reported.
const POLL: Duration = Duration::from_millis(100);

/// One piece placed in the composition.
struct Placed {
    source: Source,
    /// Where it sits in the output.
    at: CMTimeRange,
}

pub fn export(plan: &ExportPlan, progress: &dyn Fn(f32) -> bool) -> Result<()> {
    if plan.pieces.is_empty() {
        return Err(MediaError::Media("nothing to export".into()));
    }
    let composition = unsafe { AVMutableComposition::composition() };
    let placed = build(&composition, plan)?;
    let session = session(&composition, plan, &placed)?;
    // AVAssetExportSession refuses to overwrite. The engine owns this path
    // (it is the `.partial` file), so a leftover from a failed run can go.
    if plan.out.exists() {
        std::fs::remove_file(&plan.out)
            .map_err(|e| MediaError::Media(format!("{}: {e}", plan.out.display())))?;
    }
    let url = file_url(&plan.out)?;
    unsafe {
        session.setOutputURL(Some(&url));
        session.setOutputFileType(Some(file_type(plan.container)?));
    }
    run(&session, progress)
}

/// Inserts each piece's video, and audio unless muted, one after another.
fn build(composition: &AVMutableComposition, plan: &ExportPlan) -> Result<Vec<Placed>> {
    let video = add_track(composition, unsafe { AVMediaTypeVideo })?;
    let audio = if plan.audio {
        Some(add_track(composition, unsafe { AVMediaTypeAudio })?)
    } else {
        None
    };
    let mut cursor = unsafe { CMTime::new(0, 1) };
    let mut placed = Vec::with_capacity(plan.pieces.len());
    let mut any_audio = false;
    for piece in &plan.pieces {
        let source = Source::open(&piece.path)?;
        let source_video = source.video(&piece.path)?;
        let from = source.time_at(piece.start);
        let to = source.time_at(piece.end);
        let range = unsafe { CMTimeRange::new(from, to.subtract(from)) };
        unsafe { video.insertTimeRange_ofTrack_atTime_error(range, source_video, cursor) }
            .map_err(|e| ns_error(&e))?;
        if let (Some(audio), Some(source_audio), false) =
            (&audio, source.audio.as_deref(), piece.muted)
        {
            unsafe { audio.insertTimeRange_ofTrack_atTime_error(range, source_audio, cursor) }
                .map_err(|e| ns_error(&e))?;
            any_audio = true;
        }
        let at = unsafe { CMTimeRange::new(cursor, range.duration) };
        cursor = unsafe { cursor.add(range.duration) };
        placed.push(Placed { source, at });
    }
    // An empty audio track can make the export fail; leave it out instead.
    if let (Some(audio), false) = (&audio, any_audio) {
        unsafe { composition.removeTrack(audio) };
    }
    // Passthrough keeps the first piece's rotation as the output's display
    // matrix. Re-encodes apply rotation in the video composition instead.
    if plan.codec == Codec::Copy {
        let first = placed[0].source.video(&plan.pieces[0].path)?;
        unsafe { video.setPreferredTransform(first.preferredTransform()) };
    }
    Ok(placed)
}

fn add_track(
    composition: &AVMutableComposition,
    kind: Option<&'static AVMediaType>,
) -> Result<Retained<AVMutableCompositionTrack>> {
    let kind = kind.ok_or_else(|| MediaError::Media("AVFoundation media type missing".into()))?;
    // Track ID 0 is kCMPersistentTrackID_Invalid: let AVFoundation choose.
    unsafe { composition.addMutableTrackWithMediaType_preferredTrackID(kind, 0) }
        .ok_or_else(|| MediaError::Media("could not add a track to the composition".into()))
}

fn session(
    composition: &AVMutableComposition,
    plan: &ExportPlan,
    placed: &[Placed],
) -> Result<Retained<AVAssetExportSession>> {
    let preset = preset(plan);
    let session =
        unsafe { AVAssetExportSession::exportSessionWithAsset_presetName(composition, preset) }
            .ok_or_else(|| {
                MediaError::Media(format!(
                    "this media cannot be exported with preset {preset}"
                ))
            })?;
    // Always set a video composition when re-encoding: without one, the
    // H.264 presets pass H.264 samples through untouched, and `--codec h264`
    // exists precisely to bake the cuts into newly encoded frames.
    if plan.codec != Codec::Copy {
        let video = video_composition(composition, plan, placed)?;
        unsafe { session.setVideoComposition(Some(&video)) };
    }
    Ok(session)
}

/// The export preset for the codec and quality. H.264 high is the highest
/// quality preset at the project size; medium and small step down a size
/// preset, which also lowers the bit rate.
fn preset(plan: &ExportPlan) -> &'static NSString {
    unsafe {
        match plan.codec {
            Codec::Copy => AVAssetExportPresetPassthrough,
            Codec::ProRes => AVAssetExportPresetAppleProRes422LPCM,
            Codec::Hevc => match plan.quality {
                Quality::High => AVAssetExportPresetHEVCHighestQuality,
                _ if plan.height > 1080 => AVAssetExportPresetHEVC1920x1080,
                _ => AVAssetExportPresetHEVCHighestQuality,
            },
            Codec::H264 => match (plan.quality, plan.height.min(plan.width)) {
                (Quality::High, _) => AVAssetExportPresetHighestQuality,
                (Quality::Medium, h) if h > 1080 => AVAssetExportPreset1920x1080,
                (Quality::Medium, h) if h > 720 => AVAssetExportPreset1280x720,
                (Quality::Medium, h) if h > 540 => AVAssetExportPreset960x540,
                (Quality::Small, h) if h > 1080 => AVAssetExportPreset1280x720,
                (Quality::Small, h) if h > 720 => AVAssetExportPreset960x540,
                _ => AVAssetExportPreset640x480,
            },
        }
    }
}

/// Renders at the project size, each piece rotated upright and scaled to fit
/// with black bars where its shape differs.
fn video_composition(
    composition: &AVMutableComposition,
    plan: &ExportPlan,
    placed: &[Placed],
) -> Result<Retained<AVMutableVideoComposition>> {
    let track = composition_video(composition)?;
    let render = CGSize::new(plan.width as f64, plan.height as f64);
    let mut instructions: Vec<Retained<ProtocolObject<dyn AVVideoCompositionInstructionProtocol>>> =
        Vec::new();
    for (piece, place) in plan.pieces.iter().zip(placed) {
        let source_video = place.source.video(&piece.path)?;
        let layer = unsafe {
            AVMutableVideoCompositionLayerInstruction::videoCompositionLayerInstructionWithAssetTrack(&track)
        };
        let transform = fit(source_video, render);
        unsafe { layer.setTransform_atTime(transform, place.at.start) };
        let instruction =
            unsafe { AVMutableVideoCompositionInstruction::videoCompositionInstruction() };
        let layers = NSArray::from_retained_slice(&[Retained::into_super(layer)]);
        unsafe {
            instruction.setTimeRange(place.at);
            instruction.setLayerInstructions(&layers);
        }
        instructions.push(ProtocolObject::from_retained(instruction));
    }
    let video = unsafe { AVMutableVideoComposition::videoComposition() };
    let first = placed[0].source.video(&plan.pieces[0].path)?;
    unsafe {
        video.setRenderSize(render);
        video.setFrameDuration(frame_duration(first));
        video.setInstructions(&NSArray::from_retained_slice(&instructions));
    }
    Ok(video)
}

fn composition_video(
    composition: &AVMutableComposition,
) -> Result<Retained<AVMutableCompositionTrack>> {
    let kind = unsafe { AVMediaTypeVideo }
        .ok_or_else(|| MediaError::Media("no video media type".into()))?;
    #[allow(deprecated)]
    let tracks = unsafe { composition.tracksWithMediaType(kind) };
    tracks
        .firstObject()
        .ok_or_else(|| MediaError::Media("composition has no video track".into()))
}

/// The track's display matrix, then a uniform scale to fit `render`, then a
/// shift to center it.
fn fit(track: &AVAssetTrack, render: CGSize) -> CGAffineTransform {
    let (size, rotate) = unsafe { (track.naturalSize(), track.preferredTransform()) };
    let (width, height) = display_size(size, rotate);
    // Where the rotated picture lands: some files' matrices leave it at a
    // negative offset, so measure the corners rather than trusting tx, ty.
    let corners = [
        (0.0, 0.0),
        (size.width, 0.0),
        (0.0, size.height),
        (size.width, size.height),
    ];
    let xs = corners.map(|(x, y)| rotate.a * x + rotate.c * y + rotate.tx);
    let ys = corners.map(|(x, y)| rotate.b * x + rotate.d * y + rotate.ty);
    let min_x = xs.into_iter().fold(f64::INFINITY, f64::min);
    let min_y = ys.into_iter().fold(f64::INFINITY, f64::min);
    let scale = (render.width / width.max(1.0)).min(render.height / height.max(1.0));
    let offset_x = (render.width - width * scale) / 2.0;
    let offset_y = (render.height - height * scale) / 2.0;
    CGAffineTransform {
        a: rotate.a * scale,
        b: rotate.b * scale,
        c: rotate.c * scale,
        d: rotate.d * scale,
        tx: (rotate.tx - min_x) * scale + offset_x,
        ty: (rotate.ty - min_y) * scale + offset_y,
    }
}

/// The source's frame duration, so a re-encode keeps its frame rate.
fn frame_duration(track: &AVAssetTrack) -> CMTime {
    let shortest = unsafe { track.minFrameDuration() };
    if seconds(shortest) > 0.0 {
        return shortest;
    }
    let rate = unsafe { track.nominalFrameRate() } as f64;
    let rate = if rate > 0.0 { rate } else { 30.0 };
    unsafe { CMTime::new((30_000.0 / rate).round() as i64, 30_000) }
}

fn file_type(container: Container) -> Result<&'static AVFileType> {
    let kind = unsafe {
        match container {
            Container::Mp4 => AVFileTypeMPEG4,
            Container::Mov => AVFileTypeQuickTimeMovie,
            Container::M4v => AVFileTypeAppleM4V,
        }
    };
    kind.ok_or_else(|| MediaError::Media("AVFoundation file type missing".into()))
}

fn file_url(path: &Path) -> Result<Retained<NSURL>> {
    NSURL::from_file_path(path)
        .ok_or_else(|| MediaError::Media(format!("bad path: {}", path.display())))
}

/// Starts the export and blocks until it ends, reporting progress about ten
/// times a second and cancelling when `progress` returns false.
fn run(session: &AVAssetExportSession, progress: &dyn Fn(f32) -> bool) -> Result<()> {
    let (done, finished) = mpsc::channel::<()>();
    let handler = RcBlock::new(move || {
        let _ = done.send(());
    });
    unsafe { session.exportAsynchronouslyWithCompletionHandler(&handler) };
    let mut cancelled = false;
    loop {
        match finished.recv_timeout(POLL) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !cancelled && !progress(unsafe { session.progress() }) {
                    unsafe { session.cancelExport() };
                    cancelled = true;
                }
            }
        }
    }
    let status = unsafe { session.status() };
    if status == AVAssetExportSessionStatus::Completed {
        progress(1.0);
        return Ok(());
    }
    if cancelled || status == AVAssetExportSessionStatus::Cancelled {
        return Err(MediaError::Cancelled);
    }
    Err(match unsafe { session.error() } {
        Some(error) => ns_error(&error),
        None => MediaError::Media("export failed".into()),
    })
}
