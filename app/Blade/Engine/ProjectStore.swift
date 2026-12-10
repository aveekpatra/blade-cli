import SwiftUI

/// One project's window state: the project as the engine last sent it, plus
/// what only the window cares about (playhead, selection, cards). Edits go to
/// the engine as requests; the store changes when the next state arrives.
@MainActor
@Observable
final class ProjectStore {
    enum Mode: Equatable {
        /// A project the engine owns, by name.
        case live(String)
        /// The built-in demo. Notes stay in the window.
        case demo
        /// No project yet. Dropped files start one.
        case empty
    }

    let mode: Mode
    var project: ProjectState
    var playhead = 0
    /// 0 is paused. 1 plays forward, -1 backward, 2 and 4 faster (J and L).
    var rate = 0
    var inPoint: Int?
    var outPoint: Int?
    var selectedClip: String?
    var composer: Composer?
    var showKeys = false
    var hoverFrame: Int?
    var hoverNote: String?
    /// 1 fits the whole project in the strip.
    var zoom: Double = 1
    var activity: Activity?
    var cutFlash: CutFlash?
    @ObservationIgnored private(set) var playback: Playback?

    enum Composer: Equatable {
        case note
        case reply(String)
        case handoff
    }

    struct Activity: Equatable {
        enum Tone { case agent, info, error }
        var who: String?
        var text: String
        var tone: Tone = .agent
        var waiting = false
        var id = UUID()
    }

    struct CutFlash {
        var frames: [Int]
        var start = Date()
    }

    init(mode: Mode, project: ProjectState) {
        self.mode = mode
        self.project = project
        if case .live = mode {
            let playback = Playback(store: self)
            self.playback = playback
            playback.load(project)
        }
    }

    var name: String? {
        if case .live(let name) = mode { return name }
        return nil
    }

    var fps: Fps { project.fps }
    var isPlaying: Bool { rate != 0 }

    var selection: Range<Int>? {
        guard let a = inPoint, let b = outPoint, a < b else { return nil }
        return a..<b
    }

    /// The note under the playhead. Open notes win over done ones.
    var noteAtPlayhead: Marker? {
        let here = project.markers.filter { project.span(of: $0)?.contains(playhead) ?? false }
        return here.first(where: \.isOpen) ?? here.first
    }

    /// The note whose card shows: the one under the pointer, else the one under the playhead.
    var shownNote: Marker? {
        if composer != nil { return nil }
        if let id = hoverNote, let note = project.markers.first(where: { $0.id == id }) { return note }
        return noteAtPlayhead
    }

    // MARK: State from the engine

    /// A new state. The playhead stays on the same footage; an agent's change
    /// shows in the title bar and its new cuts flash.
    func apply(_ next: ProjectState) {
        let old = project
        let anchor = footage(at: playhead, in: old)
        project = next
        if let anchor, let moved = next.position(of: anchor) {
            playhead = moved
        } else {
            playhead = min(playhead, max(next.length - 1, 0))
        }
        if let last = next.last, last.rev != old.last?.rev, last.by == "agent" {
            show(Activity(who: last.agent ?? "agent", text: last.summary))
            flashCuts(newCuts(from: old, to: next))
        }
        if old.timeline != next.timeline || old.sources != next.sources {
            playback?.load(next)
        }
    }

    func jobChanged(kind: String, progress: Double, status: String, detail: String) {
        guard kind == "export" else { return }
        switch status {
        case "running": activity = Activity(who: nil, text: "Exporting \(Int(progress * 100))%", tone: .info)
        case "done": show(Activity(who: nil, text: detail.isEmpty ? "Exported" : detail, tone: .info))
        case "cancelled": show(Activity(who: nil, text: "Export cancelled", tone: .info))
        default: show(Activity(who: nil, text: "Export failed: \(detail)", tone: .error))
        }
    }

    private func footage(at frame: Int, in state: ProjectState) -> Anchor? {
        guard let (start, clip) = state.clip(at: frame) else { return nil }
        return Anchor(source: clip.source, frame: clip.srcIn + frame - start)
    }

    /// Cut points in `next` that were not in `old`, as timeline frames.
    private func newCuts(from old: ProjectState, to next: ProjectState) -> [Int] {
        func cuts(_ state: ProjectState) -> [(key: String, at: Int)] {
            zip(state.placed, state.placed.dropFirst()).map { left, right in
                ("\(left.clip.source):\(left.clip.srcOut)|\(right.clip.source):\(right.clip.srcIn)", right.start)
            }
        }
        let before = Set(cuts(old).map(\.key))
        return cuts(next).filter { !before.contains($0.key) }.map(\.at)
    }

