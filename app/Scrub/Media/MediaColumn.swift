import SwiftUI

/// Imported files on the darkened column of the frosted frame.
struct MediaColumn: View {
    @State private var store = ProjectStore.shared
    @State private var engine = EngineClient.shared

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text("Media").font(.system(size: 15, weight: .semibold))
                Spacer()
                HeaderIconButton(systemName: "plus", help: "Import files") {}
            }
            .padding(.horizontal, 14).padding(.top, 12).padding(.bottom, 8)

            ScrollView {
                LazyVStack(spacing: 2) {
                    ForEach(store.project.sources) { source in
                        SourceRow(source: source, fps: store.fps)
                    }
                }
                .padding(.horizontal, 8)
            }

            Spacer(minLength: 0)
            engineStatus.padding(14)
        }
        .frame(maxHeight: .infinity)
        .background(Shell.sidebarFill)
    }

    private var engineStatus: some View {
        HStack(spacing: 7) {
            Circle().fill(statusColor).frame(width: 7, height: 7)
            Text(statusText).font(.system(size: 11.5)).foregroundStyle(Shell.muted)
            Spacer()
        }
        .help("Demo data until the engine can load projects (M1)")
    }

    private var statusText: String {
        switch engine.status {
        case .connecting: "Connecting to engine"
        case .connected(let version): "Engine \(version)"
        case .offline(let reason): reason
        }
    }

    private var statusColor: Color {
        switch engine.status {
        case .connected: .green
        case .connecting: .yellow
        case .offline: Shell.muted
        }
    }
}

private struct SourceRow: View {
    let source: Source
    let fps: Fps

    var body: some View {
        HStack(spacing: 10) {
            RoundedRectangle(cornerRadius: 5)
                .fill(Demo.tint(for: source.id).gradient)
                .frame(width: 48, height: 28)
                .overlay {
                    if source.isOffline {
                        RoundedRectangle(cornerRadius: 5).fill(Ink.offline)
                    }
                }
            VStack(alignment: .leading, spacing: 2) {
                Text(source.name).font(.system(size: 12.5, weight: .medium)).lineLimit(1)
                Text(verbatim: "\(source.id)  \(fps.clock(source.frames))")
                    .font(.mono(10.5)).foregroundStyle(Shell.muted)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 6).padding(.vertical, 5)
        .hoverWash()
        .contentShape(Rectangle())
    }
}
