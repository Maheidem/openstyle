import Darwin
import Foundation

/// Persistent Core ML ASR worker for Openstyle (specs/coreml-asr.md).
///
/// Protocol hygiene:
/// - L039: Duplicates fd 1 into `protocolFd` and redirects fd 1 -> stderr
///   before loading CoreML/FluidAudio, so framework logs never corrupt JSONL.
/// - L044: Exits immediately on stdin EOF (broken pipe from parent crash).
/// - Not in a file with the name `main.swift`: an older Swift (Xcode 26.3, as on GitHub) refuses `@main` there.
@main struct CoreMlAsrMain {
    static func main() async {
        // L039: Isolate JSONL protocol stream from stdout.
        let protocolFd = dup(STDOUT_FILENO)
        dup2(STDERR_FILENO, STDOUT_FILENO)
        let writer = ProtocolWriter(fd: protocolFd)

        let args = CommandLine.arguments
        if args.count >= 2 {
            if args[1] == "--probe" {
                writer.sendRawLine("READY")
                Darwin.exit(0)
            }
            if args[1] == "--compile-whispernotes" {
                guard args.count >= 4 else {
                    logStderr("Usage: coreml-asr --compile-whispernotes <sourceDir> <outDir>")
                    Darwin.exit(2)
                }
                do {
                    let ms = try WhisperNotesBackend.compile(
                        sourceDir: URL(fileURLWithPath: args[2]),
                        outDir: URL(fileURLWithPath: args[3])
                    )
                    writer.send(WorkerResponse(
                        id: nil, type: "compiled", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: nil, loadMs: nil, elapsedMs: nil, compileMs: ms
                    ))
                    Darwin.exit(0)
                } catch {
                    writer.send(WorkerResponse(
                        id: nil, type: "error", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: error.localizedDescription,
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                    Darwin.exit(1)
                }
            }
        }

        // Daemon mode: signal startup and process JSONL commands from stdin.
        writer.send(WorkerResponse(
            id: nil, type: "started", model: nil, text: nil, language: nil,
            words: nil, items: nil, error: nil, loadMs: nil, elapsedMs: nil, compileMs: nil
        ))

        let wnBackend = WhisperNotesBackend()
        let faBackend = FluidAudioBackend()
        var activeBackend: String?
        var activeModelId: String?

        let decoder = JSONDecoder()

        // Read lines from stdin synchronously on a dedicated loop; EOF => parent died (L044).
        while let line = readLine(strippingNewline: true) {
            if line.isEmpty { continue }
            guard let data = line.data(using: .utf8),
                  let req = try? decoder.decode(WorkerRequest.self, from: data) else {
                writer.send(WorkerResponse(
                    id: nil, type: "error", model: nil, text: nil, language: nil,
                    words: nil, items: nil, error: "Invalid JSON request",
                    loadMs: nil, elapsedMs: nil, compileMs: nil
                ))
                continue
            }

            switch req.type {
            case "shutdown":
                wnBackend.unload()
                faBackend.unload()
                writer.send(WorkerResponse(
                    id: req.id, type: "shutdown", model: nil, text: nil, language: nil,
                    words: nil, items: nil, error: nil, loadMs: nil, elapsedMs: nil, compileMs: nil
                ))
                Darwin.exit(0)

            case "unload":
                wnBackend.unload()
                faBackend.unload()
                activeBackend = nil
                activeModelId = nil
                writer.send(WorkerResponse(
                    id: req.id, type: "unloaded", model: nil, text: nil, language: nil,
                    words: nil, items: nil, error: nil, loadMs: nil, elapsedMs: nil, compileMs: nil
                ))

            case "compile":
                guard let src = req.sourceDir, let dst = req.outDir else {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: "Missing sourceDir or outDir",
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                    continue
                }
                do {
                    let ms = try WhisperNotesBackend.compile(
                        sourceDir: URL(fileURLWithPath: src),
                        outDir: URL(fileURLWithPath: dst)
                    )
                    writer.send(WorkerResponse(
                        id: req.id, type: "compiled", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: nil, loadMs: nil, elapsedMs: nil, compileMs: ms
                    ))
                } catch {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: error.localizedDescription,
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                }

            case "load":
                guard let backend = req.backend, let modelId = req.modelId, let dir = req.modelDir else {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: "Missing backend, modelId, or modelDir",
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                    continue
                }
                do {
                    let dirURL = URL(fileURLWithPath: dir)
                    let loadMs: Int
                    if backend == "whispernotes" {
                        faBackend.unload()
                        loadMs = try wnBackend.load(modelDir: dirURL, modeStr: req.mode, language: req.language)
                    } else if backend == "fluidaudio" {
                        wnBackend.unload()
                        loadMs = try await faBackend.load(modelId: modelId, modelDir: dirURL)
                    } else {
                        throw FluidAudioBackendError.unsupportedModel("Unknown backend: \(backend)")
                    }
                    activeBackend = backend
                    activeModelId = modelId
                    writer.send(WorkerResponse(
                        id: req.id, type: "ready", model: modelId, text: nil, language: nil,
                        words: nil, items: nil, error: nil, loadMs: loadMs, elapsedMs: nil, compileMs: nil
                    ))
                } catch {
                    activeBackend = nil
                    activeModelId = nil
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: nil, text: nil, language: nil,
                        words: nil, items: nil, error: error.localizedDescription,
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                }

            case "transcribe":
                guard let audioPath = req.audioPath else {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: activeModelId, text: nil, language: nil,
                        words: nil, items: nil, error: "Missing audioPath",
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                    continue
                }
                let t0 = CFAbsoluteTimeGetCurrent()
                do {
                    let pcm = try AudioIO.load16kMono(path: audioPath, pcmSampleRate: req.pcmSampleRate)
                    let wantWords = req.wordTimestamps ?? false
                    let result: (text: String, words: [AlignedWordOut]?)
                    if activeBackend == "whispernotes" {
                        result = try wnBackend.transcribe(
                            pcm: pcm,
                            language: req.language,
                            wordTimestamps: wantWords,
                            transcriptMode: req.transcriptMode
                        )
                    } else if activeBackend == "fluidaudio" {
                        result = try await faBackend.transcribe(
                            pcm: pcm,
                            language: req.language,
                            wordTimestamps: wantWords,
                            transcriptMode: req.transcriptMode,
                            vocab: req.vocab
                        )
                    } else {
                        throw FluidAudioBackendError.notLoaded
                    }
                    let elapsedMs = Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
                    writer.send(WorkerResponse(
                        id: req.id, type: "result", model: activeModelId,
                        text: result.text, language: nil, words: result.words,
                        items: nil, error: nil, loadMs: nil, elapsedMs: elapsedMs, compileMs: nil
                    ))
                } catch {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: activeModelId, text: nil, language: nil,
                        words: nil, items: nil, error: error.localizedDescription,
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                }

            case "transcribe_batch":
                guard let paths = req.audioPaths else {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: activeModelId, text: nil, language: nil,
                        words: nil, items: nil, error: "Missing audioPaths",
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                    continue
                }
                let t0 = CFAbsoluteTimeGetCurrent()
                do {
                    let wantWords = req.wordTimestamps ?? false
                    let clips = try paths.map { try AudioIO.load16kMono(path: $0, pcmSampleRate: req.pcmSampleRate) }
                    let items: [BatchItemOut]
                    if activeBackend == "whispernotes" {
                        items = try wnBackend.transcribeBatch(
                            clips: clips,
                            language: req.language,
                            wordTimestamps: wantWords,
                            transcriptMode: req.transcriptMode
                        )
                    } else if activeBackend == "fluidaudio" {
                        var out = [BatchItemOut]()
                        for pcm in clips {
                            let r = try await faBackend.transcribe(
                                pcm: pcm,
                                language: req.language,
                                wordTimestamps: wantWords,
                                transcriptMode: req.transcriptMode,
                                vocab: req.vocab
                            )
                            out.append(BatchItemOut(text: r.text, language: nil, words: r.words))
                        }
                        items = out
                    } else {
                        throw FluidAudioBackendError.notLoaded
                    }
                    let elapsedMs = Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000.0).rounded())
                    writer.send(WorkerResponse(
                        id: req.id, type: "batch_result", model: activeModelId,
                        text: nil, language: nil, words: nil, items: items,
                        error: nil, loadMs: nil, elapsedMs: elapsedMs, compileMs: nil
                    ))
                } catch {
                    writer.send(WorkerResponse(
                        id: req.id, type: "error", model: activeModelId, text: nil, language: nil,
                        words: nil, items: nil, error: error.localizedDescription,
                        loadMs: nil, elapsedMs: nil, compileMs: nil
                    ))
                }

            default:
                writer.send(WorkerResponse(
                    id: req.id, type: "error", model: activeModelId, text: nil, language: nil,
                    words: nil, items: nil, error: "Unknown request type: \(req.type)",
                    loadMs: nil, elapsedMs: nil, compileMs: nil
                ))
            }
        }

        // Stdin closed => parent exited; exit immediately (L044).
        Darwin.exit(0)
    }
}
