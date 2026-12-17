import Foundation

// Swift mirrors of the project JSON the engine sends in `state` events.
// Field names follow docs/spec/03-model.md. The app never edits these
// directly; it sends requests and waits for the next state.

/// Frame rate as a fraction. The engine writes it as "30000/1001" or "30".
struct Fps: Codable, Equatable, Sendable {
    var num: Int
    var den: Int

    init(_ num: Int, _ den: Int = 1) {
        self.num = num
        self.den = den
    }

    init(from decoder: Decoder) throws {
        let text = try decoder.singleValueContainer().decode(String.self)
        let parts = text.split(separator: "/").compactMap { Int($0) }
        guard let num = parts.first, num > 0 else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "bad fps \(text)"))
        }
        self.init(num, parts.count > 1 ? parts[1] : 1)
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(den == 1 ? "\(num)" : "\(num)/\(den)")
    }

    var value: Double { Double(num) / Double(den) }
    var label: String { den == 1 ? "\(num)" : String(format: "%.2f", value) }

    /// Start of a frame in milliseconds, rounded up: the engine's rule, so
    /// times shown in the app paste into the CLI and land on the same frame.
    func millis(_ frame: Int) -> Int {
        (frame * den * 1000 + num - 1) / num
    }

    /// `1:02.563`, or `1:02:03.250` from an hour on.
    func clock(_ frame: Int) -> String {
        let ms = millis(max(frame, 0))
        let hours = ms / 3_600_000, minutes = ms / 60_000 % 60, seconds = ms / 1000 % 60, rest = ms % 1000
        if hours > 0 { return String(format: "%d:%02d:%02d.%03d", hours, minutes, seconds, rest) }
        return String(format: "%d:%02d.%03d", minutes, seconds, rest)
    }

    /// `4.200`, for lengths.
    func seconds(_ frames: Int) -> String {
        let ms = millis(frames)
        return String(format: "%d.%03d", ms / 1000, ms % 1000)
    }

    func frames(seconds: Double) -> Int { Int((seconds * value).rounded(.down)) }
}

struct Size: Codable, Equatable, Sendable {
    var width: Int
    var height: Int
    var label: String { "\(width)x\(height)" }
}

struct Source: Codable, Identifiable, Equatable, Sendable {
    var id: String
    var name: String
    var path: String
    var frames: Int
    var status: String?

    var isOffline: Bool { status == "offline" }
}

struct Clip: Codable, Identifiable, Equatable, Sendable {
    var id: String
    var source: String
    var srcIn: Int
    var srcOut: Int
    var muted: Bool?
    /// The JSON `length`: frames on the timeline when the clip plays faster
    /// or slower than normal. Absent at normal speed.
    var stretched: Int? = nil
    /// What happens at the cut where it starts; on the first clip, a fade in.
    var transition: Transition? = nil
    /// A fade out at its end, while it is the last clip.
    var ending: Transition? = nil

    enum CodingKeys: String, CodingKey {
        case id, source, muted, transition, ending
        case srcIn = "in"
        case srcOut = "out"
        case stretched = "length"
    }

    /// Source frames the clip uses.
    var sourceLength: Int { srcOut - srcIn }
    /// Frames it takes on the timeline.
    var length: Int { stretched.map { max($0, 0) } ?? sourceLength }
    var isMuted: Bool { muted ?? false }

    /// True when it plays faster or slower than normal.
    var isSped: Bool { length > 0 && length != sourceLength }
    /// `(out - in) / length`: 2 plays twice as fast and takes half the time.
    var speed: Double { isSped ? Double(sourceLength) / Double(length) : 1 }
    /// One source frame held still for longer, as `hold` makes it.
    var isHold: Bool { sourceLength == 1 && length > 1 }

    /// `2x`, `0.5x`, `1.5x`: at most 2 decimals, no trailing zeros. `hold`
    /// for a held frame, whose speed says nothing useful.
    var speedLabel: String {
        if isHold { return "hold" }
        var text = String(format: "%.2f", speed)
        while text.hasSuffix("0") { text.removeLast() }
        if text.hasSuffix(".") { text.removeLast() }
        return text + "x"
    }

