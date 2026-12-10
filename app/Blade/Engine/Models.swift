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

    enum CodingKeys: String, CodingKey {
        case id, source, muted
        case srcIn = "in"
        case srcOut = "out"
    }

    var length: Int { srcOut - srcIn }
    var isMuted: Bool { muted ?? false }
}

struct Anchor: Codable, Equatable, Sendable {
    var source: String
    var frame: Int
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
    /// Thumbnails by source id, once the engine has made them.
    var filmstrips: [String: FilmstripInfo]? = nil
    /// Who made the last change.
    var last: LastChange? = nil
    var path: String? = nil
    /// Who holds the timeline. The store keeps its own copy, because `lock`
    /// events change it between states.
    var lock: LockInfo? = nil

    static let empty = ProjectState(name: "Blade", fps: Fps(30), size: Size(width: 1920, height: 1080), rev: 0,
                                    sources: [], timeline: [], markers: [])

    var length: Int { timeline.reduce(0) { $0 + $1.length } }

    func source(_ id: String) -> Source? { sources.first { $0.id == id } }

    /// Each clip with the frame it starts at.
    var placed: [(start: Int, clip: Clip)] {
        var start = 0
        return timeline.map { clip in
            defer { start += clip.length }
            return (start, clip)
        }
    }

    /// First place a source frame shows on the timeline.
    func position(of anchor: Anchor) -> Int? {
        placed.first { $0.clip.source == anchor.source && $0.clip.srcIn <= anchor.frame && anchor.frame < $0.clip.srcOut }
            .map { $0.start + anchor.frame - $0.clip.srcIn }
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

    /// The clip under a timeline frame.
    func clip(at frame: Int) -> (start: Int, clip: Clip)? {
        placed.first { $0.start <= frame && frame < $0.start + $0.clip.length }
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
