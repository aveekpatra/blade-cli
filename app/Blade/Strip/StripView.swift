import SwiftUI

/// The timeline: a notes lane, the clips, the waveform, one Canvas so a redraw
/// is one pass however many clips there are. See docs/spec/09-app.md.
struct StripView: View {
    static let height: CGFloat = 98

    @Environment(ProjectStore.self) private var store
    @State private var zoomAtPinch: Double?

    // Lanes, top to bottom, inside the strip's 4 pt padding.
    private let notesTop: CGFloat = 4
    private let notesHeight: CGFloat = 14
    private let clipsTop: CGFloat = 20
    private let clipsHeight: CGFloat = 50
    private let waveTop: CGFloat = 73
    private let waveHeight: CGFloat = 21

    var body: some View {
        GeometryReader { geo in
            let layout = Layout(width: geo.size.width, store: store)
            SwiftUI.TimelineView(.animation(minimumInterval: 1 / 60, paused: store.cutFlash == nil)) { context in
                Canvas { gc, size in draw(&gc, size: size, layout: layout, now: context.date) }
            }
            .background(Theme.strip, in: Theme.panel)
            .contentShape(Rectangle())
            .gesture(scrub(layout))
            .simultaneousGesture(pinch)
            .onContinuousHover { phase in hover(phase, layout: layout) }
            .overlay(alignment: .topLeading) { card(layout: layout, width: geo.size.width) }
        }
    }

    // MARK: Note card, above the strip, pointing at its place

    /// The card sits on a zero-height row at the strip's top edge, so it grows
    /// upward over the picture and never changes the strip's layout.
    private func card(layout: Layout, width: CGFloat) -> some View {
        Color.clear.frame(width: width, height: 0)
            .overlay(alignment: .bottomLeading) {
                if let (anchor, view) = cardContent(layout: layout) {
                    let x = min(max(anchor, 12), width - 12)
                    let left = min(max(x - NoteCard.width / 2, 0), width - NoteCard.width)
                    ZStack(alignment: .bottomLeading) {
                        view.padding(.bottom, 7)
                        Caret().fill(Theme.card)
                            .frame(width: 14, height: 7.5)
                            .offset(x: x - left - 7)
                    }
                    .offset(x: left, y: -3)
                }
            }
    }

    private func cardContent(layout: Layout) -> (CGFloat, NoteCard)? {
        let fps = store.fps
        switch store.composer {
        case .note:
            let range = store.selection ?? store.playhead..<(store.playhead + 1)
            let place = range.count > 1 ? "\(fps.clock(range.lowerBound))..\(fps.clock(range.upperBound))" : fps.clock(range.lowerBound)
            let mid = (layout.x(range.lowerBound) + layout.x(range.upperBound)) / 2
            return (mid, NoteCard(note: nil, composer: .note, place: place))
        case .reply(let id):
            guard let note = store.project.markers.first(where: { $0.id == id }) else { return nil }
            return (anchor(of: note, layout), NoteCard(note: note, composer: .reply(id), place: place(of: note)))
        case .handoff:
            return (layout.x(store.playhead), NoteCard(note: nil, composer: .handoff, place: ""))
        case nil:
            guard let note = store.shownNote else { return nil }
            return (anchor(of: note, layout), NoteCard(note: note, composer: nil, place: place(of: note)))
        }
    }

    private func anchor(of note: Marker, _ layout: Layout) -> CGFloat {
        guard let span = store.project.span(of: note) else { return layout.x(store.playhead) }
        return span.count > 1 ? (layout.x(span.lowerBound) + layout.x(span.upperBound)) / 2 : layout.x(span.lowerBound)
    }

    private func place(of note: Marker) -> String {
        let fps = store.fps
        guard let span = store.project.span(of: note) else { return "cut" }
        return span.count > 1 ? "\(fps.clock(span.lowerBound))..\(fps.clock(span.upperBound))" : fps.clock(span.lowerBound)
    }

    // MARK: Pointer

