import AVFoundation
@testable import Openstyle

/// A tone of 440 Hz, as a device gives it. `voice` has many overtones, as a person has.
final class Tone: AudioSource {
    var receive: ((AVAudioPCMBuffer) -> Void)?
    var error: Error?
    private(set) var stopped = false

    func start(_ receive: @escaping (AVAudioPCMBuffer) -> Void) throws {
        if let error { throw error }
        self.receive = receive
    }
    func stop() { stopped = true; receive = nil }

    private static func wave(_ time: Double, _ voice: Bool) -> Double {
        guard voice else { return sin(2 * .pi * 440 * time) }
        var sum = 0.0
        for k in 1...24 { sum += sin(2 * .pi * 150 * Double(k) * time) / Double(k) }
        return sum / 2
    }

    /// `levels` has one value for each channel.
    func play(seconds: Double, rate: Double, levels: [Float], voice: Bool = false) {
        let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: AVAudioChannelCount(levels.count))!
        var at = 0, left = Int(seconds * rate)
        while left > 0 {
            let n = min(left, 1_024), b = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1_024)!
            b.frameLength = AVAudioFrameCount(n)
            for (c, level) in levels.enumerated() { for i in 0..<n { b.floatChannelData![c][i] = level * Float(Self.wave(Double(at + i) / rate, voice)) } }
            receive?(b)
            for c in levels.indices { for i in 0..<n { b.floatChannelData![c][i] = 1 } } // a device uses its buffer again
            at += n; left -= n
        }
    }
}
