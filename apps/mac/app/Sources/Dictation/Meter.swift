import Accelerate

/// The bars of the Voice Pill from the sound of the recorder: those of the Electron app (`pill-waveform.ts` and its analyser). They show real sound and nothing else.
struct Meter {
    static let bars = 10
    /// Each bar holds 75 ms.
    static let samples = 1_200
    /// A level below this is the noise of the room.
    static let floor = 0.05

    private static let size = 512
    private static let transform = vDSP.DFT(count: size, direction: .forward, transformType: .complexComplex, ofType: Float.self)!
    private static let window = vDSP.window(ofType: Float.self, usingSequence: .blackman, count: size, isHalfWindow: false)
    /// 80 to 4000 Hz: the voice.
    private static let voice = Int(80 * Double(size) / Recorder.rate)..<Int(4_000 * Double(size) / Recorder.rate)

    private(set) var levels = [Double](repeating: 0, count: bars)
    /// Seconds without a voice.
    private(set) var silence = 0.0
    private var rest: [Float] = []

    /// `chunk`: PCM16 at 16 kHz.
    mutating func take(_ chunk: Data) {
        rest += chunk.withUnsafeBytes { vDSP.integerToFloatingPoint($0.bindMemory(to: Int16.self), floatingPointType: Float.self) }
        while rest.count >= Self.samples {
            let part = Array(rest.prefix(Self.samples))
            rest.removeFirst(Self.samples)
            // The loudest moment, so that a short syllable does not go lost.
            let level = stride(from: 0, through: Self.samples - Self.size, by: Self.size / 2).map { Self.level(Array(part[$0..<$0 + Self.size])) }.max() ?? 0
            // A loud voice is at the flat end of the curve. Without this variation, all bars would be equal. Silence stays 0.
            levels = levels.dropFirst() + [Self.height(level * .random(in: 0.65...1.35)) * .random(in: 0.86...1)]
            silence = level > Self.floor ? 0 : silence + Double(Self.samples) / Recorder.rate
        }
    }

    /// The mean of the voice band on the scale of `getByteFrequencyData`: -100 dB is 0 and -30 dB is 1.
    static func level(_ samples: [Float]) -> Double {
        let input = vDSP.multiply(vDSP.multiply(1 / 32_768, samples), window)
        let (real, imaginary) = transform.transform(inputReal: input, inputImaginary: [Float](repeating: 0, count: size))
        let values = voice.map { i in
            let strength = hypot(Double(real[i]), Double(imaginary[i])) / Double(size)
            return min(max((20 * log10(max(strength, 1e-12)) + 100) / 70, 0), 1)
        }
        return values.reduce(0, +) / Double(values.count)
    }

    /// Steep for a quiet voice, then flat, so that a loud one does not hit the top.
    static func height(_ level: Double) -> Double { 0.82 * (1 - exp(-8 * max(0, level - floor))) }
}
