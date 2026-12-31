import AppKit
import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// From the hotkey to the text in the other app, with the real core, pill window and clipboard code.
@MainActor final class FlowTests: XCTestCase {
    private var screen: Screen!
    private var flow: DictationFlow { screen.flow }
    private var mac: FalseMac { screen.mac }
    private let text = "Send the report tomorrow at 9 AM."

    override func setUp() async throws {
        screen = try Screen()
        try screen.use(.voice, "speech")
        try screen.use(.llm, "chat")
        try set("llm_cleanup", "true")
        try set("languages", #"["en"]"#)
    }
    override func tearDown() async throws { screen.close() }

    private func set(_ key: String, _ value: String?) throws { try screen.app.core.setSetting(key: key, value: value); screen.model.refresh() }
    private func rows() throws -> Int { Int(try screen.app.core.history(search: "", since: nil, limit: 1, offset: 0).total) }
    private var pasted: [String] { mac.done.filter { $0.hasPrefix("paste ") } }

    func testHoldSpeakReleaseAndTheTextIsInTheOtherApp() async throws {
        try set("audio_playback_mode", "duck")
        mac.board.clearContents()
        mac.board.setString("old", forType: .string)
        XCTAssertNil(screen.app.pill.panel)
        await screen.dictate()
        let panel = try XCTUnwrap(screen.app.pill.panel)
        XCTAssertFalse(panel.canBecomeKey, "the other app keeps the keyboard")
        XCTAssertTrue(panel.styleMask.contains(.nonactivatingPanel))
        await screen.until("delivered") { flow.phase == .delivered }
        XCTAssertNotNil(screen.app.pill.panel, "the check must be visible")
        XCTAssertEqual(pasted, ["paste \(text) "])
        // The end of the last motion hides the window, and nothing else does.
        await screen.until("gone") { flow.phase == nil }
        XCTAssertNil(screen.app.pill.panel)
        await screen.until("the old clipboard") { mac.board.string(forType: .string) == "old" }
        XCTAssertEqual(try rows(), 1)
        XCTAssertEqual(screen.model.dictations.recent.first?.text, text, "the pages know it at once")
        // The tone comes before the volume goes down, and after it is up again.
        XCTAssertEqual(mac.done.filter { !$0.hasPrefix("paste") }, ["cue start", "hold duck", "release", "cue stop"])
    }

    /// The sound goes out while the person speaks, and no file after it. A cancel closes the connection.
    func testALiveModelGetsTheSoundOfTheRecorder() async throws {
        screen.app.window?.close()
        try screen.secrets.set(name: "api_key.deepgram", value: "k")
        try screen.app.begin(screen.dir.appending(path: "live"), screen.secrets, mac.devices, Programs(falseCloud: screen.fake.url.appending(path: "v1").absoluteString))
        try screen.app.core.setDefaultModel(kind: .voice, model: ModelChoice(provider: "deepgram", id: "deepgram/nova-3", name: "x"))
        await screen.dictate()
        await screen.until("pasted") { pasted.count == 1 }
        var seen = try await requests()
        XCTAssertEqual(seen.compactMap { $0["path"] as? String }.filter { $0.hasPrefix("/v1/listen") }.count, 1, "one connection and no file")
        XCTAssertEqual(try XCTUnwrap(seen.last?["bytes"] as? Double), 32_000, accuracy: 100, "one second")
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("open") { mac.takes == 2 && mac.tone.receive != nil }
        mac.tone.play(seconds: 0.5, rate: 48_000, levels: [0.4])
        try await Task.sleep(for: .milliseconds(200))
        flow.cancel()
        for _ in 0..<200 where seen.filter({ $0["path"] as? String == "live" }).count < 2 {
            try await Task.sleep(for: .milliseconds(10))
            seen = try await requests()
        }
        XCTAssertEqual(seen.filter { $0["path"] as? String == "live" }.count, 2, "the provider sees the end")
        await screen.app.end()
    }

    private func requests() async throws -> [[String: Any]] {
        let (data, _) = try await URLSession.shared.data(from: screen.fake.url.appending(path: "seen"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [[String: Any]])
    }

    func testTheMainWindowIsNotNeeded() async throws {
        screen.app.window?.close()
        await screen.dictate()
        await screen.until("pasted") { pasted.count == 1 }
    }

    func testLevelsTimeAndSilence() async throws {
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("open") { mac.tone.receive != nil }
        mac.tone.play(seconds: 1, rate: 48_000, levels: [0.2], voice: true)
        await screen.until("levels") { flow.levels.count == 10 && flow.levels.allSatisfy { $0 > 0.2 } }
        XCTAssertFalse(flow.silent)
        mac.tone.play(seconds: 2, rate: 48_000, levels: [0])
        await screen.until("silent") { flow.silent }
        XCTAssertEqual(flow.levels.max(), 0, "the bars show only real sound")
        mac.tone.play(seconds: 0.2, rate: 48_000, levels: [0.2], voice: true)
        await screen.until("a voice again") { !flow.silent }
        await screen.until("one second") { flow.seconds >= 1 }
    }

    func testAShortTapSendsNothing() async throws {
        mac.hotkeys["Control+Alt"]?.down()
        mac.hotkeys["Control+Alt"]?.up()
        await screen.until("quiet") { flow.phase == .quiet }
        await screen.until("gone") { flow.phase == nil }
        await screen.until("the microphone is closed") { mac.takes == 1 && (mac.tone.stopped || mac.tone.receive == nil) }
        XCTAssertEqual(try rows(), 0)
        XCTAssertEqual(pasted, [])
    }

    func testAFailureKeepsTheSoundForAnotherTry() async throws {
        try screen.use(.voice, "broken")
        await screen.dictate()
        await screen.until("failed") { if case .failed = flow.phase { true } else { false } }
        XCTAssertEqual(flow.phase, .failed(title: "Transcription failed", message: "The server could not transcribe it (HTTP 500). Try again."))
        XCTAssertTrue(flow.canRetry)
        try screen.use(.voice, "speech")
        flow.retry()
        await screen.until("pasted") { pasted == ["paste \(text) "] }
        XCTAssertEqual(try rows(), 1)
        XCTAssertEqual(mac.takes, 1, "the person did not speak again")
    }

    func testCancelWhileRecordingAndWhileWorking() async throws {
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("open") { mac.tone.receive != nil }
        flow.cancel()
        XCTAssertEqual(flow.phase, .cancelled)
        await screen.until("closed") { mac.tone.stopped }
        mac.hotkeys["Control+Alt"]?.up()
        await screen.until("gone") { flow.phase == nil }
        try screen.use(.voice, "silent")
        await screen.dictate()
        XCTAssertEqual(flow.phase, .transcribing)
        await screen.until("at work") { screen.app.core.dictationStatus().phase == .transcribing }
        flow.cancel()
        await screen.until("idle") { screen.app.core.dictationStatus().phase == .idle }
        await screen.until("gone") { flow.phase == nil }
        // The next one works.
        try screen.use(.voice, "speech")
        await screen.dictate()
        await screen.until("pasted") { pasted.count == 1 }
        XCTAssertEqual(try rows(), 1)
    }

    /// The second one is ready first, and waits.
    func testTwoDictationsComeInTheirOrder() async throws {
        try screen.use(.voice, "slow")
        await screen.dictate()
        await screen.atWork()
        try screen.use(.voice, "speech")
        await screen.dictate()
        await screen.until("the second one is ready") { (try? rows()) == 1 }
        XCTAssertEqual(pasted, [])
        await screen.until("counted") { flow.status == .waiting(2, "2 dictations are at work") }
        await screen.until("both") { pasted.count == 2 }
        await screen.until("gone") { flow.phase == nil }
    }

    /// The second text waits for the clipboard of the first one. In this moment the person cancels.
    func testNoPasteAfterACancel() async throws {
        try screen.use(.voice, "slow")
        await screen.dictate()
        await screen.atWork()
        try screen.use(.voice, "speech")
        await screen.dictate()
        await screen.until("the first one") { pasted.count == 1 }
        XCTAssertEqual(flow.phase, .transcribing)
        flow.cancel()
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertEqual(pasted.count, 1)
        XCTAssertNil(flow.phase)
    }

    func testACancelWhileTheKeysArePressed() async throws {
        mac.board.clearContents()
        mac.board.setString("old", forType: .string)
        mac.pasteTakes = .milliseconds(400)
        await screen.dictate()
        await screen.until("the paste runs") { mac.board.string(forType: .string) == "\(text) " }
        flow.cancel()
        // The keys cannot be taken back. But the pill does not say "delivered", and the next text waits for them.
        await screen.until("gone") { flow.phase == nil }
        await screen.dictate()
        await screen.until("both") { pasted.count == 2 }
        await screen.until("the old clipboard") { mac.board.string(forType: .string) == "old" }
    }

    func testTheEndOfTheAppPastesNothing() async throws {
        try screen.use(.voice, "slow")
        await screen.dictate()
        await screen.atWork()
        try screen.use(.voice, "speech")
        await screen.dictate()
        await screen.until("the first one") { pasted.count == 1 }
        await screen.app.end()
        let done = mac.done
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertEqual(mac.done, done, "nothing happens after the end")
        XCTAssertEqual(pasted.count, 1)
    }

    /// The next dictation starts while the sound of the last one still comes back.
    func testTheSoundDoesNotComeBackDuringTheNextRecording() async throws {
        try set("audio_playback_mode", "pause")
        mac.releaseTakes = .milliseconds(500)
        await screen.dictate()
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("recording") { flow.phase == .listening && mac.takes == 2 }
        await screen.until("quiet again") { mac.done.filter { $0.hasPrefix("hold") }.count == 2 }
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertEqual(mac.done.filter { $0.hasPrefix("hold") || $0 == "release" }, ["hold pause", "release", "hold pause"])
        XCTAssertEqual(flow.phase, .listening)
    }

    func testAFailureIsToldAlsoWhenTheNextDictationWorks() async throws {
        try screen.use(.voice, "slow-broken")
        await screen.dictate()
        await screen.atWork()
        try screen.use(.voice, "speech")
        await screen.dictate()
        await screen.until("the good one") { pasted.count == 1 }
        await screen.until("the card") { flow.canRetry }
    }

    func testPressToStartAndPressToStop() async throws {
        try set("hotkey_mode", "toggle")
        mac.hotkeys["Control+Alt"]?.down()
        mac.hotkeys["Control+Alt"]?.up()
        await screen.until("open") { mac.tone.receive != nil }
        mac.tone.play(seconds: 1, rate: 48_000, levels: [0.4])
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(flow.phase, .listening, "the key-up does not end it")
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("pasted") { pasted.count == 1 }
    }

    func testAHotkeyOfALanguage() async throws {
        try set("languages", #"["en","pt"]"#)
        try set("language_hotkeys", #"{"pt":"RightOption"}"#)
        XCTAssertEqual(Set(mac.hotkeys.keys), ["Control+Alt", "RightAlt"])
        mac.hotkeys["RightAlt"]?.down()
        await screen.until("open") { flow.phase == .listening }
        XCTAssertEqual(flow.language, "PT")
        mac.hotkeys["Control+Alt"]?.up()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(flow.phase, .listening, "another hotkey does not end it")
        flow.cancel()
    }

    func testAPasteThatFailsLeavesTheTextOnTheClipboard() async throws {
        mac.pasteFails = true
        await screen.dictate()
        await screen.until("told") { if case let .failed(title, _) = flow.phase { title == "The text is on the clipboard" } else { false } }
        XCTAssertFalse(flow.canRetry)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(mac.board.string(forType: .string), "\(text) ")
        XCTAssertEqual(try rows(), 1)
    }

    func testOnlyTheClipboard() async throws {
        try set("output_mode", "clipboard")
        await screen.dictate()
        await screen.until("delivered") { flow.phase == .delivered }
        XCTAssertEqual(mac.board.string(forType: .string), text)
        XCTAssertEqual(pasted, [])
    }

    func testNewClipboardContentStaysAndRichContentComesBack() async throws {
        let output = TextOutput(mac.board, wait: .milliseconds(100)) {}
        mac.board.clearContents()
        let item = NSPasteboardItem()
        item.setString("bold", forType: .string)
        item.setData(Data("<b>bold</b>".utf8), forType: .html)
        mac.board.writeObjects([item])
        try await output.paste("a")
        XCTAssertEqual(mac.board.string(forType: .string), "a ")
        await output.settle()
        XCTAssertEqual(mac.board.data(forType: .html), Data("<b>bold</b>".utf8))
        try await output.paste("b")
        output.copy("the person copied this")
        await output.settle()
        XCTAssertEqual(mac.board.string(forType: .string), "the person copied this")
    }

    func testWithoutTheMicrophoneTheCardSaysIt() async throws {
        mac.microphoneAllowed = false
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("told") { if case let .failed(_, message) = flow.phase { message.contains("System Settings") } else { false } }
        XCTAssertEqual(mac.takes, 0)
        flow.cancel()
        mac.hotkeys["Control+Alt"]?.up()
        mac.microphoneAllowed = true
        mac.microphoneError = AudioError.noMicrophone
        await screen.until("up") { flow.phase == nil || flow.phase == .cancelled }
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("no device") { if case let .failed(_, message) = flow.phase { message == "No microphone is connected." } else { false } }
    }

    /// The person starts again while the last dictation is at work, and the microphone is gone.
    func testAnOlderDictationDoesNotHideTheCardOfANewerStart() async throws {
        try screen.use(.voice, "slow")
        await screen.dictate()
        mac.microphoneAllowed = false
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("told") { flow.phase != .transcribing }
        let card = flow.phase
        guard case .failed = card else { return XCTFail("\(String(describing: card))") }
        await screen.until("the older text") { pasted == ["paste \(text) "] }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(flow.phase, card)
        XCTAssertNotNil(screen.app.pill.panel)
    }

    /// But a failure of the older one is told: its sound would be lost.
    func testAnOlderFailureIsToldAlsoAfterANewerOne() async throws {
        try screen.use(.voice, "slow-broken")
        await screen.dictate()
        mac.microphoneAllowed = false
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("told") { flow.phase != .transcribing }
        XCTAssertFalse(flow.canRetry)
        await screen.until("the older one") { flow.canRetry }
        XCTAssertEqual(flow.phase, .failed(title: "Transcription failed", message: "The server could not transcribe it (HTTP 500). Try again."))
    }

    func testWithoutAccessibilityNoHelperStarts() async throws {
        mac.accessibilityAllowed = false
        screen.model.refresh()
        XCTAssertTrue(mac.hotkeys.isEmpty)
        XCTAssertFalse(screen.model.ready)
        mac.accessibilityAllowed = true
        screen.model.refresh()
        XCTAssertEqual(Array(mac.hotkeys.keys), ["Control+Alt"])
    }

    /// The mark comes only while a local model really starts, and only after three seconds.
    func testASlowLocalModelHasAName() async throws {
        let home = screen.dir.appending(path: "hf"), folder = home.appending(path: "hub/models--mlx-community--Qwen3-ASR-0.6B-5bit/snapshots/1")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data("{}".utf8).write(to: folder.appending(path: "model.safetensors"))
        let program = try XCTUnwrap(Bundle(for: Fake.self).path(forResource: "fake-providers", ofType: nil))
        let dir = screen.dir.appending(path: "second")
        screen.app.window?.close()
        try screen.app.begin(dir, screen.secrets, mac.devices, Programs(mlxWorker: program, hfHome: home.path))
        try screen.app.core.setDefaultModel(kind: .voice, model: ModelChoice(provider: "local-mlx", id: "local-mlx/qwen3-0.6b-5bit", name: "x"))
        await screen.dictate()
        try await Task.sleep(for: .seconds(1))
        XCTAssertNil(flow.status)
        await screen.until("named") { flow.status == .working("Warming up local model…") }
        try screen.app.pill.panel?.contentView?.picture("pill-7-model-starts")
        await screen.until("pasted") { pasted.count == 1 }
        await screen.app.end()
    }

    func testTheEndOfTheAppSavesAndCleansUp() async throws {
        screen.model.vocabulary.edit(nil)
        screen.model.vocabulary.draft?.term = "Nguyen"
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("open") { mac.tone.receive != nil }
        await screen.app.end()
        XCTAssertEqual(try screen.app.core.vocabulary(search: "", limit: 9, offset: 0).items.map(\.term), ["Nguyen"])
        XCTAssertTrue(mac.hotkeys.isEmpty)
        XCTAssertEqual(mac.done.last, "release")
        await screen.until("closed") { mac.tone.stopped }
    }

    func testTheScaleOfTheBars() {
        func sine(_ volume: Double, _ hertz: Double) -> [Float] { (0..<512).map { Float(32_767 * volume * sin(2 * .pi * hertz * Double($0) / 16_000)) } }
        XCTAssertEqual(Meter.level([Float](repeating: 0, count: 512)), 0)
        XCTAssertGreaterThan(Meter.level(sine(0.3, 440)), Meter.level(sine(0.01, 440)))
        XCTAssertLessThan(Meter.level(sine(0.3, 7_000)), Meter.level(sine(0.3, 440)), "outside the voice")
        XCTAssertEqual(Meter.height(Meter.floor), 0)
        XCTAssertLessThan(Meter.height(1), 0.82)
    }
}