    /// The source frame at timeline frame `k` of the clip, counted from its
    /// start: `in + floor(k * (out - in) / length)`.
    func sourceFrame(atOffset k: Int) -> Int {
        guard isSped else { return srcIn + k }
        return srcIn + Self.floorDiv(k * sourceLength, length)
    }

    /// The first offset in the clip that shows source frame `f`:
    /// `ceil((f - in) * length / (out - in))`. A frame skipped at a higher
    /// speed gives the next frame the clip shows, kept inside the clip.
    func offset(ofSource f: Int) -> Int {
        guard isSped, sourceLength > 0 else { return f - srcIn }
        let k = -Self.floorDiv(-(f - srcIn) * length, sourceLength)
        return min(k, length - 1)
    }

    /// A drag of `frames` on the timeline as source frames, for `trim`,
    /// which moves edges in source frames.
    func sourceFrames(forTimeline frames: Int) -> Int {
        guard isSped else { return frames }
        return Int((Double(frames) * speed).rounded())
    }

    private static func floorDiv(_ a: Int, _ b: Int) -> Int {
        let q = a / b
        return (a % b != 0 && (a < 0) != (b < 0)) ? q - 1 : q
    }
}

struct Anchor: Codable, Equatable, Sendable {
    var source: String
    var frame: Int
}

/// A voice line: part of a sound file laid under the picture. It starts on
/// the first place the footage frame `at` shows, like a note, and always
/// plays at normal speed. Background music is a voice line too, on a lane
/// of its own, quieter, looping and ducked under the others.
/// See "Voice line" in docs/spec/03-model.md.
struct Voice: Codable, Identifiable, Equatable, Sendable {
    var id: String
    var source: String
    var srcIn: Int
    var srcOut: Int
    var at: Anchor
    /// Lane 1 is the top row.
    var lane = 1
    /// Level in dB; 0 is the file as it is.
    var volume = 0.0
    /// How many dB it drops while a line on another lane plays.
    var duck = 0.0
    /// Seconds.
    var fadeIn = 0.0
    var fadeOut = 0.0
    /// Repeats `in..out` until the end of the timeline.
    var loops = false

    enum CodingKeys: String, CodingKey {
        case id, source, at, lane, volume, duck
        case srcIn = "in"
        case srcOut = "out"
        case fadeIn = "fade_in"
        case fadeOut = "fade_out"
        case loops = "loop"
    }

    /// Frames it plays for, once through.
    var length: Int { max(srcOut - srcIn, 0) }
    /// Plays the file as it is, start to end: no audio mix needed.
    var isPlain: Bool { volume == 0 && duck == 0 && fadeIn <= 0 && fadeOut <= 0 }
}

extension Voice {
    /// Everything after `at` may be left out.
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        source = try c.decode(String.self, forKey: .source)
        srcIn = try c.decode(Int.self, forKey: .srcIn)
        srcOut = try c.decode(Int.self, forKey: .srcOut)
        at = try c.decode(Anchor.self, forKey: .at)
        lane = try c.decodeIfPresent(Int.self, forKey: .lane) ?? 1
        volume = try c.decodeIfPresent(Double.self, forKey: .volume) ?? 0
        duck = try c.decodeIfPresent(Double.self, forKey: .duck) ?? 0
        fadeIn = max(try c.decodeIfPresent(Double.self, forKey: .fadeIn) ?? 0, 0)
        fadeOut = max(try c.decodeIfPresent(Double.self, forKey: .fadeOut) ?? 0, 0)
        loops = try c.decodeIfPresent(Bool.self, forKey: .loops) ?? false
    }
}

/// A voice line's level over its span: points joined by straight lines,
/// gain as a factor (1 is the file as it is).
struct LevelPoint: Sendable, Equatable {
    /// Timeline frame, with a fraction: fades and ramps are set in seconds.
    var frame: Double
    var gain: Double

    /// Ducks ramp down over the 0.3 s before a line on another lane and back
    /// up over the 0.6 s after it.
    static let duckDown = 0.3, duckUp = 0.6

