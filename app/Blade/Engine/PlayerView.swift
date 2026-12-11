import SwiftUI
import AVFoundation

/// AVPlayerLayer in SwiftUI. Decoding and display stay on the hardware path.
/// The layer rounds its own corners, which costs nothing per frame, where a
/// SwiftUI clip over video would.
struct PlayerView: NSViewRepresentable {
    let player: AVPlayer
    var cornerRadius: CGFloat = 0

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        let layer = AVPlayerLayer(player: player)
        layer.videoGravity = .resizeAspect
        // The panel behind is black and already rounded; the letterbox shows it.
        layer.backgroundColor = NSColor.clear.cgColor
        layer.cornerRadius = cornerRadius
        layer.cornerCurve = .continuous
        layer.masksToBounds = true
        view.layer = layer
        view.wantsLayer = true
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        guard let layer = view.layer as? AVPlayerLayer else { return }
        if layer.player !== player { layer.player = player }
        if layer.cornerRadius != cornerRadius { layer.cornerRadius = cornerRadius }
    }
}

/// Turns a timeline into an AVMutableComposition: one insertTimeRange per
/// clip, audio on its own track so muted clips can leave it out. A clip at
/// another speed is scaled to its length on the timeline, so composition time
/// is always timeline frame / fps. Voice lines go on audio tracks of their
/// own, at normal speed, looping when set, with their volume, fades and ducks
/// in an audio mix. Each source's asset, tracks and video
/// start are loaded once and kept, so a rebuild after an edit does no file work.
/// See "Playback in the app" in docs/spec/07-media.md.
@MainActor
final class CompositionBuilder {
    /// What a rebuild needs from one source file.
    private struct Media {
        var asset: AVURLAsset
        var video: AVAssetTrack?
        /// Source frame 0 is the first video frame, which may not be at time 0.
        var videoStart: CMTime
        var audio: AVAssetTrack?
    }

    private var media: [String: Media] = [:]

    /// A composition, and the audio mix that sets the voice lines' levels
    /// when any line has one.
    struct Built {
        var composition: AVMutableComposition
        var audioMix: AVAudioMix?
    }

    func build(_ project: ProjectState, voices: [TimelineIndex.PlacedVoice] = []) async throws -> Built {
        let composition = AVMutableComposition()
        guard let video = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid),
              let audio = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { return Built(composition: composition) }

        // Forget files the project no longer uses.
        let paths = Set(project.sources.map(\.path))
        media = media.filter { paths.contains($0.key) }

        let sources = Dictionary(project.sources.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let fps = project.fps
        // Timeline frame where the next clip starts. Every clip fills both
        // tracks for its whole length, with footage or with an empty range,
        // so each one starts exactly at its frame's time.
        var frame = 0
        for clip in project.timeline {
            try Task.checkCancellation()
            let cursor = Self.time(frame, fps)
            let length = Self.time(clip.length, fps)
            frame += clip.length
            guard clip.length > 0 else { continue }
            let range = CMTimeRange(start: Self.time(clip.srcIn, fps), end: Self.time(clip.srcOut, fps))
            var file: Media?
            if let source = sources[clip.source], !source.isOffline { file = try await load(source.path) }
            // An offline clip, or one without footage, holds its place with nothing.
            guard let file, range.duration > .zero else {
                video.insertEmptyTimeRange(CMTimeRange(start: cursor, duration: length))
                audio.insertEmptyTimeRange(CMTimeRange(start: cursor, duration: length))
                continue
            }
            if let track = file.video {
                try video.insertTimeRange(CMTimeRange(start: range.start + file.videoStart, duration: range.duration), of: track, at: cursor)
            } else {
                video.insertEmptyTimeRange(CMTimeRange(start: cursor, duration: range.duration))
            }
            if !clip.isMuted, let track = file.audio {
                try audio.insertTimeRange(range, of: track, at: cursor)
            } else {
                audio.insertEmptyTimeRange(CMTimeRange(start: cursor, duration: range.duration))
            }
            // Faster or slower: stretch both tracks to the clip's length.
            if clip.isSped {
                composition.scaleTimeRange(CMTimeRange(start: cursor, duration: range.duration), toDuration: length)
            }
        }
        let mix = try await addVoices(voices, to: composition, sources: sources, fps: fps)
        return Built(composition: composition, audioMix: mix)
    }

