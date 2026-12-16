import SwiftUI
import AppKit

/// Checks for a newer Blade and installs it with the app's own CLI, which
/// does the downloading, the signature check and the swap. See "Updates" in
/// docs/spec/09-app.md and "Updating Blade" in docs/spec/10-skill.md.
@MainActor
@Observable
final class Updater {
    static let shared = Updater()

    enum Phase: Equatable {
        case idle
        case downloading
        case failed(String)
    }

    /// The newer version that is out, if any.
    private(set) var available: String?
    private(set) var phase: Phase = .idle

    private struct Found: Decodable {
        let current: String
        let latest: String
        let available: Bool
    }

    private struct Staged: Decodable {
        let version: String
        let staged: Bool
    }

    private static let every: Duration = .seconds(6 * 3600)
    private let cli = Bundle.main.bundleURL.appending(path: "Contents/Helpers/blade")
    private var started = false

    /// Tells an update in progress that this Blade started, then checks now
    /// and every 6 hours. A failed check shows nothing.
    func start() {
        guard !started, FileManager.default.isExecutableFile(atPath: cli.path) else { return }
        started = true
        let cli = self.cli
        Task.detached(priority: .utility) { _ = Self.run(cli, ["update", "--started"]) }
        Task {
            while true {
                _ = await check()
                try? await Task.sleep(for: Self.every)
            }
        }
    }

    private func check() async -> Result<Found, Failure> {
        let cli = self.cli
        let answer = await Task.detached(priority: .utility) { Self.run(cli, ["update", "--check", "--json"]) }.value
        guard answer.ok, let found = try? JSONDecoder().decode(Found.self, from: answer.out) else {
            return .failure(Failure(text: answer.error))
        }
        available = found.available ? found.latest : nil
        return .success(found)
    }

    /// Downloads and checks the update while Blade keeps running, then starts
    /// the installer, which waits for this app to quit, and quits.
    func install() {
        guard phase != .downloading, FileManager.default.isExecutableFile(atPath: cli.path) else { return }
        phase = .downloading
        let cli = self.cli
        Task {
            let answer = await Task.detached(priority: .userInitiated) {
                Self.run(cli, ["update", "--download", "--json"])
            }.value
            guard answer.ok,
                  let staged = try? JSONDecoder().decode(Staged.self, from: answer.out),
                  staged.staged
            else {
                phase = .failed(answer.error.isEmpty ? "Blade is already the latest version." : answer.error)
                return
            }
            let installer = Process()
            installer.executableURL = cli
            installer.arguments = ["update", "--wait-pid", String(ProcessInfo.processInfo.processIdentifier)]
            installer.standardOutput = FileHandle.nullDevice
            installer.standardError = FileHandle.nullDevice
            do {
                try installer.run()
            } catch {
                phase = .failed(error.localizedDescription)
                return
            }
            NSApp.terminate(nil)
        }
    }

    /// Blade > Check for Updates...: checks now and says what it found.
    func checkNow() {
        Task {
            let alert = NSAlert()
            switch await check() {
            case .success(let found) where found.available:
                alert.messageText = "Blade \(found.latest) is out"
                alert.informativeText = "You have \(found.current). Blade closes and opens again. Your projects stay as they are."
                alert.addButton(withTitle: "Update")
                alert.addButton(withTitle: "Later")
                if alert.runModal() == .alertFirstButtonReturn { install() }
            case .success(let found):
                alert.messageText = "Blade \(found.current) is the latest version"
                alert.runModal()
            case .failure(let failure):
                alert.messageText = "Could not check for updates"
                alert.informativeText = failure.text.isEmpty ? "Check the network and try again." : failure.text
                alert.alertStyle = .warning
                alert.runModal()
            }
        }
    }

    #if DEBUG
    /// For `BLADE_STATE=update` snapshots.
    func pretend(_ version: String) { available = version }
    #endif

    struct Failure: Error {
        let text: String
    }

    /// Runs the CLI and waits. Its error line, without `error: `, is the reason.
    nonisolated private static func run(_ cli: URL, _ arguments: [String]) -> (ok: Bool, out: Data, error: String) {
        let process = Process()
        process.executableURL = cli
        process.arguments = arguments
        let out = Pipe()
        let err = Pipe()
        process.standardOutput = out
        process.standardError = err
        do {
            try process.run()
        } catch {
            return (false, Data(), error.localizedDescription)
        }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        let text = String(decoding: err.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        var reason = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if reason.hasPrefix("error: ") { reason.removeFirst("error: ".count) }
        return (process.terminationStatus == 0, data, reason)
    }
}

/// The title bar's update button: `Update to 0.5.0`, then `Downloading`,
/// or `Update failed` with the reason in its tooltip.
struct UpdateButton: View {
    @State private var updater = Updater.shared

    var body: some View {
        if let version = updater.available {
            switch updater.phase {
            case .downloading:
                Text("Downloading").foregroundStyle(Theme.tertiary).fixedSize()
            case .failed(let why):
                LockButton(title: "Update failed", tint: Theme.secondary) { updater.install() }
                    .help(why)
            case .idle:
                LockButton(title: "Update to \(version)", tint: Theme.primary) { updater.install() }
                    .help("Blade \(version) is out. Blade closes and opens again. Your projects stay as they are.")
            }
        }
    }
}
