import SwiftUI

/// The picture, letterboxed on black. Click to play or pause.
/// A live project plays through AVPlayer; the demo draws a stand-in frame.
/// Mouse controls sit at the bottom while the pointer is over the picture
/// and whenever it is paused.
struct PictureView: View {
    @Environment(ProjectStore.self) private var store
    @State private var hovering = false

    var body: some View {
        GeometryReader { geo in
            picture
                .overlay { SubtitleOverlay(size: geo.size).allowsHitTesting(false) }
                .contentShape(Theme.panel)
                .onTapGesture(coordinateSpace: .local) { location in
                    // Option-click aims the zoom under the playhead at that point.
                    if NSEvent.modifierFlags.contains(.option), let point = footagePoint(location, in: geo.size) {
                        store.aimZoom(x: point.x, y: point.y)
                    } else {
                        store.togglePlay()
                    }
                }
        }
        .overlay(alignment: .bottom) {
            if !store.project.timeline.isEmpty {
                Transport()
                    .padding(.bottom, 14)
                    // Only the pointer fades them; pausing with Space shows them at once.
                    .opacity(hovering || !store.isPlaying ? 1 : 0)
                    .allowsHitTesting(hovering || !store.isPlaying)
            }
        }
        .onHover { inside in
            withAnimation(.easeOut(duration: 0.15)) { hovering = inside }
        }
    }

    @ViewBuilder private var picture: some View {
        if !store.project.timeline.isEmpty, let playback = store.playback {
            // The video layer rounds its own corners: a SwiftUI clip over
            // video costs an offscreen pass on every frame.
            ZStack {
                Theme.panel.fill(Color.black)
                StageView(player: playback.player, size: store.project.size, fps: store.fps,
                          scene: store.project.scene, cornerRadius: Theme.pictureRadius)
                    .allowsHitTesting(false)
            }
        } else {
            ZStack {
                Color.black
                if store.project.timeline.isEmpty {
                    emptyState
                } else {
                    StandIn()
                }
            }
            .clipShape(Theme.panel)
        }
    }

    /// The point of the footage under a click, from 0 to 1 across and down,
    /// through the look's padding and the camera at the playhead.
    private func footagePoint(_ location: CGPoint, in size: CGSize) -> CGPoint? {
        let w = CGFloat(max(store.project.size.width, 1)), h = CGFloat(max(store.project.size.height, 1))
        let scale = min(size.width / w, size.height / h)
        let canvas = CGRect(x: (size.width - w * scale) / 2, y: (size.height - h * scale) / 2, width: w * scale, height: h * scale)
        let scene = store.project.scene
        var pic = scene?.look?.pictureRect(in: canvas.size) ?? CGRect(origin: .zero, size: canvas.size)
        pic.origin.x += canvas.minX
        pic.origin.y += canvas.minY
        guard pic.contains(location) else { return nil }
        let camera = scene?.camera(at: Double(store.playhead)) ?? .full
        let u = (location.x - pic.minX) / pic.width, v = (location.y - pic.minY) / pic.height
        return CGPoint(x: camera.x + u * camera.w, y: camera.y + v * camera.h)
    }

    private var emptyState: some View {
        VStack(spacing: 6) {
            Text("Drop videos here").font(.system(size: 13)).foregroundStyle(Theme.secondary)
            Text("blade open <files>").font(.mono(11)).foregroundStyle(Theme.tertiary)
        }
    }
}

/// The subtitle cue under the playhead, drawn over the output frame the way
/// the export draws it. Its own view, because it follows the playhead.
private struct SubtitleOverlay: View {
    @Environment(ProjectStore.self) private var store
    var size: CGSize

    var body: some View {
        let scene = store.project.scene
        if let cue = scene?.subtitle(at: Double(store.playhead)), let style = scene?.subtitleStyle {
            let w = CGFloat(max(store.project.size.width, 1)), h = CGFloat(max(store.project.size.height, 1))
            let scale = min(size.width / w, size.height / h)
            let canvas = CGRect(x: (size.width - w * scale) / 2, y: (size.height - h * scale) / 2,
                                width: w * scale, height: h * scale)
            caption(cue.text, style: style, canvas: canvas)
        }
    }

    private func caption(_ text: String, style: SubtitleStyle, canvas: CGRect) -> some View {
        let size = style.size * canvas.height
        let padX = SubtitleStyle.padX * size, padY = SubtitleStyle.padY * size
        let rgb = Background.rgb(style.color) ?? (1, 1, 1)
        let box = style.background.flatMap(Background.rgb)
        let edge = SubtitleStyle.edge * canvas.height
        let alignment: Alignment = switch style.position {
        case "top": .top
        case "middle": .center
        default: .bottom
        }
        return Text(text)
            .font(.system(size: size, weight: .bold))
            .foregroundStyle(Color(red: rgb.0, green: rgb.1, blue: rgb.2))
            .multilineTextAlignment(.center)
            .lineSpacing(size * (SubtitleStyle.lineHeight - 1.2))
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, padX)
            .padding(.vertical, padY)
            // The box hugs the lines: the frame that limits their width
            // comes after it.
            .background {
                if let box {
                    RoundedRectangle(cornerRadius: SubtitleStyle.corner * size, style: .continuous)
                        .fill(Color(red: box.0, green: box.1, blue: box.2).opacity(style.opacity))
                }
            }
            .shadow(color: .black.opacity(box == nil ? 0.85 : 0), radius: 0.09 * size, y: 0.04 * size)
            .frame(maxWidth: SubtitleStyle.widest * canvas.width)
            .padding(alignment == .center ? 0 : edge)
            .frame(width: canvas.width, height: canvas.height, alignment: alignment)
            .offset(x: canvas.minX, y: canvas.minY)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// The demo's picture: a flat frame in the source's color, so cuts between
/// sources read as cuts. Its own view, because it follows the playhead.
private struct StandIn: View {
    @Environment(ProjectStore.self) private var store

