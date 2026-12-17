import SwiftUI

/// The whole window: picture, time, strip. Every action is a key.
/// Layout and keys from docs/spec/09-app.md.
struct ProjectView: View {
    @Environment(ProjectStore.self) private var store
    @FocusState private var focused: Bool
    /// The pointer is over the window's content.
    @State private var hovering = ProcessInfo.processInfo.environment["BLADE_STATE"] == "lockveil"

    /// While an agent holds the timeline, the window stays clear so the
    /// person can watch the changes land. Pointing at it frosts it over.
    private var veiled: Bool {
        store.agentHolds && hovering && store.composer == nil && !store.showKeys
    }

    var body: some View {
        VStack(spacing: 0) {
            PictureView()
                .padding(.horizontal, Theme.edge)
                .padding(.top, 2)
            TimeRow()
            StripView()
                .padding([.horizontal, .bottom], Theme.edge)
        }
        .background(Theme.background)
        .overlay {
            if store.agentHolds && !veiled {
                LockFrame().transition(.opacity)
            }
        }
        .overlay {
            if veiled {
                LockVeil().transition(.opacity)
            }
        }
        // The pointer, not a key, shows and hides the veil, so it may fade.
        .animation(.easeOut(duration: 0.18), value: veiled)
        .onContinuousHover { phase in
            switch phase {
            case .active: if !hovering { hovering = true }
            case .ended: hovering = false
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
            if next < 0 || next >= store.index.length { store.rate = 0 } else { store.seek(next) }
        }
    }
}

/// The playhead time, its frame and the timeline's length. Its own view,
/// because it changes every frame while playing and the window's body should not.
private struct TimeRow: View {
    @Environment(ProjectStore.self) private var store

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(store.fps.clock(store.playhead)).font(.mono(12, weight: .medium)).foregroundStyle(Theme.primary)
            Text(verbatim: "f\(store.playhead)").font(.mono(11)).foregroundStyle(Theme.tertiary)
            if let selection = store.selection {
                Text("\(store.fps.clock(selection.lowerBound))..\(store.fps.clock(selection.upperBound))")
                    .font(.mono(11)).foregroundStyle(Theme.secondary)
                    .padding(.leading, 12)
            }
            Spacer()
            Text(store.fps.clock(store.index.length)).font(.mono(12)).foregroundStyle(Theme.secondary)
        }
        .padding(.horizontal, Theme.edge + 6)
        .frame(height: 32)
        .overlay {
            if let hint = store.lockHint {
                LockHint(text: hint)
            }
        }
    }
}

/// Single-letter keys live here, not in menu shortcuts, so they never fire
/// while a note is being typed. Keyboard actions never animate.
private struct KeyHandling: ViewModifier {
    @Environment(ProjectStore.self) private var store

    func body(content: Content) -> some View {
        content
            .onKeyPress(characters: CharacterSet(charactersIn: "zZtT")) { press in
                guard store.composer == nil, !store.showKeys,
                      !press.modifiers.contains(.command), !press.modifiers.contains(.option) else { return .ignored }
                switch press.characters {
                case "z": store.addZoom()
                case "t": store.setTransition("dissolve")
                case "T": store.setTransition("black")
                default: return .ignored
                }
                return .handled
            }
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

/// The agent holds the timeline and the pointer is elsewhere: a quiet blue
/// edge, so the window says "busy" without hiding the agent's changes. It
/// fades in and out with the lock, which the agent causes. No clicks.
struct LockFrame: View {
    var body: some View {
        ConcentricRectangle(corners: .concentric(minimum: .fixed(10)), isUniform: true)
            .stroke(Ink.agent.opacity(0.45), lineWidth: 1)
            .shadow(color: Ink.agent.opacity(0.35), radius: 6)
            .padding(2)
            .allowsHitTesting(false)
    }
}

/// The agent holds the timeline and the pointer is over the window: the
/// content frosts over with a lock, what the agent is doing, and the way to
/// take over. It takes every click, so nothing under it changes by mistake.
/// Moving the pointer away clears it, so the person can watch again.
struct LockVeil: View {
    @Environment(ProjectStore.self) private var store

    var body: some View {
        ZStack {
            Rectangle().fill(.ultraThinMaterial)
            Color.black.opacity(0.32)
            VStack(spacing: 16) {
                ZStack {
                    Circle().fill(Ink.agent.opacity(0.16))
                    Circle().strokeBorder(Ink.agent.opacity(0.35), lineWidth: 1)
                    Image(systemName: "lock.fill")
                        .font(.system(size: 20, weight: .semibold))
                        .foregroundStyle(Ink.agent)
                }
                .frame(width: 52, height: 52)
                VStack(spacing: 5) {
                    Text(verbatim: "\(store.lock?.agent ?? "The agent") is working")
                        .font(.system(size: 17, weight: .semibold))
                        .tracking(-0.2)
                        .foregroundStyle(Theme.primary)
                    if !store.agentStep.isEmpty {
                        Text(verbatim: store.agentStep)
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: 420)
                    }
                }
                Button(action: store.takeOver) {
                    HStack(spacing: 10) {
                        Text("Take over").font(.system(size: 13, weight: .semibold))
                        HStack(spacing: 1) {
                            Image(systemName: "command").font(.system(size: 10, weight: .semibold))
                            Text(verbatim: ".").font(.system(size: 13, weight: .bold))
                        }
                        .foregroundStyle(Color.white.opacity(0.7))
                    }
                }
                .buttonStyle(TakeOverButton())
                Text("Edits wait until you take over. Move the pointer away to watch.")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.tertiary)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture {}
    }
}

/// Blue capsule that sinks a little while pressed.
private struct TakeOverButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .foregroundStyle(Color.white)
            .padding(.horizontal, 16)
            .frame(height: 32)
            .background(Ink.agent.opacity(configuration.isPressed ? 0.8 : 1), in: Capsule())
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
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
