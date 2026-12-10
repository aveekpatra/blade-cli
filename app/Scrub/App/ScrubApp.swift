import SwiftUI
import AppKit
import UniformTypeIdentifiers

@main
struct ScrubApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        Settings { SettingsView() }
            .commands {
                // Shortcuts with a modifier live here. Single keys are handled by
                // the window so they never fire while a note is being typed.
                CommandGroup(replacing: .newItem) {
                    Button("Add Files...") { Panels.addFiles() }.keyboardShortcut("o")
                }
                CommandGroup(replacing: .undoRedo) {
                    Button("Undo") { AppModel.shared.active?.undo() }.keyboardShortcut("z")
                    Button("Redo") { AppModel.shared.active?.redo() }.keyboardShortcut("z", modifiers: [.command, .shift])
                }
                CommandMenu("Timeline") {
                    Button("Play or Pause") { AppModel.shared.active?.togglePlay() }
                    Button("Note Here") { AppModel.shared.active?.composer = .note }
                    Button("Cut at Playhead") { AppModel.shared.active?.cutAtPlayhead() }
                    Button("Remove Selection") { AppModel.shared.active?.removeSelection() }
                    Divider()
                    Button("Zoom In") { if let s = AppModel.shared.active { s.zoom = min(s.zoom * 2, 200) } }
                        .keyboardShortcut("=")
                    Button("Zoom Out") { if let s = AppModel.shared.active { s.zoom = max(s.zoom / 2, 1) } }
                        .keyboardShortcut("-")
                    Button("Zoom to Fit") { AppModel.shared.active?.zoom = 1 }
                    Divider()
                    Button("Hand Back to Agent") { AppModel.shared.active?.composer = .handoff }
                        .keyboardShortcut(.return)
                    Button("Export...") { Panels.export() }.keyboardShortcut("e")
                }
                CommandGroup(replacing: .help) {
                    Button("Keys") { AppModel.shared.active?.showKeys.toggle() }
                }
            }
    }
}

/// Open and save panels for the menu commands.
@MainActor
enum Panels {
    static func addFiles() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = [.movie, .audio]
        guard panel.runModal() == .OK else { return }
        if let store = AppModel.shared.active { store.addFiles(panel.urls) } else { AppModel.shared.open(panel.urls) }
    }

    static func export() {
        guard let store = AppModel.shared.active, store.name != nil else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.mpeg4Movie, .quickTimeMovie]
        panel.nameFieldStringValue = "\(store.project.name).mp4"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        store.export(to: url)
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        if ProcessInfo.processInfo.environment["SCRUB_DEMO"] == "1" {
            EngineClient.shared.markDemo()
            AppModel.shared.startDemo()
        } else {
            AppModel.shared.startLive()
        }
        #if DEBUG
        DebugSnapshot.scheduleIfRequested()
        #endif
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

/// Placeholder until M1 wires these to settings.json.
struct SettingsView: View {
    var body: some View {
        Form {
            LabeledContent("Projects", value: "~/Movies/Scrub")
            LabeledContent("CLI", value: "~/.local/bin/scrub")
            LabeledContent("Agent skill", value: "~/.claude/skills/scrub/SKILL.md")
        }
        .formStyle(.grouped)
        .frame(width: 460)
    }
}