    var body: some View {
        if let clip = store.index.clip(at: store.playhead)?.clip {
            let aspect = CGFloat(store.project.size.width) / CGFloat(max(store.project.size.height, 1))
            let scene = store.project.scene
            let t = Double(store.playhead)
            GeometryReader { geo in
                let look = scene?.look
                let pic = look?.pictureRect(in: geo.size) ?? CGRect(origin: .zero, size: geo.size)
                let short = min(geo.size.width, geo.size.height)
                let camera = scene?.camera(at: t) ?? .full
                ZStack(alignment: .topLeading) {
                    if let look {
                        LinearGradient(colors: look.background.cgColors.map { Color(cgColor: $0) },
                                       startPoint: .topLeading, endPoint: .bottomTrailing)
                    }
                    footage(clip)
                        .frame(width: pic.width / camera.w, height: pic.height / camera.h)
                        .offset(x: -camera.x / camera.w * pic.width, y: -camera.y / camera.h * pic.height)
                        .frame(width: pic.width, height: pic.height, alignment: .topLeading)
                        .clipShape(RoundedRectangle(cornerRadius: (look?.radius ?? 0) * short, style: .continuous))
                        .shadow(color: .black.opacity(look.map { _ in Look.shadowAlpha } ?? 0),
                                radius: (look?.shadow ?? 0) * Look.shadowBlur * short / 2,
                                y: (look?.shadow ?? 0) * Look.shadowBlur * short / 3)
                        .offset(x: pic.minX, y: pic.minY)
                    if let shade = scene?.cover(at: t) {
                        (shade.white ? Color.white : Color.black).opacity(shade.alpha)
                    }
                }
            }
            .aspectRatio(aspect, contentMode: .fit)
        }
    }

    private func footage(_ clip: Clip) -> some View {
        ZStack(alignment: .bottomLeading) {
            Demo.tint(for: clip.source)
            RadialGradient(colors: [.clear, .black.opacity(0.45)], center: .center, startRadius: 120, endRadius: 900)
            // A grid, so a zoom shows in a still frame.
            Canvas { gc, size in
                var lines = Path()
                for i in 1..<12 {
                    let x = size.width * CGFloat(i) / 12, y = size.height * CGFloat(i) / 12
                    lines.addRect(CGRect(x: x, y: 0, width: 1, height: size.height))
                    lines.addRect(CGRect(x: 0, y: y, width: size.width, height: 1))
                }
                gc.fill(lines, with: .color(.white.opacity(0.06)))
            }
            Text(store.project.source(clip.source)?.name ?? clip.source)
                .font(.mono(11))
                .foregroundStyle(Theme.tertiary)
                .padding(14)
        }
    }
}

/// Back 5 s, play or pause, forward 5 s. The same moves as the keys.
private struct Transport: View {
    @Environment(ProjectStore.self) private var store

    var body: some View {
        HStack(spacing: 2) {
            button("gobackward.5", help: "Back 5 seconds") { jump(-5) }
            button(store.isPlaying ? "pause.fill" : "play.fill", help: "Play or pause  (Space)", size: 17) {
                store.togglePlay()
            }
            button("goforward.5", help: "Forward 5 seconds") { jump(5) }
        }
        .padding(4)
        .background(.black.opacity(0.55), in: Capsule())
        .background(.ultraThinMaterial.opacity(0.6), in: Capsule())
        .overlay(Capsule().strokeBorder(.white.opacity(0.08), lineWidth: 0.5))
        // Clicks between the buttons stay here instead of toggling playback.
        .contentShape(Capsule())
        .onTapGesture {}
    }

    private func jump(_ seconds: Double) {
        store.seek(store.playhead + Int((seconds * store.fps.value).rounded()))
    }

    private func button(_ symbol: String, help: String, size: CGFloat = 14, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: size, weight: .semibold))
                .foregroundStyle(Theme.primary)
                .frame(width: 38, height: 32)
                .contentShape(Capsule())
        }
        .buttonStyle(Press())
        .help(help)
    }
}

/// Pressed buttons shrink a little, so the click is felt.
private struct Press: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .background(.white.opacity(configuration.isPressed ? 0.12 : 0), in: Capsule())
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
    }
}
