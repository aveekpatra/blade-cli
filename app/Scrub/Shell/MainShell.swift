import SwiftUI

/// Media column on the frosted frame; viewer, markers and timeline on the
/// charcoal canvas. Layout from docs/spec/09-app.md.
struct MainShell: View {
    @State private var store = ProjectStore.shared
    @State private var engine = EngineClient.shared
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 0) {
            MediaColumn().frame(width: 236)
            VStack(spacing: 0) {
                HStack(spacing: 0) {
                    ViewerView().frame(maxWidth: .infinity, maxHeight: .infinity)
                    MarkersPane().frame(width: 300)
                        .overlay(alignment: .leading) { Rectangle().fill(Shell.hairline).frame(width: 1) }
                }
                TimelineView().frame(height: 176)
                    .overlay(alignment: .top) { Rectangle().fill(Shell.hairline).frame(height: 1) }
            }
            .background(Shell.canvas)
            .clipShape(RoundedRectangle(cornerRadius: Shell.canvasRadius))
        }
        .overlay(alignment: .topLeading) { titleLeading.padding(.top, -31).padding(.leading, 84) }
        .overlay(alignment: .topTrailing) { titleTrailing.padding(.top, -33).padding(.trailing, 4) }
        .padding(.trailing, Shell.frame).padding(.bottom, Shell.frame)
        .focusable()
        .focused($focused)
        .focusEffectDisabled()
        .onAppear { focused = true }
        .onKeyPress(keys: [.leftArrow]) { key in
            store.step(key.modifiers.contains(.shift) ? -Int(store.fps.value.rounded()) : -1)
            return .handled
        }
        .onKeyPress(keys: [.rightArrow]) { key in
            store.step(key.modifiers.contains(.shift) ? Int(store.fps.value.rounded()) : 1)
            return .handled
        }
        .onKeyPress(.upArrow) { store.jumpToBoundary(forward: false); return .handled }
        .onKeyPress(.downArrow) { store.jumpToBoundary(forward: true); return .handled }
        .onKeyPress(.space) { store.isPlaying.toggle(); return .handled }
        .onKeyPress("m") { store.composerRequests += 1; return .handled }
        .task(id: store.isPlaying) { await play() }
    }

    private var titleLeading: some View {
        HStack(spacing: 8) {
            Text(store.project.name).font(.system(size: 13, weight: .semibold))
            Chip(text: "rev \(store.project.rev)", mono: true)
        }
    }

    private var titleTrailing: some View {
        HStack(spacing: 8) {
            agentChip
            Button("Hand to agent") {}
                .buttonStyle(.bordered).controlSize(.small)
                .tint(store.agentState == .waiting ? .accentColor : nil)
                .disabled(true)
                .help("Cmd-Return. Arrives with the engine in M2.")
            Button("Export") {}
                .buttonStyle(.bordered).controlSize(.small)
                .disabled(true)
                .help("Cmd-E. Arrives with the engine in M1.")
        }
    }

    private var agentChip: some View {
        switch store.agentState {
        case .idle: Chip(text: "Agent idle", dot: Shell.muted)
        case .editing: Chip(text: "Agent editing", dot: Ink.agentMarker)
        case .waiting: Chip(text: "Agent waiting", dot: Ink.personMarker)
        }
    }

    /// Demo playback: walk the playhead at the project rate.
    private func play() async {
        guard store.isPlaying else { return }
        let frame = Duration.seconds(1 / store.fps.value)
        while store.isPlaying, !Task.isCancelled {
            try? await Task.sleep(for: frame)
            if store.playhead >= store.project.length - 1 { store.isPlaying = false } else { store.step(1) }
        }
    }
}
