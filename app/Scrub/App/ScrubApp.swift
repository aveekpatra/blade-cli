import SwiftUI
import AppKit

@main
struct ScrubApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        Settings { SettingsView() }
            .commands {
                CommandGroup(replacing: .newItem) {}
                // Single keys (Space, J K L, M, B, arrows) are handled by the
                // shell with onKeyPress, so they never steal typing from a text field.
                CommandMenu("Timeline") {
                    Button("Play or Pause") { ProjectStore.shared.isPlaying.toggle() }
                    Button("Add Marker") { ProjectStore.shared.composerRequests += 1 }
                    Divider()
                    Button("Hand to Agent") {}
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(true)
                    Button("Export") {}
                        .keyboardShortcut("e", modifiers: .command)
                        .disabled(true)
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
