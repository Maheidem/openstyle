import AppKit
@testable import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// The small window for a question, its hotkey, and the dictation that waits for it. The model is a false one, and all names are fictional.
@MainActor final class BubbleTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var app: AppModel { screen.model }
    private var model: AskModel { screen.model.quick }
    private var isOpen: Bool { screen.app.bubble.panel.isOpen }
    /// The view of the small window.
    private var view: NSView? { NSApp.windows.first { $0 is NSPanel && $0.isVisible && $0.contentView?.voices.contains { $0.label == "Your question" } == true }?.contentView }
    private let chord = "Control+Alt", key = "Control+Alt+K"

    override func setUp() async throws { screen = try Screen() }
    override func tearDown() async throws {
        await screen.app.end()
        screen.close()
    }

    private func turnOn() {
        app.settings.set(asksAnywhere: true)
        XCTAssertNotNil(screen.mac.hotkeys[key])
    }
    private func words() -> [String] { view?.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } ?? [] }
    private func says(_ text: String, _ there: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertEqual(words().contains { $0.contains(text) }, there, "“\(text)” in \(words())", file: file, line: line)
    }
    private func press(_ label: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let button = try XCTUnwrap(view?.voices.first { $0.isControl && $0.label.contains(label) }, "\(label) in \(words())", file: file, line: line)
        XCTAssertTrue(button.press(), label, file: file, line: line)
        view?.settle()
    }
    /// The press of a hotkey, and what the app does with it.
    private func down(_ key: String) async { screen.mac.hotkeys[key]?.down(); await turn() }
    private func up(_ key: String) async { screen.mac.hotkeys[key]?.up(); await turn() }
    private func turn() async { await withCheckedContinuation { done in DispatchQueue.main.async { done.resume() } } }
    private func question(_ text: String, _ script: [[String: Any]]) throws -> String { "\(text) <say>\(String(decoding: try JSONSerialization.data(withJSONObject: script), as: UTF8.self))</say>" }
    private func answered(file: StaticString = #filePath, line: UInt = #line) async {
        await screen.until("an answer", file: file, line: line) { !self.model.isBusy && self.model.messages.last?.isUser == false }
        view?.settle()
    }
    private func clean() throws {
        try screen.sql("UPDATE chat_messages SET content = trim(substr(content, 1, instr(content, '<say>') - 1)) WHERE instr(content, '<say>') > 0; UPDATE chat_messages SET ms = 1400;")
        model.load()
        view?.settle()
    }
    private func picture(_ name: String) throws { let view = try XCTUnwrap(view); view.settle(); try view.picture(name) }

    /// A meeting in a folder in a folder.
    private func fill() throws {
        let summary = #"{"title":"Plan","summary":"We ship.","key_points":[],"decisions":["We ship on Friday"],"action_items":[],"open_questions":[]}"#
        try screen.sql("""
            INSERT INTO meeting_folders (id, name, parent_id, created_at, updated_at) VALUES ('work', 'Spring launch', NULL, 1, 1), ('shop', 'Shop', 'work', 1, 1);
            INSERT INTO meetings (id, title, title_source, status, folder_id, started_at, duration_ms, created_at) VALUES ('m1', 'Weekly plan', 'user', 'summarized', 'shop', 1772539200000, 3600000, 5), ('m2', 'Kickoff', 'user', 'summarized', NULL, 1772452800000, 3600000, 5);
            INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('s1', 'm1', 'system', 0, 65000, 69000, 'We ship the lamp on Friday.', 'ok', '1');
            INSERT INTO meeting_summaries (meeting_id, markdown, summary_json, created_at) VALUES ('m1', 'We ship.', '\(summary)', 1), ('m2', 'We ship.', '\(summary)', 1);
            """)
        try screen.use(.llm, "gemma-4-e2b")
        app.meetings.load()
    }

    // MARK: the keys

    func testWithoutAskADictationDoesNotWait() async throws {
        XCTAssertNil(screen.mac.hotkeys[key], "off until the person turns it on")
        await down(chord)
        XCTAssertTrue(app.flow.recording)
        await up(chord)
        // On, but with keys that begin in another way.
        turnOn()
        app.settings.set(askHotkey: OSHotkey(accelerator: "Command+Shift+J"))
        XCTAssertNotNil(screen.mac.hotkeys["Command+Shift+J"])
        XCTAssertNil(screen.mac.hotkeys[key])
        await screen.until("the end of the first one") { self.app.flow.phase == nil || self.app.flow.phase == .quiet }
        await down(chord)
        XCTAssertTrue(app.flow.recording)
        await up(chord)
        app.settings.set(asksAnywhere: false)
        XCTAssertNil(screen.mac.hotkeys["Command+Shift+J"])
    }

    func testTheLastKeyOpensTheWindow() async throws {
        turnOn()
        await down(chord)
        XCTAssertFalse(app.flow.recording, "it waits for the last key")
        await down(key)
        XCTAssertTrue(isOpen)
        await up(key)
        await up(chord)
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNil(app.flow.phase)
        XCTAssertEqual(screen.mac.takes, 0, "no dictation")
        // The same keys close it.
        await down(chord); await down(key); await up(key); await up(chord)
        XCTAssertFalse(isOpen)
    }

    func testADictationComesAfterTheWait() async throws {
        turnOn()
        let start = ContinuousClock.now
        await down(chord)
        XCTAssertFalse(app.flow.recording)
        await screen.until("the dictation") { self.app.flow.recording }
        XCTAssertGreaterThanOrEqual(start.duration(to: .now), HotkeyGuard.wait)
        // It keeps its keys.
        await down(key)
        XCTAssertFalse(isOpen)
        XCTAssertTrue(app.flow.recording)
        await up(key)
        await up(chord)
        XCTAssertFalse(app.flow.recording)
        // A short tap is what it was.
        await screen.until("the end") { self.app.flow.phase == nil || self.app.flow.phase == .quiet }
        let takes = screen.mac.takes
        await down(chord); await up(chord)
        XCTAssertEqual(screen.mac.takes, takes + 1)
        XCTAssertFalse(app.flow.recording)
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertFalse(app.flow.recording, "nothing starts later")
    }

    func testTheEndOfADictationDoesNotWait() async throws {
        turnOn()
        app.settings.set(toggles: true)
        await down(chord); await up(chord)
        XCTAssertTrue(app.flow.recording)
        await down(chord)
        XCTAssertFalse(app.flow.recording)
        await up(chord)
    }

    func testNothingWaitsForAKeyThatCannotCome() async throws {
        turnOn()
        await down(chord)
        XCTAssertFalse(app.flow.recording)
        screen.mac.hotkeys[key]?.fault(text: "gone")
        await turn()
        XCTAssertTrue(app.askHotkeyFault)
        XCTAssertTrue(app.flow.recording, "the one that waited starts")
        await up(chord)
        await screen.until("the end") { self.app.flow.phase == nil || self.app.flow.phase == .quiet }
        await down(chord)
        XCTAssertTrue(app.flow.recording)
        await up(chord)
        screen.mac.hotkeys[key]?.fault(text: nil)
        await turn()
        XCTAssertFalse(app.askHotkeyFault)
        // The hotkeys change while one waits: its key-up never comes.
        await screen.until("the end") { self.app.flow.phase == nil || self.app.flow.phase == .quiet }
        await down(chord)
        app.records(true, for: "ask")
        try await Task.sleep(for: .milliseconds(250))
        XCTAssertFalse(app.flow.recording)
        app.records(false, for: "ask")
        await screen.until("the keys again") { self.screen.mac.hotkeys[self.key] != nil }
    }

    // MARK: the window

    func testAQuestionInTheSmallWindow() async throws {
        try fill()
        turnOn()
        app.page = .meetings
        app.meetings.show(meeting: "m1")
        await down(key)
        XCTAssertEqual(model.scope, .meeting(id: "m1"))
        view?.settle()
        says("In Weekly plan")
        await screen.until("the cursor is in the field") { self.view?.window?.firstResponder is NSTextView }
        for control in view?.voices ?? [] where control.isControl { XCTAssertFalse(control.label.isEmpty, "a control without a name") }
        try picture("bubble-start")

        model.send(try question("When do we ship?", [["content": ["On **Friday** ", "[S1]."], "gap": 300]]))
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        says("Writes")
        await answered()
        try clean()
        says("When do we ship?"); says("On Friday")
        try picture("bubble-answer")
        XCTAssertTrue(app.ask.messages.isEmpty, "the page has its own conversation")

        // One step wider, with the same question.
        XCTAssertEqual(model.wider, .folder(id: "shop"))
        try press("Ask in Spring launch / Shop")
        XCTAssertEqual(model.scope, .folder(id: "shop"))
        await screen.until("the question again") { !self.model.isBusy && self.model.messages.contains(where: \.isUser) }
        XCTAssertEqual(model.messages.first?.text, "When do we ship?")
        model.widen()
        XCTAssertEqual(model.scope, .folder(id: "work"))
        await screen.until("the end") { !self.model.isBusy }
        model.widen()
        XCTAssertEqual(model.scope, .all)
        XCTAssertNil(model.wider)
        await screen.until("the end") { !self.model.isBusy }

        // The page goes on with the same conversation, and the words that did not go come along.
        model.text = "And who"
        let thread = model.open
        try press("Open in Ask")
        XCTAssertFalse(isOpen)
        XCTAssertEqual(app.page, .ask)
        XCTAssertEqual(app.ask.open, thread)
        XCTAssertEqual(app.ask.text, "And who")
        XCTAssertEqual(model.text, "")
    }

    func testAWayToTheMeetingAndANewStart() async throws {
        try fill()
        turnOn()
        await down(key)
        XCTAssertEqual(model.scope, .all)
        view?.settle()
        says("In all meetings")
        says("Ask in", false)
        model.send(try question("When do we ship?", [["content": "On Friday [S1]."]]))
        await answered()
        let source = try XCTUnwrap(model.messages.last?.sources.first)
        try press("1 source")
        try press("Open")
        XCTAssertFalse(isOpen)
        XCTAssertEqual(app.page, .meetings)
        XCTAssertEqual(app.meetings.page?.id, source.meeting)
        // The next time there is a new conversation, about what is in sight. Words that did not go are still there.
        model.text = "What about"
        await down(key)
        XCTAssertEqual(model.scope, .meeting(id: source.meeting))
        XCTAssertTrue(model.messages.isEmpty)
        XCTAssertEqual(model.text, "What about")
        // Without the main window, nothing is in sight.
        app.closeBubble()
        screen.app.window?.close()
        await down(key)
        XCTAssertEqual(model.scope, .all)
        XCTAssertNil(screen.app.window, "the app does not come to the front")
    }

    /// Closed and open again while the answer comes: the same conversation goes on.
    func testTheWindowComesBackToItsAnswer() async throws {
        try fill()
        turnOn()
        app.page = .meetings
        app.meetings.show(meeting: "m1")
        await down(key)
        model.send(try question("When do we ship?", [["content": "On Friday. ", "repeat": 14, "gap": 200]]))
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        let thread = try XCTUnwrap(model.open)
        try clean()
        XCTAssertNotNil(view?.voices.first { $0.label == "Stop" && $0.isControl })
        try picture("bubble-live")
        await down(key)
        XCTAssertFalse(isOpen)
        let before = model.live?.text.count ?? 0
        app.meetings.show(meeting: "m2")
        await down(key)
        XCTAssertTrue(isOpen && model.isBusy)
        XCTAssertEqual(model.open, thread)
        XCTAssertEqual(model.scope, .meeting(id: "m1"))
        await screen.until("more words") { (self.model.live?.text.count ?? 0) > before }
        view?.settle()
        says("In Weekly plan")
        // It ends without the window. The next time the whole answer is there.
        await down(key)
        XCTAssertFalse(isOpen)
        await answered()
        await down(key)
        XCTAssertEqual(model.open, thread)
        view?.settle()
        says("On Friday. On Friday.")
        // Now the person has seen it.
        await down(key)
        await down(key)
        XCTAssertTrue(isOpen)
        XCTAssertNil(model.open)
        XCTAssertEqual(model.scope, .meeting(id: "m2"))
        XCTAssertTrue(model.messages.isEmpty)
    }

    /// A click in another app closes the window, and the answer goes on.
    func testAClickOutside() async throws {
        try fill()
        turnOn()
        await down(key)
        model.send(try question("When do we ship?", [["content": "On Friday. ", "repeat": 6, "gap": 200]]))
        XCTAssertTrue(isOpen)
        let click = try XCTUnwrap(NSEvent.mouseEvent(with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        try XCTUnwrap(Quiet.clickOutside)(click)
        XCTAssertFalse(isOpen)
        XCTAssertTrue(model.isBusy)
        await answered()
        await down(key)
        view?.settle()
        says("On Friday. On Friday.")
    }

    /// The page took the conversation, so the small window does not show it again. Words on the page stay.
    func testThePageKeepsItsOwnWords() async throws {
        try fill()
        turnOn()
        app.ask.text = "My own words"
        await down(key)
        model.send(try question("When do we ship?", [["content": "On Friday. ", "repeat": 20, "gap": 200]]))
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        model.text = "And who"
        let thread = model.open
        try press("Open in Ask")
        XCTAssertFalse(isOpen)
        XCTAssertEqual(app.ask.open, thread)
        XCTAssertEqual(app.ask.text, "My own words")
        XCTAssertEqual(model.text, "And who")
        XCTAssertTrue(app.ask.isBusy)
        await down(key)
        XCTAssertNil(model.open)
        XCTAssertFalse(model.isBusy)
    }

    /// The changes, a fault, many sources and a very long title, in the little room that there is.
    func testWhatNeedsRoom() async throws {
        try fill()
        turnOn()
        await down(key)
        model.show(.folder(id: "shop"))
        let rename = "```openstyle-action\n{\"type\":\"rename_meeting\",\"meeting\":\"M1\",\"title\":\"Launch plan\"}\n```"
        model.send(try question("rename the meeting", [["content": "I can do this:\n\n\(rename)"]]))
        await answered()
        try clean()
        says("Do it: Rename a meeting"); says("No: Rename a meeting")
        says("Always", false)
        try picture("bubble-change")

        model.open(nil)
        model.send(try question("Is it there?", [["status": 400, "content": "no such model"]]))
        await screen.until("a fault") { self.model.conversation?.failure != nil }
        try clean()
        says("could not answer (HTTP 400)"); says("Try again")
        says("(HTTP 400). Try again.", false)
        try picture("bubble-fault")

        model.show(.all)
        let lines = ["We ship on **Friday** [S1], and Ana sends the offer [S2].\n\n", "The lamp costs ninety euros [S2].\n\n", "The printer needs a week [S1].\n\n"]
        model.send(try question("Tell me all", [["content": lines]]))
        await answered()
        try clean()
        try press("sources")
        says("Hide the sources")
        for number in 1 ... 2 { says("Open: \(number) · ") }
        try picture("bubble-sources")

        try screen.sql("UPDATE meetings SET title = 'The long meeting about the spring launch, the price of the lamp, the offer to the printer and all other things' WHERE id = 'm1'; UPDATE meeting_folders SET name = 'Shop for lamps, chairs and tables in Lisbon and Porto' WHERE id = 'shop';")
        model.begin(.meeting(id: "m1"))
        view?.settle()
        says("In The long meeting about the spring launch")
        try picture("bubble-long-title")
    }

    func testWithoutMeetings() async throws {
        turnOn()
        await down(key)
        view?.settle()
        says("Ask answers from your meetings. Record or import one first.")
        try picture("bubble-no-meetings")
    }

    func testWithoutAModel() async throws {
        turnOn()
        await down(key)
        model.text = "When?"
        model.send("When?")
        view?.settle()
        says("No AI model is set up yet")
        XCTAssertEqual(model.text, "When?")
        try picture("bubble-no-model")
        try press("Open Models")
        XCTAssertFalse(isOpen)
        XCTAssertEqual(app.page, .models)
    }

    func testAnAnswerComesWithoutTheWindow() async throws {
        try fill()
        turnOn()
        app.page = .ask
        await down(key)
        model.send(try question("When do we ship?", [["content": ["On ", "Friday."], "gap": 200]]))
        await down(key)
        XCTAssertFalse(isOpen)
        XCTAssertEqual(app.ask.threads.count, 1, "the page shows it at once")
        await answered()
        app.ask.open(model.open)
        XCTAssertEqual(app.ask.messages.count, 2)
        // The end of the app closes the window.
        await down(key)
        XCTAssertTrue(isOpen)
        await app.stop()
        XCTAssertFalse(isOpen)
        XCTAssertNil(screen.mac.hotkeys[key])
    }

    // MARK: the settings

    func testTheSettings() throws {
        app.page = .settings
        let window = screen.app.window!, view = window.contentView!
        window.setContentSize(NSSize(width: 1_080, height: 2_400)); view.settle()
        func has(_ text: String) -> Bool { view.voices.contains { $0.label.contains(text) || $0.value.contains(text) } }
        XCTAssertTrue(has("Ask from any app"))
        XCTAssertFalse(has("Shortcut for Ask"))
        turnOn()
        view.settle()
        XCTAssertTrue(has("Shortcut for Ask"))
        XCTAssertTrue(has("A dictation starts a moment later"))
        XCTAssertFalse(has("Use ⌃⌥K"))
        try view.picture("bubble-settings")

        let keys = { try XCTUnwrap(OSHotkey(accelerator: $0)) }
        let settings = app.settings
        XCTAssertTrue(settings.isNotForAsk(try keys("Control+Alt")))
        XCTAssertTrue(settings.isNotForAsk(try keys("Control+Shift")))
        XCTAssertFalse(settings.isNotForAsk(try keys("Command+Shift+J")))
        settings.set(askHotkey: try keys("Command+Shift+J"))
        view.settle()
        XCTAssertFalse(has("A dictation starts a moment later"))
        XCTAssertTrue(has("Use ⌃⌥K"))
        // A dictation gets the same keys later. It goes first.
        settings.set(hotkey: try keys("Command+Shift+J"))
        view.settle()
        XCTAssertTrue(has("A dictation has this shortcut now"))
        XCTAssertFalse(has("Press it again to close the window."))
        try screen.sql("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('shop', 'Shop', 1, 1); INSERT INTO settings (key, value) VALUES ('chat_auto_allow_folders', '[\"shop\"]');")
        settings.load()
        view.settle()
        XCTAssertTrue(has("Changes without a question"))
        try view.picture("bubble-settings-taken")
        settings.set(hotkey: try keys("Control+Shift+Alt"))
        settings.set(askHotkey: try keys("Command+Shift+J"))
        view.settle()
        XCTAssertTrue(has("Press it again to close the window."))
        // Without the permission, no shortcut works.
        screen.mac.accessibilityAllowed = false
        app.comeBack()
        view.settle()
        XCTAssertTrue(has("Turn on Accessibility. This shortcut needs it."))
        XCTAssertFalse(has("Press it again to close the window."))
        try view.picture("bubble-settings-accessibility")
        screen.mac.accessibilityAllowed = true
        app.comeBack()
        settings.set(askHotkey: nil)
        XCTAssertEqual(settings.askHotkey?.accelerator, key)
        XCTAssertNotNil(screen.mac.hotkeys[key])
    }
}
