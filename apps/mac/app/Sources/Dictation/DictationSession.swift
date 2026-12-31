import Foundation

/// One dictation: records from a source, then gives the recording to the core.
/// The file is gone after the stop. The recording stays in the memory of the session, so that a failed transcription can run again.
final class DictationSession: @unchecked Sendable {
    private let core: OpenstyleCore, file: URL, recorder: Recorder
    private let lock = NSLock()
    /// For the running transcription. After `cancel`, no other one starts.
    private var token = Cancel(), cancelled = false, sound: Data?

    /// `nil` before the stop and after a cancel.
    var recording: Data? { lock.withLock { sound } }

    /// `chunk` gets the sound during the recording, for example for a level. It runs on the queue of the recorder. It may call `cancel`.
    init(_ core: OpenstyleCore, from source: AudioSource, chunk: @escaping (Data) -> Void = { _ in }) throws {
        self.core = core
        file = FileManager.default.temporaryDirectory.appending(path: "openstyle-\(UUID().uuidString).wav")
        recorder = try Recorder(source, to: file, chunk: chunk)
    }

    deinit { try? FileManager.default.removeItem(at: file) }

    func start() throws { try recorder.start() }

    /// Ends the recording and gives the text. The core makes the row in the history.
    func finish(_ options: DictationOptions = DictationOptions()) async throws -> Dictation {
        try recorder.stop()
        try lock.withLock {
            if cancelled { throw CoreError.Cancelled }
            sound = try Data(contentsOf: file)
            try FileManager.default.removeItem(at: file)
        }
        return try await transcribe(options)
    }

    /// Also for a second try after an error. The cancel of the Swift task ends the work in Rust: the bridge does not pass it on by itself.
    func transcribe(_ options: DictationOptions = DictationOptions()) async throws -> Dictation {
        let (sound, cancel): (Data, Cancel) = try lock.withLock { () throws -> (Data, Cancel) in
            if cancelled { throw CoreError.Cancelled }
            // `self`: for the compiler of the CI, `sound` alone is the new constant of this line.
            guard let recorded = self.sound else { throw CocoaError(.fileReadNoSuchFile) }
            token = Cancel()
            return (recorded, token)
        }
        return try await withTaskCancellationHandler {
            try await core.dictate(wav: sound, options: options, cancel: cancel)
        } onCancel: { cancel.cancel() }
    }

    /// Ends the recording or the transcription. No text, no row, and no recording is left when it returns.
    func cancel() {
        lock.withLock {
            cancelled = true
            sound = nil
            token.cancel()
        }
        try? recorder.stop()
        try? FileManager.default.removeItem(at: file)
    }
}
