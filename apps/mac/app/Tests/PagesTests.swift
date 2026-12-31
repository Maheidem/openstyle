import AppKit
import OpenstyleDesignSystem
import SwiftUI
import XCTest
@testable import Openstyle

/// The pages as a person uses them: each press goes through VoiceOver. With OPENSTYLE_EVIDENCE, the pictures for the design review.
@MainActor final class PagesTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }

    override func setUp() async throws {
        screen = try Screen()
        try screen.use(.voice, "speech")
        try core.setSetting(key: "llm_cleanup", value: "false")
    }
    override func tearDown() async throws { screen.close() }

    private func fill() throws {
        // Fictional texts. SQL, because the core has no way to write another time.
        let now = Date(), utc = DateFormatter()
        (utc.timeZone, utc.dateFormat, utc.locale) = (TimeZone(identifier: "UTC"), "yyyy-MM-dd HH:mm:ss", Locale(identifier: "en_US_POSIX"))
        let noon = Calendar.current.date(bySettingHour: 0, minute: 20, second: 0, of: now)!
        let rows: [(Date, String, String?, String?)] = [
            (noon.addingTimeInterval(600), "um confirm tomorrow's meeting at ten with the product team", "Confirm tomorrow's meeting at 10 with the product team.", nil),
            (noon, "Shopping list: coffee, bread and cheese.", nil, nil),
            (noon.addingTimeInterval(-7_200), "so the second draft is ready the numbers for march are still missing and i will add them after lunch then we can send it to the client", "The second draft is ready. The numbers for March are still missing, and I will add them after lunch. Then we can send it to the client.", nil),
            (noon.addingTimeInterval(-9_000), "please book the small room for friday", nil, "model_missing"),
            (noon.addingTimeInterval(-864_000), "Remember to water the plants before the trip.", nil, nil),
        ]
        for (i, row) in rows.enumerated() {
            let q = { (s: String?) in s.map { "'" + $0.replacingOccurrences(of: "'", with: "''") + "'" } ?? "NULL" }
            try sql("INSERT INTO transcription_history (raw_text, cleaned_text, voice_provider, voice_model, duration_ms, audio_duration_ms, fixes_count, cleanup_skipped, created_at) VALUES (\(q(row.1)), \(q(row.2)), 'local-mlx', 'local-mlx/parakeet-tdt-0.6b-v3', 420, \(8_000 + i * 9_000), 2, \(q(row.3)), '\(utc.string(from: row.0))')")
        }
        for (term, note) in [("Nguyen", "client"), ("Maré Alta", "project"), ("account number", nil), ("Søren", "colleague")] { _ = try core.addVocabulary(term: term, notes: note) }
        screen.model.dictations.load()
        screen.model.vocabulary.load()
    }

    private func sql(_ text: String) throws {
        let p = Process(), input = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        p.arguments = [screen.dir.appending(path: "openstyle-native.sqlite").path]
        p.standardInput = input
        try p.run()
        // The sqlite3 of macOS 15 refuses the search triggers of the database without it.
        input.fileHandleForWriting.write(Data((".timeout 2000\nPRAGMA trusted_schema = ON;\n" + text + ";").utf8))
        try input.fileHandleForWriting.close()
        p.waitUntilExit()
        XCTAssertEqual(p.terminationStatus, 0)
    }

    private func labels() -> [String] { view.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } }

    private func eachControlHasAName(_ place: String, in view: NSView, file: StaticString = #filePath, line: UInt = #line) {
        let controls = view.voices.filter(\.isControl)
        XCTAssertFalse(controls.isEmpty, place, file: file, line: line)
        // The three buttons of the window are of macOS.
        for control in controls where control.label.isEmpty { XCTFail("\(place): \(control.role?.rawValue ?? "") without a name", file: file, line: line) }
    }

    func testAnEmptyAppSaysWhatToDo() throws {
        try view.picture("home-empty")
        eachControlHasAName("home", in: view)
        view.press("Dictations")
        XCTAssertTrue(labels().contains("Hold ⌃⌥ to dictate. Speak, then release. Your first dictation will appear here."), "\(labels())")
        try view.picture("dictations-empty")
        view.press("Vocabulary")
        try view.picture("vocabulary-empty")
        view.press("Add your first term")
        XCTAssertNotNil(screen.model.vocabulary.draft)
        eachControlHasAName("form", in: view)
    }

    func testTheEmptyPageOfAHotkeyThatToggles() throws {
        XCTAssertFalse(labels().contains("View all"), "there is nothing to view")
        try core.setSetting(key: "hotkey_mode", value: "toggle")
        screen.model.page = .dictations
        XCTAssertTrue(labels().contains("Press ⌃⌥ to dictate. Speak, then press it again. Your first dictation will appear here."), "\(labels())")
        try view.picture("dictations-empty-toggle")
    }

    func testHomeTellsWhatIsMissing() throws {
        (screen.mac.microphoneAllowed, screen.mac.accessibilityAllowed) = (nil, false)
        screen.model.refresh()
        try view.picture("home-setup")
        view.press("Allow microphone")
        view.settle()
        XCTAssertEqual(screen.mac.done, ["ask"])
        view.press("Open Accessibility settings")
        XCTAssertEqual(screen.mac.done.last, "settings accessibility")
        XCTAssertEqual(screen.model.microphoneAllowed, true)
    }

    func testDictations() throws {
        try fill()
        XCTAssertTrue(labels().contains("View all"))
        try view.picture("home")
        view.press("Dictations")
        let model = screen.model.dictations
        XCTAssertEqual(model.total, 5)
        XCTAssertEqual(model.days.map(\.id).prefix(2), ["Today", "Yesterday"])
        eachControlHasAName("dictations", in: view)
        try view.picture("dictations")
        view.press("Show original text")
        XCTAssertTrue(labels().contains("um confirm tomorrow's meeting at ten with the product team"))
        view.press("Copy text")
        XCTAssertEqual(screen.mac.board.string(forType: .string), "um confirm tomorrow's meeting at ten with the product team", "it copies what it shows")
        model.search = "client"
        XCTAssertEqual(model.total, 1)
        model.search = "zebra"
        try view.picture("dictations-no-match")
        view.press("Clear filters")
        model.period = .today
        XCTAssertEqual(model.total, 2)
        model.period = .week
        XCTAssertEqual(model.total, 4)
        model.clear()
        view.press("Delete")
        XCTAssertEqual(model.total, 5, "first a question")
        try view.picture("dictations-delete")
        XCTAssertNotNil(model.toDelete)
        view.press("Delete") // the one of the question: the page behind it is off
        XCTAssertEqual(model.total, 4)
        XCTAssertNil(model.toDelete)
    }

    func testManyDictationsHavePages() throws {
        try sql("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 101) INSERT INTO transcription_history (raw_text, voice_provider, voice_model, duration_ms, audio_duration_ms, fixes_count) SELECT 'text ' || i, 'x', 'x', 1, 1, 0 FROM n")
        let model = screen.model.dictations
        model.load()
        XCTAssertEqual([model.pages, model.days.flatMap(\.entries).count], [3, 50])
        model.turn(1); model.turn(1); model.turn(1)
        XCTAssertEqual([model.page, model.days.flatMap(\.entries).count], [2, 1])
        model.delete(model.days[0].entries[0])
        XCTAssertEqual([model.page, model.days.flatMap(\.entries).count], [1, 50], "the last page is gone")
    }

    func testVocabulary() throws {
        try fill()
        view.press("Vocabulary")
        let model = screen.model.vocabulary
        try view.picture("vocabulary")
        eachControlHasAName("vocabulary", in: view)
        view.press("Edit Nguyen")
        XCTAssertEqual(model.draft?.notes, "client")
        // Only the term: the note stays, also when another program changed it since.
        let id = try XCTUnwrap(model.draft?.id)
        _ = try core.changeVocabulary(id: id, term: nil, notes: "new client")
        model.draft?.term = "Nguyễn"
        view.press("Save")
        let entry = try XCTUnwrap(model.entries.first { $0.id == id })
        XCTAssertEqual([entry.term, entry.notes], ["Nguyễn", "new client"])
        view.press("Add term")
        model.draft?.term = String(repeating: "x", count: 5_000)
        model.save()
        XCTAssertNotNil(model.formFault, "the form stays and says why")
        view.press("Cancel")
        XCTAssertNil(model.draft)
        view.press("Delete Søren")
        try view.picture("vocabulary-delete")
        model.toDelete.map(model.delete)
        model.toDelete = nil
        XCTAssertEqual(model.total, 3)
        model.search = "alta"
        XCTAssertEqual(model.entries.map(\.term), ["Maré Alta"])
    }

    /// Without the mode of VoiceOver: with it, SwiftUI leaves the keyboard focus where it is.
    func testTheFormStartsInTheTerm() throws {
        try fill()
        Voice.turn(on: false)
        screen.model.page = .vocabulary
        view.settle()
        for entry in [screen.model.vocabulary.entries.last, nil] {
            screen.model.vocabulary.edit(entry)
            view.settle()
            let editor = try XCTUnwrap(screen.app.window?.firstResponder as? NSTextView, "the person can type at once")
            XCTAssertEqual(editor.string, entry?.term ?? "")
            try view.picture(entry == nil ? "vocabulary-new" : "vocabulary-edit")
            screen.model.vocabulary.draft = nil
            view.settle()
        }
    }

    func testTheFieldWithTheFocusIsSavedAtTheEnd() async throws {
        Voice.turn(on: false)
        screen.model.page = .vocabulary
        screen.model.vocabulary.edit(nil)
        view.settle()
        try XCTUnwrap(screen.app.window?.firstResponder as? NSTextView).insertText("Girassol", replacementRange: NSRange(location: 0, length: 0))
        await screen.app.end()
        XCTAssertEqual(try core.vocabulary(search: "", limit: 9, offset: 0).items.map(\.term), ["Girassol"])
    }

    func testTheTrayPanel() async throws {
        try fill()
        // A button of a hidden window, so that nothing appears in the menu bar of the person.
        let home = NSWindow(contentRect: NSRect(x: 400, y: 600, width: 40, height: 24), styleMask: .borderless, backing: .buffered, defer: false)
        home.isReleasedWhenClosed = false
        let button = NSStatusBarButton(frame: NSRect(x: 0, y: 0, width: 40, height: 24))
        home.contentView?.addSubview(button)
        home.orderFrontRegardless()
        defer { home.close() }
        let tray = screen.app.tray!, before = Set(NSApp.windows)
        tray.show(on: button)
        XCTAssertEqual(button.image?.isTemplate, true, "macOS gives it the color of the menu bar")
        XCTAssertEqual(button.accessibilityLabel(), "Openstyle")
        tray.toggle(button)
        XCTAssertTrue(tray.panel.isOpen)
        let panel = try XCTUnwrap(Set(NSApp.windows).subtracting(before).first { $0 is NSPanel })
        XCTAssertFalse(panel.canBecomeKey)
        let content = try XCTUnwrap(panel.contentView)
        eachControlHasAName("tray", in: content)
        try content.picture("tray")
        screen.mac.escape?()
        XCTAssertFalse(tray.panel.isOpen)
        XCTAssertNil(screen.mac.escape, "the other apps have their Escape again")
        // It starts a dictation, and the panel goes away.
        tray.toggle(button)
        let second = try XCTUnwrap(NSApp.windows.last { $0 is NSPanel && $0.isVisible && !before.contains($0) })
        second.contentView?.press("Start dictation")
        XCTAssertFalse(tray.panel.isOpen)
        await screen.until("recording") { screen.flow.recording && screen.mac.tone.receive != nil }
        await screen.until("the icon says it") { button.accessibilityLabel() == "Openstyle, dictating" }
        XCTAssertEqual(button.image?.isTemplate, false, "it is coral")
        tray.toggle(button)
        let live = try XCTUnwrap(NSApp.windows.last { $0 is NSPanel && $0.isVisible && !before.contains($0) && $0 !== screen.app.pill.panel })
        try live.contentView?.picture("tray-dictating")
        live.contentView?.press("Stop")
        XCTAssertFalse(screen.flow.recording)
        await screen.until("the icon is as before") { button.toolTip == "Openstyle" }
        // Only a picture for the review: the real menu bar needs a person at the Mac.
        for (name, state) in [("idle", OSMark.MenuBarState.idle), ("recording", .recording)] {
            let bar = NSHostingView(rootView: Icon(image: OSMark.menuBarImage(state)))
            home.contentView = bar
            home.setContentSize(NSSize(width: 60, height: 24))
            try bar.picture("menubar-\(name)")
        }
    }

    /// The real pill window in each of its states.
    func testThePictureOfEachStateOfThePill() async throws {
        let mac = screen.mac
        func pill() throws -> NSView { try XCTUnwrap(screen.app.pill.panel?.contentView) }
        mac.hotkeys["Control+Alt"]?.down()
        await screen.until("open") { mac.tone.receive != nil }
        try await Task.sleep(for: .milliseconds(400))
        try pill().picture("pill-1-open")
        for level in [Float(0.02), 0.3, 0.1, 0.5, 0.05, 0.25, 0.4, 0.1] { mac.tone.play(seconds: 0.15, rate: 48_000, levels: [level], voice: true) }
        await screen.until("levels") { screen.flow.levels.contains { $0 > 0.3 } }
        try pill().picture("pill-2-recording")
        mac.tone.play(seconds: 2, rate: 48_000, levels: [0])
        await screen.until("silent") { screen.flow.silent }
        try pill().picture("pill-3-silent")
        try screen.use(.voice, "silent")
        mac.hotkeys["Control+Alt"]?.up()
        try await Task.sleep(for: .milliseconds(900))
        try pill().picture("pill-4-working")
        XCTAssertTrue(try pill().voices.contains { $0.label == "Transcribing" })
        screen.flow.cancel()
        await screen.until("gone") { screen.flow.phase == nil }
        try screen.use(.voice, "speech")
        await screen.dictate()
        await screen.until("delivered") { screen.flow.phase == .delivered }
        try await Task.sleep(for: .milliseconds(260))
        try pill().picture("pill-5-delivered")
        await screen.until("gone") { screen.flow.phase == nil }
        try screen.use(.voice, "broken")
        await screen.dictate()
        await screen.until("failed") { screen.flow.canRetry }
        try await Task.sleep(for: .milliseconds(450))
        eachControlHasAName("pill", in: try pill())
        try pill().picture("pill-6-failed")
        try pill().press("Dismiss")
        XCTAssertEqual(screen.flow.phase, .cancelled)
    }
}

private struct Icon: View {
    let image: NSImage
    var body: some View { Image(nsImage: image).foregroundStyle(.primary).frame(width: 60, height: 24).background(OSColor.Neutral.background) }
}
