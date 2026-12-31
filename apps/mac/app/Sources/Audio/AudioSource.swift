import AVFoundation

/// Gives sound in the format of the device. The tests give their own sound and never open a microphone.
protocol AudioSource: AnyObject {
    /// `receive` can run on each thread. The buffer is only valid during the call.
    func start(_ receive: @escaping (AVAudioPCMBuffer) -> Void) throws
    /// After this, `receive` is not called again.
    func stop()
}

enum AudioError: Error { case microphoneNotAllowed, noMicrophone, format }

/// The microphone that macOS uses by default.
final class Microphone: AudioSource {
    private let engine = AVAudioEngine()
    private var change: NSObjectProtocol?

    static var allowed: Bool { AVCaptureDevice.authorizationStatus(for: .audio) == .authorized }

    /// It never shows the question of macOS. The app asks at a moment that the person understands.
    func start(_ receive: @escaping (AVAudioPCMBuffer) -> Void) throws {
        guard Self.allowed else { throw AudioError.microphoneNotAllowed }
        try tap(receive)
        // Another device or rate, for example a headset: the engine stops and the old tap has the wrong format.
        change = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { [weak self] _ in
            guard let self, change != nil else { return }
            engine.inputNode.removeTap(onBus: 0)
            try? tap(receive)
        }
    }

    private func tap(_ receive: @escaping (AVAudioPCMBuffer) -> Void) throws {
        let format = engine.inputNode.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw AudioError.noMicrophone }
        engine.inputNode.installTap(onBus: 0, bufferSize: AVAudioFrameCount(format.sampleRate / 10), format: format) { buffer, _ in receive(buffer) }
        try engine.start()
    }

    func stop() {
        change.map(NotificationCenter.default.removeObserver)
        change = nil
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
    }
}
