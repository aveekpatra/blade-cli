import SwiftUI

/// What the window shows: the project from the engine plus view state that
/// only the app cares about (playhead, selection, filters).
@MainActor
@Observable
final class ProjectStore {
    static let shared = ProjectStore()

    /// Until M1 the engine serves no projects, so the app shows a demo.
    var project: ProjectState = Demo.project
    var playhead = 1875
    var isPlaying = false
    var selectedClip: String? = "c3"
    var selectedMarker: String?
    var showDoneMarkers = false
    /// Bumped to focus the comment field (the M key).
    var composerRequests = 0
    var agentState: AgentState = .idle

    enum AgentState { case idle, editing, waiting }

    var fps: Fps { project.fps }

    var visibleMarkers: [Marker] {
        project.markers.filter { showDoneMarkers || $0.isOpen }
    }

    func seek(_ frame: Int) {
        playhead = min(max(frame, 0), max(project.length - 1, 0))
    }

    func step(_ frames: Int) { seek(playhead + frames) }

    /// Previous or next clip boundary.
    func jumpToBoundary(forward: Bool) {
        let edges = project.placed.map(\.start) + [project.length]
        let target = forward ? edges.first { $0 > playhead } : edges.last { $0 < playhead }
        if let target { seek(target) }
    }

    func select(_ marker: Marker) {
        selectedMarker = marker.id
        if let span = project.span(of: marker) { seek(span.lowerBound) }
    }

    /// M0 keeps new comments in the window only. M1 sends `mark` to the engine.
    func addComment(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let (start, clip) = project.clip(at: playhead) else { return }
        let next = (project.markers.compactMap { Int($0.id.dropFirst()) }.max() ?? 0) + 1
        let anchor = Anchor(source: clip.source, frame: clip.srcIn + playhead - start)
        project.markers.append(Marker(id: "m\(next)", at: anchor, last: nil, text: trimmed, by: "you",
                                      status: "open", thread: nil, rev: project.rev, seen: playhead))
        project.rev += 1
    }

    func toggleDone(_ marker: Marker) {
        guard let i = project.markers.firstIndex(where: { $0.id == marker.id }) else { return }
        project.markers[i].status = marker.isOpen ? "done" : "open"
        project.rev += 1
    }
}

/// A made-up project so the UI can be built and checked before the engine
/// can load real footage. Shaped like the session in docs/spec/01-overview.md.
enum Demo {
    static let project: ProjectState = {
        let fps = Fps(30000, 1001)
        let sources = [
            Source(id: "s1", name: "IMG_0412.MOV", path: "/Users/me/Movies/IMG_0412.MOV", frames: 5400, status: "ok"),
            Source(id: "s2", name: "IMG_0413.MOV", path: "/Users/me/Movies/IMG_0413.MOV", frames: 1800, status: "ok"),
            Source(id: "s3", name: "IMG_0415.MOV", path: "/Users/me/Movies/IMG_0415.MOV", frames: 2700, status: "ok"),
        ]
        let timeline = [
            Clip(id: "c1", source: "s1", srcIn: 90, srcOut: 462, muted: nil),
            Clip(id: "c5", source: "s2", srcIn: 0, srcOut: 229, muted: true),
            Clip(id: "c3", source: "s1", srcIn: 462, srcOut: 2280, muted: nil),
            Clip(id: "c7", source: "s3", srcIn: 120, srcOut: 1500, muted: nil),
            Clip(id: "c8", source: "s1", srcIn: 3000, srcOut: 4400, muted: nil),
        ]
        let markers = [
            Marker(id: "m1", at: Anchor(source: "s1", frame: 1806), last: nil, text: "cut this",
                   by: "you", status: "open", thread: nil, rev: 9, seen: nil),
            Marker(id: "m2", at: Anchor(source: "s3", frame: 300), last: Anchor(source: "s3", frame: 1199),
                   text: "too slow, keep the best 5 seconds", by: "you", status: "open", thread: nil, rev: 10, seen: nil),
            Marker(id: "m3", at: Anchor(source: "s1", frame: 3400), last: nil, text: "remove the logo bit",
                   by: "you", status: "done",
                   thread: [Reply(by: "agent", text: "Cut 1.1s where the logo shows, frames f3810 to f3843.", at: 0)],
                   rev: 11, seen: nil),
            Marker(id: "m4", at: Anchor(source: "s1", frame: 4100), last: nil, text: "Is this the take you want for the ending?",
                   by: "agent", status: "open", thread: nil, rev: 14, seen: nil),
        ]
        return ProjectState(name: "trip", fps: fps, size: Size(width: 1920, height: 1080), rev: 15,
                            sources: sources, timeline: timeline, markers: markers)
    }()

    /// Stand-in colors for footage until filmstrips exist.
    static func tint(for source: String) -> Color {
        switch source {
        case "s1": Color(red: 0.20, green: 0.42, blue: 0.47)
        case "s2": Color(red: 0.55, green: 0.38, blue: 0.24)
        default: Color(red: 0.38, green: 0.30, blue: 0.55)
        }
    }

    /// A repeatable fake waveform level from 0 to 1.
    static func level(source: String, frame: Int) -> Double {
        let seed = source.utf8.reduce(0) { $0 &+ UInt64($1) }
        var x = UInt64(truncatingIfNeeded: frame &* 2_654_435_761) ^ seed
        x ^= x >> 13
        x = x &* 0x5851F42D4C957F2D
        let noise = Double(x % 1000) / 1000
        let phrase = (sin(Double(frame) / 23) + 1) / 2
        return min(1, 0.15 + 0.55 * phrase * noise + 0.2 * noise)
    }
}
