import Darwin
import Foundation

struct WorkerRequest: Decodable {
    let id: Int?
    let type: String
    // load
    let backend: String?
    let modelId: String?
    let modelDir: String?
    let mode: String?
    // transcribe / transcribe_batch
    let audioPath: String?
    let audioPaths: [String]?
    let pcmSampleRate: Int?
    let language: String?
    let wordTimestamps: Bool?
    let transcriptMode: String?
    let vocab: [String]?
    // compile
    let sourceDir: String?
    let outDir: String?
}

struct AlignedWordOut: Encodable, Sendable {
    let text: String
    let start: Double
    let end: Double
}

struct WorkerResponse: Encodable {
    let id: Int?
    let type: String
    let model: String?
    let text: String?
    let language: String?
    let words: [AlignedWordOut]?
    let items: [BatchItemOut]?
    let error: String?
    let loadMs: Int?
    let elapsedMs: Int?
    let compileMs: Int?
}

struct BatchItemOut: Encodable {
    let text: String
    let language: String?
    let words: [AlignedWordOut]?
}

/// Writes JSONL responses exclusively to the duplicated protocol FD (L039),
/// isolating stdout from any stray CoreML / Apple / FluidAudio logs.
final class ProtocolWriter: @unchecked Sendable {
    private let fd: Int32
    private let lock = NSLock()
    private let encoder: JSONEncoder

    init(fd: Int32) {
        self.fd = fd
        let enc = JSONEncoder()
        enc.outputFormatting = [.withoutEscapingSlashes]
        self.encoder = enc
    }

    func send(_ response: WorkerResponse) {
        lock.lock()
        defer { lock.unlock() }
        guard var data = try? encoder.encode(response) else { return }
        data.append(0x0A)
        data.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return }
            var written = 0
            while written < data.count {
                let n = Darwin.write(fd, base.advanced(by: written), data.count - written)
                if n <= 0 { break }
                written += n
            }
        }
    }

    func sendRawLine(_ line: String) {
        lock.lock()
        defer { lock.unlock() }
        let data = Data((line + "\n").utf8)
        data.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return }
            var written = 0
            while written < data.count {
                let n = Darwin.write(fd, base.advanced(by: written), data.count - written)
                if n <= 0 { break }
                written += n
            }
        }
    }
}

func logStderr(_ message: String) {
    let data = Data(("[coreml-asr] \(message)\n").utf8)
    data.withUnsafeBytes { raw in
        guard let base = raw.baseAddress else { return }
        _ = Darwin.write(STDERR_FILENO, base, data.count)
    }
}
