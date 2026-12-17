import Foundation
import CoreGraphics

// Zooms, transitions and the look, as the engine works them out on the
// timeline and sends them with every state as `scene`. The app only plays
// them back: the camera's moves, the covers and the held frames of
// dissolves are all in timeline frames. See docs/spec/12-effects.md.

/// What happens at a cut: `dissolve`, `black` or `white`, and how long.
struct Transition: Codable, Equatable, Sendable {
    var kind: String
    var frames: Int
}

/// One color, a gradient of two or three from the top left to the bottom
/// right, or an image file that fills the frame.
struct Background: Codable, Equatable, Sendable {
    var colors: [String]? = nil
    var image: String? = nil

    /// `#rrggbb` as red, green and blue from 0 to 1.
    static func rgb(_ hex: String) -> (Double, Double, Double)? {
        guard hex.hasPrefix("#"), hex.count == 7, let value = Int(hex.dropFirst(), radix: 16) else { return nil }
        return (Double(value >> 16 & 0xff) / 255, Double(value >> 8 & 0xff) / 255, Double(value & 0xff) / 255)
    }

    var cgColors: [CGColor] {
        (colors ?? []).compactMap(Self.rgb).map { CGColor(srgbRed: $0.0, green: $0.1, blue: $0.2, alpha: 1) }
    }
}

/// A frame around the picture. Padding and radius are shares of the
/// output's shorter side; shadow is 0 to 1.
struct Look: Codable, Equatable, Sendable {
    var background: Background
    var padding: Double
    var radius: Double
    var shadow: Double

    /// Where the picture sits in an output of `size`, from the top left:
    /// inside the padding, its shape kept, centered.
    func pictureRect(in size: CGSize) -> CGRect {
        guard size.width > 0, size.height > 0 else { return CGRect(origin: .zero, size: size) }
        let pad = padding * min(size.width, size.height)
        let room = CGSize(width: max(size.width - 2 * pad, 1), height: max(size.height - 2 * pad, 1))
        let scale = min(room.width / size.width, room.height / size.height)
        let w = size.width * scale, h = size.height * scale
        return CGRect(x: (size.width - w) / 2, y: (size.height - h) / 2, width: w, height: h)
    }

    /// Shadow blur and drop at full strength, as shares of the shorter side,
    /// and its opacity. The export uses the same numbers.
    static let shadowBlur = 0.04, shadowAlpha = 0.6
}

/// A camera rectangle: shares of the picture from its top left. Sent as
/// `[x, y, w, h]`.
struct CameraRect: Codable, Equatable, Sendable {
    var x = 0.0, y = 0.0, w = 1.0, h = 1.0

    static let full = CameraRect()

    init() {}
    init(x: Double, y: Double, w: Double, h: Double) {
        self.x = x; self.y = y; self.w = w; self.h = h
    }

    init(from decoder: Decoder) throws {
        let v = try decoder.singleValueContainer().decode([Double].self)
        guard v.count == 4 else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "a rectangle has 4 numbers"))
        }
        self.init(x: v[0], y: v[1], w: v[2], h: v[3])
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        try c.encode([x, y, w, h])
    }

    var isFull: Bool { abs(w - 1) < 1e-9 && abs(h - 1) < 1e-9 }

    func lerp(_ other: CameraRect, _ p: Double) -> CameraRect {
        CameraRect(x: x + (other.x - x) * p, y: y + (other.y - y) * p,
                   w: w + (other.w - w) * p, h: h + (other.h - h) * p)
    }

    /// `1/scale` wide and high, centered on (x, y), kept inside the picture.
    static func zoomed(x: Double, y: Double, scale: Double) -> CameraRect {
        let size = 1 / max(scale, 1)
        return CameraRect(x: min(max(x - size / 2, 0), 1 - size), y: min(max(y - size / 2, 0), 1 - size), w: size, h: size)
    }
}

/// How every subtitle cue looks. Size is a share of the output's height.
/// See docs/spec/13-subtitles.md.
struct SubtitleStyle: Codable, Equatable, Sendable {
    var color = "#ffffff"
    /// The box color, or none for no box.
    var background: String? = "#000000"
    var opacity = 0.75
    var position = "bottom"
    var size = 0.045
    var hidden: Bool? = nil

    var isHidden: Bool { hidden ?? false }