    /// Voice lines on their own audio tracks, as few as hold them without
    /// overlap: each line goes on the first track that has ended by its
    /// start, after empty time up to it. `voices` are sorted by start and
    /// already cut short at the end of the timeline; lines off it are not
    /// there. A looping line repeats `in..out` to the end of its span. When
    /// any line has a level, every track gets its lines' ramps in an audio
    /// mix; otherwise there is no mix and lines play as they are.
    private func addVoices(_ voices: [TimelineIndex.PlacedVoice], to composition: AVMutableComposition,
                           sources: [String: Source], fps: Fps) async throws -> AVAudioMix? {
        var tracks: [(track: AVMutableCompositionTrack, end: Int, params: AVMutableAudioMixInputParameters)] = []
        let mixed = voices.contains { !$0.level.isEmpty }
        for line in voices {
            try Task.checkCancellation()
            // A missing or silent file leaves its line out, not the whole timeline.
            guard let source = sources[line.voice.source], !source.isOffline,
                  let file = try? await load(source.path), let sound = file.audio else { continue }
            let start = line.span.lowerBound
            let slot: Int
            if let free = tracks.firstIndex(where: { $0.end <= start }) {
                slot = free
            } else {
                guard let track = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
                else { continue }
                tracks.append((track, 0, AVMutableAudioMixInputParameters(track: track)))
                slot = tracks.count - 1
            }
            let track = tracks[slot].track
            if tracks[slot].end < start {
                track.insertEmptyTimeRange(CMTimeRange(start: Self.time(tracks[slot].end, fps), end: Self.time(start, fps)))
            }
            tracks[slot].end = start
            // Once through, or again and again to the end when it loops.
            var at = start
            while at < line.span.upperBound {
                let frames = min(line.voice.length, line.span.upperBound - at)
                let range = CMTimeRange(start: Self.time(line.voice.srcIn, fps), duration: Self.time(frames, fps))
                guard (try? track.insertTimeRange(range, of: sound, at: Self.time(at, fps))) != nil else { break }
                at += frames
                tracks[slot].end = at
            }
            if mixed { setLevel(line, on: tracks[slot].params, fps: fps) }
        }
        guard mixed else { return nil }
        let mix = AVMutableAudioMix()
        mix.inputParameters = tracks.map(\.params)
        return mix
    }

    /// One line's level on its track: a ramp between each two points of its
    /// envelope, a set volume where it stays flat, and full volume for a line
    /// that plays as it is.
    private func setLevel(_ line: TimelineIndex.PlacedVoice, on params: AVMutableAudioMixInputParameters, fps: Fps) {
        guard !line.level.isEmpty else {
            params.setVolume(1, at: Self.time(line.span.lowerBound, fps))
            return
        }
        for (a, b) in zip(line.level, line.level.dropFirst()) {
            let from = Self.time(a.frame, fps), to = Self.time(b.frame, fps)
            guard to > from else { continue }
            if abs(a.gain - b.gain) < 1e-6 {
                params.setVolume(Float(a.gain), at: from)
            } else {
                params.setVolumeRamp(fromStartVolume: Float(a.gain), toEndVolume: Float(b.gain), timeRange: CMTimeRange(start: from, end: to))
            }
        }
    }

    private func load(_ path: String) async throws -> Media {
        if let known = media[path] { return known }
        let asset = AVURLAsset(url: URL(fileURLWithPath: path))
        let video = try await asset.loadTracks(withMediaType: .video).first
        let videoStart = try await video?.load(.timeRange).start ?? .zero
        let audio = try await asset.loadTracks(withMediaType: .audio).first
        let loaded = Media(asset: asset, video: video, videoStart: videoStart, audio: audio)
        media[path] = loaded
        return loaded
    }

    /// Exact time of a frame at the project rate.
    nonisolated static func time(_ frame: Int, _ fps: Fps) -> CMTime {
        CMTime(value: CMTimeValue(frame * fps.den), timescale: CMTimeScale(fps.num))
    }

    /// Time of a fractional frame, in tenths of a frame tick: exact for
    /// frame starts and for the duck ramps, which are whole tenths of a second.
    nonisolated static func time(_ frame: Double, _ fps: Fps) -> CMTime {
        CMTime(value: CMTimeValue((frame * Double(fps.den) * 10).rounded()), timescale: CMTimeScale(fps.num * 10))
    }
}
