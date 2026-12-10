import SwiftUI
import AppKit

@main
struct ScrubApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        Settings { SettingsView() }
            .commands {
                // Shortcuts with a modifier live here. Single keys are handled by
                // the window so they never fire while a note is being typed.
                CommandGroup(replacing: .newItem) {
                    Button("Add Files...") {}.keyboardShortcut("o")
                }
                CommandGroup(replacing: .undoRedo) {
                    Button("Undo") {}.keyboardShortcut("z")
                    Button("Redo") {}.keyboardShortcut("z", modifiers: [.command, .shift])
                }
                CommandMenu("Timeline") {
                    Button("Play or Pause") { ProjectStore.shared.togglePlay() }
                    Button("Note Here") { ProjectStore.shared.composer = .note }
                    Divider()
                    Button("Zoom In") { ProjectStore.shared.zoom = min(ProjectStore.shared.zoom * 2, 200) }
                        .keyboardShortcut("=")
                    Button("Zoom Out") { ProjectStore.shared.zoom = max(ProjectStore.shared.zoom / 2, 1) }
                        .keyboardShortcut("-")
                    Button("Zoom to Fit") { ProjectStore.shared.zoom = 1 }
                    Divider()
                    Button("Hand Back to Agent") { ProjectStore.shared.composer = .handoff }
                        .keyboardShortcut(.return)
                    Button("Export...") {}.keyboardShortcut("e")
                }
                CommandGroup(replacing: .help) {
                    Button("Keys") { ProjectStore.shared.showKeys.toggle() }
                }
            }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        ProjectWindow.shared.show()
        if ProcessInfo.processInfo.environment["SCRUB_DEMO"] == "1" {
            EngineClient.shared.markDemo()
        } else {
            EngineClient.shared.start()
        }
        #if DEBUG
        ProjectStore.shared.applyDebugState()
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
