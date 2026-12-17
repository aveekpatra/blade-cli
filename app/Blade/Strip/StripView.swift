import SwiftUI
import QuartzCore

/// The timeline: a notes lane, the clips, the waveform, and the voice lines
/// when there are any. Two Canvases: one
/// for the clips and notes, which redraws only when the project, zoom, width
/// or selection change, and a light one on top for the playhead, the pointer
/// and the agent's cut flash, which redraws every frame. See docs/spec/09-app.md.
struct StripView: View {
    /// Taller by a row per lane of voice lines.
    static func height(voiceRows: Int) -> CGFloat { Lane.end(voiceRows: voiceRows) + Theme.stripPadding }

    @Environment(ProjectStore.self) private var store
    @State private var zoomAtPinch: Double?
    /// A drag is under way; `grab` was worked out when it began.
    @State private var dragging = false
    @State private var grab: Grab?

    /// A clip edge under the pointer when a drag began in the clips lane.
    private struct Grab {
        var clip: Clip
        var atStart: Bool
        /// Timeline frame of the edge when the drag began.
        var edge: Int
        /// The source's length, which the end may not pass.
        var sourceFrames: Int
        var scale: CGFloat
    }

    var body: some View {
        GeometryReader { geo in
            let width = geo.size.width
            ZStack(alignment: .topLeading) {
                StripContent(width: width)
                StripMarks(width: width)
            }
            .background(Theme.strip, in: Theme.panel)
            .contentShape(Rectangle())
            .gesture(scrub(width))
            .simultaneousGesture(pinch)
            .onContinuousHover { phase in hover(phase, width: width) }
            .overlay(alignment: .topLeading) { NoteCardSpot(width: width) }
        }
        .frame(height: Self.height(voiceRows: store.index.voiceRows))
    }

    // MARK: Pointer. Layout is worked out when the event comes, so the body
    // never reads the playhead.

