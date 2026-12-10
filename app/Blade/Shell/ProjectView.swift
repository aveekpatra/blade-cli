import SwiftUI

/// The whole window: picture, time, strip. Every action is a key.
/// Layout and keys from docs/spec/09-app.md.
struct ProjectView: View {
    @Environment(ProjectStore.self) private var store
    @FocusState private var focused: Bool

    var body: some View {
        VStack(spacing: 0) {
            PictureView()
                .padding(.horizontal, Theme.edge)
                .padding(.top, 2)
            timeRow
            StripView()
                .frame(height: StripView.height)
                .padding([.horizontal, .bottom], Theme.edge)
        }
        .background(Theme.background)
        .overlay {
            if store.agentHolds {
                LockFrame().transition(.opacity)
            }
        }
        .overlay { if store.showKeys { KeysSheet() } }
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onAppear { focused = true }
        .onChange(of: store.composer) { if store.composer == nil { focused = true } }
        .modifier(KeyHandling())
        .dropDestination(for: URL.self) { urls, _ in
            store.addFiles(urls)
            return true
        }
        .task(id: store.rate) { await play() }
    }

    private var timeRow: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(store.fps.clock(store.playhead)).font(.mono(12, weight: .medium)).foregroundStyle(Theme.primary)
            Text(verbatim: "f\(store.playhead)").font(.mono(11)).foregroundStyle(Theme.tertiary)
            if let selection = store.selection {
                Text("\(store.fps.clock(selection.lowerBound))..\(store.fps.clock(selection.upperBound))")
                    .font(.mono(11)).foregroundStyle(Theme.secondary)
                    .padding(.leading, 12)
            }
            Spacer()
            Text(store.fps.clock(store.project.length)).font(.mono(12)).foregroundStyle(Theme.secondary)
        }
        .padding(.horizontal, Theme.edge + 6)
        .frame(height: 32)
        .overlay {
            if let hint = store.lockHint {
                LockHint(text: hint)
            }
        }
    }

    /// A live project plays through AVPlayer; the demo walks the playhead itself.
    private func play() async {
        if let playback = store.playback {
            playback.setRate(store.rate)
            return
        }
        let tick = Duration.seconds(1 / store.fps.value)
        while store.rate != 0, !Task.isCancelled {
            try? await Task.sleep(for: tick)
            let next = store.playhead + store.rate
            if next < 0 || next >= store.project.length { store.rate = 0 } else { store.seek(next) }
        }
    }
}

/// Single-letter keys live here, not in menu shortcuts, so they never fire
/// while a note is being typed. Keyboard actions never animate.
private struct KeyHandling: ViewModifier {
    @Environment(ProjectStore.self) private var store

    func body(content: Content) -> some View {
        content
            .onKeyPress(keys: [.space, "j", "k", "l", "i", "o", "x", "m", "b", "d", "[", "]"]) { press in
                guard store.composer == nil, !store.showKeys else { return .ignored }
                switch press.key {
                case .space: store.togglePlay()
                case "j": store.shuttle(forward: false)
                case "k": store.rate = 0
                case "l": store.shuttle(forward: true)
                case "i": store.markIn()
                case "o": store.markOut()
                case "x": store.selectClipUnderPlayhead()
                case "m": store.rate = 0; store.composer = .note
                case "d": if let note = store.noteAtPlayhead { store.toggleDone(note) }
                case "[": store.jumpToNote(forward: false)
                case "]": store.jumpToNote(forward: true)
                case "b": store.cutAtPlayhead()
                default: return .ignored
                }
                return .handled
            }
            .onKeyPress(keys: [.leftArrow, .rightArrow]) { press in
                guard store.composer == nil else { return .ignored }
                let size = press.modifiers.contains(.shift) ? Int(store.fps.value.rounded()) : 1
                store.step(press.key == .leftArrow ? -size : size)
                return .handled
            }
            .onKeyPress(keys: [.upArrow, .downArrow]) { press in
                guard store.composer == nil else { return .ignored }
                store.jumpToCut(forward: press.key == .downArrow)
                return .handled
            }
            .onKeyPress(.return) {
                guard store.composer == nil, let note = store.noteAtPlayhead else { return .ignored }
                store.composer = .reply(note.id)
                return .handled
            }
            .onKeyPress(.delete) {
                guard store.composer == nil else { return .ignored }
                // Shift-Delete deletes the note; plain Delete removes footage.
                if NSEvent.modifierFlags.contains(.shift) {
                    if let note = store.noteAtPlayhead { store.delete(note) }
                } else {
                    store.removeSelection()
                }
                return .handled
            }
            .onKeyPress(.escape) {
                store.escape()
                return .handled
            }
            .onKeyPress(characters: CharacterSet(charactersIn: "?")) { _ in
                guard store.composer == nil else { return .ignored }
                store.showKeys.toggle()
                return .handled
            }
    }
}

/// The agent holds the timeline: a blue frame with a soft glow around the
/// window, like ego-browser's frame around a page an agent drives. It fades
/// in and out with the lock, which the agent causes. It never takes clicks.
struct LockFrame: View {
    var body: some View {
        ConcentricRectangle(corners: .concentric(minimum: .fixed(10)), isUniform: true)
            .stroke(Ink.agent.opacity(0.85), lineWidth: 2)
            .shadow(color: Ink.agent.opacity(0.6), radius: 8)
            .shadow(color: Ink.agent.opacity(0.25), radius: 18)
            .padding(3)
            .allowsHitTesting(false)
    }
}

/// After an edit the agent's lock stopped: why, and the way out. Shows at
/// once, because a key caused it.
struct LockHint: View {
    let text: String

    var body: some View {
        HStack(spacing: 8) {
            Text(text).font(.system(size: 12)).foregroundStyle(Theme.primary)
            Keycap([.symbol("command"), .text(".")])
        }
        .padding(.leading, 12)
        .padding(.trailing, 4)
        .frame(height: 28)
        .background(Theme.card, in: Capsule())
        .overlay(Capsule().strokeBorder(Ink.agent.opacity(0.5), lineWidth: 1))
        .allowsHitTesting(false)
    }
}