    /// Fades at both ends of `span`, and a dip of `duck` dB over each of
    /// `ducks` (seconds, sorted, merged). Ramps are straight in gain, as
    /// AVAudioMix plays them.
    static func envelope(_ voice: Voice, span: Range<Int>, ducks: [(start: Double, end: Double)], fps: Fps) -> [LevelPoint] {
        let frame = Double(fps.den) / Double(fps.num)
        let a = Double(span.lowerBound) * frame, b = Double(span.upperBound) * frame
        let full = pow(10, voice.volume / 20), dip = pow(10, voice.duck / 20)
        let fadeIn = voice.fadeIn, fadeOut = voice.fadeOut
        // How far ducked at a time: 0 not at all, 1 fully.
        func ducked(_ t: Double) -> Double {
            guard voice.duck != 0 else { return 0 }
            for d in ducks {
                if t < d.start - duckDown { return 0 }
                if t < d.start { return (t - (d.start - duckDown)) / duckDown }
                if t <= d.end { return 1 }
                if t < d.end + duckUp { return 1 - (t - d.end) / duckUp }
            }
            return 0
        }
        func fade(_ t: Double) -> Double {
            var level = 1.0
            if fadeIn > 0 { level = min(level, (t - a) / fadeIn) }
            if fadeOut > 0 { level = min(level, (b - t) / fadeOut) }
            return max(level, 0)
        }
        // Every place the slope can change; straight lines between them.
        var times = [a, b, a + fadeIn, b - fadeOut]
        // Fades that meet before reaching full.
        if fadeIn > 0, fadeOut > 0, fadeIn + fadeOut > b - a { times.append((b * fadeIn + a * fadeOut) / (fadeIn + fadeOut)) }
        if voice.duck != 0 {
            for d in ducks where d.end + duckUp > a && d.start - duckDown < b {
                times += [d.start - duckDown, d.start, d.end, d.end + duckUp]
            }
        }
        var points: [LevelPoint] = []
        var last = -Double.infinity
        for t in times.filter({ $0 >= a && $0 <= b }).sorted() where t - last > 1e-9 {
            last = t
            points.append(LevelPoint(frame: t / frame, gain: full * fade(t) * (1 + (dip - 1) * ducked(t))))
        }
        return points
    }

    /// Stretches where lines play, in seconds, merged where one's ramp up
    /// would meet the next one's ramp down.
    static func ducks(_ spans: [Range<Int>], fps: Fps) -> [(start: Double, end: Double)] {
        let frame = Double(fps.den) / Double(fps.num)
        var ducks: [(start: Double, end: Double)] = []
        for span in spans.sorted(by: { $0.lowerBound < $1.lowerBound }) {
            let start = Double(span.lowerBound) * frame, end = Double(span.upperBound) * frame
            if let last = ducks.last, start - duckDown <= last.end + duckUp {
                ducks[ducks.count - 1].end = max(last.end, end)
            } else {
                ducks.append((start, end))
            }
        }
        return ducks
    }
}

struct Reply: Codable, Equatable, Sendable {
    var by: String
    var agent: String?
    var text: String
    var at: Int

    var who: String { by == "agent" ? agent ?? "agent" : "You" }
}

struct Marker: Codable, Identifiable, Equatable, Sendable {
    var id: String
    var at: Anchor
    var last: Anchor?
    var text: String
    var by: String
    var agent: String?
    var status: String
    var thread: [Reply]?
    var rev: Int
    var seen: Int?

    var isOpen: Bool { status == "open" }
    var byAgent: Bool { by == "agent" }
    var who: String { byAgent ? agent ?? "agent" : "You" }
    var replies: [Reply] { thread ?? [] }
}

