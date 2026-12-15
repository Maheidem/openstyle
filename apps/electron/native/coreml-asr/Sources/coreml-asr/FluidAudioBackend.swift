import CoreML
import FluidAudio
import Foundation

enum FluidAudioBackendError: Error, LocalizedError {
    case unsupportedModel(String)
    case notLoaded

    var errorDescription: String? {
        switch self {
        case .unsupportedModel(let id): return "Unsupported FluidAudio model id: \(id)"
        case .notLoaded: return "FluidAudio model not loaded"
        }
    }
}

final class FluidAudioBackend {
    private enum Loaded {
        case cohere(modelId: String, modelDir: URL, pipeline: CoherePipeline, models: CoherePipeline.LoadedModels)
        case parakeet(modelId: String, modelDir: URL, manager: AsrManager)
    }

    private var loaded: Loaded?

    func load(modelId: String, modelDir: URL) async throws -> Int {
        switch loaded {
        case .cohere(let curId, let curDir, _, _) where curId == modelId && curDir == modelDir:
            return 0
        case .parakeet(let curId, let curDir, _) where curId == modelId && curDir == modelDir:
            return 0
        default:
            break
        }

        loaded = nil
        let t0 = CFAbsoluteTimeGetCurrent()

        if modelId == "cohere-2-full-coreml" || modelId == "cohere-2-nano-fa" {
            let cohereKind: CohereAsrConfig.Model = modelId == "cohere-2-full-coreml"
                ? .transcribe2
                : .transcribe2Nano
            let models = try await CoherePipeline.loadModels(
                encoderDir: modelDir,
                decoderDir: modelDir,
                vocabDir: modelDir,
                model: cohereKind,
                wordTimestamps: true
            )
            let pipeline = CoherePipeline()
            loaded = .cohere(modelId: modelId, modelDir: modelDir, pipeline: pipeline, models: models)
            return Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
        }

        if modelId == "parakeet-tdt-0.6b-v3-coreml" {
            let models = try await AsrModels.load(from: modelDir, version: .v3)
            let manager = AsrManager(config: .default)
            try await manager.loadModels(models)
            loaded = .parakeet(modelId: modelId, modelDir: modelDir, manager: manager)
            return Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
        }

        throw FluidAudioBackendError.unsupportedModel(modelId)
    }

    func unload() {
        loaded = nil
    }

    func transcribe(
        pcm: [Float],
        language: String?,
        wordTimestamps: Bool,
        transcriptMode: String?,
        vocab: [String]?
    ) async throws -> (text: String, words: [AlignedWordOut]?) {
        if pcm.count < 320 {
            return ("", wordTimestamps ? [] : nil)
        }

        guard let loaded else { throw FluidAudioBackendError.notLoaded }

        switch loaded {
        case .cohere(_, _, let pipeline, let models):
            let lang = Self.resolveCohereLanguage(language)
            let mode: CohereAsrConfig.TranscriptMode =
                (transcriptMode?.lowercased() == "verbatim") ? .verbatim : .clean
            let result: CoherePipeline.TranscriptionResult
            if pcm.count > CohereAsrConfig.maxSamples {
                result = try await pipeline.transcribeLong(
                    audio: pcm,
                    models: models,
                    language: lang,
                    transcriptMode: mode,
                    maxConcurrency: 2
                )
            } else {
                result = try await pipeline.transcribe(
                    audio: pcm,
                    models: models,
                    language: lang,
                    transcriptMode: mode
                )
            }
            let words: [AlignedWordOut]? = wordTimestamps
                ? (result.wordTimings ?? []).map {
                    AlignedWordOut(text: $0.word, start: $0.startTime, end: $0.endTime)
                }
                : nil
            return (result.text.trimmingCharacters(in: .whitespacesAndNewlines), words)

        case .parakeet(_, _, let manager):
            if let vocab, !vocab.isEmpty {
                let terms = vocab.map { CustomVocabularyTerm(text: $0) }
                await manager.setCustomVocabulary(terms)
            } else {
                await manager.setCustomVocabulary([])
            }
            var state = TdtDecoderState.make()
            let result = try await manager.transcribe(pcm, decoderState: &state)
            let words: [AlignedWordOut]? = wordTimestamps
                ? Self.mergeTokenTimings(result.tokenTimings ?? [])
                : nil
            return (result.text.trimmingCharacters(in: .whitespacesAndNewlines), words)
        }
    }

    private static func resolveCohereLanguage(_ raw: String?) -> CohereAsrConfig.Language? {
        guard let raw, !raw.isEmpty, raw.lowercased() != "auto" else { return nil }
        let base = raw.lowercased().split(whereSeparator: { $0 == "-" || $0 == "_" }).first.map(String.init) ?? raw.lowercased()
        return CohereAsrConfig.Language(rawValue: base)
    }

    /// Merges SentencePiece subword TokenTimings into whole words with start/end bounds.
    private static func mergeTokenTimings(_ tokens: [TokenTiming]) -> [AlignedWordOut] {
        var words = [AlignedWordOut]()
        var curText = ""
        var curStart: Double = 0
        var curEnd: Double = 0

        func flush() {
            let trimmed = curText.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                words.append(AlignedWordOut(text: trimmed, start: curStart, end: max(curStart, curEnd)))
            }
            curText = ""
        }

        for tok in tokens {
            let raw = tok.token
            let startsWord = raw.hasPrefix(" ") || raw.hasPrefix("▁")
            let cleaned = raw.replacingOccurrences(of: "▁", with: " ")
            if startsWord && !curText.isEmpty {
                flush()
            }
            if curText.isEmpty {
                curStart = tok.startTime
            }
            curText += cleaned
            curEnd = tok.endTime
        }
        flush()
        return words
    }
}
