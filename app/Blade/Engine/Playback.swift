import AVFoundation
import QuartzCore

/// Plays a project through AVPlayer. The composition is rebuilt on every
/// timeline change, from assets kept per source file; the new item is sought
/// to the playhead before it replaces the old one, so playing on through an
/// agent's edit does not jump. Seeks are exact, and while one is in flight a
/// newer target replaces the waiting one instead of queueing.
/// See "Playback in the app" in docs/spec/07-media.md.
@MainActor
final class Playback {
    let player = AVPlayer()
    private weak var store: ProjectStore?
    private var observer: Any?
    private var observerFps: Fps?
    private let builder = CompositionBuilder()
    private var building: Task<Void, Never>?
    private var fps = Fps(30)
    private var seeking = false
    private var waiting: CMTime?

    init(store: ProjectStore) {
        self.store = store
        player.actionAtItemEnd = .pause
        observe(fps)
    }

    /// The playhead moves once per frame of the project, not faster.
    private func observe(_ fps: Fps) {
        guard fps != observerFps else { return }
        if let observer { player.removeTimeObserver(observer) }
        observerFps = fps
        observer = player.addPeriodicTimeObserver(forInterval: CompositionBuilder.time(1, fps), queue: .main) { [weak self] time in
            MainActor.assumeIsolated { self?.tick(time) }
        }
    }

    /// Rebuilds the composition for a new timeline. The old item keeps
    /// playing until the new one is ready.
    func load(_ project: ProjectState, voices: [TimelineIndex.PlacedVoice] = []) {
        building?.cancel()
        fps = project.fps
        observe(fps)
        let started = CACurrentMediaTime()
        let length = project.length
        building = Task {
            let built = try? await builder.build(project, voices: voices)
            guard !Task.isCancelled else { return }
            defer { building = nil }
            guard let built, let store else { return }
            // Where the playhead is now, in the new timeline: it was moved
            // to the same footage when the state came, and has played on since.
            let rate = player.rate
            var frame = store.playhead
            if rate != 0 {
                frame += Int(((CACurrentMediaTime() - started) * Double(rate) * fps.value).rounded())
            }
            frame = min(max(frame, 0), max(length - 1, 0))
            let item = AVPlayerItem(asset: built.composition)
            // Sped clips keep their pitch.
            item.audioTimePitchAlgorithm = .spectral
            // Voice lines' volume, fades and ducks; nil when all play as they are.
            item.audioMix = built.audioMix
            // Sought before it is attached, so it starts decoding at the playhead.
            item.seek(to: CompositionBuilder.time(frame, fps), toleranceBefore: .zero, toleranceAfter: .zero, completionHandler: nil)
            player.replaceCurrentItem(with: item)
            if rate != 0 { player.rate = rate }
            store.playerMoved(to: frame)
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
        // While a new composition builds, the old item's times belong to the
        // old timeline; the playhead waits for the swap.
        guard let store, player.rate != 0, !seeking, building == nil else { return }
        // A hair over the exact time, so a tick on a frame boundary lands on that frame.
        let frame = Int((time.seconds * fps.value + 0.001).rounded(.down))
        store.playerMoved(to: frame)
        if frame >= store.index.length - 1 { store.rate = 0 }
    }
}
