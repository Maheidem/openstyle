// Whisper Notes, modified 2026-12-14. Adds a clock read at the first token.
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

import CoreML
import Foundation

// We allocate our own inputs densely. Core ML is free to use other strides
// for its outputs, even when the logical shapes are identical.
func zeros(_ dims: [Int], _ type: MLMultiArrayDataType) throws -> MLMultiArray {
    let result = try MLMultiArray(shape: dims.map { NSNumber(value: $0) }, dataType: type)
    var step = 1
    for i in dims.indices.reversed() {
        guard dims[i] == 1 || result.strides[i].intValue == step else {
            throw ExampleError("Unexpected input tensor layout")
        }
        step *= dims[i]
    }
    memset(result.dataPointer, 0, step * (type == .float16 ? 2 : 4))
    return result
}

func output(_ result: MLFeatureProvider, _ name: String, _ dims: [Int],
                    type: MLMultiArrayDataType = .float16) throws -> MLMultiArray {
    guard let tensor = result.featureValue(for: name)?.multiArrayValue,
          tensor.dataType == type, tensor.shape.map(\.intValue) == dims else {
        throw ExampleError("Unexpected output for \(name)")
    }
    return tensor
}

func predict(_ model: MLModel, _ inputs: [String: MLMultiArray]) throws -> MLFeatureProvider {
    let features = inputs.mapValues { MLFeatureValue(multiArray: $0) }
    return try model.prediction(from: MLDictionaryFeatureProvider(dictionary: features))
}

func argmax(_ logits: MLMultiArray) throws -> Int {
    let stride = logits.strides[1].intValue
    return try withExtendedLifetime(logits) {
        let data = logits.dataPointer.assumingMemoryBound(to: Float.self)
        var best = 0
        for id in 0..<16384 {
            let value = data[id * stride]
            guard value.isFinite else { throw ExampleError("Non-finite decoder score") }
            if value > data[best * stride] { best = id }
        }
        return best
    }
}

struct DecoderCache {
    init(verified:BlockCall){keys=verified.keys;values=verified.values}
    let keys: MLMultiArray
    let values: MLMultiArray

    init() throws {
        keys = try zeros([4, 4, 351, 128], .float16)
        values = try zeros([4, 4, 351, 128], .float16)
    }

    // One prefill writes six adjacent positions per head. Then each step
    // writes just its own position. No prediction reads position 351 later.
    func append(_ chunk: MLMultiArray, to cache: MLMultiArray, position: Int) throws {
        let count = position == 0 ? 6 : 1
        guard (0...351).contains(position),
              chunk.shape.map(\.intValue) == [4, 4, count, 128], chunk.dataType == .float16 else {
            throw ExampleError("Invalid cache update")
        }
        if position == 351 { return }
        let strides = chunk.strides.map(\.intValue)
        try withExtendedLifetime((chunk, cache)) {
            let src = chunk.dataPointer.assumingMemoryBound(to: Float16.self)
            let dst = cache.dataPointer.assumingMemoryBound(to: Float16.self)
            for layer in 0..<4 {
                for head in 0..<4 {
                    for t in 0..<count {
                        let from = layer * strides[0] + head * strides[1] + t * strides[2]
                        let to = ((layer * 4 + head) * 351 + position + t) * 128
                        for k in 0..<128 {
                            let x = src[from + k * strides[3]]
                            guard x.isFinite else { throw ExampleError("Non-finite decoder cache") }
                            dst[to + k] = x
                        }
                    }
                }
            }
        }
    }

    func consume(_ result: MLFeatureProvider, at position: Int) throws -> Int {
        let dims = [4, 4, position == 0 ? 6 : 1, 128]
        try append(output(result, "new_keys", dims), to: keys, position: position)
        try append(output(result, "new_values", dims), to: values, position: position)
        return try argmax(output(result, "logits", [1, 16384], type: .float32))
    }
}

