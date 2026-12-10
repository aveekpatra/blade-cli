#if DEBUG
import AppKit

/// `BLADE_SNAPSHOT=<path>` writes a PNG of the window two seconds after launch
/// and quits, so an agent can check UI changes without clicking through.
enum DebugSnapshot {
    static func scheduleIfRequested() {
        guard let path = ProcessInfo.processInfo.environment["BLADE_SNAPSHOT"] else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
            defer { NSApp.terminate(nil) }
            guard let view = AppModel.shared.windows.first?.window.contentView?.superview,
                  let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
            view.cacheDisplay(in: view.bounds, to: rep)
            guard let png = rep.representation(using: .png, properties: [:]) else { return }
            try? png.write(to: URL(fileURLWithPath: (path as NSString).expandingTildeInPath))
        }
    }
}
#endif
