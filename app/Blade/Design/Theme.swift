import SwiftUI
import AppKit

// Flat, dark, concentric. Rules in docs/spec/09-app.md, "Look".

enum Theme {
    static let background = Color(white: 0.075)
    static let backgroundNS = NSColor(white: 0.075, alpha: 1)
    static let strip = Color(white: 0.11)
    static let card = Color(white: 0.17)

    /// Three tones of white: what matters, context, hints.
    static let primary = Color.white.opacity(0.92)
    static let secondary = Color.white.opacity(0.52)
    static let tertiary = Color.white.opacity(0.30)

    /// Window edge to the panels, and between them.
    static let edge: CGFloat = 10
    /// Strip edge to the clips.
    static let stripPadding: CGFloat = 4
    static let clipRadius: CGFloat = 4

    /// The picture panel's radius, for the video layer, which rounds its own
    /// corners. Matches `panel` at the window's inset.
    static let pictureRadius: CGFloat = 8

    /// Panels take the window's radius minus their inset.
    static let panel = ConcentricRectangle(corners: .concentric(minimum: .fixed(8)), isUniform: true)
}

/// Each color means one thing.
enum Ink {
    static let you = Color(red: 0.96, green: 0.70, blue: 0.30)
    static let agent = Color(red: 0.40, green: 0.62, blue: 1.0)
    static let done = Color.white.opacity(0.28)
    static let playhead = Color.white
    /// Voice lines: quiet, so the footage above stays the main thing.
    static let voice = Color.white.opacity(0.13)
    /// A voice line's level, and where a looping line starts over.
    static let level = Color.white.opacity(0.45)
    static let repeatMark = Color.white.opacity(0.22)
    /// Zooms: a little brighter than voice lines, so the two rows read apart.
    static let zoom = Color.white.opacity(0.2)
    /// Subtitle cues: like zooms, a row of their own.
    static let subtitle = Color.white.opacity(0.16)
    /// A transition at a cut.
    static let transition = Color.white.opacity(0.85)

    static func of(_ note: Marker) -> Color {
        !note.isOpen ? done : note.byAgent ? agent : you
    }
}

extension Font {
    /// Times and frame numbers: fixed width, so they do not jitter while playing.
    static func mono(_ size: CGFloat, weight: Font.Weight = .regular) -> Font {
        .system(size: size, weight: weight, design: .monospaced)
    }
}
