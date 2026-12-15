import CoreML
import Foundation
import WhisperNotesRuntime

enum WhisperNotesBackendError: Error, LocalizedError {
    case invalidState(String)

    var errorDescription: String? {
        switch self {
        case .invalidState(let msg): return msg
        }
    }
}

final class WhisperNotesBackend {
    static let supportedLanguages: Set<String> = [
        "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh"
    ]

    private var rootURL: URL?
    private var mode: NanoRuntime.Mode = .single
    private var loadedLanguage: String?
    private var runtime: NanoRuntime?

    /// Compiles the 5 `.mlpackage` files in `sourceDir` into `outDir` using
    /// macOS's built-in `MLModel.compileModel(at:)` — no Xcode required.
    static func compile(sourceDir: URL, outDir: URL) throws -> Int {
        let t0 = CFAbsoluteTimeGetCurrent()
        let fm = FileManager.default
        let modelOut = outDir.appendingPathComponent("data/model")
        let extrasOut = outDir.appendingPathComponent("compare/twin/search/inputs")
        try fm.createDirectory(at: modelOut, withIntermediateDirectories: true)
        try fm.createDirectory(at: extrasOut, withIntermediateDirectories: true)

        let baseModels = ["CohereEncoder", "NanoCrossKV", "NanoDecoderStep", "NanoBoundary"]
        for name in baseModels {
            let pkg = sourceDir.appendingPathComponent("\(name).mlpackage")
            let compiledTmp = try MLModel.compileModel(at: pkg)
            let dest = modelOut.appendingPathComponent("\(name).mlmodelc")
            if fm.fileExists(atPath: dest.path) { try fm.removeItem(at: dest) }
            try fm.moveItem(at: compiledTmp, to: dest)
        }

        let frontierPkg = sourceDir.appendingPathComponent("Frontier.mlpackage")
        let frontierTmp = try MLModel.compileModel(at: frontierPkg)
        let frontierDest = extrasOut.appendingPathComponent("Frontier.mlmodelc")
        if fm.fileExists(atPath: frontierDest.path) { try fm.removeItem(at: frontierDest) }
        try fm.moveItem(at: frontierTmp, to: frontierDest)

        let dataFiles = ["NanoCTC.bf16", "cohere_v2.json", "ctc_vocab.json", "mel_filters.bin", "tokenizer.json"]
        for name in dataFiles {
            let dest = modelOut.appendingPathComponent(name)
            if fm.fileExists(atPath: dest.path) { try fm.removeItem(at: dest) }
            try fm.copyItem(at: sourceDir.appendingPathComponent(name), to: dest)
        }

        for (srcName, dstURL) in [
            ("design.json", extrasOut.appendingPathComponent("design.json")),
            ("profile.txt", outDir.appendingPathComponent("profile.txt")),
        ] {
            if fm.fileExists(atPath: dstURL.path) { try fm.removeItem(at: dstURL) }
            try fm.copyItem(at: sourceDir.appendingPathComponent(srcName), to: dstURL)
        }

        return Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
    }

    func load(modelDir: URL, modeStr: String?, language: String?) throws -> Int {
        let t0 = CFAbsoluteTimeGetCurrent()
        let desiredMode = NanoRuntime.Mode(rawValue: modeStr ?? "single") ?? .single
        let lang = Self.normalizeLanguage(language)

        if rootURL == modelDir, mode == desiredMode, loadedLanguage == lang, runtime != nil {
            return 0
        }

        // Drop previous runtime before allocating the next one so memory stays flat.
        runtime = nil
        loadedLanguage = nil
        rootURL = modelDir
        mode = desiredMode

        runtime = try NanoRuntime(root: modelDir, mode: desiredMode, language: lang)
        loadedLanguage = lang
        return Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
    }

    func unload() {
        runtime = nil
        loadedLanguage = nil
        rootURL = nil
    }