    private func scrub(_ layout: Layout) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                store.rate = 0
                if value.startLocation.y < clipsTop, let note = note(near: value.location.x, layout) {
                    store.seek(store.project.span(of: note)?.lowerBound ?? store.playhead)
                } else {
                    store.seek(layout.frame(at: value.location.x))
                }
            }
            .onEnded { value in
                let isClick = abs(value.translation.width) < 3
                let inClips = value.location.y >= clipsTop && value.location.y < waveTop + waveHeight
                if isClick, inClips {
                    store.selectedClip = store.project.clip(at: layout.frame(at: value.location.x))?.clip.id
                }
                // A click on empty space in the notes lane is M at that time.
                if isClick, value.startLocation.y < clipsTop, note(near: value.location.x, layout) == nil,
                   !store.project.timeline.isEmpty {
                    store.rate = 0
                    store.seek(layout.frame(at: value.location.x))
                    store.composer = .note
                }
            }
    }

    private var pinch: some Gesture {
        MagnifyGesture()
            .onChanged { value in
                let base = zoomAtPinch ?? store.zoom
                zoomAtPinch = base
                store.zoom = min(max(base * value.magnification, 1), 200)
            }
            .onEnded { _ in zoomAtPinch = nil }
    }

    private func hover(_ phase: HoverPhase, layout: Layout) {
        switch phase {
        case .active(let point):
            store.hoverFrame = layout.frame(at: point.x)
            store.hoverNote = point.y < clipsTop ? note(near: point.x, layout)?.id : nil
            store.hoverInNotes = point.y < clipsTop
        case .ended:
            store.hoverFrame = nil
            store.hoverNote = nil
            store.hoverInNotes = false
        }
    }

    private func note(near x: CGFloat, _ layout: Layout) -> Marker? {
        store.project.markers.first { note in
            guard let span = store.project.span(of: note) else { return false }
            return x >= layout.x(span.lowerBound) - 6 && x <= layout.x(span.upperBound) + 6
        }
    }

    // MARK: Drawing

    private func draw(_ gc: inout GraphicsContext, size: CGSize, layout: Layout, now: Date) {
        let project = store.project
        let bottom = waveTop + waveHeight

        for (start, clip) in project.placed {
            let x0 = layout.x(start), x1 = layout.x(start + clip.length)
            guard x1 >= 0, x0 <= size.width else { continue }
            // 2 pt between clips, so every cut shows.
            let body = CGRect(x: x0 + 1, y: clipsTop, width: max(x1 - x0 - 2, 1), height: clipsHeight)
            let shape = Path(roundedRect: body, cornerRadius: Theme.clipRadius, style: .continuous)
            let offline = project.source(clip.source)?.isOffline ?? false

            gc.drawLayer { layer in
                layer.clip(to: shape)
                layer.fill(shape, with: .color(offline ? .red.opacity(0.35) : Demo.tint(for: clip.source)))
                if let strip = project.filmstrips?[clip.source] {
                    drawThumbnails(&layer, strip: strip, body: body, clip: clip, x0: x0, layout: layout, fps: project.fps)
                } else if store.mode == .demo {
                    drawStandIn(&layer, body: body, clip: clip, x0: x0, layout: layout)
                }
            }
            if store.selectedClip == clip.id {
                gc.stroke(Path(roundedRect: body.insetBy(dx: 0.75, dy: 0.75), cornerRadius: Theme.clipRadius - 0.75, style: .continuous),
                          with: .color(.white.opacity(0.9)), lineWidth: 1.5)
            }

            let wave = CGRect(x: body.minX, y: waveTop, width: body.width, height: waveHeight)
            gc.fill(Path(roundedRect: wave, cornerRadius: 3, style: .continuous), with: .color(.white.opacity(0.035)))
            // Real waveforms arrive with peaks in M2; the demo draws a stand-in.
            if store.mode == .demo {
                var bars = Path()
                var x = max(wave.minX + 1, 0)
                while x < min(wave.maxX - 1, size.width) {
                    let frame = clip.srcIn + Int((x - x0) / layout.scale)
                    let height = max(1, (wave.height - 4) * Demo.level(source: clip.source, frame: frame))
                    bars.addRect(CGRect(x: x, y: wave.midY - height / 2, width: 1, height: height))
                    x += 2
                }
                gc.fill(bars, with: .color(.white.opacity(clip.isMuted ? 0.13 : 0.5)))
            }
        }

        // Selection from I to O.
        if let selection = store.selection {
            let rect = CGRect(x: layout.x(selection.lowerBound), y: clipsTop,
                              width: layout.x(selection.upperBound) - layout.x(selection.lowerBound), height: bottom - clipsTop)
            gc.fill(Path(rect), with: .color(.white.opacity(0.10)))
            for edge in [rect.minX, rect.maxX] {
                gc.fill(Path(CGRect(x: edge - 0.5, y: rect.minY, width: 1, height: rect.height)), with: .color(.white.opacity(0.7)))
            }
        } else if let start = store.inPoint {
            gc.fill(Path(CGRect(x: layout.x(start) - 0.5, y: clipsTop, width: 1, height: bottom - clipsTop)), with: .color(.white.opacity(0.7)))
        }

        // Notes lane.
        let mid = notesTop + notesHeight / 2
        let shown = store.shownNote?.id
        for note in project.markers {
            guard let span = project.span(of: note) else { continue }
            let color = Ink.of(note)
            let x0 = layout.x(span.lowerBound)
            if span.count > 1 {
                let width = max(layout.x(span.upperBound) - x0, 6)
                gc.fill(Path(roundedRect: CGRect(x: x0, y: mid - 2, width: width, height: 4), cornerRadius: 2), with: .color(color))
                if note.id == shown {
                    gc.fill(Path(CGRect(x: x0, y: clipsTop, width: width, height: bottom - clipsTop)), with: .color(color.opacity(0.10)))
                }
            } else {
                let d: CGFloat = note.id == shown ? 8 : 6
                gc.fill(Path(ellipseIn: CGRect(x: x0 - d / 2, y: mid - d / 2, width: d, height: d)), with: .color(color))
            }
        }

        // An agent's new cut points fade out over 2 s, ease-out.
        if let flash = store.cutFlash {
            let t = min(max(now.timeIntervalSince(flash.start) / 2, 0), 1)
            let opacity = (1 - t) * (1 - t)
            for frame in flash.frames {
                gc.fill(Path(CGRect(x: layout.x(frame) - 1, y: clipsTop - 2, width: 2, height: bottom - clipsTop + 4)),
                        with: .color(Ink.agent.opacity(opacity)))
            }
        }

        // With no notes yet, say what the lane is for.
        if project.markers.isEmpty, store.hoverFrame == nil, !project.timeline.isEmpty {
            let hint = Text("Notes for the agent: press M or click here").font(.system(size: 10)).foregroundStyle(Theme.tertiary)
            gc.draw(hint, at: CGPoint(x: 10, y: mid), anchor: .leading)
        }

        // Pointer position, its time, and a ghost note where M or a click would put one.
        if let hover = store.hoverFrame, store.hoverNote == nil, !project.timeline.isEmpty {
            let x = layout.x(hover)
            gc.fill(Path(CGRect(x: x - 0.5, y: clipsTop, width: 1, height: bottom - clipsTop)), with: .color(.white.opacity(0.25)))
            let d: CGFloat = 6
            let ghost = Path(ellipseIn: CGRect(x: x - d / 2, y: mid - d / 2, width: d, height: d))
            if store.hoverInNotes {
                gc.fill(ghost, with: .color(Ink.you.opacity(0.55)))
            } else {
                gc.stroke(ghost, with: .color(Ink.you.opacity(0.5)), lineWidth: 1)
            }
            let hint = store.hoverInNotes ? "Click to add a note  (M)" : "Press M to add a note here"
            let label = Text(store.fps.clock(hover)).font(.mono(10)).foregroundStyle(Theme.tertiary)
                + Text("   \(hint)").font(.system(size: 10)).foregroundStyle(Ink.you.opacity(store.hoverInNotes ? 0.85 : 0.55))
            // The label sits on the strip's color so notes under it never garble it.
            let resolved = gc.resolve(label)
            let measured = resolved.measure(in: CGSize(width: size.width, height: notesHeight + 4))
            let flip = x > size.width - measured.width - 24
            let left = flip ? x - 8 - measured.width : x + 8
            let back = CGRect(x: left - 4, y: mid - measured.height / 2 - 1, width: measured.width + 8, height: measured.height + 2)
            gc.fill(Path(roundedRect: back, cornerRadius: 4, style: .continuous), with: .color(Theme.strip))
            gc.draw(resolved, at: CGPoint(x: left, y: mid), anchor: .leading)
        }

        // Playhead through all three lanes.
        let head = layout.x(store.playhead)
        gc.fill(Path(roundedRect: CGRect(x: head - 0.75, y: notesTop, width: 1.5, height: bottom - notesTop), cornerRadius: 0.75),
                with: .color(Ink.playhead))
    }
}

