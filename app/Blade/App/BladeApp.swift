import SwiftUI
import AppKit
import UniformTypeIdentifiers

@main
struct BladeApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate

    var body: some Scene {
        Settings { SettingsView() }
            .commands {
                // Shortcuts with a modifier live here. Single keys are handled by
                // the window so they never fire while a note is being typed.
                CommandGroup(after: .appInfo) {
                    Button("Check for Updates...") { Updater.shared.checkNow() }
                }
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
                    Button("Take Over") { AppModel.shared.active?.takeOver() }
                        .keyboardShortcut(".")
                        .disabled(!(AppModel.shared.active?.agentHolds ?? false))
                    Button("Hand Back") {
                        guard let store = AppModel.shared.active else { return }
                        if store.personHolds { store.handBack() } else { store.composer = .handoff }
                    }
                    .keyboardShortcut(.return)
                    .disabled(!canHandBack)
                    Divider()
                    Button("Export...") { Panels.export() }.keyboardShortcut("e")
                }
                CommandMenu("Picture") {
                    Button("Zoom Here") { AppModel.shared.active?.addZoom() }
                    Button("Remove Zoom Here") { AppModel.shared.active?.removeZoom() }
                    Divider()
                    Button("Dissolve at Cut") { AppModel.shared.active?.setTransition("dissolve") }
                    Button("Dip to Black at Cut") { AppModel.shared.active?.setTransition("black") }
                    Button("Dip to White at Cut") { AppModel.shared.active?.setTransition("white") }
                    Button("Fade In at Start") { AppModel.shared.active?.setFade(atEnd: false) }
                    Button("Fade Out at End") { AppModel.shared.active?.setFade(atEnd: true) }
                    Divider()
                    Menu("Look") {
                        Button("None") { AppModel.shared.active?.setLook(nil) }
                        Divider()
                        ForEach(["graphite", "dusk", "ocean", "mint", "sand", "paper", "black"], id: \.self) { name in
                            Button(name.capitalized) { AppModel.shared.active?.setLook(name) }
                        }
                    }
                    Divider()
                    Button("Make Subtitles") { AppModel.shared.active?.makeSubtitles() }
                    Menu("Subtitles") {
                        Button("Show or Hide") { AppModel.shared.active?.toggleSubtitles() }
                        Button("Box On or Off") { AppModel.shared.active?.toggleSubtitleBox() }
                        Divider()
                        Button("At the Bottom") { AppModel.shared.active?.placeSubtitles("bottom") }
                        Button("In the Middle") { AppModel.shared.active?.placeSubtitles("middle") }
                        Button("At the Top") { AppModel.shared.active?.placeSubtitles("top") }
                        Divider()
                        Button("Remove All") { AppModel.shared.active?.removeSubtitles() }
                    }
                }
                CommandGroup(replacing: .help) {
                    Button("Keys") { AppModel.shared.active?.showKeys.toggle() }
                }
            }
    }
}

/// Hand Back works when the person holds the timeline, or an agent waits.
@MainActor
private var canHandBack: Bool {
    guard let store = AppModel.shared.active else { return false }
    return store.personHolds || (store.activity?.waiting ?? false)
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
        if ProcessInfo.processInfo.environment["BLADE_DEMO"] == "1" {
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
            LabeledContent("Projects", value: "~/Movies/Blade")
            LabeledContent("CLI", value: "~/.local/bin/blade")
            LabeledContent("Agent skill", value: "~/.claude/skills/blade/SKILL.md")
        }
        .formStyle(.grouped)
        .frame(width: 460)
    }
}
