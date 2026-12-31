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
        let server = try core.addServer(address: screen.fake.url.absoluteString, key: nil)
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
        let row = try XCTUnwrap(core.history(search: "report", since: nil, limit: 50, offset: 0).items.first)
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
        XCTAssertEqual(try core.history(search: "", since: nil, limit: 50, offset: 0).total, 0)
        try use(.voice, "speech")
        let again = try await session.transcribe()
        XCTAssertEqual(again.text, "Send the report tomorrow at 9 AM.")
        XCTAssertEqual(try core.history(search: "", since: nil, limit: 50, offset: 0).total, 1)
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
        core.cancelDictations()
        let (_, ended) = try await result
        XCTAssertThrowsError(try ended.get()) { XCTAssertEqual($0 as? CoreError, .Cancelled) }
        XCTAssertEqual(try core.history(search: "", since: nil, limit: 50, offset: 0).total, 0)
    }

    /// Swift cancels a task, and the work in Rust must end too.
    func testTheCancelOfASwiftTaskEndsTheWorkInRust() async throws {
        try use(.voice, "silent")
        let tone = Tone(), session = try DictationSession(core, from: tone)
        try session.start()
        tone.play(seconds: 1, rate: 48_000, levels: [0.5])
        let work = Task { try await session.finish() }
        try await until(.transcribing)
        work.cancel()
        let result = await work.result
        XCTAssertThrowsError(try result.get()) { XCTAssertEqual($0 as? CoreError, .Cancelled) }
        XCTAssertEqual(core.dictationStatus().phase, .idle, "the end came at once")
        // A task that is cancelled before it starts sends nothing.
        let before = try await requests().count
        let late = Task { while !Task.isCancelled { await Task.yield() }; return try await session.transcribe() }
        late.cancel()
        let second = await late.result
        XCTAssertThrowsError(try second.get()) { XCTAssertEqual($0 as? CoreError, .Cancelled) }
        let after = try await requests().count
        XCTAssertEqual(after, before)
        XCTAssertEqual(try core.history(search: "", since: nil, limit: 50, offset: 0).total, 0)
    }

    func testACancelRemovesTheRecordingAtOnce() async throws {
        let files = { try FileManager.default.contentsOfDirectory(atPath: FileManager.default.temporaryDirectory.path).filter { $0.hasPrefix("openstyle-") && $0.hasSuffix(".wav") } }
        let old = Set(try files())
        let tone = Tone(), session = try DictationSession(core, from: tone)
        try session.start()
        tone.play(seconds: 1, rate: 48_000, levels: [0.5])
        let own = Set(try files()).subtracting(old)
        XCTAssertFalse(own.isEmpty)
        session.cancel()
        XCTAssertTrue(tone.stopped)
        XCTAssertTrue(own.isDisjoint(with: try files()), "the file is gone while the session still lives")
        XCTAssertNil(session.recording)
        do { _ = try await session.finish(); XCTFail("cancelled") } catch { XCTAssertEqual(error as? CoreError, .Cancelled) }
        // The recording in the memory also goes, after a transcription that failed.
        try use(.voice, "broken")
        let (failed, _) = try await record()
        XCTAssertNotNil(failed.recording)
        failed.cancel()
        XCTAssertNil(failed.recording)
    }

    /// The pill can cancel from the level callback, which runs on the queue of the recorder.
    func testACancelFromInsideTheSoundCallbackDoesNotHang() throws {
        let done = expectation(description: "cancelled"), tone = Tone()
        done.assertForOverFulfill = false
        var session: DictationSession?, chunks = 0
        session = try DictationSession(core, from: tone) { _ in
            chunks += 1
            if chunks == 3 { session?.cancel(); done.fulfill() }
        }
        try session?.start()
        tone.play(seconds: 2, rate: 48_000, levels: [0.5])
        wait(for: [done], timeout: 5)
        session?.cancel()
        XCTAssertNil(session?.recording)
    }

    func testVocabularyOfThePersonGoesToTheSpeechEngine() async throws {
        _ = try core.addVocabulary(term: "Fluxograma", notes: nil)
        XCTAssertThrowsError(try core.addVocabulary(term: "Fluxograma", notes: nil)) { guard case CoreError.Invalid = $0 else { return XCTFail("\($0)") } }
        _ = try await record().1.get()
        let prompt = try await firstRequest()["prompt"] as? String
        XCTAssertEqual(prompt, "Technical terms: Fluxograma")
    }

    private func until(_ phase: DictationPhase) async throws {
        for _ in 0..<500 where core.dictationStatus().phase != phase { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(core.dictationStatus().phase, phase)
    }

    /// What the false server got first: the fields of the speech request.
    private func firstRequest() async throws -> [String: Any] {
        let first = try await requests().first
        return try XCTUnwrap(first?["body"] as? [String: Any])
    }

    private func requests() async throws -> [[String: Any]] {
        let (data, _) = try await URLSession.shared.data(from: screen.fake.url.appending(path: "seen"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
    }
}
