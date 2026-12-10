import SwiftUI

/// The picture and the transport. In M0 the picture is a stand-in drawn from
/// the demo project; M1 puts `PlayerView` here.
struct ViewerView: View {
    @State private var store = ProjectStore.shared

    var body: some View {
        VStack(spacing: 0) {
            picture.padding(.horizontal, 18).padding(.top, 18).padding(.bottom, 10)
            transport.padding(.horizontal, 18).padding(.bottom, 12)
        }
    }

    private var picture: some View {
        let current = store.project.clip(at: store.playhead)
        let aspect = CGFloat(store.project.size.width) / CGFloat(max(store.project.size.height, 1))
        return ZStack {
            Rectangle().fill(.black)
            if let current {
                LinearGradient(colors: [Demo.tint(for: current.clip.source), .black],
                               startPoint: .topLeading, endPoint: .bottomTrailing)
                    .opacity(0.85)
                VStack(spacing: 6) {
                    Text(store.project.source(current.clip.source)?.name ?? current.clip.source)
                        .font(.system(size: 22, weight: .semibold))
                    Text(verbatim: "\(current.clip.id)  source frame \(current.clip.srcIn + store.playhead - current.start)")
                        .font(.mono(12)).foregroundStyle(.white.opacity(0.6))
                }
            }
            commentBubble
        }
        .aspectRatio(aspect, contentMode: .fit)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// The comment of an open marker under the playhead.
    @ViewBuilder private var commentBubble: some View {
        let near = store.project.markers.first { marker in
            guard marker.isOpen, let span = store.project.span(of: marker) else { return false }
            return span.lowerBound - 15 <= store.playhead && store.playhead < span.upperBound + 15
        }
        if let near {
            VStack {
                Spacer()
                HStack(spacing: 8) {
                    Circle().fill(near.byAgent ? Ink.agentMarker : Ink.personMarker).frame(width: 7, height: 7)
                    Text(near.text).font(.system(size: 13, weight: .medium))
                }
                .padding(.horizontal, 12).padding(.vertical, 8)
                .glassEffect(.regular, in: Capsule())
                .padding(.bottom, 16)
            }
        }
    }

    private var transport: some View {
        HStack(spacing: 14) {
            HStack(spacing: 10) {
                Text(store.fps.clock(store.playhead)).font(.mono(13, weight: .medium))
                Text(verbatim: "f\(store.playhead)").font(.mono(12)).foregroundStyle(Shell.muted)
            }
            Spacer()
            HStack(spacing: 4) {
                HeaderIconButton(systemName: "arrow.up.to.line", help: "Previous clip boundary (Up)") {
                    store.jumpToBoundary(forward: false)
                }
                HeaderIconButton(systemName: "chevron.left", help: "Back one frame (Left)") { store.step(-1) }
                HeaderIconButton(systemName: store.isPlaying ? "pause.fill" : "play.fill", help: "Play or pause (Space)") {
                    store.isPlaying.toggle()
                }
                HeaderIconButton(systemName: "chevron.right", help: "Forward one frame (Right)") { store.step(1) }
                HeaderIconButton(systemName: "arrow.down.to.line", help: "Next clip boundary (Down)") {
                    store.jumpToBoundary(forward: true)
                }
            }
            Spacer()
            HStack(spacing: 8) {
                Chip(text: store.project.size.label, mono: true)
                Chip(text: "\(store.fps.label) fps", mono: true)
                Chip(text: store.fps.clock(store.project.length), mono: true)
            }
        }
    }
}