    // MARK: Moving around

    func seek(_ frame: Int) {
        playhead = min(max(frame, 0), max(project.length - 1, 0))
        playback?.seek(frame: playhead)
    }

    /// The player moved on its own while playing.
    func playerMoved(to frame: Int) {
        playhead = min(max(frame, 0), max(project.length - 1, 0))
    }

    func step(_ frames: Int) {
        rate = 0
        seek(playhead + frames)
    }

    func togglePlay() { rate = isPlaying ? 0 : 1 }

    /// J and L: start in that direction, or go faster if already going that way.
    func shuttle(forward: Bool) {
        let sign = forward ? 1 : -1
        rate = rate.signum() == sign ? max(-8, min(8, rate * 2)) : sign
    }

    func jumpToCut(forward: Bool) {
        let cuts = project.placed.map(\.start) + [max(project.length - 1, 0)]
        let target = forward ? cuts.first { $0 > playhead } : cuts.last { $0 < playhead }
        if let target { rate = 0; seek(target) }
    }

    func jumpToNote(forward: Bool) {
        let starts = project.markers.filter(\.isOpen).compactMap { project.span(of: $0)?.lowerBound }.sorted()
        let target = forward ? starts.first { $0 > playhead } : starts.last { $0 < playhead }
        if let target { rate = 0; seek(target) }
    }

    // MARK: Selection

    func markIn() {
        inPoint = playhead
        if let out = outPoint, out <= playhead { outPoint = nil }
    }

    func markOut() {
        outPoint = playhead + 1
        if let start = inPoint, start > playhead { inPoint = nil }
    }

    func selectClipUnderPlayhead() {
        selectedClip = project.clip(at: playhead)?.clip.id
    }

    /// Escape closes the innermost thing that is open.
    func escape() {
        if showKeys { showKeys = false }
        else if composer != nil { composer = nil }
        else if inPoint != nil || outPoint != nil { inPoint = nil; outPoint = nil }
        else { selectedClip = nil }
    }

    // MARK: Edits. Requests to the engine; the next state shows the result.

    func send(_ cmd: String, _ args: [String: Any] = [:]) {
        guard let name else { return }
        Task {
            let result = await EngineClient.shared.send(cmd, project: name, args: args)
            if case .failure(let failure) = result {
                show(Activity(who: nil, text: failure.message, tone: .error))
            }
        }
    }

    /// B
    func cutAtPlayhead() { send("split", ["times": ["f\(playhead)"]]) }

    /// Delete: the selection, else the selected clip.
    func removeSelection() {
        if let selection {
            send("delete", ["ranges": ["f\(selection.lowerBound)..f\(selection.upperBound)"]])
            inPoint = nil
            outPoint = nil
        } else if let clip = selectedClip {
            send("delete", ["ranges": [clip]])
            selectedClip = nil
        }
    }

    func undo() { send("undo") }
    func redo() { send("redo") }

    func addFiles(_ urls: [URL]) {
        if mode == .empty || name == nil {
            AppModel.shared.open(urls)
        } else {
            send("add", ["files": urls.map(\.path)])
        }
    }

    func export(to url: URL) {
        send("export", ["file": url.path, "force": true])
    }

    // MARK: Notes

    func commit(_ text: String) {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        defer { composer = nil }
        if composer == .handoff {
            // M2 sends the handoff, with the message, to the waiting agent.
            activity = nil
            return
        }
        guard !text.isEmpty else { return }
        switch (composer, mode) {
        case (.note, .live):
            let range = selection ?? playhead..<(playhead + 1)
            let target = range.count > 1 ? "f\(range.lowerBound)..f\(range.upperBound)" : "f\(range.lowerBound)"
            send("mark", ["target": target, "text": text])
            inPoint = nil
            outPoint = nil
        case (.reply(let id), .live):
            send("reply", ["id": id, "text": text])
        case (.note, _):
            addLocalNote(text)
        case (.reply(let id), _):
            guard let i = project.markers.firstIndex(where: { $0.id == id }) else { return }
            project.markers[i].thread = project.markers[i].replies + [Reply(by: "you", agent: nil, text: text, at: 0)]
        default:
            break
        }
    }