struct ProjectState: Codable, Equatable, Sendable {
    var name: String
    var fps: Fps
    var size: Size
    var rev: Int
    var sources: [Source]
    var timeline: [Clip]
    var markers: [Marker]
    /// Absent in projects without voice lines; see `lines`.
    var voices: [Voice]? = nil
    /// Thumbnails by source id, once the engine has made them.
    var filmstrips: [String: FilmstripInfo]? = nil
    /// Who made the last change.
    var last: LastChange? = nil
    var path: String? = nil
    /// Who holds the timeline. The store keeps its own copy, because `lock`
    /// events change it between states.
    var lock: LockInfo? = nil
    /// The frame around the picture, or none.
    var look: Look? = nil
    /// Zooms and transitions on the timeline, worked out by the engine.
    var scene: PictureScene? = nil
    /// How subtitles look, once they have been styled or made.
    var subtitleStyle: SubtitleStyle? = nil

    enum CodingKeys: String, CodingKey {
        case name, fps, size, rev, sources, timeline, markers, voices, filmstrips, last, path, lock, look, scene
        case subtitleStyle = "subtitle_style"
    }

    static let empty = ProjectState(name: "Blade", fps: Fps(30), size: Size(width: 1920, height: 1080), rev: 0,
                                    sources: [], timeline: [], markers: [])

    var length: Int { timeline.reduce(0) { $0 + $1.length } }

    /// The voice lines, none when the project has none.
    var lines: [Voice] { voices ?? [] }

    func source(_ id: String) -> Source? { sources.first { $0.id == id } }

    /// Each clip with the frame it starts at. Builds a new array: per state,
    /// not per frame. Drawing uses `TimelineIndex`.
    var placed: [(start: Int, clip: Clip)] {
        var start = 0
        return timeline.map { clip in
            defer { start += clip.length }
            return (start, clip)
        }
    }

    /// The window title: the first file on the timeline with its extension,
    /// "and 2 more" when there are others, and the project name only when it
    /// says something the file name does not.
    var title: (file: String, project: String?) {
        var order: [String] = []
        for clip in timeline where !order.contains(clip.source) { order.append(clip.source) }
        if order.isEmpty { order = sources.map(\.id) }
        let names = order.compactMap { id in sources.first { $0.id == id }?.name }
        guard let first = names.first else { return (name, nil) }
        let file = names.count > 1 ? "\(first) and \(names.count - 1) more" : first
        func plain(_ text: String) -> String { text.lowercased().filter { $0.isLetter || $0.isNumber } }
        let stem = (first as NSString).deletingPathExtension
        return (file, plain(stem) == plain(name) ? nil : name)
    }
}

/// What the timeline needs to find things fast, worked out once per state
/// instead of on every frame: where each clip starts, each source's clips
/// by source frame, and where every note is now.
struct TimelineIndex: Sendable {
    /// Start frame of each clip, in timeline order.
    private(set) var starts: [Int] = []
    private(set) var length = 0
    private var timeline: [Clip] = []
    /// Per source: clip positions sorted by `srcIn`, and the furthest
    /// `srcOut` up to each of them, so a lookup can stop early.
    private var bySource: [String: (clips: [Int], reach: [Int])] = [:]
    private var offline: Set<String> = []
    /// Note spans in the order of `markers`; nil when the footage was cut.
    private(set) var spans: [Range<Int>?] = []
    private var spanByID: [String: Range<Int>] = [:]
    /// Voice lines on the timeline, by start. Lines whose picture was cut
    /// are left out.
    private(set) var voices: [PlacedVoice] = []
    /// Rows under the waveform: one for zooms when there are any, one for
    /// subtitles when there are any, then one per lane of voice lines in use.
    private(set) var voiceRows = 0
    /// Zooms on the timeline, by start, drawn in the first row under the
    /// waveform.
    private(set) var zooms: [PictureScene.PlacedZoom] = []
    /// Cuts with a transition, as timeline frames; the end of the timeline
    /// when the last clip fades out.
    private(set) var transitions: [(frame: Int, transition: Transition)] = []
    var hasZoomRow: Bool { !zooms.isEmpty }
    /// Subtitle cues on the timeline, in order, drawn in the row after the
    /// zooms. None while subtitles are hidden.
    private(set) var subtitles: [PictureScene.Cue] = []
    var hasSubtitleRow: Bool { !subtitles.isEmpty }
    var subtitleRow: Int { hasZoomRow ? 1 : 0 }
    /// Rows above the voice lines.
    var effectRows: Int { (hasZoomRow ? 1 : 0) + (hasSubtitleRow ? 1 : 0) }

