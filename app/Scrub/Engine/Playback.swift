import AVFoundation

/// Plays a project through AVPlayer. The composition is rebuilt on every
/// timeline change; the playhead keeps its frame. Seeks are exact, and while
/// one is in flight a newer target replaces the waiting one instead of queueing.
/// See "Playback in the app" in docs/spec/07-media.md.
@MainActor
final class Playback {
    let player = AVPlayer()
    private weak var store: ProjectStore?
    private var observer: Any?
    private var building: Task<Void, Never>?
    private var fps = Fps(30)
    private var seeking = false
    private var waiting: CMTime?

    init(store: ProjectStore) {
        self.store = store
        player.actionAtItemEnd = .pause
        observer = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 60), queue: .main) { [weak self] time in
            MainActor.assumeIsolated { self?.tick(time) }
        }
    }

    /// Rebuilds the composition for a new timeline.
    func load(_ project: ProjectState) {
        building?.cancel()
        fps = project.fps
        building = Task {
            guard let composition = try? await CompositionBuilder.build(project), !Task.isCancelled else { return }
            let resume = player.rate
            player.replaceCurrentItem(with: AVPlayerItem(asset: composition))
            seek(frame: store?.playhead ?? 0)
            if resume != 0 { player.rate = resume }
        }
    }

    func seek(frame: Int) {
        let time = CompositionBuilder.time(frame, fps)
        if seeking {
            waiting = time
            return
        }
        seeking = true
        player.seek(to: time, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in
            Task { @MainActor in self?.seekDone() }
        }
    }

    /// 0 pauses. Negative plays backward where the footage allows it.
    func setRate(_ rate: Int) {
        if rate < 0, player.currentItem?.canPlayReverse != true { return }
        player.rate = Float(rate)
    }

    private func seekDone() {
        seeking = false
        if let next = waiting {
            waiting = nil
            seeking = true
            player.seek(to: next, toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in
                Task { @MainActor in self?.seekDone() }
            }
        }
    }

    private func tick(_ time: CMTime) {
        guard let store, player.rate != 0, !seeking else { return }
        let frame = Int((time.seconds * fps.value).rounded(.down))
        store.playerMoved(to: frame)
        if frame >= store.project.length - 1 { store.rate = 0 }
    }
}
