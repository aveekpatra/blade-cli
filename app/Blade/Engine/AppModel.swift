import SwiftUI
import AppKit

/// Windows and their projects. Engine events land here and go to the right
/// project's store; a project the agent opens gets its own window.
@MainActor
@Observable
final class AppModel {
    static let shared = AppModel()

    private(set) var windows: [ProjectWindow] = []
    /// The last state of every project the engine has sent, so `blade app`
    /// can bring back a window that was closed.
    private var lastStates: [String: ProjectState] = [:]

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
        DispatchQueue.global(qos: .utility).async { AppModel.syncSkill() }
        EngineClient.shared.start()
        Task {
            try? await Task.sleep(for: .milliseconds(700))
            if windows.isEmpty { show(ProjectStore(mode: .empty, project: .empty)) }
        }
    }

    /// The skill for Claude ships inside the app's own CLI. Each launch asks
    /// it to put back any skill file that is missing, changed or out of
    /// date, compared by SHA-256. See docs/spec/10-skill.md.
    nonisolated private static func syncSkill() {
        let cli = Bundle.main.bundleURL.appending(path: "Contents/Helpers/blade")
        guard FileManager.default.isExecutableFile(atPath: cli.path) else { return }
        let process = Process()
        process.executableURL = cli
        process.arguments = ["skill", "sync", "--quiet"]
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        try? process.run()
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
        guard let event = try? JSONDecoder().decode(EngineEvent.self, from: eventData) else { return }
        if event.event == "app" {
            handleApp(action: event.action ?? "", project: event.project)
            return
        }
        guard let name = event.project else { return }
        let existing = windows.first { $0.store.name == name }
        switch event.event {
        case "state":
            guard let state = event.state else { return }
            lastStates[name] = state
            let lock = state.lock ?? event.lock
            if let existing {
                existing.store.apply(state)
                existing.store.setLock(lock)
                existing.updateTitle()
            } else {
                // An empty window gives way to the first real project.
                let empty = windows.first { $0.store.mode == .empty }
                let store = ProjectStore(mode: .live(name), project: state)
                store.setLock(lock)
                show(store)
                empty?.window.close()
            }
        case "lock":
            existing?.store.setLock(event.lock)
        case "closed":
            existing?.window.close()
        case "job":
            existing?.store.jobChanged(id: event.job ?? event.kind ?? "", kind: event.kind ?? "",
                                       progress: event.progress ?? 0, status: event.status ?? "",
                                       detail: event.detail ?? "")
        case "activity":
            guard let text = event.text else { return }
            existing?.store.show(.init(who: event.agent ?? "agent", text: text), for: 3)
        case "recovered":
            existing?.store.show(.init(who: nil, text: "Recovered after a crash", tone: .info))
        default:
            break
        }
    }

    /// `blade app`: the agent asks for the window to come forward, or for the
    /// app to get out of the way while it keeps working.
    private func handleApp(action: String, project: String?) {
        switch action {
        case "front":
            NSApp.unhide(nil)
            let wanted = project.flatMap { name in windows.first { $0.store.name == name } }
            if let window = wanted ?? (project == nil ? windows.first : nil) {
                window.show()
            } else if let name = project ?? lastStates.keys.sorted().first, let state = lastStates[name] {
                show(ProjectStore(mode: .live(name), project: state))
            } else if let window = windows.first {
                window.show()
            } else {
                show(ProjectStore(mode: .empty, project: .empty))
            }
        case "background":
            NSApp.hide(nil)
        case "quit":
            NSApp.terminate(nil)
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
