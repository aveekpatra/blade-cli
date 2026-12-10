import SwiftUI
import AppKit

/// The project window: transparent title bar over the frosted frame, like LexyOS.
@MainActor
final class ProjectWindow {
    static let shared = ProjectWindow()
    private(set) var window: NSWindow?

    func show() {
        if window == nil {
            let window = NSWindow(contentViewController: NSHostingController(rootView: RootView()))
            window.title = "Scrub"
            window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.titlebarSeparatorStyle = .none
            let toolbar = NSToolbar(identifier: "ScrubWindowToolbar")
            toolbar.displayMode = .iconOnly
            toolbar.allowsUserCustomization = false
            window.toolbar = toolbar
            window.toolbarStyle = .unifiedCompact
            window.isOpaque = false
            window.backgroundColor = .clear
            window.appearance = NSAppearance(named: .darkAqua)
            window.isReleasedWhenClosed = false
            window.minSize = NSSize(width: 1000, height: 640)
            window.setContentSize(NSSize(width: 1360, height: 860))
            window.setFrameAutosaveName("ScrubProjectWindow")
            if !window.setFrameUsingName("ScrubProjectWindow") { window.center() }
            self.window = window
        }
        NSApp.setActivationPolicy(.regular)
        window?.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
}

struct RootView: View {
    var body: some View {
        MainShell()
            .frame(minWidth: 1000, minHeight: 640)
            .background(ShellFrostedMaterial().ignoresSafeArea())
            .preferredColorScheme(.dark)
    }
}
