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

struct TimingInput {
    let window: Window
    let features: MLMultiArray
    let mask: MLMultiArray
    let timestampHidden: MLMultiArray
    let boundaryHidden: MLMultiArray
}

struct TimedWord: Encodable {
    let text: String
    let anchor_text: String
    let leading_space: Bool
    let start: Double
    let end: Double
    let ctc_start: Double
    let ctc_end: Double

    init(_ target: TargetWord, time: Span, ctc: Span) {
        text = target.text
        anchor_text = target.anchorText
        leading_space = target.leadingSpace
        start = Double(time.start) / 100
        end = Double(time.end) / 100
        ctc_start = Double(ctc.start) / 100
        ctc_end = Double(ctc.end) / 100
    }
}

struct Timing {
    enum Status: String, Encodable {
        case empty, boundary, ctcOnly = "ctc_only", unaligned
    }
    let status: Status
    let words: [TimedWord]
    let copies: Int
    let warning: String?
}

struct WordTimer {
    private let ctc: SparseProjection
    private let boundary: MLModel

    init(directory: URL, boundaryURL: URL) throws {
        let url = directory.appendingPathComponent("NanoCTC.bf16")
        ctc = try SparseProjection(data: Data(contentsOf: url, options: .mappedIfSafe))
        let cfg = MLModelConfiguration()
        cfg.computeUnits = .cpuOnly
        boundary = try MLModel(contentsOf: boundaryURL, configuration: cfg)
    }

    private func anchors(_ input: TimingInput, _ words: [TargetWord],
                         labels: [Int], copies: Int) throws -> [Span] {
        let classes = [TimingVocabulary.blank] + Set(labels).sorted()
        let column = Dictionary(uniqueKeysWithValues: classes.enumerated().map { ($0.element, $0.offset) })
        let targets = labels.compactMap { column[$0] }
        guard targets.count == labels.count else { throw ExampleError("Unknown CTC class") }
        let h = try validRows(input.timestampHidden, count: input.window.validEncoder, width: 768)
        let scores = try ctc.logits(h, classes: classes)
        let spans = try CTC.viterbi(scores, columns: classes.count, targets: targets, copies: copies)
        var next = 0
        var result = [Span]()
        for word in words {
            let first = spans[next]
            next += word.labels.count
            let last = spans[next - 1]
            guard first.start < input.window.frames else {
                throw ExampleError("A split frame would put a word outside the audio")
            }
            result.append(Span(start: first.start, end: last.end))
        }
        return result
    }

    private func refine(_ input: TimingInput, _ raw: [Span]) throws -> [Span]? {
        let result = try predict(boundary, [
            "features": input.features, "feature_mask": input.mask, "boundary_hidden": input.boundaryHidden
        ])
        let values = try output(result, "boundary_logits", [1, input.window.slots, 2], type: .float32)
        let logits = try validRows(values, count: input.window.frames, width: 2)
        return try Boundaries.refine(raw, logits: logits)
    }

    // Timing failure should not discard a successfully decoded transcript.
    func align(_ input: TimingInput, words: [TargetWord]) -> Timing {
        let labels = words.flatMap(\.labels)
        if labels.isEmpty { return Timing(status: .empty, words: [], copies: 0, warning: nil) }
        guard let copies = CTC.copies(labels: labels, frames: input.window.validEncoder) else {
            return Timing(status: .unaligned, words: [], copies: 0, warning: "Too few CTC frames")
        }
        let raw: [Span]
        do {
            raw = try anchors(input, words, labels: labels, copies: copies)
        } catch {
            let message = (error as? ExampleError)?.description ?? "CTC projection or alignment failed"
            return Timing(status: .unaligned, words: [], copies: copies, warning: message)
        }
        // The reference uses the unclipped final anchor for the distance
        // penalty, but clips the CTC-only output to the actual mel duration.
        let capped = raw.map { Span(start: $0.start, end: min($0.end, input.window.frames)) }
        var times = capped
        var warning: String?
        do {
            if let refined = try refine(input, raw) {
                times = refined
            } else {
                warning = "No ordered placement satisfies the minimum duration"
            }
        } catch {
            warning = (error as? ExampleError)?.description ?? "Boundary model inference failed"
        }
        let timed = words.indices.map { TimedWord(words[$0], time: times[$0], ctc: capped[$0]) }
        return Timing(status: warning == nil ? .boundary : .ctcOnly, words: timed,
                      copies: copies, warning: warning)
    }
}
