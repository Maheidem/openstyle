import AVFoundation
import Foundation

enum AudioIOError: Error, LocalizedError {
    case unreadable(String)

    var errorDescription: String? {
        switch self {
        case .unreadable(let msg): return msg
        }
    }
}

enum AudioIO {
    static let targetSampleRate: Double = 16_000

    /// Loads either a raw 16-bit signed LE PCM file (when `pcmSampleRate != nil`)
    /// or a WAV/audio file via AVAudioFile, resampling to 16 kHz mono Float32.
    static func load16kMono(path: String, pcmSampleRate: Int?) throws -> [Float] {
        let url = URL(fileURLWithPath: path)
        if let sr = pcmSampleRate {
            let data = try Data(contentsOf: url)
            let count = data.count / 2
            guard count > 0 else { return [] }
            var floats = [Float](repeating: 0, count: count)
            data.withUnsafeBytes { raw in
                let ptr = raw.bindMemory(to: Int16.self)
                for i in 0..<count {
                    floats[i] = Float(Int16(littleEndian: ptr[i])) / 32768.0
                }
            }
            if sr == 16_000 { return floats }
            return resampleLinear(floats, from: Double(sr), to: targetSampleRate)
        }

        let file = try AVAudioFile(forReading: url)
        let format = file.processingFormat
        let frameCount = AVAudioFrameCount(file.length)
        guard frameCount > 0 else { return [] }

        guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frameCount) else {
            throw AudioIOError.unreadable("Failed to allocate audio buffer")
        }
        try file.read(into: buffer)
        guard let chData = buffer.floatChannelData else {
            throw AudioIOError.unreadable("Missing float channel data in \(path)")
        }

        let frames = Int(buffer.frameLength)
        let channels = Int(format.channelCount)
        var mono = [Float](repeating: 0, count: frames)
        if channels == 1 {
            for i in 0..<frames { mono[i] = chData[0][i] }
        } else {
            let inv = 1.0 / Float(channels)
            for i in 0..<frames {
                var sum: Float = 0
                for c in 0..<channels { sum += chData[c][i] }
                mono[i] = sum * inv
            }
        }

        // Guard against NaN/Inf samples which WhisperNotes rejects.
        for i in 0..<mono.count {
            if !mono[i].isFinite { mono[i] = 0 }
        }

        if abs(format.sampleRate - targetSampleRate) < 1.0 {
            return mono
        }
        return resampleLinear(mono, from: format.sampleRate, to: targetSampleRate)
    }

    private static func resampleLinear(_ input: [Float], from srcRate: Double, to dstRate: Double) -> [Float] {
        guard !input.isEmpty, srcRate > 0, dstRate > 0 else { return [] }
        let ratio = srcRate / dstRate
        let outCount = max(1, Int(Double(input.count) / ratio))
        var out = [Float](repeating: 0, count: outCount)
        let last = input.count - 1
        for i in 0..<outCount {
            let pos = Double(i) * ratio
            let idx = Int(pos)
            let frac = Float(pos - Double(idx))
            let a = input[min(idx, last)]
            let b = input[min(idx + 1, last)]
            out[i] = a + (b - a) * frac
        }
        return out
    }

    /// Splits audio > 35 s into quiet-cut windows (26–30 s) matching WhisperNotes CLI,
    /// returning `(offsetSamples, windowSamples)` pairs.
    static func splitForCohereWindows(_ pcm: [Float]) -> [(offset: Int, samples: [Float])] {
        let maxWindow = 560_000 // 35 s @ 16 kHz
        if pcm.count <= maxWindow {
            return [(0, pcm)]
        }
        var result = [(Int, [Float])]()
        var offset = 0
        while offset < pcm.count {
            let remain = pcm.count - offset
            if remain <= maxWindow {
                result.append((offset, Array(pcm[offset..<pcm.count])))
                break
            }
            let slice = Array(pcm[offset..<(offset + maxWindow)])
            var minEnergy = Double.infinity
            var cut = 30 * 16_000
            for center in stride(from: cut, through: 26 * 16_000, by: -160) {
                var energy = 0.0
                for s in slice[(center - 400)..<(center + 400)] {
                    energy += Double(s) * Double(s)
                }
                if energy < minEnergy {
                    minEnergy = energy
                    cut = center
                }
            }
            result.append((offset, Array(slice.prefix(cut))))
            offset += cut
        }
        return result
    }
}
