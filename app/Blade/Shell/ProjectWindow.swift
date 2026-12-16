import SwiftUI
import AppKit

/// One window per project. The file name sits at the leading end of the
/// title bar, what the agent and the engine are doing at the trailing end.
@MainActor
final class ProjectWindow: NSObject, NSWindowDelegate {
    let store: ProjectStore
    let window: NSWindow
    private let title: NSHostingView<AnyView>
    private let activity: NSHostingView<AnyView>
    /// Room the traffic lights take.
    private static let lights: CGFloat = 84
    /// The trailing activity grows with the window, between these, and
    /// leaves the title at least `titleRoom`.
    private static let activityRange: ClosedRange<CGFloat> = 420...680
    private static let titleRoom: CGFloat = 360

    init(store: ProjectStore) {
        self.store = store
        let root = ProjectView().environment(store)
        window = NSWindow(contentViewController: NSHostingController(rootView: root))
        title = NSHostingView(rootView: AnyView(TitleName().environment(store)))
        activity = NSHostingView(rootView: AnyView(TitleActivity().environment(store)))
        super.init()
        window.titleVisibility = .hidden
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        window.backgroundColor = Theme.backgroundNS
        window.appearance = NSAppearance(named: .darkAqua)
        window.isReleasedWhenClosed = false
        window.minSize = NSSize(width: 760, height: 520)
        window.setContentSize(NSSize(width: 1280, height: 800))
        window.delegate = self

        title.sizingOptions = []
        title.frame = NSRect(x: 0, y: 0, width: 300, height: 28)
        let leading = NSTitlebarAccessoryViewController()
        leading.view = title
        leading.layoutAttribute = .leading
        window.addTitlebarAccessoryViewController(leading)

        activity.sizingOptions = []
        activity.frame = NSRect(x: 0, y: 0, width: Self.activityRange.lowerBound, height: 28)
        let accessory = NSTitlebarAccessoryViewController()
        accessory.view = activity
        accessory.layoutAttribute = .trailing
        window.addTitlebarAccessoryViewController(accessory)

        let key = "Blade-\(store.name ?? "window")"
        window.setFrameAutosaveName(key)
        if !window.setFrameUsingName(key) { window.center() }
        updateTitle()
        fitTitle()
    }

    /// The Window menu and Mission Control read the plain title.
    func updateTitle() {
        let (file, project) = store.project.title
        window.title = project.map { "\(file)  \($0)" } ?? file
    }

    /// The activity gets what the title does not need; the title takes the
    /// room between the traffic lights and the activity.
    private func fitTitle() {
        let spare = window.frame.width - Self.lights - Self.titleRoom
        let trailing = min(max(spare, Self.activityRange.lowerBound), Self.activityRange.upperBound)
        activity.frame.size = NSSize(width: trailing, height: 28)
        title.frame.size = NSSize(width: max(window.frame.width - Self.lights - trailing, 120), height: 28)
    }

    func windowDidResize(_ notification: Notification) { fitTitle() }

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

/// Left side of the title bar: the full file name, and the project name
/// dimmed when it differs. Long names lose their middle, never their end.
struct TitleName: View {
    @Environment(ProjectStore.self) private var store

    var body: some View {
        let (file, project) = store.project.title
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(file)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(Theme.primary)
                .lineLimit(1)
                .truncationMode(.middle)
                .layoutPriority(1)
            if let project {
                Text(project)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.tertiary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 0)
        }
        .padding(.leading, 4)
        .frame(maxHeight: .infinity)
        .help(store.project.sources.map(\.path).joined(separator: "\n"))
    }
}

/// Right side of the title bar: what an agent did or looked at last, or that
/// it is waiting, and the engine's running job with its progress. Empty when
/// nothing is going on. Engine trouble also shows here.
struct TitleActivity: View {
    @Environment(ProjectStore.self) private var store
    @State private var engine = EngineClient.shared

