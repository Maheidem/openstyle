import Foundation

/// One dictation: records from a source, then gives the recording to the core.
/// The recording stays in the memory of the session, so that a failed transcription can run again. The file is gone after the stop.
final class DictationSession {
    private let core: OpenstyleCore, file: URL, recorder: Recorder
    private(set) var recording: Data?

    /// `chunk` gets the sound during the recording, for example for a level. It runs on the queue of the recorder.
    init(_ core: OpenstyleCore, from source: AudioSource, chunk: @escaping (Data) -> Void = { _ in }) throws {
        self.core = core
        file = FileManager.default.temporaryDirectory.appending(path: "openstyle-\(UUID().uuidString).wav")
        recorder = try Recorder(source, to: file, chunk: chunk)
    }

    deinit { try? FileManager.default.removeItem(at: file) }

    func start() throws { try recorder.start() }

    /// Ends the recording and gives the text. The row in the history is made by the core.
    func finish(_ options: DictationOptions = DictationOptions()) async throws -> Dictation {
        try recorder.stop()
        recording = try Data(contentsOf: file)
        try FileManager.default.removeItem(at: file)
        return try await transcribe(options)
    }

    /// Also for a second try after an error.
    func transcribe(_ options: DictationOptions = DictationOptions()) async throws -> Dictation {
        guard let recording else { throw CocoaError(.fileReadNoSuchFile) }
        return try await core.dictate(wav: recording, options: options)
    }

    /// Ends the recording without a text.
    func cancel() {
        try? recorder.stop()
        core.cancelDictation()
    }
}
