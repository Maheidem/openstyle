import AppKit
import AVFoundation
import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// The page of one meeting, as a person uses it. Nothing sounds. All names and texts are fictional.
@MainActor final class MeetingPageTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var list: MeetingsModel { screen.model.meetings }
    private var page: MeetingPageModel { list.page! }
    private var player: FalsePlayer { screen.mac.players.last! }

    override func setUp() async throws {
        screen = try Screen()
        screen.model.page = .meetings
    }
    override func tearDown() async throws { screen.close() }

    private func sql(_ text: String) throws { try screen.sql(text) }

    private static let sentences = [
        "We move the launch to Friday, because the numbers for March are still missing.",
        "I agree.",
        "Can you send the second draft to the client before lunch? Then they have the weekend to read the part about the price, and we can talk about it on Monday.",
        "The price stays as it is for this year. For the next one we need a better plan, and I will write a first version of it.",
        "Yes, that works for me.",
        "One more thing: the text for the page is still missing in Portuguese, and the team in Lisbon asked for it two times.",
    ]
    private static let summary = "## Overview\n\nThe launch moves to **Friday**, because the numbers for March are late.\n\n## Decisions\n\n- The price stays as it is for this year.\n- The client gets the second draft before lunch.\n\n## Action items\n\n| Task | Owner | Due |\n|---|---|---|\n| Send the second draft | Ana | Friday |\n| Write the text in Portuguese | Søren | Monday |"

    /// A WAV file with one second of silence.
    private func sound(_ id: String, _ files: [String] = ["mic.wav", "system.wav"]) throws -> String {
        let folder = screen.dir.appending(path: "meetings/\(id)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        func bytes<T: FixedWidthInteger>(_ n: T) -> Data { withUnsafeBytes(of: n.littleEndian) { Data($0) } }
        let size: UInt32 = 32_000
        var wav = Data("RIFF".utf8) + bytes(size + 36) + Data("WAVEfmt ".utf8) + bytes(UInt32(16)) + bytes(UInt16(1)) + bytes(UInt16(1))
        wav += bytes(UInt32(16_000)) + bytes(UInt32(32_000)) + bytes(UInt16(2)) + bytes(UInt16(16)) + Data("data".utf8) + bytes(size) + Data(count: Int(size))
        for file in files { try wav.write(to: folder.appending(path: file)) }
        return folder.path
    }

    /// Two hours, and as many turns as `count`.
    private func meeting(_ id: String = "review", state: String = "summarized", turns count: Int = 300, silent: Bool = false, extra: String = "") throws {
        let folder = silent ? "NULL" : "'\(try sound(id))'", now = Int64(Date.now.timeIntervalSince1970 * 1_000)
        var all = "INSERT INTO meetings (id, title, title_source, status, audio_dir, started_at, duration_ms, created_at, enhanced_at) VALUES ('\(id)', 'Product review with the design and the research team', 'user', '\(state)', \(folder), \(now - 7_420_000), 7420000, \(now), 5);\n"
        let step = 7_400_000 / max(count, 1)
        for i in 0 ..< count {
            let voice = [0, 1, 2, 1, 3, 0, 4, 5, 2][i % 9], text = Self.sentences[i % Self.sentences.count]
            let better = i % 4 == 0 ? "'\(text) (clean)'" : "NULL"
            all += "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label, enhanced_text) VALUES ('\(id)-\(i)', '\(id)', '\(voice == 0 ? "mic" : "system")', \(i), \(i * step), \(i * step + step - 200), '\(text)', 'ok', \(voice == 0 ? "NULL" : "'\(voice)'"), \(better));\n"
        }
        for (label, name) in [("1", "Søren"), ("2", "Bartholomew Featherstonehaugh-Cholmondeley")] where count > 0 {
            all += "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, confirmed_at, updated_at) VALUES ('\(id)', '\(label)', '\(name)', 5, 5);\n"
        }
        if count > 0 { all += "INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, updated_at) VALUES ('\(id)', '3', 'Ana Souza', 5);\n" }
        if state == "summarized" { all += "INSERT INTO meeting_summaries (meeting_id, markdown, created_at) VALUES ('\(id)', '\(Self.summary)', 10);\n" }
        try sql(all + extra)
        list.load()
        for tag in [["launch", "price", "client"]] where state == "summarized" { _ = try core.setMeetingTags(id: id, tags: tag) }
    }
    private func open(_ id: String = "review") async {
        list.show(meeting: id)
        await screen.until("the sound") { !self.page.opens }
        view.settle()
        // The head tells its height after its first layout.
        if let host = table?.enclosingScrollView?.superview as? TranscriptHost { await screen.until("the head") { host.engine.bar.frame.minY > 60 } }
    }
    /// What the app puts in the queue, for example the new height of the head, runs only when the test waits.
    private func rest() async { for _ in 0 ..< 3 { view.settle(); try? await Task.sleep(for: .milliseconds(30)) } }
    private func model() throws { try screen.use(.llm, "chat"); list.load() }
    private func small(_ name: String) async throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        window.setContentSize(NSSize(width: 760, height: 480))
        await rest()
        try view.picture(name + "-small")
        window.setContentSize(size)
        await rest()
    }
    private func labels() -> [String] { view.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } }
    private func says(_ text: String, file: StaticString = #filePath, line: UInt = #line) {
        let all = labels()
        XCTAssertTrue(all.contains { $0.contains(text) }, "no “\(text)” in \(all.prefix(60))", file: file, line: line)
    }
    private func eachControlHasAName(_ place: String, file: StaticString = #filePath, line: UInt = #line) {
        for control in view.voices where control.isControl && control.label.isEmpty { XCTFail("\(place): \(control.role?.rawValue ?? "") without a name", file: file, line: line) }
    }
    private var table: NSTableView? { func find(_ v: NSView) -> NSTableView? { v as? NSTableView ?? v.subviews.lazy.compactMap(find).first }; return find(view) }
    private func scroll(to y: CGFloat) {
        let scroll = table!.enclosingScrollView!
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: scroll) // as the wheel does
        scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
        scroll.reflectScrolledClipView(scroll.contentView)
        view.settle()
    }

    func testAFinishedMeeting() async throws {
        try model()
        try meeting()
        await open()
        says("Product review with the design")
        says("Correct the name of Søren")
        says("launch")
        eachControlHasAName("page")
        try view.picture("meeting-transcript")
        try await small("meeting-transcript")
        // The bar stays at the top, also far below, and the text has at least half of a small window.
        scroll(to: 4_000)
        try view.picture("meeting-scrolled")
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        scroll(to: 4_000)
        try view.picture("meeting-scrolled-small")
        let clip = table!.enclosingScrollView!
        let bar = try XCTUnwrap((clip.superview as? TranscriptHost)?.engine.bar), place = bar.frame
        XCTAssertEqual(place.minY, 0, accuracy: 1, "the bar is at the top")
        XCTAssertGreaterThanOrEqual(clip.bounds.height - place.maxY, 240, "half of the window is text")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 720))
        page.tab = .summary
        says("The launch moves to")
        eachControlHasAName("summary")
        try view.picture("meeting-summary")
        try await small("meeting-summary")
    }

    func testTheSound() async throws {
        try meeting(turns: 20)
        await open()
        XCTAssertEqual(player.files.map(\.lastPathComponent), ["mic.wav", "system.wav"])
        XCTAssertEqual(page.length, 7_420)
        let second = page.turns[1]
        page.play(second.id)
        XCTAssertEqual(player.calls.suffix(2), ["seek 370.0", "play 1.0"])
        XCTAssertEqual(page.turns.filter { $0.state == .playing }.map(\.id), [second.id], "only one")
        try view.picture("meeting-playing")
        player.move(to: 745)
        XCTAssertEqual(page.heard, page.turns[2].id, "it follows the sound")
        page.rate = 1.5
        XCTAssertEqual(player.calls.last, "play 1.5")
        page.play(page.turns[2].id)
        XCTAssertFalse(page.plays, "a click on the turn that plays stops it")
        XCTAssertTrue(page.turns.allSatisfy { $0.state == .normal })
        view.press("Play")
        XCTAssertTrue(page.plays)
        let old = player
        list.back()
        XCTAssertTrue(old.closed, "another page is no place for this sound")
        XCTAssertNil(list.page)
    }

    /// The sound belongs to its page, and a recording must not hear it.
    func testTheSoundStopsWithItsPage() async throws {
        try meeting(turns: 20)
        await open()
        page.toggleSound()
        XCTAssertTrue(page.plays)
        screen.model.page = .settings
        XCTAssertFalse(page.plays)
        XCTAssertEqual(player.calls.last, "pause")
        screen.model.page = .meetings
        XCTAssertNotNil(list.page, "the meeting is still open")
        page.toggleSound()
        XCTAssertTrue(page.plays)
        screen.model.meeting.start(in: nil)
        XCTAssertFalse(page.plays)
        await screen.until("the end of the start") { self.screen.model.meeting.phase == .idle }
        page.toggleSound()
        XCTAssertTrue(page.plays)
        screen.app.window!.close()
        XCTAssertNil(screen.app.window)
        XCTAssertFalse(page.plays, "no window, no sound")
        XCTAssertEqual(player.calls.last, "pause")
        XCTAssertNotNil(list.page, "the meeting is still open for the next window")
    }

    /// It is closed while the files open: no spinner stays.
    func testACloseWhileTheSoundOpens() async throws {
        try meeting(turns: 5)
        list.show(meeting: "review")
        let page = page
        XCTAssertTrue(page.opens)
        page.close()
        XCTAssertFalse(page.opens)
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertNil(page.length)
    }

    /// The observers of the last files go away. The sound is silence, and it does not play.
    func testThePlayerOpensAgainAndAgain() async throws {
        let folder = URL(fileURLWithPath: try sound("x")), mac = MacPlayer(), file = folder.appending(path: "mic.wav")
        var calls = 0
        mac.onChange = { _, _ in calls += 1 }
        func jumps() async throws -> Int {
            calls = 0
            mac.seek(to: 0.5)
            try await Task.sleep(for: .milliseconds(400))
            return calls
        }
        _ = await mac.open([file])
        let one = try await jumps(), first = try XCTUnwrap(mac.player.currentItem)
        XCTAssertGreaterThan(one, 0)
        for _ in 0 ..< 5 { _ = await mac.open([file]) }
        try await Task.sleep(for: .milliseconds(300))
        let many = try await jumps()
        XCTAssertLessThanOrEqual(many, one, "one observer")
        calls = 0
        NotificationCenter.default.post(name: AVPlayerItem.didPlayToEndTimeNotification, object: first)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(calls, 0, "the end of an old file")
        NotificationCenter.default.post(name: AVPlayerItem.didPlayToEndTimeNotification, object: mac.player.currentItem)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertGreaterThan(calls, 0)
        mac.close()
        mac.close()
        XCTAssertNil(mac.player.currentItem)
    }

    /// The real player reads both files. It does not play here.
    func testThePlayerOfTheMac() async throws {
        let folder = URL(fileURLWithPath: try sound("x")), mac = MacPlayer()
        let length = await mac.open([folder.appending(path: "mic.wav"), folder.appending(path: "system.wav")])
        XCTAssertEqual(try XCTUnwrap(length), 1, accuracy: 0.01)
        mac.close()
        let none = await MacPlayer().open([folder.appending(path: "nothing.wav")])
        XCTAssertNil(none)
    }

    /// The keyboard opened the editor, so the focus is at the same name again after it.
    func testTheFocusAfterTheEditor() async throws {
        try meeting()
        await open()
        let window = screen.app.window!
        window.setContentSize(NSSize(width: 1_080, height: 560))
        Voice.turn(on: false)
        view.settle()
        func all(_ view: NSView) -> [RowButton] { [view as? RowButton].compactMap { $0 } + view.subviews.flatMap(all) }
        func find() -> RowButton? { all(view).first { $0.accessibilityLabel() == "Correct the name of Them 3" } }
        // The screen of the CI is small, and the table makes only the rows in sight.
        let row = try XCTUnwrap(page.turns.firstIndex { $0.name == "Them 3" }), list = try XCTUnwrap(table)
        await screen.until("the name in sight") { list.scrollRowToVisible(row + TranscriptEngine.before); return find() != nil }
        let name = try XCTUnwrap(find())
        for end in ["escape", "save"] {
            XCTAssertTrue(window.makeFirstResponder(name))
            name.press()
            await screen.until("the editor") { NSApp.windows.contains { $0.isVisible && $0.firstResponder is NSTextView && $0 !== window } }
            XCTAssertNotNil(page.editingAt)
            if end == "save" { page.save(name: "Ana Souza", for: "3") } else { page.stopEditing() }
            await screen.until("closed") { !NSApp.windows.contains { $0.isVisible && $0.firstResponder is NSTextView && $0 !== window } }
            view.settle()
            XCTAssertTrue(window.firstResponder === name, "\(end): \(String(describing: window.firstResponder))")
        }
        XCTAssertEqual(name.accessibilityLabel(), "Correct the name of Ana Souza")
    }

    func testTheNameOfASpeaker() async throws {
        try meeting()
        await open()
        Voice.turn(on: false)
        let row = try XCTUnwrap(page.turns.firstIndex { $0.name == "Them 3" }), turn = page.turns[row]
        // A person can only press a name in sight, and the editor closes when it goes away. The screen of the CI is small.
        let list = try XCTUnwrap(table)
        list.scrollRowToVisible(row + TranscriptEngine.before)
        await screen.until("the name in sight") { list.visibleRect.insetBy(dx: 0, dy: -1).contains(list.rect(ofRow: row + TranscriptEngine.before)) } // AppKit rounds the place
        page.play(turn.id)
        page.editName(of: turn.id)
        await screen.until("the editor") { NSApp.windows.contains { $0.isVisible && $0.firstResponder is NSTextView && $0 !== self.screen.app.window } }
        XCTAssertTrue(page.turns.allSatisfy { $0.state == .normal }, "no turn is marked as playing")
        XCTAssertEqual(page.turns.filter(\.selected).map(\.id), [turn.id])
        let panel = try XCTUnwrap(NSApp.windows.first { $0.isVisible && $0.firstResponder is NSTextView && $0 !== screen.app.window })
        try panel.contentView!.picture("speaker-editor")
        try view.picture("meeting-speaker-selected")
        XCTAssertEqual(page.suggestions(for: "3", ""), ["Ana Souza", "Søren", "Bartholomew Featherstonehaugh-Cholmondeley"])
        XCTAssertEqual(page.suggestions(for: "3", "sø"), ["Søren"])
        page.save(name: String(repeating: "x", count: 81), for: "3")
        XCTAssertNotNil(page.nameFault)
        XCTAssertEqual(page.editing, "3", "a refused name stays open")
        page.save(name: " Ana ", for: "3")
        XCTAssertNil(page.editing)
        XCTAssertEqual(page.name("3"), "Ana")
        XCTAssertTrue(page.turns.contains { $0.name == "Ana" })
        XCTAssertEqual(page.notes?.oldNames, true)
        // The row goes out of sight, and the editor with it.
        page.editName(of: turn.id)
        await screen.until("the editor") { self.page.editing == "3" }
        view.settle()
        scroll(to: 9_000)
        await screen.until("closed") { self.page.editing == nil }
    }

    func testTheSamePerson() async throws {
        try meeting(turns: 40)
        await open()
        page.form = .speakers
        eachControlHasAName("speakers")
        try view.picture("speakers")
        try await small("speakers")
        view.press("Edit Them 4")
        try view.picture("speakers-edit")
        page.merge("4", into: "1")
        XCTAssertEqual(page.name("4"), "Søren")
        XCTAssertFalse(page.turns.contains { $0.name == "Them 4" })
        XCTAssertEqual(page.others(than: "2").map(\.label), ["1", "3", "5"])
        page.merge("4", into: nil)
        XCTAssertTrue(page.turns.contains { $0.name == "Them 4" }, "it can be undone")
        page.form = nil
    }

    func testTheTags() async throws {
        try meeting(turns: 5)
        try meeting("other", state: "recorded", turns: 0)
        _ = try core.setMeetingTags(id: "other", tags: ["budget", "lisbon"])
        await open()
        page.openTags()
        XCTAssertEqual(Set(page.tagSuggestions), ["budget", "lisbon"])
        page.tagText = "bud"
        XCTAssertEqual(page.tagSuggestions, ["budget"])
        view.settle()
        let panel = try XCTUnwrap(NSApp.windows.first { $0.isVisible && $0 is NSPanel && $0 !== screen.app.window && $0.parent === screen.app.window })
        try panel.contentView!.picture("tag-editor")
        page.add(tag: "Budget")
        XCTAssertEqual(page.notes?.tags, ["budget", "client", "launch", "price"])
        XCTAssertEqual(page.tagText, "")
        page.add(tag: String(repeating: "x", count: 41))
        XCTAssertNotNil(page.tagFault)
        page.remove(tag: "launch")
        XCTAssertEqual(page.notes?.tags, ["budget", "client", "price"])
    }

    /// What takes something away asks first, and a cancel changes nothing.
    func testTheQuestions() async throws {
        try model()
        try meeting(turns: 20)
        await open()
        page.askToTranscribe()
        says("Transcribe this meeting again?")
        says("Søren")
        try view.picture("meeting-transcribe-again")
        try await small("meeting-transcribe-again")
        view.press("Cancel")
        XCTAssertNil(page.question)
        XCTAssertEqual(page.lines.count, 20)
        page.askToFindSpeakers()
        says("these names go away")
        try view.picture("meeting-find-speakers")
        view.press("Cancel")
        XCTAssertEqual(page.confirmedNames.count, 2)
        page.form = .context
        try view.picture("meeting-context")
        page.form = nil
        page.set(context: "The client is Maré Alta")
        XCTAssertEqual(page.meeting.context, "The client is Maré Alta")
        page.form = .language
        view.settle()
        try view.picture("meeting-language")
        try await small("meeting-language")
        page.form = nil
        page.set(language: "pt")
        XCTAssertEqual(page.transcript?.language, "pt")
    }

    func testAJobOnThePage() async throws {
        try screen.use(.llm, "silent")
        try meeting(state: "transcribed", turns: 20)
        await open()
        page.summarize()
        await screen.until("at work") { self.list.jobs["review"] != nil }
        says("Cancel")
        await rest()
        eachControlHasAName("job")
        try view.picture("meeting-job")
        try await small("meeting-job")
        try meeting("second", state: "transcribed", turns: 10)
        try core.summarizeMeeting(id: "second")
        await open("second")
        await screen.until("it waits") { self.list.jobs["second"]?.waits == true || { self.list.load(); return false }() }
        says("Waits until the AI model is free")
        await rest()
        try view.picture("meeting-queued")
        page.cancel()
        await screen.until("cancelled") { self.list.jobs["second"] == nil || { self.list.load(); return false }() }
        says("Summarize was cancelled")
        await rest()
        try view.picture("meeting-cancelled")
        list.show(meeting: "review")
        page.cancel()
        await screen.until("cancelled") { self.core.meetingJob(id: "review") == nil }
    }

    func testWhatIsLeftToDo() async throws {
        try meeting("recorded", state: "recorded", turns: 0)
        await open("recorded")
        says("Transcribe the recording to read")
        try view.picture("meeting-no-transcript")
        try meeting("silent", state: "recorded", turns: 0, silent: true)
        await open("silent")
        says("The sound of this meeting is deleted")
        XCTAssertNil(page.length)
        try view.picture("meeting-no-sound")
        try meeting("empty", state: "transcribed", turns: 0)
        await open("empty")
        says("No speech was found")
        XCTAssertFalse(labels().contains { $0 == "Enhance" || $0.contains("need an AI model") }, "there is nothing to enhance")
        try view.picture("meeting-no-speech")
        try meeting("failed", state: "transcribed", turns: 12, extra: "UPDATE meeting_segments SET status = 'failed', text = NULL WHERE id IN ('failed-3', 'failed-4'); UPDATE meetings SET error = '2 chunks failed' WHERE id = 'failed'")
        await open("failed")
        says("Retry 2 failed parts")
        says("2 parts could not be transcribed")
        says("need an AI model")
        try view.picture("meeting-failed-parts")
        page.tab = .summary
        says("No summary yet")
        try view.picture("meeting-no-summary")
    }

    func testTheEndOfARun() async throws {
        try model()
        let run = { (id: String, kind: String, status: String, error: String) in "INSERT INTO llm_runs (id, scope, scope_id, meeting_id, kind, started_by, status, graph_version, resume_count, lost_records, started_at, updated_at, error_kind, error_detail) VALUES ('r-\(id)', 'meeting', '\(id)', '\(id)', '\(kind)', 'button', '\(status)', 1, 0, 0, 5, 5, 'provider_timeout', '\(error)')" }
        try meeting("bad", turns: 12, extra: run("bad", "enhance", "failed", "The model did not answer in time."))
        await open("bad")
        says("Enhance failed. The model did not answer in time.")
        try view.picture("meeting-run-failed")
        try meeting("stopped", turns: 12, extra: run("stopped", "summarize", "interrupted", ""))
        await open("stopped")
        says("Summarize stopped when Openstyle closed.")
        try view.picture("meeting-run-interrupted")
    }

    func testTheOlderSummaries() async throws {
        try meeting(turns: 12, extra: "INSERT INTO meeting_summary_versions (meeting_id, markdown, llm_model, created_at, replaced_at, partial) VALUES ('review', '## Overview\n\nAn older text about the **launch**.', 'local-mlx/gemma-4-e2b', 1700000000000, 1710000000000, 1), ('review', 'The first text.', 'local-mlx/gemma-4-e2b', 1690000000000, 1700000000000, 0)")
        try sql("UPDATE meeting_summaries SET partial = 1, created_at = 1; UPDATE meeting_speakers SET confirmed_at = 5 WHERE display_name IS NOT NULL")
        list.load()
        await open()
        page.tab = .summary
        says("This summary is not complete")
        says("You changed names after this summary")
        says("gemma-4-e2b")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 1_200)) // the list makes only what is in sight
        XCTAssertEqual(page.versions.map(\.partial), [false, true], "the last one that was replaced is the first")
        page.version = page.versions[1].id
        try view.picture("meeting-older-summaries")
        says("An older text about the")
        page.version = page.versions[0].id
        XCTAssertFalse(labels().contains { $0.contains("An older text about the") }, "one at a time")
    }
}
