import SwiftUI
import AppKit

/// Windows and their projects. Engine events land here and go to the right
/// project's store; a project the agent opens gets its own window.
@MainActor
@Observable
final class AppModel {
    static let shared = AppModel()

    private(set) var windows: [ProjectWindow] = []

    /// The store of the key window, for menu commands.
    var active: ProjectStore? {
        windows.first { $0.window.isKeyWindow }?.store ?? windows.first?.store
    }

    func startDemo() {
        let store = ProjectStore(mode: .demo, project: Demo.project)
        show(store)
        #if DEBUG
        store.applyDebugState()
        #endif
    }

    /// Connects to the engine. If no project shows up quickly, opens an empty
    /// window that takes dropped files.
    func startLive() {
        EngineClient.shared.start()
        Task {
            try? await Task.sleep(for: .milliseconds(700))
            if windows.isEmpty { show(ProjectStore(mode: .empty, project: .empty)) }
        }
    }

    func show(_ store: ProjectStore) {
        let window = ProjectWindow(store: store)
        windows.append(window)
        window.show()
    }

    func closed(_ window: ProjectWindow) {
        windows.removeAll { $0 === window }
    }

    func handle(eventData: Data) {
        guard let event = try? JSONDecoder().decode(EngineEvent.self, from: eventData), let name = event.project else { return }
        let existing = windows.first { $0.store.name == name }
        switch event.event {
        case "state":
            guard let state = event.state else { return }
            if let existing {
                existing.store.apply(state)
                existing.window.title = state.name
            } else {
                // An empty window gives way to the first real project.
                let empty = windows.first { $0.store.mode == .empty }
                show(ProjectStore(mode: .live(name), project: state))
                empty?.window.close()
            }
        case "closed":
            existing?.window.close()
        case "job":
            existing?.store.jobChanged(kind: event.kind ?? "", progress: event.progress ?? 0,
                                       status: event.status ?? "", detail: event.detail ?? "")
        case "recovered":
            existing?.store.show(.init(who: nil, text: "Recovered after a crash", tone: .info))
        default:
            break
        }
    }

    /// Files from an open panel or a drop with no project to add them to.
    func open(_ urls: [URL]) {
        Task {
            let result = await EngineClient.shared.send("open", project: nil, args: ["paths": urls.map(\.path)])
            if case .failure(let failure) = result {
                windows.first?.store.show(.init(who: nil, text: failure.message, tone: .error))
            }
        }
    }
}
