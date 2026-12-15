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

// A label-bearing unit can carry adjacent punctuation or an out-of-vocabulary
// fragment for display. Only anchorText supplies evidence for the timestamp.
struct TargetWord {
    var text: String
    let anchorText: String
    let leadingSpace: Bool
    let labels: [Int]
}

struct TimingVocabulary {
    static let blank = 14964
    private struct Pair: Hashable {
        let left: Int
        let right: Int
    }
    private struct Merge {
        let rank: Int
        let result: Int
    }
    private let alphabet: [String: Int]
    private let rules: [Pair: Merge]

    // In this release the alignment tokenizer is exactly a restriction of the
    // decoder's BPE. The CTC table itself has 249 additional, unused entries.
    // Use the original merge order. Row IDs are not merge priorities.
    init(rows: [String], decoder: [String: Int], merges: [[String]]) throws {
        guard rows.count == Self.blank, rows.first == "<unk>", !rows.contains("▁"),
              Set(rows).count == rows.count,
              (0...255).allSatisfy({ rows[$0 + 1] == String(format: "<0x%02X>", $0) }) else {
            throw ExampleError("Incompatible CTC class table")
        }
        var ids = ["▁": Self.blank]
        for (i, label) in rows.enumerated() where decoder[label] != nil { ids[label] = i }
        var pairs = [Pair: Merge]()
        for (rank, merge) in merges.enumerated() {
            guard merge.count == 2 else { throw ExampleError("Invalid merge rule") }
            guard let a = ids[merge[0]], let b = ids[merge[1]],
                  let id = ids[merge[0] + merge[1]] else { continue }
            pairs[Pair(left: a, right: b)] = Merge(rank: rank, result: id)
        }
        guard ids.count == 14716, pairs.count == 21107 else {
            throw ExampleError("Unexpected alignment tokenizer version")
        }
        alphabet = ids
        rules = pairs
    }

    // Compatibility composition and case folding precede punctuation removal.
    // A decimal separator is kept only when both neighbors are numeric.
    static func normalized(_ word: String) -> String {
        let folded = word.precomposedStringWithCompatibilityMapping
            .folding(options: .caseInsensitive, locale: Locale(identifier: "en_US_POSIX"))
        let input = Array(folded.unicodeScalars)
        func number(_ index: Int) -> Bool {
            guard input.indices.contains(index) else { return false }
            let c = input[index].properties.generalCategory
            return c == .decimalNumber || c == .otherNumber
        }
        var result = ""
        for (i, u) in input.enumerated() {
            if u == "." || u == "\u{066B}" {
                if number(i - 1) && number(i + 1) { result.append(".") }
                continue
            }
            switch u.properties.generalCategory {
            case .uppercaseLetter, .lowercaseLetter, .titlecaseLetter, .modifierLetter, .otherLetter,
                 .nonspacingMark, .spacingMark, .enclosingMark, .decimalNumber, .letterNumber, .otherNumber:
                result.unicodeScalars.append(u)
            default:
                break
            }
        }
        return result.precomposedStringWithCompatibilityMapping
    }

    func labels(for token: String) -> [Int] {
        var ids = [Self.blank]
        for u in Self.normalized(token).unicodeScalars {
            if let id = alphabet[String(u)] {
                ids.append(id)
            } else {
                // CTC byte labels are 1...256, independent of decoder IDs.
                ids.append(contentsOf: String(u).utf8.map { Int($0) + 1 })
            }
        }
        // These are short words. Scanning avoids a priority queue and makes
        // leftmost tie-breaking explicit.
        while ids.count >= 2 {
            var best = Int.max
            var offset = 0
            var replacement = 0
            for i in 1..<ids.count {
                let pair = Pair(left: ids[i - 1], right: ids[i])
                if let rule = rules[pair], rule.rank < best {
                    best = rule.rank
                    offset = i
                    replacement = rule.result
                }
            }
            if best == Int.max { break }
            ids[offset - 1] = replacement
            ids.remove(at: offset)
        }
        return ids.filter { $0 != Self.blank }
    }

    static func perPiece(_ language: String, text: String) -> Bool {
        guard language == "auto" else { return language == "zh" || language == "ja" }
        var majority = 0
        for scalar in text.unicodeScalars {
            switch scalar.properties.generalCategory {
            case .uppercaseLetter, .lowercaseLetter, .titlecaseLetter, .modifierLetter, .otherLetter:
                break
            default:
                continue
            }
            switch scalar.value {
            case 0x3040...0x30FF, 0x31F0...0x31FF, 0x3400...0x4DBF, 0x4E00...0x9FFF,
                 0xF900...0xFAFF, 0xFF66...0xFF9F, 0x20000...0x2A6DF, 0x2A700...0x2CEAF,
                 0x2F800...0x2FA1F:
                majority += 1
            default:
                majority -= 1
            }
        }
        return majority > 0
    }

    func targets(_ transcript: Transcript, language: String) -> [TargetWord] {
        let byPiece = Self.perPiece(language, text: transcript.text)
        let units = byPiece ? transcript.pieces : [.init(text: transcript.text, fromBytes: false)]
        var result = [TargetWord]()
        var prefix = ""
        var space = false
        for unit in units {
            var fragment = ""
            func finish() {
                guard !fragment.isEmpty else { return }
                // Isolated fallback bytes in CJK do not create independent
                // acoustic words. Preserve their decoded spelling for display.
                let ids = unit.fromBytes ? [] : labels(for: fragment)
                if ids.isEmpty {
                    if result.isEmpty {
                        prefix += (space && !prefix.isEmpty ? " " : "") + fragment
                    } else {
                        result[result.count - 1].text += (space ? " " : "") + fragment
                    }
                } else {
                    let surface = prefix + (space && !prefix.isEmpty ? " " : "") + fragment
                    result.append(TargetWord(text: surface, anchorText: fragment,
                                             leadingSpace: space && !result.isEmpty, labels: ids))
                    prefix = ""
                }
                fragment = ""
                space = false
            }
            for scalar in unit.text.unicodeScalars {
                if scalar.properties.isWhitespace || (0x1C...0x1F).contains(scalar.value) {
                    finish()
                    space = true
                } else {
                    fragment.unicodeScalars.append(scalar)
                }
            }
            finish()
        }
        return result
    }
}