    private func scrub(_ width: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                let layout = Layout(width: width, store: store)
                store.rate = 0
                if !dragging {
                    dragging = true
                    grab = edge(near: value.startLocation, layout)
                }
                // From a clip's edge the drag trims, and the edge follows the
                // pointer. Until it moves 3 pt it may still be a click.
                if let grab {
                    if abs(value.translation.width) >= 3 {
                        store.trimEdge = grab.edge + trimDelta(grab, value.translation.width).timeline
                    }
                    return
                }
                if value.startLocation.y < Lane.clipsTop, let hit = note(near: value.location.x, layout) {
                    store.seek(hit.span.lowerBound)
                } else {
                    store.seek(layout.frame(at: value.location.x))
                }
            }
            .onEnded { value in
                let layout = Layout(width: width, store: store)
                let isClick = abs(value.translation.width) < 3
                let inClips = value.location.y >= Lane.clipsTop && value.location.y < Lane.bottom
                let grabbed = grab
                dragging = false
                grab = nil
                store.trimEdge = nil
                if let grabbed {
                    if !isClick {
                        store.trim(grabbed.clip.id, start: grabbed.atStart, by: trimDelta(grabbed, value.translation.width).source)
                        return
                    }
                    // A click on an edge seeks like anywhere else.
                    store.seek(layout.frame(at: value.location.x))
                }
                if isClick, inClips {
                    store.selectedClip = store.index.clip(at: layout.frame(at: value.location.x))?.clip.id
                }
                // A click on empty space in the notes lane is M at that time.
                if isClick, value.startLocation.y < Lane.clipsTop, note(near: value.location.x, layout) == nil,
                   !store.project.timeline.isEmpty {
                    store.rate = 0
                    store.seek(layout.frame(at: value.location.x))
                    store.composer = .note
                }
            }
    }

    /// The edge of a clip within 5 pt of a point in the clips lane. Clips
    /// too narrow to hold an edge are scrubbed over instead, and nothing is
    /// grabbed while an agent holds the timeline.
    private func edge(near point: CGPoint, _ layout: Layout) -> Grab? {
        guard store.name != nil, !store.agentHolds,
              point.y >= Lane.clipsTop, point.y < Lane.clipsTop + Lane.clipsHeight,
              let (start, clip) = store.index.clip(at: layout.frame(at: point.x)) else { return nil }
        let x0 = layout.x(start), x1 = layout.x(start + clip.length)
        guard x1 - x0 >= 16 else { return nil }
        let frames = store.project.source(clip.source)?.frames ?? clip.srcOut
        if point.x - x0 <= 5 {
            return Grab(clip: clip, atStart: true, edge: start, sourceFrames: frames, scale: layout.scale)
        }
        if x1 - point.x <= 5 {
            return Grab(clip: clip, atStart: false, edge: start + clip.length, sourceFrames: frames, scale: layout.scale)
        }
        return nil
    }

    /// A drag of `dx` points on an edge: where the edge moves on the timeline,
    /// and the same distance in source frames for `trim`, by the clip's speed.
    /// The clip keeps at least one frame and stays inside its source.
    private func trimDelta(_ grab: Grab, _ dx: CGFloat) -> (timeline: Int, source: Int) {
        let clip = grab.clip
        var source = clip.sourceFrames(forTimeline: Int((dx / grab.scale).rounded()))
        source = grab.atStart
            ? min(max(source, -clip.srcIn), clip.sourceLength - 1)
            : min(max(source, 1 - clip.sourceLength), grab.sourceFrames - clip.srcOut)
        return (Int((Double(source) / clip.speed).rounded()), source)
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

    private func hover(_ phase: HoverPhase, width: CGFloat) {
        switch phase {
        case .active(let point):
            let layout = Layout(width: width, store: store)
            let frame = layout.frame(at: point.x)
            let inNotes = point.y < Lane.clipsTop
            let note = inNotes ? note(near: point.x, layout)?.note.id : nil
            if store.hoverFrame != frame { store.hoverFrame = frame }
            if store.hoverNote != note { store.hoverNote = note }
            if store.hoverInNotes != inNotes { store.hoverInNotes = inNotes }
        case .ended:
            store.hoverFrame = nil
            store.hoverNote = nil
            store.hoverInNotes = false
        }
    }

    /// The first note within 6 pt of x, with its span.
    private func note(near x: CGFloat, _ layout: Layout) -> (note: Marker, span: Range<Int>)? {
        for (note, span) in zip(store.project.markers, store.index.spans) {
            guard let span else { continue }
            if x >= layout.x(span.lowerBound) - 6 && x <= layout.x(span.upperBound) + 6 { return (note, span) }
        }
        return nil
    }
}

/// Lanes, top to bottom, inside the strip's 4 pt padding.
private enum Lane {
    static let notesTop: CGFloat = 4
    static let notesHeight: CGFloat = 14
    static let notesMid = notesTop + notesHeight / 2
    static let clipsTop: CGFloat = 20
    static let clipsHeight: CGFloat = 50
    static let waveTop: CGFloat = 73
    static let waveHeight: CGFloat = 21
    static let bottom = waveTop + waveHeight
    static let voiceTop = bottom + 3
    static let voiceHeight: CGFloat = 14
    static let voiceGap: CGFloat = 2

    /// Where the lanes end: under the waveform, or under the voice rows.
    static func end(voiceRows: Int) -> CGFloat {
        guard voiceRows > 0 else { return bottom }
        return voiceTop + CGFloat(voiceRows) * voiceHeight + CGFloat(voiceRows - 1) * voiceGap
    }
}

// MARK: Clips and notes

/// Reads what changes every frame (the note under the playhead, the pointer)
/// and hands the clip layer only what it draws, so the layer skips its body
/// while those stay the same.
private struct StripContent: View {
    @Environment(ProjectStore.self) private var store
    let width: CGFloat

