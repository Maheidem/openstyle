import AVFoundation

/// The tones at the start and at the end of a recording: those of the Electron app (`pill-tones.ts`).
enum Cue: CaseIterable {
    case start, stop

    var hertz: Double { self == .start ? 347 : 255 }

    /// 125 ms, with a soft start and end.
    var wav: Data {
        let rate = 44_100.0, seconds = 0.125, attack = 0.02
        var samples = Data()
        for i in 0..<Int(rate * seconds) {
            let t = Double(i) / rate
            let volume = t < attack ? 0.16 * t / attack : 0.16 * pow(0.001 / 0.16, (t - attack) / (seconds - attack))
            withUnsafeBytes(of: Int16(32_767 * volume * sin(2 * .pi * hertz * t)).littleEndian) { samples.append(contentsOf: $0) }
        }
        return WavFile.header(UInt32(samples.count), rate: UInt32(rate)) + samples
    }
}

final class Cues {
    private let players = Dictionary(uniqueKeysWithValues: Cue.allCases.map { ($0, try? AVAudioPlayer(data: $0.wav)) })

    func play(_ cue: Cue) {
        guard let player = players[cue] ?? nil else { return }
        player.currentTime = 0
        player.play()
    }
}
