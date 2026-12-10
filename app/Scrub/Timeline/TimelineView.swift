import SwiftUI

/// Ruler, marker row and one track of clips, drawn in a single Canvas so a
/// redraw is one pass however many clips there are. Colors in docs/spec/09-app.md.
struct TimelineView: View {
    @State private var store = ProjectStore.shared

    private let rulerHeight: CGFloat = 26
    private let markerHeight: CGFloat = 22
    private let trackHeight: CGFloat = 84
    private let inset: CGFloat = 16

    var body: some View {
        GeometryReader { geo in
            let width = geo.size.width - inset * 2
            let scale = width / CGFloat(max(store.project.length, 1))
            Canvas { context, _ in
                context.translateBy(x: inset, y: 10)
                drawRuler(&context, width: width, scale: scale)
                drawMarkers(&context, scale: scale)
                drawClips(&context, scale: scale)
                drawPlayhead(&context, scale: scale)
            }
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onChanged { value in
                store.isPlaying = false
                let x = value.location.x - inset
                let frame = Int((x / scale).rounded(.down))
                store.seek(frame)
                if value.location.y > 10 + rulerHeight + markerHeight, let hit = store.project.clip(at: frame) {
                    store.selectedClip = hit.clip.id
                }
            })
        }
    }

    // MARK: Drawing

    private func drawRuler(_ context: inout GraphicsContext, width: CGFloat, scale: CGFloat) {
        let fps = store.fps
        let pointsPerSecond = scale * fps.value
        // The smallest step that keeps labels about 80 points apart.
        let steps: [Double] = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1800]
        let step = steps.first { $0 * pointsPerSecond >= 80 } ?? 3600
        var second = 0.0
        while second * pointsPerSecond <= width {
            let x = second * pointsPerSecond
            context.fill(Path(CGRect(x: x, y: rulerHeight - 8, width: 1, height: 8)), with: .color(.white.opacity(0.25)))
            let minutes = Int(second) / 60, seconds = Int(second) % 60
            context.draw(Text(String(format: "%d:%02d", minutes, seconds)).font(.mono(10)).foregroundStyle(Shell.muted),
                         at: CGPoint(x: x + 4, y: rulerHeight - 14), anchor: .leading)
            second += step
        }
    }

    private func drawMarkers(_ context: inout GraphicsContext, scale: CGFloat) {
        let y = rulerHeight + 4
        for marker in store.project.markers {
            guard let span = store.project.span(of: marker) else { continue }
            let color = !marker.isOpen ? Ink.doneMarker : marker.byAgent ? Ink.agentMarker : Ink.personMarker
            let x = CGFloat(span.lowerBound) * scale
            if span.count > 1 {
                let rect = CGRect(x: x, y: y + 3, width: max(CGFloat(span.count) * scale, 6), height: 10)
                context.fill(Path(roundedRect: rect, cornerRadius: 5), with: .color(color.opacity(0.35)))
                context.stroke(Path(roundedRect: rect, cornerRadius: 5), with: .color(color), lineWidth: 1)
                context.draw(Text(marker.id).font(.mono(9, weight: .semibold)).foregroundStyle(color),
                             at: CGPoint(x: x + 6, y: y + 8), anchor: .leading)
            } else {
                var pin = Path()
                pin.move(to: CGPoint(x: x - 5, y: y + 2))
                pin.addLine(to: CGPoint(x: x + 5, y: y + 2))
                pin.addLine(to: CGPoint(x: x, y: y + 12))
                pin.closeSubpath()
                context.fill(pin, with: .color(color))
                context.draw(Text(marker.id).font(.mono(9, weight: .semibold)).foregroundStyle(color),
                             at: CGPoint(x: x + 8, y: y + 7), anchor: .leading)
            }
        }
    }

    private func drawClips(_ context: inout GraphicsContext, scale: CGFloat) {
        let top = rulerHeight + markerHeight
        for (start, clip) in store.project.placed {
            let rect = CGRect(x: CGFloat(start) * scale + 1, y: top, width: max(CGFloat(clip.length) * scale - 2, 1), height: trackHeight)
            let shape = Path(roundedRect: rect, cornerRadius: 5)
            let offline = store.project.source(clip.source)?.isOffline ?? false

            context.drawLayer { layer in
                layer.clip(to: shape)
                layer.fill(shape, with: .color(offline ? Ink.offline : Demo.tint(for: clip.source)))
                drawFilmstrip(&layer, rect: rect, clip: clip)
                drawWaveform(&layer, rect: rect, clip: clip, scale: scale)
            }

            context.stroke(shape, with: .color(Shell.cardStroke), lineWidth: 1)
            if store.selectedClip == clip.id {
                context.stroke(shape, with: .color(.white.opacity(0.9)), lineWidth: 1.5)
            }
            if rect.width > 70 {
                let name = store.project.source(clip.source)?.name ?? clip.source
                context.draw(Text("\(clip.id)  \(name)").font(.system(size: 10.5, weight: .medium)).foregroundStyle(.white.opacity(0.85)),
                             at: CGPoint(x: rect.minX + 7, y: rect.minY + 10), anchor: .leading)
            }
            if clip.isMuted {
                context.draw(Text(Image(systemName: "speaker.slash.fill")).font(.system(size: 10)).foregroundStyle(.white.opacity(0.8)),
                             at: CGPoint(x: rect.maxX - 12, y: rect.minY + 10))
            }
        }
    }

    /// Stand-in thumbnails: frame-shaped tiles with a little light variation.
    private func drawFilmstrip(_ context: inout GraphicsContext, rect: CGRect, clip: Clip) {
        let tile = trackHeight * 16 / 9
        var x = rect.minX
        var i = 0
        while x < rect.maxX {
            let shade = 0.04 + 0.05 * Demo.level(source: clip.source, frame: clip.srcIn + i * 97)
            context.fill(Path(CGRect(x: x, y: rect.minY, width: tile - 1, height: rect.height)), with: .color(.white.opacity(shade)))
            context.fill(Path(CGRect(x: x + tile - 1, y: rect.minY, width: 1, height: rect.height)), with: .color(.black.opacity(0.25)))
            x += tile
            i += 1
        }
    }

    /// Waveform over the lower third.
    private func drawWaveform(_ context: inout GraphicsContext, rect: CGRect, clip: Clip, scale: CGFloat) {
        let band = rect.height / 3
        let mid = rect.maxY - band / 2
        context.fill(Path(CGRect(x: rect.minX, y: rect.maxY - band, width: rect.width, height: band)), with: .color(.black.opacity(0.28)))
        let opacity = clip.isMuted ? 0.3 : 0.75
        var x = rect.minX + 1
        while x < rect.maxX {
            let frame = clip.srcIn + Int((x - rect.minX) / scale)
            let height = max(1, band * 0.9 * Demo.level(source: clip.source, frame: frame))
            context.fill(Path(CGRect(x: x, y: mid - height / 2, width: 1.5, height: height)), with: .color(.white.opacity(opacity)))
            x += 3
        }
    }

    private func drawPlayhead(_ context: inout GraphicsContext, scale: CGFloat) {
        let x = CGFloat(store.playhead) * scale
        let bottom = rulerHeight + markerHeight + trackHeight + 4
        context.fill(Path(CGRect(x: x - 0.5, y: 4, width: 1, height: bottom - 4)), with: .color(Ink.playhead))
        context.fill(Path(ellipseIn: CGRect(x: x - 4.5, y: rulerHeight - 9, width: 9, height: 9)), with: .color(Ink.playhead))
    }
}