    var body: some View {
        let project = store.project
        // With no notes yet, the lane says what it is for, except under the pointer.
        let hint = project.markers.isEmpty && store.hoverFrame == nil && !project.timeline.isEmpty
        StripClips(width: width, shown: store.shownNote?.id, hint: hint).equatable()
    }
}

private struct StripClips: View, Equatable {
    @Environment(ProjectStore.self) private var store
    let width: CGFloat
    let shown: String?
    let hint: Bool

    static func == (a: Self, b: Self) -> Bool {
        a.width == b.width && a.shown == b.shown && a.hint == b.hint
    }

    var body: some View {
        // Everything the drawing needs is read here, so the view redraws
        // exactly when one of these changes, and never for the playhead
        // unless zoomed in.
        let drawing = Drawing(
            layout: Layout(width: width, store: store),
            project: store.project,
            index: store.index,
            selectedClip: store.selectedClip,
            selection: store.selection,
            inPoint: store.inPoint,
            demo: store.mode == .demo,
            shown: shown,
            hint: hint,
            thumbnails: FilmstripCache.shared.ready
        )
        Canvas { gc, size in
            let start = DrawTiming.start()
            drawing.draw(&gc, size: size)
            DrawTiming.log("clips", since: start)
        }
    }

    @MainActor
    struct Drawing {
        let layout: Layout
        let project: ProjectState
        let index: TimelineIndex
        let selectedClip: String?
        let selection: Range<Int>?
        let inPoint: Int?
        let demo: Bool
        let shown: String?
        let hint: Bool
        /// Bumped when a filmstrip sprite finishes decoding.
        let thumbnails: Int

