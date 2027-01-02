import AVFoundation

/// Plays some seconds of a voice from memory. Nothing of it goes into a file.
@MainActor protocol SamplePlayer: AnyObject {
    /// False: it cannot be played.
    func play(_ wav: Data, ended: @escaping () -> Void) -> Bool
    func stop()
}

@MainActor final class MacSamplePlayer: NSObject, SamplePlayer, AVAudioPlayerDelegate {
    private var player: AVAudioPlayer?, ended: () -> Void = {}

    func play(_ wav: Data, ended: @escaping () -> Void) -> Bool {
        stop()
        guard let player = try? AVAudioPlayer(data: wav) else { return false }
        player.delegate = self
        (self.player, self.ended) = (player, ended)
        return player.play()
    }
    func stop() {
        player?.stop()
        (player, ended) = (nil, {})
    }
    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        let done = ObjectIdentifier(player)
        DispatchQueue.main.async { MainActor.assumeIsolated { if self.player.map(ObjectIdentifier.init) == done { self.ended() } } }
    }
}