struct Recognition {
    let ids: [Int]
    let truncated: Bool

    static func greedy(first: Int, step: (Int, Int) throws -> Int) rethrows -> Recognition {
        var next = first
        var ids = [Int]()
        for position in 6...351 {
            if next == 3 { break }
            ids.append(next)
            next = try step(next, position)
        }
        // The final prediction may itself be EOS. Keep the last piece otherwise.
        if next != 3 { ids.append(next) }
        return Recognition(ids: ids, truncated: next != 3)
    }
}

struct Recognizer {
    let encoder: MLModel
    private let projection: MLModel
    let prefill: MLModel
    let step: MLModel
    let timer: WordTimer

    init(directory: URL, encoderURL: URL, projectionURL: URL, decoderURL: URL, boundaryURL: URL, trial:Trial?=nil,frontier:URL?=nil) throws {
        func load(_ url: URL, _ name: String? = nil) throws -> MLModel {
            let config = MLModelConfiguration()
            config.computeUnits = .cpuAndNeuralEngine
            if let name { config.functionName = name }
            return try MLModel(contentsOf: url, configuration: config)
        }
        if let trial=trial {encoder=try trial.encoder(encoderURL)}else{encoder=try load(encoderURL)}
        projection = try load(projectionURL)
        prefill = try load(decoderURL, "prefill")
        if let opt=trial,let url=frontier {
            let cc=MLModelConfiguration()
            cc.computeUnits=opt.units
            cc.functionName=opt.decoder
            let original=opt.decoder=="main"
            step=try MLModel(contentsOf:original ? decoderURL:url,configuration:cc)
        }else{step=try load(decoderURL,"main")}
        timer = try WordTimer(directory: directory, boundaryURL: boundaryURL)
    }

    func encode(_ mel: [Float], _ window: Window, chosen:MLModel?=nil) throws -> ([String: MLMultiArray], TimingInput) {
        guard mel.count == window.frames * 128 else { throw ExampleError("Unexpected mel length") }
        let x = try zeros([1, window.slots, 128], .float32)
        let mask = try zeros([1, window.slots], .float32)
        mel.withUnsafeBufferPointer { values in
            x.dataPointer.assumingMemoryBound(to: Float.self).update(from: values.baseAddress!, count: values.count)
        }
        for t in 0..<window.frames { mask[t] = NSNumber(value: 1) }
        let encoded = try predict(chosen ?? encoder, ["features": x, "feature_mask": mask])
        let hidden = try output(encoded, "encoder_hidden", [1, window.encoderSlots, 768])
        let strides = hidden.strides.map(\.intValue)
        let padded = try zeros([1, 438, 768], .float16)
        try withExtendedLifetime(hidden) {
            let src = hidden.dataPointer.assumingMemoryBound(to: Float16.self)
            let dst = padded.dataPointer.assumingMemoryBound(to: Float16.self)
            for t in 0..<window.validEncoder {
                for c in 0..<768 {
                    let value = src[t * strides[1] + c * strides[2]]
                    guard value.isFinite else { throw ExampleError("Non-finite encoder output") }
                    dst[t * 768 + c] = value
                }
            }
        }
        let cross = try predict(projection, ["encoder_hidden": padded])
        let bias = try zeros([1, 438], .float16)
        for t in window.validEncoder..<438 { bias[t] = NSNumber(value: -10000) }
        let dims = [1, window.encoderSlots, 768]
        let timing = TimingInput(window: window, features: x, mask: mask,
                                 timestampHidden: try output(encoded, "timestamp_hidden", dims),
                                 boundaryHidden: try output(encoded, "boundary_hidden", dims))
        let context = [
            "cross_keys": try output(cross, "cross_keys", [4, 8, 128, 438]),
            "cross_values": try output(cross, "cross_values", [4, 8, 438, 128]),
            "cross_bias": bias
        ]
        return (context, timing)
    }