    func transcribe(
        pcm: [Float],
        language: String?,
        wordTimestamps: Bool,
        transcriptMode: String?
    ) throws -> (text: String, words: [AlignedWordOut]?) {
        // WhisperNotes requires at least 20 ms (320 samples @ 16 kHz).
        if pcm.count < 320 {
            return ("", wordTimestamps ? [] : nil)
        }

        let lang = Self.normalizeLanguage(language)
        let clean = Self.isCleanMode(transcriptMode)
        guard let root = rootURL else {
            throw WhisperNotesBackendError.invalidState("WhisperNotes model not loaded")
        }

        // If language changed from the currently loaded session, re-init cheaply.
        if loadedLanguage != lang || runtime == nil {
            runtime = nil
            runtime = try NanoRuntime(root: root, mode: mode, language: lang)
            loadedLanguage = lang
        }
        guard let rt = runtime else {
            throw WhisperNotesBackendError.invalidState("WhisperNotes runtime unavailable")
        }

        let windows = AudioIO.splitForCohereWindows(pcm)
        let validWindows = windows.filter { $0.samples.count >= 320 }
        if validWindows.isEmpty {
            return ("", wordTimestamps ? [] : nil)
        }

        let results = try rt.transcribe(validWindows.map(\.samples), clean: clean)
        var texts = [String]()
        var wordsOut = [AlignedWordOut]()

        for (win, res) in zip(validWindows, results) {
            let trimmed = res.text.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                texts.append(trimmed)
            }
            if wordTimestamps {
                let offsetSec = Double(win.offset) / 16_000.0
                for w in res.words {
                    wordsOut.append(
                        AlignedWordOut(
                            text: w.text,
                            start: offsetSec + w.start,
                            end: offsetSec + w.end
                        )
                    )
                }
            }
        }

        return (texts.joined(separator: " "), wordTimestamps ? wordsOut : nil)
    }

    func transcribeBatch(
        clips: [[Float]],
        language: String?,
        wordTimestamps: Bool,
        transcriptMode: String?
    ) throws -> [BatchItemOut] {
        guard let root = rootURL else {
            throw WhisperNotesBackendError.invalidState("WhisperNotes model not loaded")
        }
        let lang = Self.normalizeLanguage(language)
        let clean = Self.isCleanMode(transcriptMode)
        if loadedLanguage != lang || runtime == nil {
            runtime = nil
            runtime = try NanoRuntime(root: root, mode: mode, language: lang)
            loadedLanguage = lang
        }
        guard let rt = runtime else {
            throw WhisperNotesBackendError.invalidState("WhisperNotes runtime unavailable")
        }

        // Map each clip into one or more <=35s windows, run in one batch call, then stitch per clip.
        var flatWindows = [[Float]]()
        var clipMap = [(clipIndex: Int, offsetSec: Double)]()
        for (idx, pcm) in clips.enumerated() {
            guard pcm.count >= 320 else { continue }
            for w in AudioIO.splitForCohereWindows(pcm) where w.samples.count >= 320 {
                flatWindows.append(w.samples)
                clipMap.append((idx, Double(w.offset) / 16_000.0))
            }
        }

        var perClipTexts = Array(repeating: [String](), count: clips.count)
        var perClipWords = Array(repeating: [AlignedWordOut](), count: clips.count)

        if !flatWindows.isEmpty {
            let results = try rt.transcribe(flatWindows, clean: clean)
            for (meta, res) in zip(clipMap, results) {
                let trimmed = res.text.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    perClipTexts[meta.clipIndex].append(trimmed)
                }
                if wordTimestamps {
                    for w in res.words {
                        perClipWords[meta.clipIndex].append(
                            AlignedWordOut(
                                text: w.text,
                                start: meta.offsetSec + w.start,
                                end: meta.offsetSec + w.end
                            )
                        )
                    }
                }
            }
        }

        return (0..<clips.count).map { i in
            BatchItemOut(
                text: perClipTexts[i].joined(separator: " "),
                language: nil,
                words: wordTimestamps ? perClipWords[i] : nil
            )
        }
    }

    private static func isCleanMode(_ raw: String?) -> Bool {
        return raw?.lowercased() != "verbatim"
    }

    private static func normalizeLanguage(_ raw: String?) -> String {
        guard let raw else { return "en" }
        let base = raw.lowercased().split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map(String.init) ?? "en"
        return supportedLanguages.contains(base) ? base : "en"
    }
}
