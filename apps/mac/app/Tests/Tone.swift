import AVFoundation
@testable import Openstyle

/// A tone of 440 Hz, as a device gives it.
final class Tone: AudioSource {
    var receive: ((AVAudioPCMBuffer) -> Void)?
    var error: Error?
    private(set) var stopped = false

    func start(_ receive: @escaping (AVAudioPCMBuffer) -> Void) throws {
        if let error { throw error }
        self.receive = receive
    }
    func stop() { stopped = true; receive = nil }

    /// `levels` has one value for each channel.
    func play(seconds: Double, rate: Double, levels: [Float]) {
        let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: AVAudioChannelCount(levels.count))!
        var at = 0, left = Int(seconds * rate)
        while left > 0 {
            let n = min(left, 1_024), b = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1_024)!
            b.frameLength = AVAudioFrameCount(n)
            for (c, level) in levels.enumerated() { for i in 0..<n { b.floatChannelData![c][i] = level * Float(sin(2 * .pi * 440 * Double(at + i) / rate)) } }
            receive?(b)
            for c in levels.indices { for i in 0..<n { b.floatChannelData![c][i] = 1 } } // a device uses its buffer again
            at += n; left -= n
        }
    }
}