extension StripView {
    /// The engine's thumbnails, one per tile width, each from the source time under it.
    fileprivate func drawThumbnails(_ gc: inout GraphicsContext, strip: FilmstripInfo, body: CGRect, clip: Clip,
                                    x0: CGFloat, layout: Layout, fps: Fps) {
        let tile = body.height * CGFloat(strip.tileWidth) / CGFloat(max(strip.tileHeight, 1))
        var x = body.minX
        while x < body.maxX {
            let frame = clip.srcIn + Int((x - x0) / layout.scale)
            let seconds = Double(frame) * Double(fps.den) / Double(fps.num)
            if let image = FilmstripCache.shared.tile(strip, seconds: seconds) {
                gc.draw(Image(decorative: image, scale: 1), in: CGRect(x: x, y: body.minY, width: tile, height: body.height))
            }
            x += tile
        }
    }

    /// Stand-in filmstrip for the demo: frame-shaped tiles with a little variation.
    fileprivate func drawStandIn(_ gc: inout GraphicsContext, body: CGRect, clip: Clip, x0: CGFloat, layout: Layout) {
        let tile = body.height * 16 / 9
        var x = x0 + 1 - layout.offset.truncatingRemainder(dividingBy: tile)
        var i = 0
        while x < body.maxX {
            let shade = Demo.level(source: clip.source, frame: clip.srcIn + i * 131)
            gc.fill(Path(CGRect(x: x, y: body.minY, width: tile, height: body.height)),
                    with: .color(.white.opacity(0.02 + 0.06 * shade)))
            gc.fill(Path(CGRect(x: x + tile - 0.5, y: body.minY, width: 0.5, height: body.height)),
                    with: .color(.black.opacity(0.3)))
            x += tile
            i += 1
        }
    }
}

/// Frame to x and back, with zoom. At zoom 1 the whole project fits; zoomed
/// in, the view scrolls to keep the playhead in the middle.
private struct Layout {
    let left: CGFloat
    let scale: CGFloat
    let offset: CGFloat

    @MainActor
    init(width: CGFloat, store: ProjectStore) {
        let pad: CGFloat = 4
        let inner = max(width - pad * 2, 1)
        let content = inner * store.zoom
        left = pad
        scale = content / CGFloat(max(store.project.length, 1))
        let head = CGFloat(store.playhead) * scale
        offset = store.zoom <= 1 ? 0 : min(max(head - inner / 2, 0), content - inner)
    }

    func x(_ frame: Int) -> CGFloat { left + CGFloat(frame) * scale - offset }
    func frame(at x: CGFloat) -> Int { Int(((x - left + offset) / scale).rounded(.down)) }
}

private struct Caret: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: CGPoint(x: rect.minX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.midX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}