    /// Room around the text and the box's corners in text sizes, the widest
    /// line, the line height, and the gap to the top or bottom edge. The
    /// export uses the same numbers.
    static let padX = 0.45, padY = 0.2, corner = 0.35, widest = 0.8, lineHeight = 1.2, edge = 0.06
}

struct PictureScene: Codable, Equatable, Sendable {
    /// A subtitle cue where it is on the timeline now.
    struct Cue: Codable, Equatable, Sendable, Identifiable {
        var id: String
        var start: Int
        var end: Int
        var text: String
    }

    struct Move: Codable, Equatable, Sendable {
        var start: Int
        var end: Int
        var from: CameraRect
        var to: CameraRect
    }

    struct Cover: Codable, Equatable, Sendable {
        var start: Int
        var end: Int
        var color: String
        var from: Double
        var to: Double
    }

    struct Blend: Codable, Equatable, Sendable {
        var start: Int
        var end: Int
        var frame: Int
        var from: Double
        var to: Double
    }

    struct PlacedZoom: Codable, Equatable, Sendable, Identifiable {
        var id: String
        var start: Int
        var end: Int
        var scale: Double
    }

    var moves: [Move]? = nil
    var covers: [Cover]? = nil
    var blends: [Blend]? = nil
    var zooms: [PlacedZoom]? = nil
    var look: Look? = nil
    /// Cues in order, when subtitles are shown.
    var subtitles: [Cue]? = nil
    var subtitleStyle: SubtitleStyle? = nil

    enum CodingKeys: String, CodingKey {
        case moves, covers, blends, zooms, look, subtitles
        case subtitleStyle = "subtitle_style"
    }

    var isEmpty: Bool {
        (moves ?? []).isEmpty && (covers ?? []).isEmpty && (blends ?? []).isEmpty && look == nil && (subtitles ?? []).isEmpty
    }

    /// The cue showing at timeline time `t`, in frames.
    func subtitle(at t: Double) -> Cue? {
        guard let c = Self.last(subtitles, t, start: \.start), t < Double(c.end) else { return nil }
        return c
    }

    /// Share of a camera move done after `u` of its time: a critically damped
    /// spring scaled to land exactly at 1. The engine's `effects::spring`.
    static func spring(_ u: Double) -> Double {
        if u <= 0 { return 0 }
        if u >= 1 { return 1 }
        let k = 6.0
        let end = 1 - (1 + k) * exp(-k)
        return (1 - (1 + k * u) * exp(-k * u)) / end
    }

    /// The last item starting at or before `t`.
    private static func last<T>(_ items: [T]?, _ t: Double, start: (T) -> Int) -> T? {
        guard let items, !items.isEmpty else { return nil }
        var lo = 0, hi = items.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if Double(start(items[mid])) <= t { lo = mid + 1 } else { hi = mid }
        }
        return lo > 0 ? items[lo - 1] : nil
    }

    private static func along(_ start: Int, _ end: Int, _ from: Double, _ to: Double, _ t: Double) -> Double {
        guard end > start else { return to }
        let u = min(max((t - Double(start)) / Double(end - start), 0), 1)
        return from + (to - from) * u
    }

    /// The camera at timeline time `t`, in frames.
    func camera(at t: Double) -> CameraRect {
        guard let m = Self.last(moves, t, start: \.start) else { return .full }
        if t >= Double(m.end) || m.end <= m.start { return m.to }
        return m.from.lerp(m.to, Self.spring((t - Double(m.start)) / Double(m.end - m.start)))
    }

    /// Black or white over the frame at `t`, and how much.
    func cover(at t: Double) -> (white: Bool, alpha: Double)? {
        guard let c = Self.last(covers, t, start: \.start), t <= Double(c.end) else { return nil }
        let alpha = Self.along(c.start, c.end, c.from, c.to, t)
        return alpha > 0 ? (c.color == "white", alpha) : nil
    }

    /// The frame a dissolve holds over the picture at `t`, and how much.
    func blend(at t: Double) -> (frame: Int, alpha: Double)? {
        guard let b = Self.last(blends, t, start: \.start), t <= Double(b.end) else { return nil }
        let alpha = Self.along(b.start, b.end, b.from, b.to, t)
        return alpha > 0 ? (b.frame, alpha) : nil
    }
}
