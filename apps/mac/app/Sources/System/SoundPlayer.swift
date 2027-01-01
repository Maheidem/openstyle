import AVFoundation

/// Plays the sound of a meeting: one or two files at the same time.
@MainActor protocol SoundPlayer: AnyObject {
    /// The place in seconds, and whether it plays. Several times in a second while it plays, and at each change.
    var onChange: (Double, Bool) -> Void { get set }
    /// The length in seconds. `nil`: nothing of it can be played.
    func open(_ files: [URL]) async -> Double?
    func play(rate: Double)
    func pause()
    func seek(to seconds: Double)
    /// Nothing plays any more, and no call comes.
    func close()
}

@MainActor final class MacPlayer: SoundPlayer {
    var onChange: (Double, Bool) -> Void = { _, _ in }
    let player = AVPlayer()
    private var ticks: Any?, end: (any NSObjectProtocol)?

    func open(_ files: [URL]) async -> Double? {
        let both = AVMutableComposition()
        for file in files {
            let asset = AVURLAsset(url: file)
            guard let track = try? await asset.loadTracks(withMediaType: .audio).first, let range = try? await track.load(.timeRange), range.duration > .zero else { continue }
            try? both.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)?.insertTimeRange(range, of: track, at: .zero)
        }
        guard both.duration > .zero, !Task.isCancelled else { return nil }
        let item = AVPlayerItem(asset: both)
        item.audioTimePitchAlgorithm = .timeDomain // a faster voice is not higher
        release() // those of the last files
        player.replaceCurrentItem(with: item)
        ticks = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 5), queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.tell() } }
        end = NotificationCenter.default.addObserver(forName: AVPlayerItem.didPlayToEndTimeNotification, object: item, queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.pause(); self?.seek(to: 0) } }
        return both.duration.seconds
    }

    private func release() {
        ticks.map(player.removeTimeObserver)
        end.map(NotificationCenter.default.removeObserver)
        (ticks, end) = (nil, nil)
    }
    private func tell() { onChange(max(0, player.currentTime().seconds), player.rate > 0) }
    func play(rate: Double) { player.rate = Float(rate); tell() }
    func pause() { player.pause(); tell() }
    func seek(to seconds: Double) {
        player.seek(to: CMTime(seconds: seconds, preferredTimescale: 1_000), toleranceBefore: .zero, toleranceAfter: .zero) { [weak self] _ in DispatchQueue.main.async { MainActor.assumeIsolated { self?.tell() } } }
    }
    func close() {
        player.pause()
        release()
        onChange = { _, _ in }
        player.replaceCurrentItem(with: nil)
    }
}
