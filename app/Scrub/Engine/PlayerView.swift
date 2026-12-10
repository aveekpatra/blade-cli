import SwiftUI
import AVFoundation

/// AVPlayerLayer in SwiftUI. Decoding and display stay on the hardware path.
/// Used from M1, when the engine sends real projects.
struct PlayerView: NSViewRepresentable {
    let player: AVPlayer

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        let layer = AVPlayerLayer(player: player)
        layer.videoGravity = .resizeAspect
        layer.backgroundColor = NSColor.black.cgColor
        view.layer = layer
        view.wantsLayer = true
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        (view.layer as? AVPlayerLayer)?.player = player
    }
}

/// Turns a timeline into an AVMutableComposition: one insertTimeRange per
/// clip, audio on its own track so muted clips can leave it out.
/// See "Playback in the app" in docs/spec/07-media.md.
enum CompositionBuilder {
    static func build(_ project: ProjectState) async throws -> AVMutableComposition {
        let composition = AVMutableComposition()
        guard let video = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid),
              let audio = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { return composition }

        var assets: [String: AVURLAsset] = [:]
        var cursor = CMTime.zero
        for clip in project.timeline {
            guard let source = project.source(clip.source), !source.isOffline else { continue }
            let asset = assets[source.id] ?? AVURLAsset(url: URL(fileURLWithPath: source.path))
            assets[source.id] = asset

            let range = CMTimeRange(start: time(clip.srcIn, project.fps), end: time(clip.srcOut, project.fps))
            if let track = try await asset.loadTracks(withMediaType: .video).first {
                // Source frame 0 is the first video frame, which may not be at time 0.
                let offset = try await track.load(.timeRange).start
                try video.insertTimeRange(CMTimeRange(start: range.start + offset, duration: range.duration), of: track, at: cursor)
            }
            if !clip.isMuted, let track = try await asset.loadTracks(withMediaType: .audio).first {
                try audio.insertTimeRange(range, of: track, at: cursor)
            }
            cursor = cursor + range.duration
        }
        return composition
    }

    /// Exact time of a frame at the project rate.
    static func time(_ frame: Int, _ fps: Fps) -> CMTime {
        CMTime(value: CMTimeValue(frame * fps.den), timescale: CMTimeScale(fps.num))
    }
}