    /// A voice line with where it plays now.
    struct PlacedVoice: Sendable {
        var voice: Voice
        /// Timeline frames it plays over, cut short at the end of the
        /// timeline. A looping line runs to the end.
        var span: Range<Int>
        /// Its lane's row, 0 at the top.
        var row = 0
        /// The file name without its extension.
        var name: String
        /// Its gain over the span; empty when it plays the file as it is.
        var level: [LevelPoint] = []
    }

    init() {}

    init(_ state: ProjectState) {
        timeline = state.timeline
        starts.reserveCapacity(timeline.count)
        var start = 0
        var groups: [String: [Int]] = [:]
        for (i, clip) in timeline.enumerated() {
            starts.append(start)
            start += clip.length
            groups[clip.source, default: []].append(i)
        }
        length = start
        for (source, clips) in groups {
            let sorted = clips.sorted { (timeline[$0].srcIn, $0) < (timeline[$1].srcIn, $1) }
            var reach: [Int] = []
            reach.reserveCapacity(sorted.count)
            var furthest = Int.min
            for i in sorted {
                furthest = max(furthest, timeline[i].srcOut)
                reach.append(furthest)
            }
            bySource[source] = (sorted, reach)
        }
        offline = Set(state.sources.filter(\.isOffline).map(\.id))
        spans = state.markers.map { span(of: $0) }
        for (marker, span) in zip(state.markers, spans) {
            if let span, spanByID[marker.id] == nil { spanByID[marker.id] = span }
        }
        zooms = (state.scene?.zooms ?? []).sorted { $0.start < $1.start }
        subtitles = state.scene?.subtitles ?? []
        for (i, clip) in timeline.enumerated() {
            if let t = clip.transition { transitions.append((starts[i], t)) }
            if i == timeline.count - 1, let t = clip.ending { transitions.append((length, t)) }
        }
        placeVoices(state)
        voiceRows += effectRows
    }

    /// Each voice line starts where its picture first shows and lasts
    /// `out - in` frames, or to the end of the timeline when it loops. One
    /// row per lane in use, lane 1 at the top. A line with a level gets its
    /// envelope here, ducked under the lines on other lanes.
    private mutating func placeVoices(_ state: ProjectState) {
        let lines = state.lines
        guard !lines.isEmpty else { return }
        var names: [String: String] = [:]
        for source in state.sources where names[source.id] == nil {
            names[source.id] = (source.name as NSString).deletingPathExtension
        }
        // Rows show while the project has voice lines, even if all are cut.
        let lanes = Set(lines.map(\.lane)).sorted()
        voiceRows = lanes.count
        let rows = Dictionary(uniqueKeysWithValues: lanes.enumerated().map { ($1, $0) })
        for voice in lines where voice.length > 0 {
            guard let start = position(of: voice.at) else { continue }
            let end = voice.loops ? length : min(start + voice.length, length)
            guard end > start else { continue }
            voices.append(PlacedVoice(voice: voice, span: start..<end, row: (rows[voice.lane] ?? 0) + effectRows,
                                      name: names[voice.source] ?? voice.id))
        }
        voices.sort { ($0.span.lowerBound, $0.span.upperBound) < ($1.span.lowerBound, $1.span.upperBound) }
        // Ducks per lane, from the lines on all the others.
        var ducks: [Int: [(start: Double, end: Double)]] = [:]
        for i in voices.indices where !voices[i].voice.isPlain {
            let lane = voices[i].voice.lane
            if ducks[lane] == nil {
                ducks[lane] = LevelPoint.ducks(voices.filter { $0.voice.lane != lane }.map(\.span), fps: state.fps)
            }
            voices[i].level = LevelPoint.envelope(voices[i].voice, span: voices[i].span, ducks: ducks[lane] ?? [], fps: state.fps)
        }
    }

    var count: Int { starts.count }

    func isOffline(_ source: String) -> Bool { offline.contains(source) }