        func draw(_ gc: inout GraphicsContext, size: CGSize) {
            let clipsTop = Lane.clipsTop, bottom = Lane.bottom

            // Only the clips on screen: binary search for the first one.
            var i = index.firstClip(endingAfter: layout.frame(at: 0) - 1)
            while i < index.count {
                let (start, clip) = index.placed(i)
                i += 1
                let x0 = layout.x(start), x1 = layout.x(start + clip.length)
                if x0 > size.width { break }
                guard x1 >= 0 else { continue }
                // 2 pt between clips, so every cut shows.
                let body = CGRect(x: x0 + 1, y: clipsTop, width: max(x1 - x0 - 2, 1), height: Lane.clipsHeight)
                let shape = Path(roundedRect: body, cornerRadius: Theme.clipRadius, style: .continuous)
                let tint: Color = index.isOffline(clip.source) ? .red.opacity(0.35) : Demo.tint(for: clip.source)

                if x1 - x0 < 4 {
                    // Too narrow for thumbnails to show: the plain color, without a layer.
                    gc.fill(shape, with: .color(tint))
                } else {
                    gc.drawLayer { layer in
                        layer.clip(to: shape)
                        layer.fill(shape, with: .color(tint))
                        if let strip = project.filmstrips?[clip.source] {
                            drawThumbnails(&layer, strip: strip, body: body, clip: clip, x0: x0)
                        } else if demo {
                            drawStandIn(&layer, body: body, clip: clip, x0: x0)
                        }
                    }
                    if clip.isSped { drawSpeed(&gc, body: body, clip: clip, width: size.width) }
                }
                if selectedClip == clip.id {
                    gc.stroke(Path(roundedRect: body.insetBy(dx: 0.75, dy: 0.75), cornerRadius: Theme.clipRadius - 0.75, style: .continuous),
                              with: .color(.white.opacity(0.9)), lineWidth: 1.5)
                }

                let wave = CGRect(x: body.minX, y: Lane.waveTop, width: body.width, height: Lane.waveHeight)
                gc.fill(Path(roundedRect: wave, cornerRadius: 3, style: .continuous), with: .color(.white.opacity(0.035)))
                // Real waveforms arrive with peaks in M2; the demo draws a stand-in.
                if demo {
                    var bars = Path()
                    var x = max(wave.minX + 1, 0)
                    while x < min(wave.maxX - 1, size.width) {
                        let frame = clip.sourceFrame(atOffset: Int((x - x0) / layout.scale))
                        let height = max(1, (wave.height - 4) * Demo.level(source: clip.source, frame: frame))
                        bars.addRect(CGRect(x: x, y: wave.midY - height / 2, width: 1, height: height))
                        x += 2
                    }
                    gc.fill(bars, with: .color(.white.opacity(clip.isMuted ? 0.13 : 0.5)))
                }
            }

            if !index.voices.isEmpty { drawVoices(&gc, width: size.width) }
            if index.hasZoomRow { drawZooms(&gc, width: size.width) }
            if index.hasSubtitleRow { drawSubtitles(&gc, width: size.width) }
            if !index.transitions.isEmpty { drawTransitions(&gc, width: size.width) }

            // Selection from I to O, over the voice lines too.
            let end = Lane.end(voiceRows: index.voiceRows)
            if let selection {
                let rect = CGRect(x: layout.x(selection.lowerBound), y: clipsTop,
                                  width: layout.x(selection.upperBound) - layout.x(selection.lowerBound), height: end - clipsTop)
                gc.fill(Path(rect), with: .color(.white.opacity(0.10)))
                for edge in [rect.minX, rect.maxX] {
                    gc.fill(Path(CGRect(x: edge - 0.5, y: rect.minY, width: 1, height: rect.height)), with: .color(.white.opacity(0.7)))
                }
            } else if let start = inPoint {
                gc.fill(Path(CGRect(x: layout.x(start) - 0.5, y: clipsTop, width: 1, height: end - clipsTop)), with: .color(.white.opacity(0.7)))
            }

            // Notes lane, from the spans worked out with the state.
            let mid = Lane.notesMid
            for (note, span) in zip(project.markers, index.spans) {
                guard let span else { continue }
                let x0 = layout.x(span.lowerBound)
                if x0 > size.width + 8 || layout.x(span.upperBound) < -8 { continue }
                let color = Ink.of(note)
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

            if hint {
                let text = Text("Notes for the agent: press M or click here").font(.system(size: 10)).foregroundStyle(Theme.tertiary)
                gc.draw(text, at: CGPoint(x: 10, y: mid), anchor: .leading)
            }
        }

        /// The engine's thumbnails, one per tile width, each from the source time under it.
        /// Until the sprite is decoded the clip keeps its plain color.
        private func drawThumbnails(_ gc: inout GraphicsContext, strip: FilmstripInfo, body: CGRect, clip: Clip, x0: CGFloat) {
            let tile = body.height * CGFloat(strip.tileWidth) / CGFloat(max(strip.tileHeight, 1))
            let fps = project.fps
            var x = body.minX
            while x < body.maxX {
                // Timeline offset under the tile, then the source frame it shows.
                let frame = clip.sourceFrame(atOffset: Int((x - x0) / layout.scale))
                let seconds = Double(frame) * Double(fps.den) / Double(fps.num)
                if let image = FilmstripCache.shared.tile(strip, seconds: seconds) {
                    gc.draw(Image(decorative: image, scale: 1), in: CGRect(x: x, y: body.minY, width: tile, height: body.height))
                }
                x += tile
            }
        }

        /// One rounded bar per voice line in its lane's row, 2 pt apart like
        /// clips, with the file's name where it fits, its level as a thin
        /// line, and a faint mark where a looping line starts over. Lines are
        /// sorted by start, so drawing stops at the first one past the right edge.
        private func drawVoices(_ gc: inout GraphicsContext, width: CGFloat) {
            for line in index.voices {
                let x0 = layout.x(line.span.lowerBound), x1 = layout.x(line.span.upperBound)
                if x0 > width { break }
                guard x1 >= 0 else { continue }
                let y = Lane.voiceTop + CGFloat(line.row) * (Lane.voiceHeight + Lane.voiceGap)
                let bar = CGRect(x: x0 + 1, y: y, width: max(x1 - x0 - 2, 2), height: Lane.voiceHeight)
                gc.fill(Path(roundedRect: bar, cornerRadius: 3, style: .continuous), with: .color(Ink.voice))
                if line.voice.loops { drawRepeats(&gc, line, bar: bar, width: width) }
                // The name sits in the part of the bar on screen. 10 pt text is
                // about 5.5 pt a character; skip bars too short for a few.
                let left = max(bar.minX, 0) + 5, right = min(bar.maxX, width) - 4
                let name = right - left >= 20
                    ? drawName(&gc, line.name, in: CGRect(x: left, y: bar.minY, width: right - left, height: bar.height)) : nil
                if !line.level.isEmpty { drawLevel(&gc, line.level, bar: bar, width: width, around: name) }
            }
        }

        /// One bar per zoom in the row under the waveform, with its scale.
        private func drawZooms(_ gc: inout GraphicsContext, width: CGFloat) {
            for zoom in index.zooms {
                let x0 = layout.x(zoom.start), x1 = layout.x(zoom.end)
                if x0 > width { break }
                guard x1 >= 0 else { continue }
                let bar = CGRect(x: x0 + 1, y: Lane.voiceTop, width: max(x1 - x0 - 2, 2), height: Lane.voiceHeight)
                gc.fill(Path(roundedRect: bar, cornerRadius: 3, style: .continuous), with: .color(Ink.zoom))
                let left = max(bar.minX, 0) + 5, right = min(bar.maxX, width) - 4
                if right - left >= 24 {
                    var text = String(format: "%.2f", zoom.scale)
                    while text.hasSuffix("0") { text.removeLast() }
                    if text.hasSuffix(".") { text.removeLast() }
                    _ = drawName(&gc, "Zoom \(text)x", in: CGRect(x: left, y: bar.minY, width: right - left, height: bar.height))
                }
            }
        }

        /// One bar per subtitle cue in its row, with its words.
        private func drawSubtitles(_ gc: inout GraphicsContext, width: CGFloat) {
            let y = Lane.voiceTop + CGFloat(index.subtitleRow) * (Lane.voiceHeight + Lane.voiceGap)
            for cue in index.subtitles {
                let x0 = layout.x(cue.start), x1 = layout.x(cue.end)
                if x0 > width { break }
                guard x1 >= 0 else { continue }
                let bar = CGRect(x: x0 + 1, y: y, width: max(x1 - x0 - 2, 2), height: Lane.voiceHeight)
                gc.fill(Path(roundedRect: bar, cornerRadius: 3, style: .continuous), with: .color(Ink.subtitle))
                let left = max(bar.minX, 0) + 5, right = min(bar.maxX, width) - 4
                if right - left >= 24 {
                    _ = drawName(&gc, cue.text, in: CGRect(x: left, y: bar.minY, width: right - left, height: bar.height))
                }
            }
        }

        /// A small diamond on the top edge of the clips at each cut with a
        /// transition, inside the strip at the start and the end.
        private func drawTransitions(_ gc: inout GraphicsContext, width: CGFloat) {
            let d: CGFloat = 4
            for (frame, _) in index.transitions {
                var x = layout.x(frame)
                if frame == 0 { x += d + 1 } else if frame == index.length { x -= d + 1 }
                guard x > -d, x < width + d else { continue }
                let y = Lane.clipsTop + 1
                var diamond = Path()
                diamond.move(to: CGPoint(x: x, y: y - d))
                diamond.addLine(to: CGPoint(x: x + d, y: y))
                diamond.addLine(to: CGPoint(x: x, y: y + d))
                diamond.addLine(to: CGPoint(x: x - d, y: y))
                diamond.closeSubpath()
                gc.fill(diamond, with: .color(Ink.transition))
            }
        }

        /// The gain as a line across the bar, on a dB scale so the volume,
        /// the fades and the ducks all show: the top is 0 dB, the bottom -40 dB
        /// and silence. Only the points on screen, and one either side.
        private func drawLevel(_ gc: inout GraphicsContext, _ level: [LevelPoint], bar: CGRect, width: CGFloat, around name: CGRect?) {
            let top = bar.minY + 2, rise = bar.height - 4
            var path = Path()
            for (i, point) in level.enumerated() {
                if i + 1 < level.count, layout.x(level[i + 1].frame) < 0 { continue }
                let db = point.gain > 0 ? 20 * log10(point.gain) : -.infinity
                let x = min(max(layout.x(point.frame), bar.minX), bar.maxX)
                let p = CGPoint(x: x, y: top + rise * (1 - CGFloat(min(max((db + 40) / 40, 0), 1))))
                if path.isEmpty { path.move(to: p) } else { path.addLine(to: p) }
                if x > width { break }
            }
            // It stops short of the name, so the name stays readable.
            guard let name else { return gc.stroke(path, with: .color(Ink.level), lineWidth: 1) }
            gc.drawLayer { layer in
                layer.clip(to: Path(name.insetBy(dx: -3, dy: -2)), options: .inverse)
                layer.stroke(path, with: .color(Ink.level), lineWidth: 1)
            }
        }

        /// A short mark at each place a looping line starts over, when they
        /// are far enough apart to tell.
        private func drawRepeats(_ gc: inout GraphicsContext, _ line: TimelineIndex.PlacedVoice, bar: CGRect, width: CGFloat) {
            let every = line.voice.length, start = line.span.lowerBound
            guard every > 0, CGFloat(every) * layout.scale >= 4 else { return }
            var k = max(1, (layout.frame(at: 0) - start) / every)
            var marks = Path()
            while start + k * every < line.span.upperBound {
                let x = layout.x(start + k * every)
                if x > width { break }
                marks.addRect(CGRect(x: x - 0.5, y: bar.minY + 3, width: 1, height: bar.height - 6))
                k += 1
            }
            gc.fill(marks, with: .color(Ink.repeatMark))
        }

        /// A name on one line, cut short with "..." when it does not fit.
        /// Returns where it went, nil when not even a few letters fit.
        private func drawName(_ gc: inout GraphicsContext, _ name: String, in rect: CGRect) -> CGRect? {
            func resolved(_ text: String) -> GraphicsContext.ResolvedText {
                gc.resolve(Text(text).font(.system(size: 10)).foregroundStyle(Theme.secondary))
            }
            let unbounded = CGSize(width: .infinity, height: rect.height)
            var text = resolved(name)
            var measured = text.measure(in: unbounded).width
            if measured > rect.width {
                // Guess from the average width, then drop letters until it fits.
                var keep = Int(Double(name.count) * Double(rect.width / measured)) - 2
                repeat {
                    guard keep >= 2 else { return nil }
                    text = resolved(String(name.prefix(keep)) + "...")
                    measured = text.measure(in: unbounded).width
                    keep -= 1
                } while measured > rect.width
            }
            gc.draw(text, at: CGPoint(x: rect.minX, y: rect.midY), anchor: .leading)
            return CGRect(x: rect.minX, y: rect.minY, width: measured, height: rect.height)
        }

        /// `2x` or `0.5x` at the clip's bottom left, on a dark pill so it reads
        /// over any footage. Left out when the clip is too narrow for it.
        private func drawSpeed(_ gc: inout GraphicsContext, body: CGRect, clip: Clip, width: CGFloat) {
            let label = clip.speedLabel
            // SF Mono 10 is 6 pt a character; skips resolving text for clips that cannot fit it.
            let estimate = CGFloat(label.count) * 6 + 8
            let left = max(body.minX, 0) + 3
            let right = min(body.maxX, width) - 3
            guard right - left >= estimate else { return }
            let text = gc.resolve(Text(label).font(.mono(10, weight: .medium)).foregroundStyle(Theme.primary))
            let size = text.measure(in: CGSize(width: right - left, height: 20))
            let pill = CGRect(x: left, y: body.maxY - 3 - size.height - 2, width: size.width + 8, height: size.height + 2)
            guard pill.maxX <= right else { return }
            gc.fill(Path(roundedRect: pill, cornerRadius: 3, style: .continuous), with: .color(.black.opacity(0.55)))
            gc.draw(text, at: CGPoint(x: pill.minX + 4, y: pill.midY), anchor: .leading)
        }

        /// Stand-in filmstrip for the demo: frame-shaped tiles with a little variation.
        private func drawStandIn(_ gc: inout GraphicsContext, body: CGRect, clip: Clip, x0: CGFloat) {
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
}

// MARK: Playhead, pointer and cut flash, redrawn every frame

private struct StripMarks: View {
    @Environment(ProjectStore.self) private var store
    let width: CGFloat

    var body: some View {
        let marks = Marks(
            layout: Layout(width: width, store: store),
            playhead: store.playhead,
            hover: store.hoverNote == nil && !store.project.timeline.isEmpty ? store.hoverFrame : nil,
            hoverInNotes: store.hoverInNotes,
            flash: store.cutFlash,
            fps: store.fps,
            trimEdge: store.trimEdge,
            end: Lane.end(voiceRows: store.index.voiceRows)
        )
        SwiftUI.TimelineView(.animation(minimumInterval: 1 / 60, paused: marks.flash == nil)) { context in
            Canvas { gc, size in
                let start = DrawTiming.start()
                marks.draw(&gc, size: size, now: context.date)
                DrawTiming.log("marks", since: start)
            }
        }
        .allowsHitTesting(false)
    }

    struct Marks {
        let layout: Layout
        let playhead: Int
        let hover: Int?
        let hoverInNotes: Bool
        let flash: ProjectStore.CutFlash?
        let fps: Fps
        let trimEdge: Int?
        /// Bottom of the last lane: the waveform, or the voice lines.
        let end: CGFloat

        func draw(_ gc: inout GraphicsContext, size: CGSize, now: Date) {
            let clipsTop = Lane.clipsTop, bottom = Lane.bottom, mid = Lane.notesMid

            // An agent's new cut points fade out over 2 s, ease-out.
            if let flash {
                let t = min(max(now.timeIntervalSince(flash.start) / 2, 0), 1)
                let opacity = (1 - t) * (1 - t)
                for frame in flash.frames {
                    gc.fill(Path(CGRect(x: layout.x(frame) - 1, y: clipsTop - 2, width: 2, height: bottom - clipsTop + 4)),
                            with: .color(Ink.agent.opacity(opacity)))
                }
            }

            // Pointer position, its time, and a ghost note where M or a click would put one.
            if let hover {
                let x = layout.x(hover)
                gc.fill(Path(CGRect(x: x - 0.5, y: clipsTop, width: 1, height: end - clipsTop)), with: .color(.white.opacity(0.25)))
                let d: CGFloat = 6
                let ghost = Path(ellipseIn: CGRect(x: x - d / 2, y: mid - d / 2, width: d, height: d))
                if hoverInNotes {
                    gc.fill(ghost, with: .color(Ink.you.opacity(0.55)))
                } else {
                    gc.stroke(ghost, with: .color(Ink.you.opacity(0.5)), lineWidth: 1)
                }
                let hint = hoverInNotes ? "Click to add a note  (M)" : "Press M to add a note here"
                let label = Text(fps.clock(hover)).font(.mono(10)).foregroundStyle(Theme.tertiary)
                    + Text("   \(hint)").font(.system(size: 10)).foregroundStyle(Ink.you.opacity(hoverInNotes ? 0.85 : 0.55))
                // The label sits on the strip's color so notes under it never garble it.
                let resolved = gc.resolve(label)
                let measured = resolved.measure(in: CGSize(width: size.width, height: Lane.notesHeight + 4))
                let flip = x > size.width - measured.width - 24
                let left = flip ? x - 8 - measured.width : x + 8
                let back = CGRect(x: left - 4, y: mid - measured.height / 2 - 1, width: measured.width + 8, height: measured.height + 2)
                gc.fill(Path(roundedRect: back, cornerRadius: 4, style: .continuous), with: .color(Theme.strip))
                gc.draw(resolved, at: CGPoint(x: left, y: mid), anchor: .leading)
            }

            // The clip edge being dragged.
            if let trimEdge {
                gc.fill(Path(roundedRect: CGRect(x: layout.x(trimEdge) - 1, y: clipsTop - 2, width: 2, height: bottom - clipsTop + 4), cornerRadius: 1),
                        with: .color(.white.opacity(0.9)))
            }

            // Playhead through all the lanes.
            let head = layout.x(playhead)
            gc.fill(Path(roundedRect: CGRect(x: head - 0.75, y: Lane.notesTop, width: 1.5, height: end - Lane.notesTop), cornerRadius: 0.75),
                    with: .color(Ink.playhead))
        }
    }
}

// MARK: Note card, above the strip, pointing at its place

/// The card sits on a zero-height row at the strip's top edge, so it grows
/// upward over the picture and never changes the strip's layout. Its own
/// view, because it follows the playhead.
private struct NoteCardSpot: View {
    @Environment(ProjectStore.self) private var store
    let width: CGFloat

    var body: some View {
        Color.clear.frame(width: width, height: 0)
            .overlay(alignment: .bottomLeading) {
                if let (anchor, view) = cardContent(layout: Layout(width: width, store: store)) {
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
        guard let span = store.index.span(id: note.id) else { return layout.x(store.playhead) }
        return span.count > 1 ? (layout.x(span.lowerBound) + layout.x(span.upperBound)) / 2 : layout.x(span.lowerBound)
    }

    private func place(of note: Marker) -> String {
        let fps = store.fps
        guard let span = store.index.span(id: note.id) else { return "cut" }
        return span.count > 1 ? "\(fps.clock(span.lowerBound))..\(fps.clock(span.upperBound))" : fps.clock(span.lowerBound)
    }
}

/// Frame to x and back, with zoom. At zoom 1 the whole project fits; zoomed
/// in, the view scrolls to keep the playhead in the middle. Reads the
/// playhead only when zoomed in, so at fit the clip layer does not follow it.
private struct Layout {
    let left: CGFloat
    let scale: CGFloat
    let offset: CGFloat

    @MainActor
    init(width: CGFloat, store: ProjectStore) {
        let pad: CGFloat = 4
        let inner = max(width - pad * 2, 1)
        let zoom = store.zoom
        let content = inner * zoom
        left = pad
        scale = content / CGFloat(max(store.index.length, 1))
        if zoom <= 1 {
            offset = 0
        } else {
            let head = CGFloat(store.playhead) * scale
            offset = min(max(head - inner / 2, 0), content - inner)
        }
    }

    func x(_ frame: Int) -> CGFloat { left + CGFloat(frame) * scale - offset }
    func x(_ frame: Double) -> CGFloat { left + CGFloat(frame) * scale - offset }
    func frame(at x: CGFloat) -> Int { Int(((x - left + offset) / scale).rounded(.down)) }
}

/// `BLADE_TIMING=1` logs how long each strip draw takes, to stderr: `clips`
/// for the clip layer, `marks` for the playhead layer.
enum DrawTiming {
    static let enabled = ProcessInfo.processInfo.environment["BLADE_TIMING"] == "1"

    static func start() -> CFTimeInterval { enabled ? CACurrentMediaTime() : 0 }

    static func log(_ name: String, since start: CFTimeInterval) {
        guard enabled else { return }
        fputs(String(format: "draw %@ %.3f ms\n", name, (CACurrentMediaTime() - start) * 1000), stderr)
    }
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