    func decode(_ mel: [Float], window: Window, prompt: [Int], chosen:MLModel?=nil,stock:MLModel?=nil) throws -> (Recognition, TimingInput) {
        guard prompt.count == 6 else { throw ExampleError("Expected a six-token prompt") }
        let (cross, timing) = try autoreleasepool { try encode(mel, window,chosen:chosen) }
        let state = try DecoderCache()
        let prefix = try zeros([6], .int32)
        for i in prompt.indices { prefix[i] = NSNumber(value: prompt[i]) }
        let first = try autoreleasepool {
            var context = cross
            context["prompt"] = prefix
            return try state.consume(predict(prefill, context), at: 0)
        }
        firstClock = stamp()
        let token = try zeros([1], .int32)
        let position = try zeros([1], .int32)
        var inputs = cross
        inputs["token"] = token
        inputs["position"] = position
        inputs["self_keys"] = state.keys
        inputs["self_values"] = state.values
        let decoded = try Recognition.greedy(first: first) { next, p in
            token[0] = NSNumber(value: next)
            position[0] = NSNumber(value: p)
            return try autoreleasepool { try state.consume(predict(stock ?? step, inputs), at: p) }
        }
        return (decoded, timing)
    }
}

// Compiling source packages is convenient for a one-off example. A caller
// that already compiled the four packages can pass that folder directly.
// Lazily prepare the models only when a non-silent request reaches the decoder.
func withRecognizer(_ dir: URL, body: (() throws -> Recognizer) throws -> Void) throws {
    let names = ["CohereEncoder", "NanoCrossKV", "NanoDecoderStep", "NanoBoundary"]
    let sources = names.map { dir.appendingPathComponent($0 + ".mlpackage") }
    var compiled = names.map { dir.appendingPathComponent($0 + ".mlmodelc") }
    var temporary = [URL]()
    defer {
        for url in temporary { try? FileManager.default.removeItem(at: url) }
    }
    var instance: Recognizer?
    func acquire() throws -> Recognizer {
        if let instance { return instance }
        if sources.allSatisfy({ FileManager.default.fileExists(atPath: $0.path) }) {
            for url in sources {
                temporary.append(try MLModel.compileModel(at: url))
            }
            compiled = temporary
        } else if !compiled.allSatisfy({ FileManager.default.fileExists(atPath: $0.path) }) {
            throw ExampleError("Expected a complete set of encoder, cross-KV, decoder and boundary models")
        }
        let result = try Recognizer(directory: dir, encoderURL: compiled[0], projectionURL: compiled[1],
                                    decoderURL: compiled[2], boundaryURL: compiled[3])
        instance = result
        return result
    }
    defer { instance = nil }
    try autoreleasepool { try body(acquire) }
}

private extension DecoderCache {
    func importPrefix(_ result: MLFeatureProvider, width: Int, count: Int) throws {
        guard count >= 6 && count <= width && width <= 351 else { throw ExampleError("Invalid prefix") }
        for (name, cache) in [("new_keys",keys),("new_values",values)] {
            let chunk = try output(result,name,[4,4,width,128])
            let s = chunk.strides.map(\.intValue)
            try withExtendedLifetime((chunk,cache)) {
                let src = chunk.dataPointer.assumingMemoryBound(to: Float16.self)
                let dst = cache.dataPointer.assumingMemoryBound(to: Float16.self)
                for h in 0..<16 {
                    let start = (h/4)*s[0] + (h%4)*s[1]
                    let to = dst + h*351*128
                    for t in 0..<count {
                        let row = src + start + t*s[2]
                        for k in 0..<128 {
                            let v = row[k*s[3]]
                            guard v.isFinite else { throw ExampleError("Nonfinite prefix cache") }
                            to[t*128+k] = v
                        }
                    }
                }
            }
        }
    }
}