    var body: some View {
        HStack(spacing: 6) {
            Spacer(minLength: 0)
            if let lock = store.lock {
                lockLine(lock)
            } else if let activity = store.activity {
                if let who = activity.who {
                    Text(who).foregroundStyle(Ink.agent).fontWeight(.medium)
                }
                Text(activity.text)
                    .foregroundStyle(activity.tone == .error ? Color.red.opacity(0.85) : Theme.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                if activity.waiting {
                    Keycap(symbols: ["command", "return"]).padding(.leading, 2)
                }
            } else if store.shownJob == nil, let problem {
                Text(problem).foregroundStyle(Theme.tertiary)
            }
            if let job = store.shownJob {
                JobChip(job: job, others: max(store.runningJobs - (job.isRunning ? 1 : 0), 0))
                    .fixedSize()
                    .layoutPriority(2)
                    .padding(.leading, store.activity == nil ? 0 : 6)
            }
            if store.lock?.holder != .agent {
                UpdateButton().padding(.leading, 6)
            }
        }
        .font(.system(size: 12))
        .padding(.trailing, 12)
        .frame(maxHeight: .infinity)
    }

    /// Who holds the timeline, what they are doing, and the way to change it.
    @ViewBuilder
    private func lockLine(_ lock: ProjectStore.Lock) -> some View {
        switch lock.holder {
        case .agent:
            Text(lock.agent).foregroundStyle(Ink.agent).fontWeight(.medium)
            Text("is working").foregroundStyle(Theme.secondary).fixedSize()
            let doing = doing(lock)
            if !doing.isEmpty {
                Text(doing)
                    .foregroundStyle(Theme.tertiary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .padding(.leading, 2)
            }
            LockButton(title: "Take over", tint: Ink.agent) { store.takeOver() }
                .help("Take the timeline back from \(lock.agent) (Command-Period)")
                .padding(.leading, 4)
        case .person:
            Text("You have the timeline").foregroundStyle(Ink.you).fontWeight(.medium).fixedSize()
            LockButton(title: "Hand back", tint: Ink.you) { store.handBack() }
                .help("Let agents edit again (Command-Return)")
                .padding(.leading, 4)
        }
    }

    /// The agent's latest step: what it just did, else what it is reading.
    private func doing(_ lock: ProjectStore.Lock) -> String {
        if let activity = store.activity, activity.who == lock.agent, activity.tone == .agent {
            return activity.text
        }
        return lock.doing
    }

    private var problem: String? {
        switch engine.status {
        case .connected: nil
        case .connecting: "Connecting"
        case .offline(let reason): reason
        }
    }
}

/// One engine job: "Exporting  42%" with a thin bar while it runs, the result
/// for a few seconds after. Progress jumps straight to each new value.
struct JobChip: View {
    let job: ProjectStore.Job
    /// Other jobs running at the same time.
    let others: Int

    var body: some View {
        HStack(spacing: 7) {
            if job.isRunning {
                ProgressBar(value: job.progress)
                    .frame(width: 36, height: 3)
                    .transaction { $0.animation = nil }
            } else {
                Image(systemName: job.status == "done" ? "checkmark" : "exclamationmark")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(job.status == "done" ? Theme.secondary : failed)
            }
            Text(job.label)
                .foregroundStyle(job.status == "failed" ? failed : Theme.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            if job.isRunning {
                Text(verbatim: "\(Int((job.progress * 100).rounded()))%")
                    .font(.mono(11))
                    .foregroundStyle(Theme.tertiary)
                    .monospacedDigit()
                    .transaction { $0.animation = nil }
            }
            if others > 0 {
                Text(verbatim: "+\(others)").font(.mono(11)).foregroundStyle(Theme.tertiary)
            }
        }
        .padding(.horizontal, 9)
        .frame(height: 20)
        .background(.white.opacity(0.06), in: Capsule())
    }

    private var failed: Color { Color(red: 0.95, green: 0.45, blue: 0.42).opacity(0.85) }
}

private struct ProgressBar: View {
    let value: Double

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule().fill(.white.opacity(0.12))
                Capsule().fill(Ink.agent).frame(width: geo.size.width * min(max(value, 0.02), 1))
            }
        }
    }
}

/// A small outlined capsule button in the title bar. Pressing scales it a
/// little, so a click feels answered.
struct LockButton: View {
    let title: String
    let tint: Color
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(tint)
                .padding(.horizontal, 9)
                .frame(height: 20)
                .overlay(Capsule().strokeBorder(tint.opacity(0.7), lineWidth: 1))
                .contentShape(Capsule())
        }
        .buttonStyle(PressScale())
        .fixedSize()
    }
}

private struct PressScale: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .opacity(configuration.isPressed ? 0.8 : 1)
            .animation(.easeOut(duration: 0.1), value: configuration.isPressed)
    }
}
