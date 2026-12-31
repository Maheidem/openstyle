import XCTest
@testable import Openstyle

/// Phase 1A, all of it: sound of a false device, the recorder, Rust, the false server, the text and the history.
@MainActor final class DictationTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }

    override func setUp() async throws {
        screen = try Screen()
        try use(.voice, "speech")
        try use(.llm, "chat")
        try core.setSetting(key: "llm_cleanup", value: "true")
        try core.setSetting(key: "languages", value: #"["en"]"#)
    }
    override func tearDown() async throws { screen.close() }

    private func use(_ kind: ModelKind, _ model: String) throws {
        let server = try core.addServer(address: screen.fake.url.absoluteString)
        try core.setDefaultModel(kind: kind, model: ModelChoice(provider: "server", id: "server/\(server)/\(model)", name: model))
    }

    private func record(_ options: DictationOptions = DictationOptions()) async throws -> (DictationSession, Result<Dictation, Error>) {
        let tone = Tone(), session = try DictationSession(core, from: tone)
        try session.start()
        tone.play(seconds: 1.5, rate: 48_000, levels: [0.5, 0.5])
        do { return (session, .success(try await session.finish(options))) } catch { return (session, .failure(error)) }
    }

    func testFromTheSoundOfADeviceToTheHistory() async throws {
        let (session, result) = try await record()
        let done = try result.get()
        XCTAssertEqual(done.raw, "um send the report tomorrow at nine am")
        XCTAssertEqual(done.text, "Send the report tomorrow at 9 AM.")
        XCTAssertEqual(Double(done.audioMs), 1_500, accuracy: 5)
        XCTAssertNil(done.cleanupFault)
        let row = try XCTUnwrap(core.history(search: "report", limit: 50, offset: 0).items.first)
        XCTAssertEqual(row.id, done.historyId)
        XCTAssertEqual(row.cleaned, done.text)
        XCTAssertEqual(core.dictationStatus().phase, .idle)
        // The server got a WAV file of 16 kHz mono: 1.5 s are 48000 bytes.
        let file = try await firstRequest()["file"] as? [String: Any]
        let bytes = try XCTUnwrap(file?["bytes"] as? Int)
        XCTAssertEqual(Double(bytes), 48_044, accuracy: 100)
        XCTAssertEqual(bytes, session.recording?.count)
    }

    func testAFailedTranscriptionLeavesNoRowAndCanRunAgain() async throws {
        try use(.voice, "broken")
        let (session, result) = try await record()
        XCTAssertThrowsError(try result.get()) { guard case CoreError.Transcription = $0 else { return XCTFail("\($0)") } }
        XCTAssertEqual(try core.history(search: "", limit: 50, offset: 0).total, 0)
        try use(.voice, "speech")
        let again = try await session.transcribe()
        XCTAssertEqual(again.text, "Send the report tomorrow at 9 AM.")
        XCTAssertEqual(try core.history(search: "", limit: 50, offset: 0).total, 1)
    }

    func testTheMainThreadStaysFreeAndACancelEndsTheWork() async throws {
        try use(.voice, "silent")
        async let result = record()
        var phase = DictationPhase.idle
        for _ in 0..<500 where phase != .transcribing {
            try await Task.sleep(for: .milliseconds(5))
            phase = core.dictationStatus().phase
        }
        XCTAssertEqual(phase, .transcribing)
        core.cancelDictation()
        let (_, ended) = try await result
        XCTAssertThrowsError(try ended.get()) { XCTAssertEqual($0 as? CoreError, .Cancelled) }
        XCTAssertEqual(try core.history(search: "", limit: 50, offset: 0).total, 0)
    }

    func testVocabularyOfThePersonGoesToTheSpeechEngine() async throws {
        _ = try core.addVocabulary(term: "Fluxograma", notes: nil)
        XCTAssertThrowsError(try core.addVocabulary(term: "Fluxograma", notes: nil)) { guard case CoreError.Invalid = $0 else { return XCTFail("\($0)") } }
        _ = try await record().1.get()
        let prompt = try await firstRequest()["prompt"] as? String
        XCTAssertEqual(prompt, "Technical terms: Fluxograma")
    }

    /// What the false server got first: the fields of the speech request.
    private func firstRequest() async throws -> [String: Any] {
        let (data, _) = try await URLSession.shared.data(from: screen.fake.url.appending(path: "seen"))
        let all = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
        return try XCTUnwrap(all.first?["body"] as? [String: Any])
    }
}
