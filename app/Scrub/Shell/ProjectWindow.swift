import SwiftUI
import AppKit

/// One window per project. The system draws the title; the agent's
/// activity sits at the trailing end of the title bar.
@MainActor
final class ProjectWindow {
    static let shared = ProjectWindow()
    private(set) var window: NSWindow?

    func show() {
        if window == nil {
            let window = NSWindow(contentViewController: NSHostingController(rootView: ProjectView()))
            window.title = ProjectStore.shared.project.name
            window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
            window.titlebarAppearsTransparent = true
            window.titlebarSeparatorStyle = .none
            window.backgroundColor = Theme.backgroundNS
            window.appearance = NSAppearance(named: .darkAqua)
            window.isReleasedWhenClosed = false
            window.minSize = NSSize(width: 760, height: 520)
            window.setContentSize(NSSize(width: 1280, height: 800))

            let activity = NSHostingView(rootView: TitleActivity())
            activity.sizingOptions = []
            activity.frame = NSRect(x: 0, y: 0, width: 360, height: 28)
            let accessory = NSTitlebarAccessoryViewController()
            accessory.view = activity
            accessory.layoutAttribute = .trailing
            window.addTitlebarAccessoryViewController(accessory)

            window.setFrameAutosaveName("ScrubProjectWindow")
            if !window.setFrameUsingName("ScrubProjectWindow") { window.center() }
            self.window = window
        }
        NSApp.setActivationPolicy(.regular)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
}

/// Right side of the title bar: what an agent did last, or that it is waiting.
/// Empty when no agent is active. Engine trouble also shows here.
struct TitleActivity: View {
    @State private var store = ProjectStore.shared
    @State private var engine = EngineClient.shared

    var body: some View {
        HStack(spacing: 6) {
            Spacer(minLength: 0)
            if let activity = store.activity {
                Text(activity.agent).foregroundStyle(Ink.agent).fontWeight(.medium)
                Text(activity.text).foregroundStyle(Theme.secondary)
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