/// One verifier per width, loaded on demand. Use only on a single serial queue.
/// The draft is a proposal, never an enforced prefix. No KV crosses audio updates.
final class DraftVerifier {
    private var loaded = [Int:MLModel]()
    private(set) var verifications = [48:0,128:0]
    private let url: URL
    init(_ url: URL) { self.url = url }

    func adopt(_ available: [Int:MLModel]) {
        for (width, model) in available { loaded[width] = model }
    }
    func isReady(_ width:Int) -> Bool { loaded[width] != nil }

    func model(_ width: Int) throws -> MLModel {
        guard width == 48 || width == 128 else { throw ExampleError("Unsupported verification width") }
        if let v = loaded[width] { return v }
        let c = MLModelConfiguration()
        c.computeUnits = .cpuAndNeuralEngine
        c.functionName = width == 48 ? "verify" : "verify128"
        let v = try MLModel(contentsOf: url, configuration: c)
        loaded[width] = v
        return v
    }

    func propose(prompt: [Int], prior: [Int], cross: [String:MLMultiArray],
                 cache: DecoderCache, width: Int) throws -> (accepted: Int, next: Int) {
        guard width==48 || width==128 else {throw ExampleError("Invalid verification shape")}
        let n = min(prior.count, width-6)
        let tokens = try zeros([width],.int32)
        for (i,id) in (prompt+prior.prefix(n)).enumerated() {
            guard (0..<16384).contains(id) else { throw ExampleError("Invalid proposal ID") }
            tokens[i] = NSNumber(value:id)
        }
        var inputs = cross
        inputs["prompt"] = tokens
        let result = try predict(model(width),inputs)
        let winners = try output(result,"winners",[width],type:.int32)
        // Position 5 is the last prompt input and predicts token zero.
        for i in 0...n {
            let next = winners[5+i].intValue
            guard (0..<16384).contains(next) else { throw ExampleError("Invalid winner") }
            if i == n || next != prior[i] {
                // Never copy a mismatched proposed token or padded future positions.
                try cache.importPrefix(result,width:width,count:6+i)
                verifications[width, default:0] += 1
                return (i,next)
            }
        }
        throw ExampleError("Incomplete verification")
    }
}

extension Recognizer {
    /// Fresh acoustic context, causal verification and ordinary greedy continuation.
    /// Not numerically guaranteed equivalent to one-token greedy on every accelerator.
    func partial(_ mel: [Float], window: Window, prompt: [Int], prior: [Int],
                 verifier: DraftVerifier?, width: Int) throws -> (ids: [Int], accepted: Int, capped: Bool) {
        guard prompt.count == 6 && prior.count <= 345 else { throw ExampleError("Bad prefix") }
        let cross = try autoreleasepool { try encode(mel,window).0 }
        let state = try DecoderCache()
        let pair: (Int, Int) = try autoreleasepool {
            if let verifier, prior.count >= 4 {
                return try verifier.propose(prompt:prompt,prior:prior,cross:cross,cache:state,width:width)
            }
            let list = try zeros([6],.int32)
            for i in prompt.indices { list[i] = NSNumber(value:prompt[i]) }
            var inputs = cross
            inputs["prompt"] = list
            return try (0,state.consume(predict(prefill,inputs),at:0))
        }
        let token = try zeros([1],.int32)
        let position = try zeros([1],.int32)
        var ctx = cross
        ctx["token"] = token
        ctx["position"] = position
        ctx["self_keys"] = state.keys
        ctx["self_values"] = state.values
        let limit = min(345,15*window.frames/100+10)
        var ids = Array(prior.prefix(pair.0))
        var next = pair.1
        while next != 3 && ids.count < limit {
            try Task.checkCancellation()
            let p = 6+ids.count
            token[0] = NSNumber(value:next)
            position[0] = NSNumber(value:p)
            ids.append(next)
            next = try autoreleasepool { try state.consume(predict(step,ctx),at:p) }
        }
        return (ids,pair.0,next != 3)
    }
}
