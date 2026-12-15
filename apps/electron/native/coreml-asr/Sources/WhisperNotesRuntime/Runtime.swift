// Copyright 2026 Whisper Notes. Apache-2.0
// Minimal adapter for the same decoder and scheduler sources as the paired study.
// Keep one session, call it off the main thread, and provide independent PCM windows.
import CryptoKit
import CoreML
import Foundation

// Compatibility definitions for the measurement hooks in the shared sources.
func stamp() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e9 }
var firstClock = 0.0
struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ note: String) { description = note }
}
func require(_ ok: Bool, _ note: String) throws { if !ok { throw Failure(note) } }
func hash(_ b: Data) -> String { SHA256.hash(data: b).map { String(format: "%02x", $0) }.joined() }
func check(_ unused: Int) throws {
    try Task.checkCancellation()
    if ProcessInfo.processInfo.thermalState == .critical { throw Failure("Device thermal state is critical") }
}
struct BenchClip {
    let id: String
    let lang: String
    let clean: Bool
    let pcm: [Float]
    var frames: Int { pcm.count }
    var sha256: String { pcm.withUnsafeBytes { hash(Data($0)) } }
    func samples(_ directory: URL) throws -> [Float] { pcm }
}
struct Hypothesis {
    let end: Double
    let text: String
    let tokens: Int
    let bucket: String
    let words: [(String, Double, Double)]
    let note: String
    let cap: Bool
    let protocolPhase: String
    let ids: [Int]
    let probabilities: [Float]
    let stages: [String: Double]
    let ctc: [[Double]]
}

public struct NanoResult: Encodable {
    public struct Word: Encodable {
        public let text: String
        public let start: Double
        public let end: Double
    }
    public let text: String
    public let alignment: String
    public let words: [Word]

    fileprivate init(_ text: String, _ status: String, _ words: [Word]) {
        self.text = text
        self.alignment = status
        self.words = words
    }
    fileprivate init(_ x: Hypothesis) throws {
        try require(!x.cap && x.note.isEmpty, "Token limit or alignment warning")
        self.init(x.text, x.protocolPhase, x.words.map { Word(text: $0.0, start: $0.1, end: $0.2) })
    }
    fileprivate func validate(samples: Int) throws {
        try require(alignment != "unaligned" && (text.isEmpty || !words.isEmpty), "Missing alignment")
        let limit = Double(samples) / 16000 + 0.011
        var prior = 0.0
        for w in words {
            try require(w.start.isFinite && w.end.isFinite && w.start >= prior &&
                        w.end >= w.start && w.end <= limit, "Invalid word interval")
            prior = w.start
        }
    }
}

public final class NanoRuntime {
    public enum Mode: String { case original, single, batch }
    // The original Swift timing probe is process-wide. Serialize access, including across sessions.
    private static let lock = NSLock()
    private let recognize: ([BenchClip]) throws -> [(String, NanoResult)]
    public let width: Int
    public let language: String

    /// Root points at the compiled directory produced by prepare.py. Use one language per session.
    public init(root: URL, mode: Mode, language: String) throws {
        self.language = language
        let profile = try String(contentsOf: root.appendingPathComponent("profile.txt"), encoding: .ascii)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        try require(profile == "M5" || profile == "A14", "Unrecognized profile")
        let mac = profile == "M5"
        width = mode == .batch ? (mac ? 6 : 2) : 1
        let model = root.appendingPathComponent("data/model")
        let inputs = root.appendingPathComponent("compare/twin/search/inputs")
        switch mode {
        case .batch:
            let shape = try LaneShape(width, 448, 352, true, fast: true)
            let scheduler = try WindowSchedule(path: inputs, root: root, method: mac ? "cross6" : "cross2", shape: shape)
            _ = try scheduler.vocab.prompt(language)
            recognize = { clips in
                var stats = BatchProfile()
                let jobs = clips.map { MeasuringWindow(item: $0, dir: root) }
                let done = try scheduler.overlap(jobs, 0, 6, &stats)
                return try done.map { ($0.clip.id, try NanoResult($0.x)) }
            }
        case .single:
            let forward = try Forward(mac ? "b" : "x", root: root)
            _ = try forward.v.prompt(language)
            recognize = { clips in
                try clips.map { item in
                    try autoreleasepool {
                        try check(0)
                        let value = try forward.run(item.pcm, language, true, clean: item.clean)
                        return (item.id, try NanoResult(value))
                    }
                }
            }
        case .original:
            func file(_ n: String) -> URL { model.appendingPathComponent(n + ".mlmodelc") }
            let vocab = try Vocabulary(directory: model)
            _ = try vocab.prompt(language)
            let frontend = try Frontend(directory: model)
            let engine = try Recognizer(directory: model, encoderURL: file("CohereEncoder"),
                projectionURL: file("NanoCrossKV"), decoderURL: file("NanoDecoderStep"),
                boundaryURL: file("NanoBoundary"))
            recognize = { clips in
                try clips.map { item in
                    try autoreleasepool {
                        try check(0)
                        let prompt = try vocab.prompt(item.lang, clean: item.clean)
                        let window = try Window(samples: item.frames)
                        let mel = try frontend.features(item.pcm, window: window)
                        let (answer, heads) = try engine.decode(mel, window: window, prompt: prompt)
                        try require(!answer.truncated, "Original hit its token limit")
                        let transcript = try vocab.transcript(answer.ids)
                        let timing = engine.timer.align(heads, words: vocab.timing.targets(transcript, language: language))
                        try require((timing.warning ?? "").isEmpty, "Alignment warning")
                        let words = timing.words.map {
                            NanoResult.Word(text: $0.text, start: $0.start, end: $0.end)
                        }
                        return (item.id, NanoResult(transcript.text, timing.status.rawValue, words))
                    }
                }
            }
        }
    }

    /// Return one result per 16 kHz mono window, in caller order. Times are local to each window.
    /// All inputs and completed results are held through this call. Bound the group size on mobile.
    public func transcribe(_ windows: [[Float]], clean: Bool = true) throws -> [NanoResult] {
        try check(0)
        Self.lock.lock()
        defer { Self.lock.unlock() }
        firstClock = 0
        var ready = [NanoResult?](repeating: nil, count: windows.count)
        var jobs = [BenchClip]()
        for (i, pcm) in windows.enumerated() {
            try check(0)
            try require((320...560000).contains(pcm.count) && pcm.allSatisfy { $0.isFinite },
                        "Expected 320 to 560000 finite mono samples per window")
            if isDigitalSilence(pcm) {
                ready[i] = NanoResult("", "silence", [])
            } else {
                jobs.append(BenchClip(id: String(i), lang: language, clean: clean, pcm: pcm))
            }
        }
        if !jobs.isEmpty {
            for (key, result) in try recognize(jobs) {
                guard let i = Int(key), windows.indices.contains(i), ready[i] == nil else {
                    throw Failure("Unexpected or repeated output")
                }
                try result.validate(samples: windows[i].count)
                ready[i] = result
            }
        }
        try check(0)
        return try ready.map {
            guard let result = $0 else { throw Failure("Missing output") }
            return result
        }
    }
}
