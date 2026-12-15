// Copyright 2026 Whisper Notes
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

import Accelerate
import AVFoundation
import Foundation

func readWAV(_ url: URL) throws -> [Float] {
    let handle = try FileHandle(forReadingFrom: url)
    defer { try? handle.close() }
    let header = try handle.read(upToCount: 12) ?? Data()
    guard header.prefix(4) == Data("RIFF".utf8), header.suffix(4) == Data("WAVE".utf8) else {
        throw ExampleError("Expected a RIFF/WAVE file")
    }
    let file = try AVAudioFile(forReading: url)
    let format = file.processingFormat
    guard file.fileFormat.streamDescription.pointee.mFormatID == kAudioFormatLinearPCM,
          format.channelCount == 1, format.sampleRate == 16000, format.commonFormat == .pcmFormatFloat32,
          file.length >= 320, file.length <= 560000,
          let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(file.length)) else {
        throw ExampleError("Expected 16 kHz mono PCM, 320 to 560000 samples")
    }
    try file.read(into: buffer)
    guard Int64(buffer.frameLength) == file.length, let channel = buffer.floatChannelData?[0] else {
        throw ExampleError("Incomplete WAV data")
    }
    return Array(UnsafeBufferPointer(start: channel, count: Int(buffer.frameLength)))
}

// Test zero exactly in the input domain. Do not infer silence from the
// log-energy, a normalized feature, an RMS threshold or the first frames.
func isDigitalSilence(_ audio: [Float]) -> Bool {
    !audio.isEmpty && audio.allSatisfy { ($0.bitPattern & 0x7fff_ffff) == 0 }
}

struct Window {
    let frames: Int
    let slots: Int
    var validEncoder: Int { (frames + 7) / 8 }
    var encoderSlots: Int { (slots + 7) / 8 }

    init(samples: Int, lengths:[Int]=[]) throws {
        guard (320...560000).contains(samples) else { throw ExampleError("Audio length outside 20 ms to 35 s") }
        let n = samples / 160
        frames = n
        slots = lengths.first(where:{$0>=n}) ?? (n <= 501 ? 501 : (n <= 1501 ? 1501 : 3501))
    }
}

struct Frontend {
    private let filters: [Float]
    // Keep the angle, cosine and subtraction in Float, even near the zero endpoints.
    private static let tap: [Float] = (0..<512).map { bin in
        let k = bin - 56
        guard k >= 0 && k < 400 else { return 0 }
        let angle = (2 * Float.pi) * Float(k) / 399
        return (1 - cosf(angle)) / 2
    }

    init(directory: URL) throws {
        let raw = try Data(contentsOf: directory.appendingPathComponent("mel_filters.bin"))
        guard raw.count == 128 * 257 * MemoryLayout<Float>.size else {
            throw ExampleError("Invalid mel filter size")
        }
        var matrix = [Float](repeating: 0, count: 128 * 257)
        _ = matrix.withUnsafeMutableBytes { raw.copyBytes(to: $0) }
        guard matrix.allSatisfy({ $0.isFinite && $0 >= 0 }) else { throw ExampleError("Invalid mel filters") }
        // Rows on disk describe bands. Multiplication needs a row per FFT bin.
        var byBin = [Float](repeating: 0, count: matrix.count)
        vDSP_mtrans(matrix, 1, &byBin, 1, 257, 128)
        filters = byBin
    }

    // Centered STFT produces one more row than the number of active frames.
    // Keep the full matrix for the projection, discard the last row before normalization.
    static func power(_ audio: [Float], window: Window) throws -> [Float] {
        guard audio.count / 160 == window.frames, audio.allSatisfy(\.isFinite),
              let fft = vDSP_create_fftsetup(9, FFTRadix(kFFTRadix2)) else {
            throw ExampleError("Invalid audio or unavailable FFT")
        }
        defer { vDSP_destroy_fftsetup(fft) }
        var padded = [Float](repeating: 0, count: audio.count + 512)
        padded[256] = audio[0]
        for j in 1..<audio.count {
            padded[256 + j] = audio[j] - 0.97 * audio[j - 1]
        }

        var spectrum = [Float](repeating: 0, count: (window.frames + 1) * 257)
        var scratch = [Float](repeating: 0, count: 512)
        scratch.withUnsafeMutableBufferPointer { storage in
            let even = storage.baseAddress!
            let odd = even.advanced(by: 256)
            var packed = DSPSplitComplex(realp: even, imagp: odd)
            for t in 0...window.frames {
                let origin = 160 * t
                for pair in 0..<256 {
                    let j = 2 * pair
                    even[pair] = padded[origin + j] * tap[j]
                    odd[pair] = padded[origin + j + 1] * tap[j + 1]
                }
                vDSP_fft_zrip(fft, &packed, 1, 9, FFTDirection(kFFTDirection_Forward))

                // vDSP packs DC/Nyquist together and doubles the real FFT.
                let row = 257 * t
                let nyquist = odd[0] / 2
                odd[0] = 0
                for bin in 0..<256 {
                    let a = even[bin] / 2
                    let b = odd[bin] / 2
                    spectrum[row + bin] = a * a + b * b
                }
                spectrum[row + 256] = nyquist * nyquist
            }
        }
        return spectrum
    }

    func features(_ audio: [Float], window: Window) throws -> [Float] {
        let spectrum = try Self.power(audio, window: window)
        let n = window.frames
        var mel = [Float](repeating: 0, count: (n + 1) * 128)
        vDSP_mmul(spectrum, 1, filters, 1, &mel, 1, vDSP_Length(n + 1), 128, 257)
        mel.removeLast(128)
        for i in mel.indices { mel[i] = logf(mel[i] + 0x1p-24) }
        for band in 0..<128 {
            var total: Float = 0
            for t in 0..<n { total += mel[t * 128 + band] }
            let mean = total / Float(n)
            var energy: Float = 0
            for t in 0..<n {
                let delta = mel[t * 128 + band] - mean
                energy += delta * delta
            }
            let gain: Float = 1 / ((energy / Float(n - 1)).squareRoot() + 0.00001)
            for t in 0..<n {
                let index = t * 128 + band
                mel[index] = (mel[index] - mean) * gain
            }
        }
        guard mel.allSatisfy(\.isFinite) else { throw ExampleError("Non-finite audio features") }
        return mel
    }
}
