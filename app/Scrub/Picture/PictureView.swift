import SwiftUI

/// The picture, letterboxed on black. Click to play or pause.
/// In M0 the frame is a stand-in; M1 puts PlayerView here.
struct PictureView: View {
    @State private var store = ProjectStore.shared

    var body: some View {
        ZStack {
            Color.black
            if store.project.timeline.isEmpty {
                emptyState
            } else if let current = store.project.clip(at: store.playhead) {
                standIn(current.clip)
                    .aspectRatio(CGFloat(store.project.size.width) / CGFloat(max(store.project.size.height, 1)), contentMode: .fit)
            }
        }
        .clipShape(Theme.panel)
        .contentShape(Theme.panel)
        .onTapGesture { store.togglePlay() }
    }

    /// A flat frame in the source's color, so cuts between sources read as cuts.
    private func standIn(_ clip: Clip) -> some View {
        ZStack(alignment: .bottomLeading) {
            Demo.tint(for: clip.source)
            RadialGradient(colors: [.clear, .black.opacity(0.45)], center: .center, startRadius: 120, endRadius: 900)
            Text(store.project.source(clip.source)?.name ?? clip.source)
                .font(.mono(11))
                .foregroundStyle(Theme.tertiary)
                .padding(14)
        }
    }

    private var emptyState: some View {
        VStack(spacing: 6) {
            Text("Drop videos here").font(.system(size: 13)).foregroundStyle(Theme.secondary)
            Text("scrub open <files>").font(.mono(11)).foregroundStyle(Theme.tertiary)
        }
    }
}
