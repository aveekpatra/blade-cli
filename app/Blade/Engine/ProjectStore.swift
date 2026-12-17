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
    var project: ProjectState {
        didSet { index = TimelineIndex(project) }
    }
    /// Clip starts and note spans for `project`, kept in step with it.
    private(set) var index: TimelineIndex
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
    /// The pointer is over the notes lane, where a click adds a note.
    var hoverInNotes = false
    /// Where a clip edge being dragged is now, as a timeline frame.
    var trimEdge: Int?
    /// 1 fits the whole project in the strip.
    var zoom: Double = 1
    var activity: Activity?
    /// Engine jobs for this project: running ones, and finished ones for a
    /// few seconds. Oldest first.
    var jobs: [Job] = []
    var cutFlash: CutFlash?
    /// Who holds the timeline. While an agent does, the person can watch,
    /// play and leave notes, but not edit.
    var lock: Lock?
    /// "claude is working. Take over to edit", after a blocked edit.
    var lockHint: String?
    @ObservationIgnored private var lockHintID = UUID()
    /// When the person last took over or handed back from this window, so
    /// the engine's answer to it does not animate.
    @ObservationIgnored private var localLockChange = Date.distantPast
    @ObservationIgnored private(set) var playback: Playback?

    struct Lock: Equatable {
        enum Holder { case agent, person }
        var holder: Holder
        var agent: String
        var doing: String
        var id = UUID()
    }
    /// When the lock lapses on its own. Not observed: it moves with every
    /// state while an agent works, and nothing on screen shows it.
    @ObservationIgnored private var lockUntil = Date.distantPast

    var agentHolds: Bool { lock?.holder == .agent }

    /// The agent's latest step: what it just did, else what it is reading.
    var agentStep: String {
        guard let lock, lock.holder == .agent else { return "" }
        if let activity, activity.who == lock.agent, activity.tone == .agent { return activity.text }
        return lock.doing
    }
    var personHolds: Bool { lock?.holder == .person }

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

    struct Job: Equatable {
        var id: String
        var kind: String
        var progress: Double
        var status: String
        var detail: String
        var token = UUID()

        var isRunning: Bool { status == "running" }

        /// What the title bar says: "Exporting" while it runs, "Exported" after.
        var label: String {
            let (running, done) = Job.words[kind] ?? (kind.capitalized, "\(kind.capitalized) done")
            switch status {
            case "running": return running
            case "done": return done
            case "cancelled": return "\(running) cancelled"
            default: return detail.isEmpty ? "\(running) failed" : detail
            }
        }

        private static let words: [String: (String, String)] = [
            "export": ("Exporting", "Exported"),
            "filmstrip": ("Making thumbnails", "Thumbnails ready"),
            "motion": ("Measuring motion", "Motion measured"),
            "text": ("Reading screen text", "Screen text read"),
            "transcript": ("Transcribing", "Transcribed"),
        ]
    }

    /// The job the title bar shows: the newest running one, else the newest
    /// finished one.
    var shownJob: Job? { jobs.last(where: \.isRunning) ?? jobs.last }
    var runningJobs: Int { jobs.filter(\.isRunning).count }

    struct CutFlash {
        var frames: [Int]
        var start = Date()
    }

    init(mode: Mode, project: ProjectState) {
        self.mode = mode
        self.project = project
        self.index = TimelineIndex(project)
        if case .live = mode {
            let playback = Playback(store: self)
            self.playback = playback
            playback.load(project, voices: index.voices)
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
        var first: Marker?
        for (note, span) in zip(project.markers, index.spans) where span?.contains(playhead) ?? false {
            if note.isOpen { return note }
            if first == nil { first = note }
        }
        return first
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
        let anchor = index.footage(at: playhead)
        // In a slowed clip a source frame shows on several timeline frames;
        // keep which of them the playhead was on.
        let phase = anchor.map { playhead - (index.position(of: $0) ?? playhead) } ?? 0
        project = next
        if let anchor, let moved = index.position(of: anchor) {
            let held = moved + max(phase, 0)
            playhead = index.footage(at: held) == anchor ? held : moved
        } else {
            playhead = min(playhead, max(index.length - 1, 0))
        }
        if let last = next.last, last.rev != old.last?.rev, last.by == "agent" {
            show(Activity(who: last.agent ?? "agent", text: last.summary))
            flashCuts(newCuts(from: old, to: next))
        }
        if old.timeline != next.timeline || old.sources != next.sources || old.lines != next.lines {
            playback?.load(next, voices: index.voices)
        }
    }

    /// Progress changes are set without animation; only a finished job fades.
    func jobChanged(id: String, kind: String, progress: Double, status: String, detail: String) {
        var job = Job(id: id, kind: kind, progress: progress, status: status, detail: detail)
        if let i = jobs.firstIndex(where: { $0.id == id }) {
            job.token = jobs[i].token
            jobs[i] = job
        } else {
            jobs.append(job)
        }
        guard !job.isRunning else { return }
        let token = UUID()
        if let i = jobs.firstIndex(where: { $0.id == id }) { jobs[i].token = token }
        let linger: Double = status == "failed" ? 8 : 4
        Task {
            try? await Task.sleep(for: .seconds(linger))
            if self.jobs.first(where: { $0.id == id })?.token == token {
                withAnimation(.easeOut(duration: 0.2)) { self.jobs.removeAll { $0.id == id } }
            }
        }
    }

    /// Cut points in `next` that were not in `old`, as timeline frames.
    private func newCuts(from old: ProjectState, to next: ProjectState) -> [Int] {
        func cuts(_ state: ProjectState) -> [(key: String, at: Int)] {
            let placed = state.placed
            return zip(placed, placed.dropFirst()).map { left, right in
                ("\(left.clip.source):\(left.clip.srcOut)|\(right.clip.source):\(right.clip.srcIn)", right.start)
            }
        }
        let before = Set(cuts(old).map(\.key))
        return cuts(next).filter { !before.contains($0.key) }.map(\.at)
    }

    // MARK: The lock

    /// A lock from the engine, or nil. The engine says nothing when a lock
    /// lapses, so a timer clears it at `expires_in`. The agent frame fades
    /// in and out, except right after the person's own Take Over or Hand Back.
    func setLock(_ info: LockInfo?) {
        let until = Date().addingTimeInterval(info?.expiresIn ?? 60)
        var next = info.map { info in
            Lock(holder: info.holder == "person" ? .person : .agent,
                 agent: info.agent ?? "agent",
                 doing: info.doing ?? "")
        }
        // Every state carries the lock. The same holder keeps its lock and
        // timer; only its end moves, which nothing on screen shows.
        if let current = lock, let new = next, new.holder == current.holder, new.agent == current.agent {
            next?.id = current.id
            lockUntil = until
            if next != current { withTransaction(Transaction(animation: nil)) { lock = next } }
            return
        }
        if next == nil, lock == nil { return }
        let animate = Date().timeIntervalSince(localLockChange) > 1
            && (lock?.holder == .agent) != (next?.holder == .agent)
        var transaction = Transaction(animation: animate ? .easeOut(duration: 0.2) : nil)
        transaction.disablesAnimations = !animate
        withTransaction(transaction) { lock = next }
        if let next { hold(next, until: until) }
    }

    /// Clears the lock at `lockUntil`, which a newer state may move later.
    private func hold(_ lock: Lock, until: Date) {
        lockUntil = until
        let id = lock.id
        Task {
            while self.lock?.id == id {
                let wait = self.lockUntil.timeIntervalSinceNow
                if wait <= 0 {
                    withAnimation(.easeOut(duration: 0.2)) { self.lock = nil }
                    return
                }
                try? await Task.sleep(for: .seconds(wait))
            }
        }
    }

    /// Cmd-Period or the Take Over button: the person gets the timeline now,
    /// and the agent's next edit is refused until they hand it back.
    func takeOver() {
        guard agentHolds else { return }
        localLockChange = Date()
        let mine = Lock(holder: .person, agent: lock?.agent ?? "agent", doing: "")
        lock = mine
        hold(mine, until: Date().addingTimeInterval(60))
        lockHint = nil
        sendLock("takeover")
    }

    /// Cmd-Return or the Hand Back button.
    func handBack() {
        guard personHolds else { return }
        localLockChange = Date()
        lock = nil
        sendLock("handback")
    }

    private func sendLock(_ cmd: String) {
        guard let name else { return }
        Task {
            let result = await EngineClient.shared.send(cmd, project: name)
            switch result {
            case .success(let answer):
                let data = (try? JSONSerialization.data(withJSONObject: ["lock": answer["lock"] ?? NSNull()])) ?? Data()
                let info = (try? JSONDecoder().decode(LockReply.self, from: data))?.lock
                setLock(info)
            case .failure(let failure):
                show(Activity(who: nil, text: failure.message, tone: .error))
            }
        }
    }

    private struct LockReply: Decodable { var lock: LockInfo? }

    /// True when the person may edit the timeline. Otherwise shows the hint
    /// at once (it answers a key) and lets it fade after 2 seconds.
    func mayEdit() -> Bool {
        guard agentHolds else { return true }
        showLockHint()
        return false
    }

    private func showLockHint() {
        let id = UUID()
        lockHintID = id
        lockHint = "\(lock?.agent ?? "The agent") is working. Take over to edit"
        Task {
            try? await Task.sleep(for: .seconds(2))
            if self.lockHintID == id {
                withAnimation(.easeOut(duration: 0.2)) { self.lockHint = nil }
            }
        }
    }

    // MARK: Moving around

    func seek(_ frame: Int) {
        playhead = min(max(frame, 0), max(index.length - 1, 0))
        playback?.seek(frame: playhead)
    }

    /// The player moved on its own while playing.
    func playerMoved(to frame: Int) {
        let frame = min(max(frame, 0), max(index.length - 1, 0))
        if frame != playhead { playhead = frame }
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
        let cuts = index.starts + [max(index.length - 1, 0)]
        let target = forward ? cuts.first { $0 > playhead } : cuts.last { $0 < playhead }
        if let target { rate = 0; seek(target) }
    }

    func jumpToNote(forward: Bool) {
        let starts = zip(project.markers, index.spans).compactMap { note, span in note.isOpen ? span?.lowerBound : nil }.sorted()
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
        selectedClip = index.clip(at: playhead)?.clip.id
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
                if failure.code == "locked" {
                    showLockHint()
                } else {
                    show(Activity(who: nil, text: failure.message, tone: .error))
                }
            }
        }
    }

    /// B
    func cutAtPlayhead() {
        guard mayEdit() else { return }
        send("split", ["times": ["f\(playhead)"]])
    }

    /// Delete: the selection, else the selected clip. Kept as it was while
    /// an agent holds the timeline.
    func removeSelection() {
        guard selection != nil || selectedClip != nil, mayEdit() else { return }
        if let selection {
            send("delete", ["ranges": ["f\(selection.lowerBound)..f\(selection.upperBound)"]])
            inPoint = nil
            outPoint = nil
        } else if let clip = selectedClip {
            send("delete", ["ranges": [clip]])
            selectedClip = nil
        }
    }

    /// A dragged clip edge. `frames` are source frames: the strip turns the
    /// distance on the timeline into them by the clip's speed.
    func trim(_ clip: String, start: Bool, by frames: Int) {
        guard frames != 0, mayEdit() else { return }
        send("trim", ["clip": clip, start ? "start" : "end": String(format: "%+df", frames)])
    }

    // MARK: Zooms, transitions and the look. See docs/spec/12-effects.md.

    /// The zoom showing at the playhead, if any.
    var zoomAtPlayhead: PictureScene.PlacedZoom? {
        project.scene?.zooms?.first { $0.start <= playhead && playhead < $0.end }
    }

    /// Z: a zoom over the selection, or the next 3 seconds. The engine
    /// aims it where the picture changes; Option-click aims it by hand.
    func addZoom() {
        guard mayEdit(), index.length > 0 else { return }
        let range = selection ?? playhead..<min(playhead + Int((3 * fps.value).rounded()), index.length)
        guard !range.isEmpty else { return }
        send("zoom", ["items": ["f\(range.lowerBound)..f\(range.upperBound)"]])
        inPoint = nil
        outPoint = nil
    }

    /// Option-click on the picture: the zoom at the playhead zooms into that
    /// point of the footage. With no zoom there, a new 3 second one does.
    func aimZoom(x: Double, y: Double) {
        guard mayEdit() else { return }
        let at = String(format: "%.3f,%.3f", min(max(x, 0), 1), min(max(y, 0), 1))
        if let zoom = zoomAtPlayhead {
            send("zoom", ["items": [zoom.id], "at": at])
        } else if index.length > 0 {
            let end = min(playhead + Int((3 * fps.value).rounded()), index.length)
            guard end > playhead else { return }
            send("zoom", ["items": ["f\(playhead)..f\(end)"], "at": at])
        }
    }

    func removeZoom() {
        guard let zoom = zoomAtPlayhead, mayEdit() else { return }
        send("unzoom", ["ids": [zoom.id]])
    }

    /// The cut nearest the playhead: a clip start other than the first.
    private var nearestCut: Int? {
        index.starts.dropFirst().min { abs($0 - playhead) < abs($1 - playhead) }
    }

    /// T and Shift-T: a dissolve, or a dip to black, at the cut nearest the
    /// playhead. The same again takes it away.
    func setTransition(_ kind: String) {
        guard mayEdit(), let cut = nearestCut else { return }
        let i = index.starts.firstIndex(of: cut)
        let current = i.map { project.timeline[$0].transition?.kind }
        let next = current == kind ? "none" : kind
        send("transition", ["kind": next, "cuts": ["f\(cut)"]])
    }

    /// A fade in at the start, or a fade out at the end, through black.
    func setFade(atEnd: Bool) {
        guard mayEdit(), let clip = atEnd ? project.timeline.last : project.timeline.first else { return }
        let has = atEnd ? clip.ending != nil : clip.transition != nil
        send("transition", ["kind": has ? "none" : "black", "cuts": [atEnd ? "end" : "start"]])
    }

    /// A named background with the default padding, corners and shadow, or
    /// nil for no look.
    func setLook(_ background: String?) {
        guard mayEdit() else { return }
        if let background {
            send("look", ["background": background])
        } else {
            send("look", ["off": true])
        }
    }

    // MARK: Subtitles

    /// Subtitles from what is said in the selection, else on the whole
    /// timeline. Cues already there are replaced.
    func makeSubtitles() {
        guard mayEdit(), index.length > 0 else { return }
        var args: [String: Any] = ["make": true]
        if let selection { args["range"] = "f\(selection.lowerBound)..f\(selection.upperBound)" }
        show(Activity(who: nil, text: "Making subtitles from what is said", tone: .info))
        send("subtitles", args)
    }

    /// Whether the project has subtitles, shown or hidden.
    var hasSubtitles: Bool { !index.subtitles.isEmpty || project.subtitleStyle?.isHidden == true }

    func toggleSubtitles() {
        guard mayEdit(), hasSubtitles else { return }
        send("subtitles", [project.subtitleStyle?.isHidden == true ? "show" : "hide": true])
    }

    /// The black box behind the words, or none.
    func toggleSubtitleBox() {
        guard mayEdit(), hasSubtitles else { return }
        let boxed = (project.subtitleStyle ?? SubtitleStyle()).background != nil
        send("subtitles", ["background": boxed ? "none" : "#000000"])
    }

    func placeSubtitles(_ position: String) {
        guard mayEdit(), hasSubtitles else { return }
        send("subtitles", ["position": position])
    }

    func removeSubtitles() {
        guard mayEdit(), hasSubtitles else { return }
        send("unsubtitle", ["ids": ["all"]])
    }

    func undo() { if mayEdit() { send("undo") } }
    func redo() { if mayEdit() { send("redo") } }

    func addFiles(_ urls: [URL]) {
        if mode == .empty || name == nil {
            AppModel.shared.open(urls)
        } else if mayEdit() {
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
        guard let first = index.footage(at: range.lowerBound),
              let last = index.footage(at: range.upperBound - 1) else { return }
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

    /// Shown for `seconds`, 6 unless asked. A waiting agent stays.
    func show(_ activity: Activity, for seconds: Double = 6) {
        self.activity = activity
        guard !activity.waiting else { return }
        Task {
            try? await Task.sleep(for: .seconds(seconds))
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
        // Several states can be combined with commas, like `big,playing`.
        let states = (ProcessInfo.processInfo.environment["BLADE_STATE"] ?? "").split(separator: ",").map(String.init)
        if states.contains("big") { project = Demo.big }
        playhead = 1180
        show(Activity(who: "claude", text: "cut 2 ranges"))
        flashCuts([601, 2419])
        for state in states { applyDebugState(state) }
    }

    private func applyDebugState(_ state: String) {
        switch state {
        case "note": playhead = 1945
        case "compose": playhead = 900; composer = .note
        case "keys": showKeys = true
        case "select": inPoint = 3100; outPoint = 3400; playhead = 3400
        case "waiting": show(Activity(who: "claude", text: "is waiting", waiting: true))
        case "busy":
            show(Activity(who: "claude", text: "looking at 0:09.000..0:20.500"), for: 60)
            jobs = [Job(id: "j3", kind: "export", progress: 0.42, status: "running", detail: ""),
                    Job(id: "j4", kind: "text", progress: 0.7, status: "running", detail: "")]
        case "done":
            activity = nil
            jobs = [Job(id: "j3", kind: "export", progress: 1, status: "done", detail: "")]
        case "hover":
            hoverFrame = 2100
            hoverInNotes = true
        case "hoverclips":
            hoverFrame = 2600
        case "look":
            // A look, a zoom held at the playhead, and a dissolve.
            playhead = 1200
            project.look = Look(background: Background(colors: ["#4b3f9e", "#d9706f"]), padding: 0.06, radius: 0.015, shadow: 0.5)
            let zoomed = CameraRect.zoomed(x: 0.3, y: 0.4, scale: 2)
            project.scene = PictureScene(
                moves: [.init(start: 1000, end: 1030, from: .full, to: zoomed), .init(start: 1500, end: 1530, from: zoomed, to: .full)],
                zooms: [.init(id: "z1", start: 1000, end: 1530, scale: 2), .init(id: "z2", start: 3600, end: 3900, scale: 1.5)],
                look: project.look)
            project.timeline[2].transition = Transition(kind: "dissolve", frames: 15)
        case "nonotes":
            project.markers = []
        case "update":
            activity = nil
            Updater.shared.pretend("9.9.9")
        case "playing":
            rate = 1
        case "zoom":
            zoom = 8
            playhead = index.length / 2
        case "locked", "lockhint", "lockveil":
            activity = nil
            lock = Lock(holder: .agent, agent: "claude", doing: "searching for \"outlook\"")
            jobs = [Job(id: "j4", kind: "text", progress: 0.35, status: "running", detail: "")]
            if state == "lockhint" {
                lockHint = "claude is working. Take over to edit"
            }
        case "taken":
            activity = nil
            lock = Lock(holder: .person, agent: "claude", doing: "")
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
        ] + ["01-intro", "02-open-settings", "03-pick-a-theme", "04-wrap-up", "05-thanks", "06-outtake"].enumerated().map { i, name in
            Source(id: "s\(i + 4)", name: "\(name).mp3", path: "/Users/me/Voiceover/\(name).mp3", frames: 600, status: "ok")
        } + [Source(id: "s10", name: "Slow Morning.m4a", path: "/Users/me/Music/Slow Morning.m4a", frames: 1800, status: "ok")]
        let timeline = [
            // Slowed to half speed.
            Clip(id: "c1", source: "s1", srcIn: 90, srcOut: 276, muted: nil, stretched: 372),
            Clip(id: "c5", source: "s2", srcIn: 0, srcOut: 229, muted: true),
            Clip(id: "c3", source: "s1", srcIn: 462, srcOut: 2280, muted: nil),
            Clip(id: "c7", source: "s3", srcIn: 120, srcOut: 1500, muted: nil),
            // Its last frame held for 5 s.
            Clip(id: "c9", source: "s3", srcIn: 1499, srcOut: 1500, muted: true, stretched: 150),
            // Twice as fast.
            Clip(id: "c8", source: "s1", srcIn: 3000, srcOut: 5400, muted: nil, stretched: 1200),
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
        // A voiceover: 5 runs past the end and is cut short, and 6 starts on
        // picture that was cut, so it is off the timeline.
        // Music on lane 2 from the first frame: quiet, looping every minute,
        // ducked under the voiceover.
        let voices = [
            Voice(id: "v1", source: "s4", srcIn: 0, srcOut: 252, at: Anchor(source: "s1", frame: 100)),
            Voice(id: "v2", source: "s5", srcIn: 0, srcOut: 270, at: Anchor(source: "s1", frame: 700)),
            Voice(id: "v3", source: "s6", srcIn: 0, srcOut: 360, at: Anchor(source: "s1", frame: 1000)),
            Voice(id: "v4", source: "s7", srcIn: 0, srcOut: 300, at: Anchor(source: "s3", frame: 900)),
            Voice(id: "v5", source: "s8", srcIn: 0, srcOut: 330, at: Anchor(source: "s1", frame: 5000)),
            Voice(id: "v6", source: "s9", srcIn: 0, srcOut: 200, at: Anchor(source: "s2", frame: 1000)),
            Voice(id: "v7", source: "s10", srcIn: 0, srcOut: 1800, at: Anchor(source: "s1", frame: 90),
                  lane: 2, volume: -18, duck: -10, fadeIn: 1, fadeOut: 2, loops: true),
        ]
        return ProjectState(name: "trip", fps: fps, size: Size(width: 1920, height: 1080), rev: 15,
                            sources: sources, timeline: timeline, markers: markers, voices: voices)
    }()

    /// A long project for measuring the timeline: 1,000 clips from three
    /// sources, 100 notes, 40 voice lines and looping music. `BLADE_STATE=big`.
    static let big: ProjectState = {
        let ids = ["s1", "s2", "s3"]
        let sources = ids.enumerated().map { i, id in
            Source(id: id, name: "IMG_04\(20 + i).MOV", path: "/Users/me/Movies/IMG_04\(20 + i).MOV", frames: 60_000, status: "ok")
        } + (0..<40).map { i in
            Source(id: "s\(i + 4)", name: String(format: "%02d-step.mp3", i + 1), path: "/Users/me/Voiceover/\(i + 1).mp3", frames: 900, status: "ok")
        } + [Source(id: "s44", name: "Long Drive.mp3", path: "/Users/me/Music/Long Drive.mp3", frames: 5400, status: "ok")]
        let timeline = (0..<1000).map { i in
            let start = (i * 7919) % 59_000
            let frames = 30 + (i * 37) % 90
            // A few clips at other speeds: 2x, 0.5x and 1.5x.
            let stretched: Int? = i % 50 == 7 ? frames / 2 : i % 50 == 23 ? frames * 2 : i % 50 == 41 ? frames * 2 / 3 : nil
            // And a few held frames.
            if i % 50 == 31 {
                return Clip(id: "c\(i + 1)", source: ids[i % 3], srcIn: start, srcOut: start + 1, muted: true, stretched: frames)
            }
            return Clip(id: "c\(i + 1)", source: ids[i % 3], srcIn: start, srcOut: start + frames,
                        muted: i % 11 == 0 ? true : nil, stretched: stretched)
        }
        // One line every 25 clips, some long enough to overlap the next, and
        // music on lane 2 from the first frame, looping and ducked under them.
        let voices = (0..<40).map { i in
            let clip = timeline[i * 25 + 2]
            return Voice(id: "v\(i + 1)", source: "s\(i + 4)", srcIn: 0, srcOut: 150 + (i * 97) % 600,
                         at: Anchor(source: clip.source, frame: clip.srcIn))
        } + [Voice(id: "v41", source: "s44", srcIn: 0, srcOut: 5400, at: Anchor(source: timeline[0].source, frame: timeline[0].srcIn),
                   lane: 2, volume: -18, duck: -10, fadeIn: 1, fadeOut: 2, loops: true)]
        let markers = (0..<100).map { i in
            let clip = timeline[i * 10 + 3]
            let range = i % 4 == 0 ? timeline[i * 10 + 5] : nil
            return Marker(id: "m\(i + 1)", at: Anchor(source: clip.source, frame: clip.srcIn + 5),
                          last: range.map { Anchor(source: $0.source, frame: $0.srcIn + 10) },
                          text: "note \(i + 1)", by: i % 5 == 0 ? "agent" : "you", agent: i % 5 == 0 ? "claude" : nil,
                          status: i % 3 == 0 ? "done" : "open", thread: nil, rev: 1, seen: nil)
        }
        return ProjectState(name: "big", fps: Fps(30000, 1001), size: Size(width: 1920, height: 1080), rev: 1,
                            sources: sources, timeline: timeline, markers: markers, voices: voices)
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
