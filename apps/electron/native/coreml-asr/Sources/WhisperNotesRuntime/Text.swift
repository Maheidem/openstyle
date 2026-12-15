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

struct ExampleError: Error, CustomStringConvertible {
    let description: String
    init(_ message: String) { description = message }
}

// Retain piece boundaries for languages where a space is not a word separator.
struct Transcript {
    struct Piece {
        let text: String
        let fromBytes: Bool
    }
    let pieces: [Piece]
    var text: String { pieces.map(\.text).joined() }
}

struct Vocabulary {
    private struct File: Decodable {
        struct BPE: Decodable {
            let vocab: [String: Int]
            let merges: [[String]]
        }
        struct Added: Decodable { let id: Int; let special: Bool }
        let model: BPE
        let added_tokens: [Added]
    }

    private struct Config: Decodable {
        struct Tokens: Decodable {
            let languages: [String: Int]
            let transcript_modes: [String: Int]
            let eos: Int
        }
        let tokens: Tokens
    }

    private let languages: [String: Int]
    private let pieces: [String]
    private let special: Set<Int>
    let timing: TimingVocabulary

    init(directory: URL) throws {
        let decoder = JSONDecoder()
        let file = try decoder.decode(File.self, from: Data(contentsOf: directory.appendingPathComponent("tokenizer.json")))
        let cfg = try decoder.decode(Config.self, from: Data(contentsOf: directory.appendingPathComponent("cohere_v2.json")))
        let vocab = file.model.vocab
        let reserved = Set(file.added_tokens.filter(\.special).map(\.id))
        let prompt = ["▁", "<|startofcontext|>", "<|startoftranscript|>", "<|pnc|>", "<|verbatim|>"]
        guard vocab.count == 16384, Set(vocab.values) == Set(0..<16384),
              prompt.compactMap({ vocab[$0] }) == [13764, 7, 4, 5, 221],
              vocab["<|clean|>"] == 222,
              cfg.tokens.eos == 3,
              cfg.tokens.transcript_modes["verbatim"] == 221,
              cfg.tokens.transcript_modes["clean"] == 222,
              cfg.tokens.languages.count == 15, cfg.tokens.languages["auto"] == 21 else {
            throw ExampleError("Incompatible Nano tokenizer or prompt configuration")
        }
        for (code, id) in cfg.tokens.languages {
            let name = code == "auto" ? "unklang" : code
            guard reserved.contains(id), vocab["<|\(name)|>"] == id else {
                throw ExampleError("Invalid language token for \(code)")
            }
        }
        var table = [String](repeating: "", count: vocab.count)
        for (piece, id) in vocab { table[id] = piece }
        self.pieces = table
        self.special = reserved
        self.languages = cfg.tokens.languages
        let data = try Data(contentsOf: directory.appendingPathComponent("ctc_vocab.json"))
        let labels = try decoder.decode([String].self, from: data)
        timing = try TimingVocabulary(rows: labels, decoder: vocab, merges: file.model.merges)
    }

    func prompt(_ language: String, clean: Bool = true) throws -> [Int] {
        guard let id = languages[language] else {
            throw ExampleError("Unknown language \(language). Choose \(languages.keys.sorted().joined(separator: ", "))")
        }
        return [13764, 7, 4, 5, clean ? 222 : 221, id]
    }

    func decode(_ ids: [Int]) throws -> String { try transcript(ids).text }

    func transcript(_ ids: [Int]) throws -> Transcript {
        var runs = [Transcript.Piece]()
        var bytes = [UInt8]()
        var atStart = true

        func append(_ raw: String, fromBytes: Bool) {
            guard !raw.isEmpty else { return }
            // Strip one leading ASCII space across the entire transcript.
            var text = raw
            if atStart, raw.utf8.first == 32 { text.unicodeScalars.removeFirst() }
            atStart = false
            if !text.isEmpty { runs.append(.init(text: text, fromBytes: fromBytes)) }
        }

        func flush() throws {
            guard !bytes.isEmpty else { return }
            guard let text = String(bytes: bytes, encoding: .utf8) else {
                throw ExampleError("Incomplete UTF-8 byte fallback")
            }
            append(text, fromBytes: true)
            bytes.removeAll(keepingCapacity: true)
        }

        for id in ids {
            guard pieces.indices.contains(id) else { throw ExampleError("Invalid token index") }
            if special.contains(id) { continue }
            let piece = pieces[id]
            if piece.utf8.count == 6, piece.hasPrefix("<0x"), piece.hasSuffix(">"),
               let byte = UInt8(piece.dropFirst(3).dropLast(), radix: 16) {
                bytes.append(byte)
            } else {
                try flush()
                append(piece.replacingOccurrences(of: "▁", with: " "), fromBytes: false)
            }
        }
        try flush()
        return Transcript(pieces: runs)
    }
}
