import SwiftUI

/// The picture, letterboxed on black. Click to play or pause.
/// A live project plays through AVPlayer; the demo draws a stand-in frame.
/// Mouse controls sit at the bottom while the pointer is over the picture
/// and whenever it is paused.
struct PictureView: View {
    @Environment(ProjectStore.self) private var store
    @State private var hovering = false

    var body: some View {
        picture
        .contentShape(Theme.panel)
        .onTapGesture { store.togglePlay() }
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
                PlayerView(player: playback.player, cornerRadius: Theme.pictureRadius).allowsHitTesting(false)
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

    private var emptyState: some View {
        VStack(spacing: 6) {
            Text("Drop videos here").font(.system(size: 13)).foregroundStyle(Theme.secondary)
            Text("blade open <files>").font(.mono(11)).foregroundStyle(Theme.tertiary)
        }
    }
}

/// The demo's picture: a flat frame in the source's color, so cuts between
/// sources read as cuts. Its own view, because it follows the playhead.
private struct StandIn: View {
    @Environment(ProjectStore.self) private var store

    var body: some View {
        if let clip = store.index.clip(at: store.playhead)?.clip {
            ZStack(alignment: .bottomLeading) {
                Demo.tint(for: clip.source)
                RadialGradient(colors: [.clear, .black.opacity(0.45)], center: .center, startRadius: 120, endRadius: 900)
                Text(store.project.source(clip.source)?.name ?? clip.source)
                    .font(.mono(11))
                    .foregroundStyle(Theme.tertiary)
                    .padding(14)
            }
            .aspectRatio(CGFloat(store.project.size.width) / CGFloat(max(store.project.size.height, 1)), contentMode: .fit)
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
