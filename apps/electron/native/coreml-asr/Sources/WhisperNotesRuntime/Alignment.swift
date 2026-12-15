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

import Foundation

// Half-open interval. Units are the original 10 ms mel hops throughout.
struct Span: Equatable {
    let start: Int
    let end: Int
}

enum CTC {
    // One frame per label and an intervening blank between equal neighbors.
    // For fast speech the single-window reference permits two copies of each
    // encoder frame, preserving its total duration.
    static func copies(labels: [Int], frames: Int) -> Int? {
        guard !labels.isEmpty, (1...438).contains(frames) else { return nil }
        var need = labels.count
        for i in labels.indices.dropFirst() where labels[i] == labels[i - 1] { need += 1 }
        if need <= frames { return 1 }
        return need <= 2 * frames ? 2 : nil
    }

    // scores[t,0] is blank. The remaining columns correspond to distinct
    // transcript labels. Each target is its column index, never the class ID.
    // Every path visits exactly one state per frame, so the log-softmax
    // normalizer is a path-independent additive constant and can be omitted.
    static func viterbi(_ scores: [Float], columns: Int, targets: [Int], copies: Int) throws -> [Span] {
        guard columns >= 2, scores.count.isMultiple(of: columns),
              (1...438).contains(scores.count / columns), scores.allSatisfy(\.isFinite),
              targets.allSatisfy({ $0 > 0 && $0 < columns }),
              Self.copies(labels: targets, frames: scores.count / columns) == copies else {
            throw ExampleError("Invalid sparse CTC inputs")
        }
        let step = 8 / copies
        let frames = scores.count / columns * copies
        let states = 2 * targets.count + 1
        let emitted = (0..<states).map { $0.isMultiple(of: 2) ? 0 : targets[$0 / 2] }
        var trace = [UInt8](repeating: 0, count: frames * states)
        var prev = [Double](repeating: -.infinity, count: states)
        var curr = prev
        prev[0] = 0
        for t in 0..<frames {
            let row = t / copies * columns
            for s in 0..<states {
                var from = s
                if s >= 1, prev[s - 1] > prev[from] { from = s - 1 }
                if s >= 3, emitted[s] != 0, emitted[s] != emitted[s - 2],
                   prev[s - 2] > prev[from] { from = s - 2 }
                curr[s] = prev[from] + Double(scores[row + emitted[s]])
                trace[t * states + s] = UInt8(s - from)
            }
            swap(&prev, &curr)
        }
        var state = states - 2
        if prev[state + 1] > prev[state] { state += 1 }
        guard prev[state].isFinite else { throw ExampleError("CTC has no complete path") }
        var spans = [Span](repeating: Span(start: 0, end: 0), count: targets.count)
        for t in (0..<frames).reversed() {
            if emitted[state] != 0 {
                let i = state / 2
                spans[i] = Span(start: t * step, end: max((t + 1) * step, spans[i].end))
            }
            state -= Int(trace[t * states + state])
        }
        guard state == 0, spans.allSatisfy({ $0.end > $0.start }) else {
            throw ExampleError("Invalid CTC backtrace")
        }
        return spans
    }
}

enum Boundaries {
    static let radius = 48
    static let duration = 6
    static let penalty = 0.05

    private struct Node {
        let frame: Int
        let score: Double
        let parent: Int
    }

    // Ordered optimization over alternating start/end decisions. As candidate
    // frames increase, the set of eligible predecessors only grows. Retaining
    // its best score takes constant amortized time per candidate.
    static func refine(_ anchors: [Span], logits: [Float]) throws -> [Span]? {
        guard !logits.isEmpty, logits.count.isMultiple(of: 2), logits.allSatisfy(\.isFinite),
              anchors.allSatisfy({ $0.start >= 0 && $0.start < $0.end && $0.end <= 438 * 8 }) else {
            throw ExampleError("Invalid boundary inputs")
        }
        if anchors.isEmpty { return [] }
        let n = logits.count / 2
        if anchors.count * duration > n { return nil }
        let evidence = logits.map { value -> Double in
            let x = Double(value)
            return min(x, 0) - log1p(exp(-abs(x)))
        }
        var layers = [[Node]]()
        for index in 0..<(2 * anchors.count) {
            let channel = index % 2
            let word = anchors[index / 2]
            let center = channel == 0 ? word.start : word.end
            let gap = channel == 0 ? 0 : duration
            let low = max(0, center - radius)
            let high = min(n, center + radius)
            guard low <= high else { return nil }

            let previous = layers.last ?? [Node(frame: 0, score: 0, parent: -1)]
            var layer = [Node]()
            var cursor = 0
            var best = -1
            for frame in low...high {
                while cursor < previous.count && previous[cursor].frame <= frame - gap {
                    if best < 0 || previous[cursor].score > previous[best].score { best = cursor }
                    cursor += 1
                }
                guard best >= 0 else { continue }
                // There is a valid exclusive end at n. It shares evidence with n-1.
                let logP = evidence[2 * min(frame, n - 1) + channel]
                let score = previous[best].score + logP - penalty * Double(abs(frame - center))
                layer.append(Node(frame: frame, score: score, parent: best))
            }
            guard !layer.isEmpty else { return nil }
            layers.append(layer)
        }
        guard let last = layers.last else { return nil }
        var best = 0
        for j in last.indices where last[j].score > last[best].score { best = j }
        var path = [Int](repeating: 0, count: layers.count)
        for i in layers.indices.reversed() {
            let node = layers[i][best]
            path[i] = node.frame
            best = node.parent
        }
        return anchors.indices.map { Span(start: path[$0 * 2], end: path[$0 * 2 + 1]) }
    }
}