    /// The clip at a position in the timeline, with its start frame.
    func placed(_ i: Int) -> (start: Int, clip: Clip) { (starts[i], timeline[i]) }

    /// The source frame showing at a timeline frame.
    func footage(at frame: Int) -> Anchor? {
        guard let (start, clip) = clip(at: frame) else { return nil }
        return Anchor(source: clip.source, frame: clip.sourceFrame(atOffset: frame - start))
    }

    /// Position of the first clip that ends after `frame`.
    func firstClip(endingAfter frame: Int) -> Int {
        var low = 0, high = starts.count
        while low < high {
            let mid = (low + high) / 2
            if starts[mid] + timeline[mid].length > frame { high = mid } else { low = mid + 1 }
        }
        return low
    }

    /// The clip under a timeline frame.
    func clip(at frame: Int) -> (start: Int, clip: Clip)? {
        guard frame >= 0 else { return nil }
        let i = firstClip(endingAfter: frame)
        guard i < starts.count, starts[i] <= frame else { return nil }
        return placed(i)
    }

    /// First place a source frame shows on the timeline.
    func position(of anchor: Anchor) -> Int? {
        guard let (clips, reach) = bySource[anchor.source] else { return nil }
        // Clips that start at or before the frame, found by binary search.
        var low = 0, high = clips.count
        while low < high {
            let mid = (low + high) / 2
            if timeline[clips[mid]].srcIn <= anchor.frame { low = mid + 1 } else { high = mid }
        }
        // Walk back while some clip so far still reaches past the frame, and
        // keep the one earliest on the timeline.
        var best: Int?
        var j = low - 1
        while j >= 0, reach[j] > anchor.frame {
            let i = clips[j]
            if anchor.frame < timeline[i].srcOut, i < (best ?? .max) { best = i }
            j -= 1
        }
        return best.map { starts[$0] + timeline[$0].offset(ofSource: anchor.frame) }
    }

    /// Where a marker is now: start and end (exclusive), or nil when its footage was cut.
    func span(of marker: Marker) -> Range<Int>? {
        let start = position(of: marker.at)
        guard let last = marker.last else { return start.map { $0..<($0 + 1) } }
        switch (start, position(of: last)) {
        case let (s?, l?): return min(s, l)..<(max(s, l) + 1)
        case let (s?, nil): return s..<(s + 1)
        case let (nil, l?): return l..<(l + 1)
        default: return nil
        }
    }

    /// A note's span from the last state, by id.
    func span(id: String) -> Range<Int>? { spanByID[id] }
}

/// Where a source's thumbnails are in its sprite: left to right, top to bottom.
struct FilmstripInfo: Codable, Equatable, Sendable {
    var path: String
    var interval: Double
    var tileWidth: Int
    var tileHeight: Int
    var cols: Int
    var count: Int

    enum CodingKeys: String, CodingKey {
        case path, interval, cols, count
        case tileWidth = "tile_width"
        case tileHeight = "tile_height"
    }
}

/// Who holds the timeline: an agent while it works, or the person after
/// taking over. See docs/spec/09-app.md.
struct LockInfo: Codable, Equatable, Sendable {
    /// "agent" or "person".
    var holder: String
    var agent: String?
    var doing: String?
    /// Seconds until the lock lapses on its own.
    var expiresIn: Double?

    enum CodingKeys: String, CodingKey {
        case holder, agent, doing
        case expiresIn = "expires_in"
    }
}

struct LastChange: Codable, Equatable, Sendable {
    var rev: Int
    var by: String
    var agent: String?
    var summary: String
    var at: Int
}

/// One line from the engine that is an event, not an answer. See docs/spec/08-protocol.md.
struct EngineEvent: Decodable, Sendable {
    var event: String
    var project: String?
    var state: ProjectState?
    var job: String?
    var kind: String?
    var progress: Double?
    var status: String?
    var detail: String?
    /// `activity`: who read something, and what.
    var agent: String?
    var text: String?
    /// `app`: front, background or quit.
    var action: String?
    /// `lock`, and `state` when the engine puts it beside the project.
    var lock: LockInfo?
}
