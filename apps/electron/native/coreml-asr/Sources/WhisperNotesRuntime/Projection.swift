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
import CoreML
import Foundation

// Read only the valid prefix, including for non-contiguous Core ML outputs.
func validRows(_ x: MLMultiArray, count: Int, width: Int) throws -> [Float] {
    let dims = x.shape.map(\.intValue)
    guard dims.count == 3, dims[0] == 1, count > 0, count <= dims[1], width > 0,
          dims[2] == width, x.dataType == .float16 || x.dataType == .float32 else {
        throw ExampleError("Invalid time-head output")
    }
    let steps = x.strides.map(\.intValue)
    func copy<T: BinaryFloatingPoint>(_ pointer: UnsafePointer<T>) -> [Float] {
        var out = [Float](repeating: 0, count: count * width)
        for i in 0..<count {
            for j in 0..<width {
                out[i * width + j] = Float(pointer[i * steps[1] + j * steps[2]])
            }
        }
        return out
    }
    let values = withExtendedLifetime(x) {
        x.dataType == .float16
            ? copy(x.dataPointer.assumingMemoryBound(to: Float16.self))
            : copy(x.dataPointer.assumingMemoryBound(to: Float.self))
    }
    guard values.allSatisfy(\.isFinite) else { throw ExampleError("Non-finite time-head value") }
    return values
}

// Each little-endian BF16 record holds the weights followed by the bias.
// Gather just the requested rows and multiply a [frames, width] Float matrix
// by their transpose. The full 14,965-way softmax is never materialized.
struct SparseProjection {
    private let data: Data
    private let rows: Int
    private let width: Int

    init(data: Data, rows: Int = TimingVocabulary.blank + 1, width: Int = 768) throws {
        guard (2...14965).contains(rows), (1...768).contains(width),
              data.count == 2 * rows * (width + 1) else {
            throw ExampleError("Invalid BF16 projection file")
        }
        self.data = data
        self.rows = rows
        self.width = width
    }

    func logits(_ input: [Float], classes: [Int]) throws -> [Float] {
        let frames = input.count / width
        let count = classes.count
        guard input.count == frames * width, (1...438).contains(frames),
              input.allSatisfy(\.isFinite), (2...rows).contains(count),
              classes.allSatisfy({ (0..<rows).contains($0) }), Set(classes).count == count else {
            throw ExampleError("Invalid sparse projection request")
        }
        var w = [Float](repeating: 0, count: count * width)
        var bias = [Float](repeating: 0, count: count)
        try data.withUnsafeBytes { (raw: UnsafeRawBufferPointer) in
            func read(_ index: Int) -> Float {
                let high = UInt32(raw[2 * index + 1]) << 24
                return Float(bitPattern: high | (UInt32(raw[2 * index]) << 16))
            }
            for (i, id) in classes.enumerated() {
                let row = id * (width + 1)
                for c in 0..<width { w[i * width + c] = read(row + c) }
                bias[i] = read(row + width)
            }
            guard w.allSatisfy(\.isFinite), bias.allSatisfy(\.isFinite) else {
                throw ExampleError("Invalid BF16 weight or bias")
            }
        }
        var scores = [Float](repeating: 0, count: frames * count)
        cblas_sgemm(CblasRowMajor, CblasNoTrans, CblasTrans,
                    Int32(frames), Int32(count), Int32(width), 1, input, Int32(width),
                    w, Int32(width), 0, &scores, Int32(count))
        for t in 0..<frames {
            for i in classes.indices { scores[t * count + i] += bias[i] }
        }
        guard scores.allSatisfy(\.isFinite) else { throw ExampleError("Non-finite CTC score") }
        return scores
    }
}
