import SwiftUI
import AppKit

// The LexyOS shell: one frosted sidebar material behind the whole window, a
// darkened list column, and a flat charcoal canvas clipped to a 14-point
// corner. Glass is for navigation only; content sits on plain fills.
// See docs/spec/09-app.md.

enum Shell {
    static let canvas = Color(white: 0.092)
    static let muted = Color(white: 0.53)
    /// Fill of the media column.
    static let sidebarFill = Color.black.opacity(0.28)
    static let raised = Color(white: 0.19)
    static let cardFill = Color.white.opacity(0.055)
    static let cardHover = Color.white.opacity(0.085)
    static let cardStroke = Color.white.opacity(0.06)
    static let selection = Color.white.opacity(0.065)
    static let hairline = Color.white.opacity(0.08)
    static let canvasRadius: CGFloat = 14
    static let frame: CGFloat = 6
}

/// Timeline and marker colors.
enum Ink {
    static let personMarker = Color(red: 0.96, green: 0.72, blue: 0.29)
    static let agentMarker = Color.accentColor
    static let doneMarker = Color.white.opacity(0.35)
    static let playhead = Color.white
    static let offline = Color.red.opacity(0.35)
}

/// Times and frame numbers in a fixed-width face so they do not jitter while playing.
extension Font {
    static func mono(_ size: CGFloat, weight: Font.Weight = .regular) -> Font {
        .system(size: size, weight: weight, design: .monospaced)
    }
}

/// One native material spans the title area, the media column and the window frame.
struct ShellFrostedMaterial: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .sidebar
        view.blendingMode = .behindWindow
        view.state = .followsWindowActiveState
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {}
}

/// A small square icon button for headers.
struct HeaderIconButton: View {
    let systemName: String
    var active = false
    let help: String
    let action: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Image(systemName: systemName).font(.system(size: 13)).foregroundStyle(.white)
                .frame(width: 28, height: 28)
                .background(.white.opacity(hovered || active ? 0.09 : 0), in: RoundedRectangle(cornerRadius: 7))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain).help(help).accessibilityLabel(help)
        .onHover { hovered = $0 }
    }
}

/// Small capsule chip for times, authors and states.
struct Chip: View {
    let text: String
    var systemImage: String? = nil
    var dot: Color? = nil
    var tint: Color = .white.opacity(0.72)
    var mono = false

    var body: some View {
        HStack(spacing: 5) {
            if let dot { Circle().fill(dot).frame(width: 6, height: 6) }
            if let systemImage { Image(systemName: systemImage).font(.system(size: 9, weight: .semibold)) }
            Text(text).lineLimit(1)
        }
        .font(mono ? .mono(11, weight: .medium) : .system(size: 11.5, weight: .medium))
        .foregroundStyle(tint)
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(.white.opacity(0.06), in: Capsule())
    }
}

/// Presses give way a little, so a click is felt.
struct PressableStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.94 : 1)
            .animation(.spring(response: 0.2, dampingFraction: 0.6), value: configuration.isPressed)
    }
}

extension View {
    /// A soft wash under the pointer, the row-level hover used across the app.
    func hoverWash(radius: CGFloat = 8, strength: Double = 0.04, active: Bool = false) -> some View {
        modifier(HoverWash(radius: radius, strength: strength, active: active))
    }
}

private struct HoverWash: ViewModifier {
    let radius: CGFloat
    let strength: Double
    let active: Bool
    @State private var hovered = false

    func body(content: Content) -> some View {
        content
            .background(.white.opacity(active ? 0.065 : hovered ? strength : 0), in: RoundedRectangle(cornerRadius: radius))
            .onHover { inside in withAnimation(.easeOut(duration: 0.12)) { hovered = inside } }
    }
}