    private func addLocalNote(_ text: String) {
        let range = selection ?? playhead..<(playhead + 1)
        guard let first = footage(at: range.lowerBound, in: project),
              let last = footage(at: range.upperBound - 1, in: project) else { return }
        let next = (project.markers.compactMap { Int($0.id.dropFirst()) }.max() ?? 0) + 1
        project.markers.append(Marker(id: "m\(next)", at: first, last: range.count > 1 ? last : nil, text: text,
                                      by: "you", agent: nil, status: "open", thread: nil, rev: project.rev, seen: range.lowerBound))
        inPoint = nil
        outPoint = nil
    }

    func toggleDone(_ note: Marker) {
        if name != nil {
            note.isOpen ? send("done", ["ids": [note.id]]) : send("reopen", ["id": note.id])
        } else if let i = project.markers.firstIndex(where: { $0.id == note.id }) {
            project.markers[i].status = note.isOpen ? "done" : "open"
        }
    }

    func delete(_ note: Marker) {
        if name != nil {
            send("unmark", ["id": note.id])
        } else {
            project.markers.removeAll { $0.id == note.id }
        }
    }

    // MARK: Title bar

    /// Shown for 6 seconds. A waiting agent stays.
    func show(_ activity: Activity) {
        self.activity = activity
        guard !activity.waiting else { return }
        Task {
            try? await Task.sleep(for: .seconds(6))
            if self.activity?.id == activity.id {
                withAnimation(.easeOut(duration: 0.2)) { self.activity = nil }
            }
        }
    }

    func flashCuts(_ frames: [Int]) {
        guard !frames.isEmpty else { return }
        cutFlash = CutFlash(frames: frames)
        Task {
            try? await Task.sleep(for: .seconds(2.1))
            self.cutFlash = nil
        }
    }

    #if DEBUG
    /// BLADE_STATE sets up a state for snapshots. See docs/spec/09-app.md.
    func applyDebugState() {
        playhead = 1180
        show(Activity(who: "claude", text: "cut 2 ranges"))
        flashCuts([601, 2419])
        switch ProcessInfo.processInfo.environment["BLADE_STATE"] {
        case "note": playhead = 1945
        case "compose": playhead = 900; composer = .note
        case "keys": showKeys = true
        case "select": inPoint = 3100; outPoint = 3400; playhead = 3400
        case "waiting": show(Activity(who: "claude", text: "is waiting", waiting: true))
        default: break
        }
    }
    #endif
}

/// A made-up project so the window can be built and checked without footage.
/// Shaped like the session in docs/spec/01-overview.md.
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
                   by: "you", agent: nil, status: "open", thread: nil, rev: 9, seen: nil),
            Marker(id: "m2", at: Anchor(source: "s3", frame: 300), last: Anchor(source: "s3", frame: 1199),
                   text: "too slow, keep the best 5 seconds", by: "you", agent: nil, status: "open", thread: nil, rev: 10, seen: nil),
            Marker(id: "m3", at: Anchor(source: "s1", frame: 3400), last: nil, text: "remove the logo bit",
                   by: "you", agent: nil, status: "done",
                   thread: [Reply(by: "agent", agent: "claude", text: "Cut 1.1 s where the logo shows.", at: 0)],
                   rev: 11, seen: nil),
            Marker(id: "m4", at: Anchor(source: "s1", frame: 4100), last: nil, text: "Is this the take you want for the ending?",
                   by: "agent", agent: "claude", status: "open", thread: nil, rev: 14, seen: nil),
        ]
        return ProjectState(name: "trip", fps: fps, size: Size(width: 1920, height: 1080), rev: 15,
                            sources: sources, timeline: timeline, markers: markers)
    }()

    /// Stand-in footage colors until filmstrips load. Muted, like real footage.
    static func tint(for source: String) -> Color {
        switch source {
        case "s1": Color(red: 0.22, green: 0.30, blue: 0.32)
        case "s2": Color(red: 0.34, green: 0.28, blue: 0.23)
        default: Color(red: 0.27, green: 0.25, blue: 0.33)
        }
    }

    /// A repeatable fake loudness from 0 to 1.
    static func level(source: String, frame: Int) -> Double {
        let seed = source.utf8.reduce(0) { $0 &+ UInt64($1) }
        var x = UInt64(truncatingIfNeeded: frame &* 2_654_435_761) ^ seed
        x ^= x >> 13
        x = x &* 0x5851F42D4C957F2D
        let noise = Double(x % 1000) / 1000
        let phrase = (sin(Double(frame) / 23) + 1) / 2
        return min(1, 0.12 + 0.6 * phrase * noise + 0.18 * noise)
    }
}
