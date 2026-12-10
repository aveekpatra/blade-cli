import SwiftUI
import AppKit

/// One window per project. The system draws the title; the agent's activity
/// sits at the trailing end of the title bar.
@MainActor
final class ProjectWindow: NSObject, NSWindowDelegate {
    let store: ProjectStore
    let window: NSWindow

    init(store: ProjectStore) {
        self.store = store
        let root = ProjectView().environment(store)
        window = NSWindow(contentViewController: NSHostingController(rootView: root))
        super.init()
        window.title = store.project.name
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        window.backgroundColor = Theme.backgroundNS
        window.appearance = NSAppearance(named: .darkAqua)
        window.isReleasedWhenClosed = false
        window.minSize = NSSize(width: 760, height: 520)
        window.setContentSize(NSSize(width: 1280, height: 800))
        window.delegate = self

        let activity = NSHostingView(rootView: TitleActivity().environment(store))
        activity.sizingOptions = []
        activity.frame = NSRect(x: 0, y: 0, width: 420, height: 28)
        let accessory = NSTitlebarAccessoryViewController()
        accessory.view = activity
        accessory.layoutAttribute = .trailing
        window.addTitlebarAccessoryViewController(accessory)

        let key = "Blade-\(store.name ?? "window")"
        window.setFrameAutosaveName(key)
        if !window.setFrameUsingName(key) { window.center() }
    }

    func show() {
        NSApp.setActivationPolicy(.regular)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func windowWillClose(_ notification: Notification) {
        store.rate = 0
        AppModel.shared.closed(self)
    }
}

/// Right side of the title bar: what an agent did last, or that it is waiting.
/// Empty when nothing is going on. Engine trouble also shows here.
struct TitleActivity: View {
    @Environment(ProjectStore.self) private var store
    @State private var engine = EngineClient.shared

    var body: some View {
        HStack(spacing: 6) {
            Spacer(minLength: 0)
            if let activity = store.activity {
                if let who = activity.who {
                    Text(who).foregroundStyle(Ink.agent).fontWeight(.medium)
                }
                Text(activity.text)
                    .foregroundStyle(activity.tone == .error ? Color.red.opacity(0.85) : Theme.secondary)
                    .lineLimit(1)
                if activity.waiting {
                    Keycap(symbols: ["command", "return"]).padding(.leading, 2)
                }
            } else if let problem {
                Text(problem).foregroundStyle(Theme.tertiary)
            }
        }
        .font(.system(size: 12))
        .padding(.trailing, 12)
        .frame(maxHeight: .infinity)
    }

    private var problem: String? {
        switch engine.status {
        case .connected: nil
        case .connecting: "Connecting"
        case .offline(let reason): reason
        }
    }
}
