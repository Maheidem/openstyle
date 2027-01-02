import AppKit
import OpenstyleDesignSystem
import SwiftUI
import XCTest
@testable import Openstyle

/// The recording, the list and the folders, as a person uses them. The recorder is a false program: no microphone opens. All names are fictional.
@MainActor final class MeetingsTests: XCTestCase {
    private var screen: Screen!, tools: URL!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var model: MeetingsModel { screen.model.meetings }
    private var flow: MeetingFlow { screen.model.meeting }

    override func setUp() async throws {
        tools = FileManager.default.temporaryDirectory.appending(path: "openstyle-tools-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tools, withIntermediateDirectories: true)
        let fake = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "fake-providers", withExtension: nil))
        try FileManager.default.createSymbolicLink(at: tools.appending(path: "macos-meeting-capture"), withDestinationURL: fake)
        try devices("MacBook microphone", "MacBook speakers")
        screen = try Screen(Programs(helpers: tools.path))
        screen.model.page = .meetings
    }
    override func tearDown() async throws {
        if flow.runs { flow.stop(); await screen.until("saved") { self.flow.phase == .idle } }
        screen.close()
        try? FileManager.default.removeItem(at: tools)
    }

    private func devices(_ mic: String, _ speaker: String) throws {
        let one = { (name: String) in ["uid": "uid " + name, "name": name, "transport": "bltn"] }
        let all: [String: Any] = ["defaultInput": "uid " + mic, "defaultOutput": "uid " + speaker, "inputs": [one(mic)], "outputs": [one(speaker)]]
        try JSONSerialization.data(withJSONObject: all).write(to: tools.appending(path: "devices"))
    }
    private func recorder(_ mode: String) throws { try Data(mode.utf8).write(to: tools.appending(path: "capture")) }

    private func sql(_ text: String) throws { try screen.sql(text) }
    private func stored(_ query: String) throws -> String {
        let p = Process(), output = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        (p.arguments, p.standardOutput) = ([screen.dir.appending(path: "openstyle-native.sqlite").path, query], output)
        try p.run()
        p.waitUntilExit()
        return String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func labels(_ view: NSView? = nil) -> [String] { (view ?? self.view).voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } }
    private func says(_ text: String, in view: NSView? = nil, file: StaticString = #filePath, line: UInt = #line) {
        let all = labels(view)
        XCTAssertTrue(all.contains { $0.contains(text) }, "no “\(text)” in \(all)", file: file, line: line)
    }
    private func eachControlHasAName(_ place: String, in view: NSView? = nil, file: StaticString = #filePath, line: UInt = #line) {
        for control in (view ?? self.view).voices where control.isControl && control.label.isEmpty { XCTFail("\(place): \(control.role?.rawValue ?? "") without a name", file: file, line: line) }
    }
    private func small(_ name: String) throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        window.setContentSize(NSSize(width: 760, height: 480))
        try view.picture(name + "-small")
        window.setContentSize(size)
        view.settle()
    }
    private func start() async {
        view.press("Start recording")
        await screen.until("recording") { self.flow.phase == .recording && self.flow.microphone > 0 }
    }

    /// Folders of two levels, each state, and long names.
    private func fill(_ many: Int = 0) throws {
        let work = try core.addMeetingFolder(name: "Work", description: "Product and team meetings. The summary of each one goes to the whole team.", color: "teal", parent: nil)
        let clients = try core.addMeetingFolder(name: "Clients with a name that is much too long for this list", description: nil, color: "violet", parent: work)
        let studies = try core.addMeetingFolder(name: "Studies", description: nil, color: "orange", parent: nil)
        _ = try core.addMeetingFolder(name: "House/Garden".replacingOccurrences(of: "/", with: " and "), description: nil, color: nil, parent: nil)
        let now = Int64(Date.now.timeIntervalSince1970 * 1_000)
        let rows: [(String, String, String, String?, Int64, String?)] = [
            ("review", "Product review with the design and the research team, second part", "summarized", work, 7_420_000, nil),
            ("plan", "Weekly plan", "transcribed", work, 1_082_000, nil),
            ("offer", "Offer for Maré Alta", "recorded", clients, 2_530_000, nil),
            ("price", "Price talk with Søren", "failed", clients, 610_000, "The voice model did not answer."),
            ("talk", "", "interrupted", nil, 95_000, nil),
            ("class", "Portuguese class", "transcribed", studies, 3_347_000, nil),
        ]
        for (i, row) in rows.enumerated() {
            let at = now - Int64(i) * 5_400_000
            try sql("INSERT INTO meetings (id, title, status, folder_id, started_at, ended_at, duration_ms, error, created_at, enhanced_at) VALUES ('\(row.0)', '\(row.1)', '\(row.2)', \(row.3.map { "'\($0)'" } ?? "NULL"), \(at), \(at + row.4), \(row.4), \(row.5.map { "'\($0)'" } ?? "NULL"), \(at), \(row.0 == "class" ? "1" : "NULL"))")
        }
        if many > 0 {
            try sql("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < \(many)) INSERT INTO meetings (id, title, status, started_at, duration_ms, created_at) SELECT 'many-' || i, 'Meeting number ' || i, 'recorded', \(now) - 86400000 - i * 3600000, 1800000 + i * 1000, \(now) - 86400000 - i * 3600000 FROM n")
        }
        model.load()
    }

    // MARK: the recording

    func testTheFirstRecording() async throws {
        await screen.until("devices") { self.flow.devices != nil }
        says("No meetings yet")
        says("Tell everyone that you record")
        says("Microphone: MacBook microphone")
        eachControlHasAName("empty")
        try view.picture("meetings-empty")
        try small("meetings-empty")
        XCTAssertNil(screen.app.pill.panel)

        await start()
        says("Recording")
        eachControlHasAName("recording")
        try view.picture("meetings-recording")
        try small("meetings-recording")
        let pill = try XCTUnwrap(screen.app.pill.panel?.contentView)
        says("Recording a meeting", in: pill)
        eachControlHasAName("capsule", in: pill)
        try pill.picture("capsule-recording")
        XCTAssertEqual(flow.capsule, .recording)
        XCTAssertEqual(model.total, 1)
        let id = try XCTUnwrap(flow.id)
        model.toDelete = try core.meeting(id: id)
        model.delete(model.toDelete!)
        model.toDelete = nil
        await screen.until("refused") { self.model.fault?.contains("recorded now") == true }
        XCTAssertEqual(model.total, 1)

        pill.press("Pause")
        await screen.until("paused") { self.flow.phase == .paused }
        XCTAssertEqual([flow.microphone, flow.mac], [0, 0], "no level while the microphone is closed")
        says("Nothing is recorded")
        // The row of the list has its badge in one label with the title.
        XCTAssertFalse(labels().contains { $0.contains("Recording") || $0 == "RECORDING" }, "nothing is live now: \(labels())")
        XCTAssertTrue(labels().contains { $0.contains("Untitled meeting") && $0.contains("Paused") }, "\(labels())")
        let still = flow.seconds
        try view.picture("meetings-paused")
        try pill.picture("capsule-paused")
        try await Task.sleep(for: .milliseconds(1_200))
        XCTAssertEqual(flow.seconds, still, "the clock stands")
        view.press("Resume")
        await screen.until("again") { self.flow.phase == .recording && self.flow.microphone > 0 }

        view.press("Stop")
        XCTAssertEqual([flow.phase == .saving || flow.phase == .idle, flow.microphone == 0], [true, true])
        await screen.until("saved") { self.flow.phase == .idle }
        await screen.until("hidden") { self.screen.app.pill.panel == nil }
        XCTAssertEqual(try core.meeting(id: id).state, .recorded)
        says("Recorded")
        XCTAssertNil(flow.fault)
    }

    func testSavingNeedsAMoment() async throws {
        try recorder("stubborn")
        await start()
        view.press("Stop")
        XCTAssertEqual(flow.phase, .saving)
        says("Saving the recording")
        try view.picture("meetings-saving")
        try XCTUnwrap(screen.app.pill.panel?.contentView).picture("capsule-saving")
        flow.stop() // a second click does nothing
        flow.pause()
        XCTAssertEqual(flow.phase, .saving)
        await screen.until("saved") { self.flow.phase == .idle }
    }

    /// After the recording, the transcription starts by itself, and the list follows it to its end.
    func testTheListShowsTheWorkOnAMeeting() async throws {
        try screen.use(.voice, "slow")
        await start()
        let id = try XCTUnwrap(flow.id)
        try await Task.sleep(for: .milliseconds(1_500))
        view.press("Stop")
        await screen.until("saved") { self.flow.phase == .idle }
        await screen.until("at work") { self.model.jobs[id] != nil }
        says("Transcribing")
        XCTAssertFalse(labels().contains { $0.contains("Recording") }, "\(labels())")
        try view.picture("meetings-job")
        await screen.until("done") { self.model.jobs.isEmpty }
        XCTAssertNotEqual(try core.meeting(id: id).state, .transcribing)
        XCTAssertFalse(labels().contains { $0.contains("Transcribing") }, "the list read the end")
    }

    func testARecordingGoesIntoTheOpenFolder() async throws {
        try fill()
        let studies = try XCTUnwrap(model.folders.first { $0.name == "Studies" })
        model.show(folder: studies.id)
        says("Goes into Studies")
        await start()
        let id = try XCTUnwrap(flow.id)
        XCTAssertEqual(try core.meeting(id: id).folder, studies.id)
        model.back()
        view.press("Stop")
        await screen.until("saved") { self.flow.phase == .idle }
        XCTAssertEqual(model.folder(studies.id)?.meetings, 2)
    }

    func testOtherDevicesNeedAYes() async throws {
        await start()
        view.press("Stop")
        await screen.until("saved") { self.flow.phase == .idle }
        try devices("Headset", "Headset")
        view.press("Start recording")
        await screen.until("question") { self.flow.question != nil }
        says("Record with these devices?")
        says("last meeting: MacBook microphone")
        try view.picture("meetings-devices")
        try small("meetings-devices")
        view.press("Cancel")
        XCTAssertEqual([flow.question == nil, flow.phase == .idle, model.total == 1], [true, true, true], "nothing was recorded")
        view.press("Start recording")
        await screen.until("question") { self.flow.question != nil }
        view.press("Record")
        await screen.until("recording") { self.flow.phase == .recording }
        XCTAssertEqual(model.total, 2)
    }

    func testWithoutThePermission() throws {
        screen.mac.microphoneAllowed = false
        view.press("Start recording")
        XCTAssertEqual(flow.phase, .idle)
        says("Openstyle cannot hear you")
        try view.picture("meetings-no-permission")
        view.press("Open Microphone settings")
        XCTAssertEqual(screen.mac.done, ["settings microphone"])
    }

    /// macOS asks while the recorder starts, and the person says no.
    func testTheAnswerNoToTheQuestionOfMacOS() async throws {
        screen.mac.microphoneAllowed = nil
        try recorder("fault 0 ERR_START 1")
        flow.start(in: nil)
        XCTAssertEqual(flow.phase, .starting)
        screen.mac.microphoneAllowed = false
        await screen.until("refused") { self.flow.noPermission }
        says("Openstyle cannot hear you")
        view.press("Open Microphone settings")
        XCTAssertEqual(screen.mac.done, ["settings microphone"])
    }

    func testARecorderThatDoesNotStart() async throws {
        try recorder("fault 0 ERR_START 1")
        view.press("Start recording")
        await screen.until("fault") { self.flow.fault != nil }
        XCTAssertEqual([flow.phase == .idle, screen.app.pill.panel == nil], [true, true])
        XCTAssertEqual(flow.fault, "The recording did not start. Check your microphone, then try again.")
        XCTAssertFalse(flow.noPermission)
        try view.picture("meetings-not-started")
        try recorder("good")
        await start()
        XCTAssertNil(flow.fault, "a new start takes the message away")
    }

    /// The panel of the menu bar is closed when the answer comes, so the window shows it.
    func testAStartFromTheMenuBarShowsItsFault() async throws {
        screen.model.page = .home
        try recorder("fault 0 ERR_START 1")
        flow.start(in: nil)
        await screen.until("fault") { self.flow.fault != nil }
        XCTAssertEqual(screen.model.page, .meetings)
        screen.model.page = .home
        screen.mac.microphoneAllowed = false
        flow.start(in: nil)
        XCTAssertEqual(screen.model.page, .meetings)
    }

    func testAMicrophoneThatGoesAway() async throws {
        try recorder("lost 20")
        view.press("Start recording")
        await screen.until("lost") { self.flow.problem != nil }
        XCTAssertEqual(flow.phase, .recording, "the sound of the Mac goes on")
        XCTAssertEqual(flow.microphone, 0, "it hears nothing, so it shows no level")
        says("The microphone went away")
        try view.picture("meetings-microphone-lost")
        try XCTUnwrap(screen.app.pill.panel?.contentView).picture("capsule-problem")
    }

    /// Both share one panel. The meeting stays when the dictation goes.
    func testADictationWhileAMeetingIsRecorded() async throws {
        try screen.use(.voice, "speech")
        try core.setSetting(key: "llm_cleanup", value: "false")
        await start()
        let panel = screen.app.pill.panel
        await screen.dictate()
        try XCTUnwrap(panel?.contentView).picture("capsule-with-pill")
        await screen.until("delivered") { self.screen.flow.phase == nil }
        XCTAssertTrue(screen.app.pill.panel === panel && flow.phase == .recording)
    }

    // MARK: the list

    func testTheListAndItsFolders() throws {
        try fill()
        for folder in model.folders { if !model.expanded.contains(folder.id) { model.toggle(folder.id) } }
        XCTAssertEqual(model.top.map(\.name), ["House and Garden", "Studies", "Work"])
        XCTAssertEqual(model.lines.compactMap { if case let .meeting(meeting) = $0.what { meeting.name } else { nil } }.last, "Untitled meeting")
        eachControlHasAName("list")
        try view.picture("meetings-list")
        try small("meetings-list")
        model.show(folder: try XCTUnwrap(model.folders.first { $0.name == "Work" }).id) // its row says "Work, 4"
        view.settle()
        guard case let .folder(id) = model.open else { return XCTFail("\(model.open)") }
        says("4 meetings")
        says("Product and team meetings")
        eachControlHasAName("folder")
        try view.picture("meetings-folder")
        try small("meetings-folder")
        XCTAssertEqual(model.own(id).map(\.id), ["review", "plan"], "those of the folder in it have their own place")

        // In a small window the list gives way, and the button goes back to it.
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        view.press("All meetings")
        XCTAssertEqual(model.open, .nothing)
        says("Start recording")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 720))
        model.show(meeting: "price")
        says("The voice model did not answer.")
        try view.picture("meetings-failed")
        model.show(meeting: "talk")
        try view.picture("meetings-interrupted")
    }

    /// From the question to the result, with what is left out and why.
    func testTheWorkOnAFolder() async throws {
        try fill()
        let text = { (id: String) in "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status) VALUES ('s-\(id)', '\(id)', 'mic', 0, 0, 4000, 'We send the offer on Friday.', 'ok');" }
        try sql(["review", "plan"].map(text).joined())
        let work = try XCTUnwrap(model.folders.first { $0.name == "Work" })
        model.show(folder: work.id)
        await screen.until("the first answer") { self.model.about?.overview != nil }
        says("STILL TO DO")
        says("wait for an AI model")
        try view.picture("folder-work-no-model")
        try screen.use(.llm, "silent")
        model.load()
        says("1 meeting needs it")
        try view.picture("folder-work")
        try small("folder-work")
        view.press("Start: Summarize")
        says("Summarize: 1 meeting?")
        try view.picture("folder-work-question")
        try small("folder-work-question")
        view.press("Cancel")
        XCTAssertFalse(core.meetingBatch().active, "a cancel starts nothing")

        view.press("Choose")
        let order = ["review", "plan", "offer", "price"]
        model.choose("plan", range: false, in: order)
        model.choose("price", range: true, in: order)
        XCTAssertEqual(model.chosen, ["plan", "offer", "price"])
        model.choose("offer", range: false, in: order)
        XCTAssertEqual(model.chosen, ["plan", "price"])
        eachControlHasAName("choice")
        try view.picture("folder-choice")
        try small("folder-choice")
        // The same, scrolled down to the bar of the choice.
        let window = screen.app.window!, size = window.contentView!.frame.size
        window.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        func scrolls(_ view: NSView) -> [NSScrollView] { [view as? NSScrollView].compactMap { $0 } + view.subviews.flatMap(scrolls) }
        let scroll = try XCTUnwrap(scrolls(view).max { $0.frame.width < $1.frame.width })
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 330))
        scroll.reflectScrolledClipView(scroll.contentView)
        try view.picture("folder-choice-scrolled-small")
        window.setContentSize(size)
        view.settle()
        view.press("All")
        XCTAssertEqual(model.chosen.count, 4)
        view.press("Start")
        says("It also runs on meetings that are done")
        view.press("Start") // the one of the question
        await screen.until("at work") { self.model.batch?.current != nil && self.model.jobs["review"] != nil || { self.model.load(); return false }() }
        XCTAssertFalse(model.chooses)
        says("Summarizing · 0 of 4")
        eachControlHasAName("batch")
        try view.picture("folder-batch")
        try small("folder-batch")
        window.setContentSize(NSSize(width: 760, height: 480))
        says("Summarizing · 0 of 4") // also in one column, where the list is not there
        XCTAssertEqual(view.voices.filter { $0.label == "Cancel" && $0.isControl }.count, 1)
        window.setContentSize(size)
        XCTAssertEqual(view.voices.filter { $0.label == "Cancel" && $0.isControl }.count, 1, "only in the list")
        model.cancelBatch()
        await screen.until("the end") { self.model.batch?.active == false }
        says("0 of 4 done")
        says("4 cancelled")
        try view.picture("folder-batch-cancelled")
        view.press("Close the result")
        XCTAssertNil(model.shownBatch)

        try screen.use(.llm, "refused")
        model.startBatch(.init(work: .summarize, of: .meetings(ids: ["plan", "offer", "talk"]), count: 3))
        await screen.until("the end") { self.model.batch?.active == false }
        says("1 failed: the key was refused")
        says("2 left out: no transcript")
        try view.picture("folder-batch-result")
        try small("folder-batch-result")
        window.setContentSize(NSSize(width: 760, height: 480))
        says("1 failed: the key was refused")
        window.setContentSize(size)
        view.settle()
        model.show(meeting: "talk")
        XCTAssertNotNil(model.shownBatch, "the result stays on other pages")

        // No meeting of the batch is in the list. It is watched to its end all the same.
        model.back()
        for id in model.expanded { model.toggle(id) }
        model.startBatch(.init(work: .summarize, of: .meetings(ids: ["plan"]), count: 1))
        XCTAssertNotNil(model.watch)
        XCTAssertTrue(model.jobs.isEmpty, "only the batch keeps the watch")
        await screen.until("its end") { self.model.batch?.active == false && self.model.watch == nil }
    }

    func testANewFolder() throws {
        try fill()
        view.press("New folder")
        for (name, count) in [("work", 4), ("a/b", 4), (String(repeating: "x", count: 61), 4)] {
            model.save(name: name)
            XCTAssertNotNil(model.nameFault, name)
            XCTAssertEqual(model.folders.count, count, name)
        }
        try view.picture("folder-name-refused")
        view.press("Cancel")
        XCTAssertEqual([model.naming == nil, model.nameFault == nil, model.folders.count == 4], [true, true, true])
        model.add(in: nil)
        model.save(name: "Travel")
        let travel = try XCTUnwrap(model.folders.first { $0.name == "Travel" })
        XCTAssertEqual(model.open, .folder(travel.id))
        try view.picture("folder-empty")
        XCTAssertTrue(labels().contains("0 meetings"), "no length of nothing: \(labels())")
        model.add(in: travel.id)
        model.save(name: "Lisbon")
        XCTAssertEqual(model.inside(travel.id).map(\.name), ["Lisbon"])
        XCTAssertEqual(model.open, .folder(travel.id), "what is open stays")
    }

    /// Without the mode of VoiceOver: with it, SwiftUI leaves the keyboard focus where it is.
    func testThePersonCanTypeAtOnce() async throws {
        try fill()
        Voice.turn(on: false)
        // Real time, and not `settle`, which blocks the main queue in an async test.
        func cursor(_ name: String) async throws -> NSTextView {
            await screen.until("the cursor: \(name)") { self.screen.app.window?.firstResponder is NSTextView }
            return try XCTUnwrap(screen.app.window?.firstResponder as? NSTextView, name)
        }
        try await Task.sleep(for: .milliseconds(300))
        let work = try XCTUnwrap(model.folders.first { $0.name == "Work" })
        let steps: [(String, String, () -> Void)] = [
            ("folder-new", "", { self.model.add(in: nil) }),
            ("folder-new-inside", "", { self.model.add(in: work.id) }),
            ("folder-rename", "Work", { self.model.naming = .rename(work.id) }),
            ("meeting-rename", "", { self.model.naming = .meeting("talk") }),
            ("meeting-move-many", "", {
                for i in 1 ... 12 { _ = try! self.core.addMeetingFolder(name: "Project \(i)", description: nil, color: nil, parent: nil) }
                self.model.load()
                self.model.moves = .meeting(try! self.core.meeting(id: "talk"))
            }),
            ("folder-description", work.description ?? "", { self.model.describes = work }),
        ]
        // Return saves what the person typed.
        model.add(in: nil)
        let editor = try await cursor("a typed name")
        editor.insertText("Typed", replacementRange: NSRange(location: 0, length: 0))
        editor.insertNewline(nil)
        view.settle()
        XCTAssertTrue(model.folders.contains { $0.name == "Typed" })
        XCTAssertNil(model.naming)
        await screen.until("the end of the name") { !(self.screen.app.window?.firstResponder is NSTextView) }
        try await Task.sleep(for: .milliseconds(300))
        for (name, text, open) in steps {
            open()
            let editor = try await cursor(name)
            XCTAssertEqual(editor.string, text, name)
            try view.picture(name)
            if ["folder-description", "meeting-move-many"].contains(name) {
                let window = screen.app.window!, size = window.contentView!.frame.size
                window.setContentSize(NSSize(width: 760, height: 480))
                try await Task.sleep(for: .milliseconds(200))
                try view.picture(name + "-small")
                window.setContentSize(size)
            }
            try await Task.sleep(for: .milliseconds(200)) // a picture blocks the main queue
            (model.naming, model.describes, model.moves) = (nil, nil, nil)
            await screen.until("the end of \(name)") { !(self.screen.app.window?.firstResponder is NSTextView) }
            try await Task.sleep(for: .milliseconds(300)) // the form fades out
        }
    }

    /// The field for the next folder is empty, however fast the person is: it is not the field of the last one. macOS 15 kept its text.
    func testEachNameStartsNew() async throws {
        try fill()
        Voice.turn(on: false)
        let window = screen.app.window!
        for (wait, name) in [(0, "One"), (20, "Two"), (120, "Three"), (400, "Four")] {
            model.add(in: nil)
            await screen.until("the cursor for \(name)") { window.firstResponder is NSTextView }
            try await Task.sleep(for: .milliseconds(100))
            let editor = try XCTUnwrap(window.firstResponder as? NSTextView)
            XCTAssertEqual(editor.string, "", name)
            editor.insertText(name, replacementRange: NSRange(location: 0, length: 0))
            try await Task.sleep(for: .milliseconds(50))
            editor.insertNewline(nil)
            XCTAssertTrue(model.folders.contains { $0.name == name }, name)
            try await Task.sleep(for: .milliseconds(wait))
        }
    }

    /// What the change of the window did: the first wish for the cursor goes lost. This one finds it each time.
    func testAFormAsksAgainForTheCursor() async throws {
        struct Form: View {
            @FocusState var focused: Bool
            @State var lost = false
            var body: some View {
                TextField("name", text: .constant("name")).focused($focused).takesFocus($focused)
                    .onChange(of: focused) { if focused, !lost { (lost, focused) = (true, false) } }
            }
        }
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.alphaValue = 0
        defer { w.close() }
        w.contentView = NSHostingView(rootView: Form())
        w.orderFront(nil)
        try await Task.sleep(for: .milliseconds(700)) // the first one came and went in this time
        XCTAssertTrue(w.firstResponder is NSTextView, "the second wish")
        // Later the cursor belongs to the person.
        w.makeFirstResponder(nil)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertFalse(w.firstResponder is NSTextView)
    }

    /// The person made the window small and large again while a form was open. Before the second try of `takesFocus`, the next form came without the cursor in about 1 of 14 cases, so this test finds that fault only sometimes.
    func testTheCursorAfterAChangeOfTheWindow() async throws {
        try fill()
        Voice.turn(on: false)
        let work = try XCTUnwrap(model.folders.first { $0.name == "Work" }), talk = try core.meeting(id: "talk"), window = screen.app.window!
        for round in 0 ..< 10 {
            model.moves = .meeting(talk)
            await screen.until("the first form") { window.firstResponder is NSTextView }
            window.setContentSize(NSSize(width: 760, height: 480))
            try await Task.sleep(for: .milliseconds(200))
            window.setContentSize(NSSize(width: 1_080, height: 720))
            try await Task.sleep(for: .milliseconds(100))
            model.moves = nil
            await screen.until("its end") { !(window.firstResponder is NSTextView) }
            try await Task.sleep(for: .milliseconds(300))
            model.describes = work
            await screen.until("the cursor in round \(round)", .seconds(3)) { window.firstResponder is NSTextView }
            model.describes = nil
            try await Task.sleep(for: .milliseconds(400))
            // The field of the design system, since its version 1.5.6.
            model.add(in: nil)
            await screen.until("the cursor for a name in round \(round)", .seconds(3)) { window.firstResponder is NSTextView }
            model.naming = nil
            try await Task.sleep(for: .milliseconds(300))
        }
    }

    /// In a small window there is one column. The field is in the list, so the list comes, and then what was open.
    func testANameInASmallWindow() throws {
        try fill(300)
        Voice.turn(on: false)
        let window = screen.app.window!
        window.setContentSize(NSSize(width: 760, height: 480))
        let work = try XCTUnwrap(model.folders.first { $0.name == "Work" }), clients = try XCTUnwrap(model.inside(work.id).first)
        let steps: [(String, String, MeetingsModel.Open, MeetingsModel.Naming)] = [
            ("folder-rename", "Work", .folder(work.id), .rename(work.id)),
            ("folder-new-inside", "", .folder(work.id), .new(parent: work.id)),
            ("folder-rename-inside", clients.name, .folder(clients.id), .rename(clients.id)),
            ("meeting-rename", "Price talk with Søren", .meeting("price"), .meeting("price")),
            ("meeting-rename-far", "Meeting number 290", .meeting("many-290"), .meeting("many-290")),
        ]
        for (name, text, open, naming) in steps {
            switch open {
            case let .folder(id): model.show(folder: id)
            case let .meeting(id): model.show(meeting: id)
            case .nothing: break
            }
            // Its folder is closed.
            for id in model.expanded { model.toggle(id) }
            view.settle()
            if case .new = naming { model.add(in: work.id) } else { model.naming = naming }
            view.settle()
            view.settle()
            let editor = try XCTUnwrap(window.firstResponder as? NSTextView, name)
            XCTAssertEqual(editor.string, text, name)
            let place = editor.convert(editor.bounds, to: nil)
            XCTAssertTrue(view.frame.contains(place), "\(name) is in sight: \(place)")
            try view.picture(name + "-small")
            model.naming = nil
            view.settle()
            XCTAssertEqual(model.open, open, name)
            XCTAssertTrue(Self.texts(view).isEmpty, "the page of \(name) is back")
        }
    }
    private static func texts(_ view: NSView) -> [NSTextField] { ((view as? NSTextField).map { [$0] } ?? []).filter(\.isEditable) + view.subviews.flatMap(texts) }

    /// SwiftUI takes the scroll bar of a disabled list away. Then the list would jump behind a question.
    func testTheListStaysBehindAQuestion() throws {
        try fill(60)
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        let list = try XCTUnwrap(Self.scrolls(view).first { ($0.documentView?.frame.height ?? 0) > 480 })
        list.contentView.scroll(to: NSPoint(x: 0, y: 200))
        view.settle()
        let before = (list.contentView.bounds, list.hasVerticalScroller, list.documentView?.frame.width)
        for open in [{ self.model.toDelete = try? self.core.meeting(id: "talk") }, { self.model.describes = self.model.folders.first }] {
            open()
            view.settle()
            XCTAssertTrue(before == (list.contentView.bounds, list.hasVerticalScroller, list.documentView?.frame.width), "\(before) \(list.contentView.bounds)")
            (model.toDelete, model.describes) = (nil, nil)
            view.settle()
        }
        // The controls behind the question are off. A field is a view of AppKit, so it can say so.
        model.add(in: nil)
        view.settle()
        // Not the field of the search: it is off without its model.
        let field = try XCTUnwrap(Self.texts(view).first(where: \.isEnabled))
        model.toDelete = try core.meeting(id: "talk")
        view.settle()
        XCTAssertFalse(field.isEnabled)
    }

    /// An older app knows eight colors. Only a choice of the person may write one.
    func testOnlyAChoiceWritesTheColor() throws {
        try fill()
        let work = try XCTUnwrap(model.folders.first { $0.name == "Work" }), color = "SELECT color FROM meeting_folders WHERE id = '\(work.id)'"
        model.naming = .rename(work.id)
        model.save(name: "Office")
        model.describe(work, "  ")
        XCTAssertNil(model.folder(work.id)?.description)
        XCTAssertEqual(try stored(color), "teal")
        model.show(folder: work.id)
        view.press("Sage") // it shows this color already
        XCTAssertEqual(try stored(color), "teal")
        view.press("Plum")
        XCTAssertEqual(try stored(color), "violet")
        view.press("No color")
        XCTAssertEqual(try stored(color), "")
    }

    func testTheDescription() throws {
        try fill()
        let studies = try XCTUnwrap(model.folders.first { $0.name == "Studies" })
        model.show(folder: studies.id)
        view.press("Edit description")
        eachControlHasAName("description")
        view.press("Cancel")
        XCTAssertNil(model.describes)
        XCTAssertNil(model.folder(studies.id)?.description)
        model.describe(studies, " Classes and books ")
        says("Classes and books")
    }

    func testMoves() throws {
        try fill()
        let folder = { (name: String) in self.model.folders.first { $0.name == name }! }
        XCTAssertTrue(model.places(for: folder("Work")).isEmpty, "it has a folder in it")
        XCTAssertEqual(model.places(for: folder("Studies")).map { $0?.name }, ["House and Garden", "Work"])
        model.moves = .meeting(try core.meeting(id: "talk"))
        XCTAssertEqual(model.destinations.map(\.title), ["Clients", "House and Garden", "Studies", "Work"].map { name in name == "Clients" ? "Work / Clients with a name that is much too long for this list" : name })
        try view.picture("meeting-move")
        try small("meeting-move")
        view.press("Cancel")
        XCTAssertNil(try core.meeting(id: "talk").folder)
        model.moves = .meeting(try core.meeting(id: "talk"))
        view.settle()
        view.press("Studies")
        XCTAssertEqual(try core.meeting(id: "talk").folder, folder("Studies").id)
        XCTAssertNil(model.moves)

        let other = String(repeating: "x", count: MeetingsModel.drag.count) + "plan"
        XCTAssertFalse(model.drop(["plan", "a text from another app", other, MeetingsModel.drag + "unknown"], on: nil))
        XCTAssertFalse(model.drop([MeetingsModel.drag + "talk"], on: folder("Studies").id), "it is there already")
        XCTAssertTrue(model.drop([MeetingsModel.drag + "talk"], on: nil))
        XCTAssertNil(try core.meeting(id: "talk").folder)
        model.move(folder("Studies"), to: folder("Work").id)
        XCTAssertEqual(model.path(folder("Studies").id), "Work / Studies")
    }

    func testDelete() async throws {
        try fill()
        model.show(meeting: "plan")
        model.toDelete = model.meeting
        says("Delete this meeting?")
        says("“Weekly plan”")
        try view.picture("meeting-delete")
        try small("meeting-delete")
        view.press("Cancel")
        XCTAssertEqual(model.total, 6, "a cancel changes nothing")
        model.toDelete = model.meeting
        view.settle()
        view.press("Delete")
        await screen.until("gone") { self.model.total == 5 }
        XCTAssertEqual(model.open, .nothing)

        let garden = try XCTUnwrap(model.folders.first { $0.name.contains("Garden") })
        model.folderToDelete = garden
        try view.picture("folder-delete")
        view.press("Cancel")
        XCTAssertNotNil(model.folder(garden.id))
        model.folderToDelete = garden
        view.settle()
        view.press("Delete")
        XCTAssertNil(model.folder(garden.id))
        model.delete(try XCTUnwrap(model.folders.first { $0.name == "Work" }))
        XCTAssertNotNil(model.fault, "only an empty folder can go")
        XCTAssertEqual(model.total, 5)
    }

    func testANewTitle() throws {
        try fill()
        model.naming = .meeting("talk")
        model.save(name: "Talk with Ana")
        XCTAssertEqual(try core.meeting(id: "talk").title, "Talk with Ana")
        says("Talk with Ana")
    }

    /// Counts each call of both models to the core. A start answers only when the test says so.
    private final class CountingCore: OpenstyleCore {
        var listener: MeetingListener?, answer: CheckedContinuation<MeetingStart, Error>?
        /// The calls that wait for an answer come from some threads at once.
        var calls: [String] {
            get { lock.withLock { all } }
            _modify { lock.lock(); defer { lock.unlock() }; yield &all }
        }
        private var all: [String] = []
        private let lock = NSLock()
        var fails = false

        init() { super.init(noHandle: NoHandle()) }
        required init(unsafeFromHandle handle: UInt64) { fatalError("only in this test") }
        override func meetingFolders() throws -> [MeetingFolder] { calls.append("folders"); return [Self.folder] }
        override func addMeetingFolder(name: String, description: String?, color: String?, parent: String?) throws -> String { calls.append("add"); return "f" }
        override func renameMeetingFolder(id: String, name: String) throws { calls.append("rename folder") }
        override func renameMeeting(id: String, title: String) throws { calls.append("rename meeting") }
        override func colorMeetingFolder(id: String, color: String?) throws { calls.append("color") }
        override func describeMeetingFolder(id: String, text: String?) throws { calls.append("describe") }
        override func moveMeetingFolder(id: String, parent: String?) throws { calls.append("move folder") }
        override func moveMeetings(ids: [String], folder: String?) throws { calls.append("move meetings") }
        override func deleteMeetingFolder(id: String) throws { calls.append("delete folder") }
        override func folderWork(folder: String) throws -> [FolderWork] { calls.append("left"); return [] }
        override func meetingBatch() -> MeetingBatch { calls.append("batch"); return Self.none }
        override func startMeetingBatch(work: MeetingWork, of: BatchOf) throws -> MeetingBatch { calls.append("start batch"); return Self.none }
        override func cancelMeetingBatch() -> MeetingBatch { calls.append("cancel batch"); return Self.none }
        static let none = MeetingBatch(number: 0, active: false, total: 0, done: 0, cancelled: 0, skipped: [], failed: [], current: nil, work: nil, waiting: [])
        override func deleteMeeting(id: String) async throws { calls.append("delete meeting") }
        override func meetings(within: MeetingsIn, limit: UInt32, offset: UInt32) throws -> MeetingPage { calls.append("meetings"); return MeetingPage(items: [Self.one], total: 1) }
        override func meeting(id: String) throws -> Meeting { calls.append("meeting"); return Self.one }
        override func meetingJob(id: String) -> MeetingJob? { calls.append("job"); return MeetingJob(kind: .transcribe, findsSpeakers: false, done: 0, total: 2, failed: 0, cancelled: false, step: nil, waits: false) }
        override func meetingDevices(microphone: String?) async throws -> MeetingDevices? { calls.append("devices"); return nil }
        override func startMeeting(options: MeetingOptions, listener: MeetingListener) async throws -> MeetingStart {
            calls.append("start")
            self.listener = listener
            return try await withCheckedThrowingContinuation { answer = $0 }
        }
        override func transcript(id: String) throws -> Transcript {
            calls.append("transcript")
            let voices = ["1", "2"].map { MeetingSpeaker(label: $0, texts: 1, quote: nil, name: nil, mergedInto: nil, suggested: nil) }
            return Transcript(lines: [TranscriptLine(id: "l", isMe: false, speaker: "1", name: nil, startMs: 0, endMs: 1, text: "Hi.", enhanced: nil)], speakers: voices, failed: 0, language: nil, lostNames: [])
        }
        override func meetingNotes(id: String) throws -> MeetingNotes { calls.append("notes"); return MeetingNotes(summary: nil, tags: [], run: nil, canGoOn: false, oldNames: false) }
        override func summaryVersions(id: String) throws -> [SummaryVersion] { calls.append("versions"); return [] }
        override func meetingSound(id: String) throws -> MeetingSound? { calls.append("sound"); return nil }
        override func defaultModel(kind: ModelKind) throws -> ModelChoice? { calls.append("model"); return nil }
        override func meetingTags() throws -> [MeetingTag] { calls.append("all tags"); return [] }
        override func setMeetingTags(id: String, tags: [String]) throws -> [String] { calls.append("tags"); return tags }
        override func transcribeMeeting(id: String) throws { calls.append("transcribe") }
        override func retryFailed(id: String) throws -> UInt32 { calls.append("retry"); return 0 }
        override func enhanceMeeting(id: String) throws { calls.append("enhance") }
        override func summarizeMeeting(id: String) throws { calls.append("summarize") }
        override func resumeMeeting(id: String) throws { calls.append("go on") }
        override func cancelMeetingJob(id: String) -> Bool { calls.append("cancel"); return true }
        override func identifySpeakers(id: String) async throws -> Bool { calls.append("find speakers"); return true }
        override func newMeetingTitle(id: String) async throws -> String { calls.append("new title"); return "" }
        override func setMeetingContext(id: String, text: String) throws { calls.append("context") }
        override func setMeetingLanguage(id: String, language: String?) throws { calls.append("language") }
        override func importMeeting(file: String, options: MeetingOptions, cancel: Cancel) async throws -> Meeting { calls.append("import"); return Self.one }
        override func calendarEvents(from: Int64, to: Int64) async throws -> [MeetingEvent] { calls.append("events"); return [] }
        override func llmRuns(meeting: String, most: UInt32) throws -> [LlmRun] { calls.append("runs"); return [] }
        override func llmRun(meeting: String, run: String) throws -> LlmRun? { calls.append("run"); return nil }
        override func llmCalls(meeting: String, which: LlmCalls, whole: Bool, most: UInt32) throws -> [LlmCall] { calls.append("calls"); return [] }
        override func folderOverview(id: String) async throws -> FolderOverview { calls.append("overview"); throw CoreError.Cancelled }
        override func writeFolderStanding(id: String) async throws -> FolderStanding { calls.append("standing"); throw CoreError.Cancelled }
        override func suggestFolderDescription(id: String) async throws -> String { calls.append("description"); return "" }
        override func cancelFolderText(id: String) { calls.append("cancel text") }
        override func finishFolderTask(folder: String, key: String, done: Bool) throws { calls.append("task") }
        override func hideFolderItem(folder: String, kind: FolderItemKind, key: String, hidden: Bool) throws { calls.append("hide") }
        override func searchStatus() throws -> SearchStatus { calls.append("search status"); return SearchStatus(model: "m", ready: 1, meetings: 2, failed: 0) }
        override func searchWords(question: String) -> [String] { calls.append("search words"); return [] }
        override func searchMeetings(question: String, within: MeetingsIn, tags: [String], most: UInt32) async throws -> [SearchHit] { calls.append("search"); return [] }
        static let hit = SearchHit(id: 1, meeting: "a", title: nil, startedAt: 1, folder: nil, place: .transcript(startMs: 0, endMs: 1), segments: ["l"], text: "Hi.", score: 1)
        override func askHotkey() throws -> AskHotkey { calls.append("ask hotkey"); return AskHotkey(accelerator: "Control+Alt+K", isOn: false, isTaken: false, after: []) }
        override func setAskHotkey(accelerator: String?) throws { calls.append("set ask hotkey") }
        override func askAllowedFolders() throws -> [AskFolder] { calls.append("ask folders"); return [] }
        override func disallowAskFolder(id: String) throws { calls.append("disallow") }
        override func askThreads(scope: AskScope) throws -> [AskThread] { calls.append("ask threads"); return [Self.thread] }
        override func newAskThread(scope: AskScope) throws -> AskThread { calls.append("new ask"); return Self.thread }
        override func askConversation(thread: String) throws -> AskConversation { calls.append("conversation"); return AskConversation(thread: Self.thread, messages: [], isAnswering: false, failure: nil) }
        override func askScopeSize(scope: AskScope) throws -> UInt32 { calls.append("ask size"); return 1 }
        override func ask(thread: String, question: String) throws -> Int64 { calls.append("ask"); return 1 }
        override func stopAsk(thread: String) { calls.append("stop ask") }
        override func applyAskChange(thread: String, id: String, always: Bool) throws -> AskMessage { calls.append("apply ask"); throw CoreError.Cancelled }
        override func refuseAskChange(thread: String, id: String) throws -> AskMessage { calls.append("refuse ask"); throw CoreError.Cancelled }
        override func renameAskThread(thread: String, title: String) throws { calls.append("rename ask") }
        override func deleteAskThread(thread: String) throws { calls.append("delete ask") }
        static let thread = AskThread(id: "t", scope: .all, title: nil, createdAt: 1, updatedAt: 1)
        override func dictationHotkeys() throws -> [DictationHotkey] { calls.append("hotkeys"); return [] }
        override func ownLanguages() throws -> [String] { calls.append("own languages"); return [] }
        override func setOwnLanguages(codes: [String]) throws { calls.append("set languages") }
        override func setLanguageHotkey(language: String, accelerator: String?) throws { calls.append("language hotkey") }
        override func setSetting(key: String, value: String?) throws { calls.append("set \(key)") }
        override func dictationsOlderThan(days: UInt32) throws -> UInt32 { calls.append("older"); return 0 }
        override func clearHistory() throws -> UInt32 { calls.append("clear"); return 0 }
        override func calendarAccess(question: Bool) async -> CalendarAccess? {
            calls.append("access")
            if waits { await withCheckedContinuation { access = $0 } }
            return .allowed
        }
        var waits = false, access: CheckedContinuation<Void, Never>?
        override func vocabulary(search: String, limit: UInt32, offset: UInt32) throws -> VocabularyPage { calls.append("vocabulary"); return VocabularyPage(items: [], total: 0) }
        override func addVocabulary(term: String, notes: String?) throws -> Int64 { calls.append("add \(term)"); return 1 }
        override func removeVocabulary(ids: [Int64]) throws -> UInt32 { calls.append("remove"); return 1 }
        override func toneRules() throws -> [ToneRule] { calls.append("rules"); return [] }
        override func setToneRules(rules: [ToneRule]) throws { calls.append("set rules") }
        override func presetPrompt(intensity: String) -> String? { calls.append("preset"); return nil }
        override func history(search: String, since: String?, limit: UInt32, offset: UInt32) throws -> HistoryPage { calls.append("history"); return HistoryPage(items: [], total: 0) }
        override func removeHistory(id: Int64) throws -> Bool { calls.append("remove history"); return true }
        override func setting(key: String) throws -> String? { calls.append("setting"); return nil }
        override func setMeetingEvent(id: String, event: MeetingEvent?) throws { calls.append("event") }
        override func languages() -> [Language] { calls.append("languages"); return [] }
        override func nameSpeaker(id: String, label: String, name: String?) throws { calls.append("name speaker") }
        override func mergeSpeaker(id: String, label: String, into: String?) throws { calls.append("merge speaker") }
        static let folder = MeetingFolder(id: "f", name: "Work", description: nil, color: nil, parent: nil, folders: 0, meetings: 0, firstAt: nil, lastAt: nil, durationMs: 0)
        static let one = Meeting(id: "a", title: "Talk", startedAt: 1, endedAt: 2, durationMs: 1, state: .recorded, hasAudio: true, error: nil, folder: nil, event: nil, language: nil, context: nil, enhanced: false, partial: false, tags: [])
    }
    private final class Ended: MeetingRecording {
        let core: CountingCore
        init(_ core: CountingCore) { self.core = core; super.init(noHandle: NoHandle()) }
        required init(unsafeFromHandle handle: UInt64) { fatalError("only in this test") }
        override func id() -> String { core.calls.append("id"); return "a" }
        override func pause() async throws { core.calls.append("pause") }
        override func resume() async throws { core.calls.append("resume") }
        override func stop() async throws -> Meeting { core.calls.append("stop"); return CountingCore.one }
        override func woke() { core.calls.append("woke") }
    }

    /// All that a person or macOS can do with both models, one after the other.
    private func everything(_ model: MeetingsModel, _ flow: MeetingFlow) async throws {
        let (folder, meeting) = (CountingCore.folder, CountingCore.one)
        model.load()
        model.show(meeting: "a")
        if let page = model.page {
            page.load(meeting)
            for step in [page.transcribe, page.retry, page.enhance, page.summarize, page.goOn, page.cancel, page.findSpeakers, page.newTitle, page.openTags] { step() }
            page.add(tag: "x")
            page.remove(tag: "x")
            page.set(context: "")
            page.set(event: nil)
            for place in [InspectorModel.Place.runs, .run("r"), .step(run: "r", key: "k"), .speaker("1"), .summary] { page.inspect(place); page.inspector?.load() }
            model.pickEvent(for: page)
            page.set(language: nil)
            _ = page.languages
            page.save(name: "Ana", for: "1")
            page.merge("1", into: "2")
            try await Task.sleep(for: .milliseconds(30))
        }
        model.imports.take(URL(fileURLWithPath: "/nowhere/a.wav"), in: nil)
        try await Task.sleep(for: .milliseconds(30))
        model.imports.cancel()
        model.search.look()
        model.search.text = "hi"
        model.search.ask(in: nil)
        try await Task.sleep(for: .milliseconds(30))
        model.search.comeBack()
        model.open(CountingCore.hit)
        model.show(folder: "f")
        model.startBatch(.init(work: .summarize, of: .folder(id: "f"), count: 1))
        model.cancelBatch()
        model.toggle("f")
        model.more(nil)
        for naming in [MeetingsModel.Naming.meeting("a"), .rename("f"), .new(parent: nil), .new(parent: "f")] {
            model.naming = naming
            model.save(name: "New")
            model.naming = nil
        }
        model.add(in: "f")
        model.color(folder, .plum)
        model.describe(folder, "text")
        model.move(folder, to: nil)
        model.move(meetings: ["a"], to: "f")
        model.moves = .meeting(meeting)
        model.move(to: "f")
        _ = model.drop([MeetingsModel.drag + "a"], on: "f")
        model.delete(folder)
        model.delete(meeting)
        for step in [flow.pause, flow.resume, flow.woke, flow.stop] { step(); try await Task.sleep(for: .milliseconds(30)) }
        flow.look()
        flow.start(in: nil)
        try await Task.sleep(for: .milliseconds(50))
    }

    /// Without this, the next test could count nothing for a wrong reason.
    func testEachWayLeadsToTheCore() async throws {
        let core = CountingCore(), model = MeetingsModel(core), flow = MeetingFlow(core, microphoneAllowed: { true })
        flow.start(in: nil)
        await screen.until("asked") { core.answer != nil }
        core.answer?.resume(returning: .started(recording: Ended(core)))
        await screen.until("it runs") { flow.phase == .recording }
        core.calls = []
        try await everything(model, flow)
        core.listener?.ended(meeting: CountingCore.one)
        await screen.until("idle") { flow.phase == .idle }
        await screen.until("devices") { core.calls.contains("devices") }
        let all: Set = ["search status", "search words", "search", "folders", "meetings", "meeting", "job", "add", "rename folder", "rename meeting", "color", "describe", "move folder", "move meetings", "delete folder", "delete meeting", "left", "batch", "start batch", "cancel batch", "transcript", "notes", "versions", "sound", "model", "all tags", "tags", "transcribe", "retry", "enhance", "summarize", "go on", "cancel", "find speakers", "new title", "context", "language", "languages", "name speaker", "merge speaker", "import", "setting", "event", "events", "runs", "run", "calls", "pause", "resume", "woke", "stop", "devices"]
        // Some calls come from a task of their own, a moment later.
        await screen.until("all calls") { all.isSubset(of: core.calls) }
        XCTAssertEqual(all.subtracting(core.calls), [])
        model.close()
        flow.close()
    }

    /// SwiftUI can hold the overview of a folder a moment longer than the page.
    func testTheOverviewOfAFolderEnds() async throws {
        let core = CountingCore(), about = FolderModel(core, "f")
        let item = FolderItem(key: "k", text: "t", owner: nil, due: nil, done: false, meetings: [])
        func all() async throws {
            about.load()
            about.write()
            about.cancel()
            about.finish(item, true)
            about.hide(item, .decision)
            about.bringBack()
            try await Task.sleep(for: .milliseconds(50))
        }
        try await all()
        XCTAssertEqual(Set(core.calls), ["overview", "standing", "cancel text", "task", "hide"])
        about.load()
        about.close()
        core.calls = []
        try await all()
        await about.watch()
        XCTAssertEqual(core.calls, [])
    }

    /// Each way back to the core is closed after the end: a load, a look, the watch of a job, the end of a recording, and a start that answers late.
    func testNoCallToTheCoreAfterTheEnd() async throws {
        for late in ["runs", "paused", "saves", "starts", "fails", "asks"] {
            let core = CountingCore(), model = MeetingsModel(core), flow = MeetingFlow(core, microphoneAllowed: { true })
            var changes = 0, questions = 0
            flow.onChanged = { changes += 1; model.load() }
            flow.onAttention = { questions += 1 }
            XCTAssertNotNil(model.watch, "a job runs")
            model.show(meeting: "a")
            XCTAssertNotNil(model.page, "its page is open at the end")
            model.page?.inspect(.runs)
            let inspector = try XCTUnwrap(model.page?.inspector)
            flow.start(in: nil)
            await screen.until("asked") { core.answer != nil }
            XCTAssertTrue(Set(core.calls).isSuperset(of: ["folders", "meetings", "job", "start"]), "\(core.calls)")

            var shows: [Bool] = []
            flow.onShow = { shows.append($0) }
            if ["runs", "paused", "saves"].contains(late) {
                core.answer?.resume(returning: .started(recording: Ended(core)))
                await screen.until("it runs") { flow.phase == .recording && changes == 1 }
                if late == "paused" { core.listener?.changed(state: RecordingState(startedAt: 1, pausedAt: 5_000, microphone: 0, speaker: 0, microphoneLost: false)) }
                if late == "paused" { await screen.until("paused") { flow.phase == .paused } }
                if late == "saves" { flow.stop(); await screen.until("stop") { core.calls.contains("stop") } }
                XCTAssertEqual(shows, [true])
            }
            let before: MeetingFlow.Phase = switch late {
            case "runs": .recording
            case "paused": .paused
            case "saves": .saving
            default: .starting
            }
            XCTAssertEqual(flow.phase, before)

            let page = try XCTUnwrap(model.page)
            page.findSpeakers()
            page.newTitle()
            model.close()
            flow.close()
            (core.calls, changes) = ([], 0)
            XCTAssertNil(model.page)
            XCTAssertNil(model.meeting)
            XCTAssertEqual(model.open, .nothing)
            XCTAssertEqual([page.transcript == nil, page.notes == nil, page.versions.isEmpty, !page.opens, !page.plays, page.length == nil, page.form == nil], Array(repeating: true, count: 7))
            // At once, and without an `ended`.
            func isOver(_ when: String) {
                XCTAssertEqual(flow.phase, .idle, "\(late) \(when)")
                XCTAssertEqual([flow.capsule == nil, flow.id == nil, flow.problem == nil, flow.question == nil, flow.fault == nil, flow.changes == false, flow.clock == nil], Array(repeating: true, count: 7), "\(late) \(when)")
                XCTAssertEqual([Double(flow.seconds), flow.microphone, flow.mac], [0, 0, 0], "\(late) \(when)")
            }
            isOver("at once")
            XCTAssertEqual(shows, before == .starting ? [] : [true, false], "the panel is gone: \(late)")
            switch late {
            case "runs", "paused", "saves": break
            case "starts": core.answer?.resume(returning: .started(recording: Ended(core)))
            case "fails": core.answer?.resume(throwing: CoreError.Helper(text: "late"))
            default: core.answer?.resume(returning: .devicesChanged(devices: MeetingDevices(microphone: nil, speaker: nil, skipped: nil, changed: true, lastMicrophone: nil, lastSpeaker: nil, key: "k")))
            }
            try await Task.sleep(for: .milliseconds(100))
            core.listener?.changed(state: RecordingState(startedAt: 1, pausedAt: nil, microphone: 1, speaker: 1, microphoneLost: false))
            try await Task.sleep(for: .milliseconds(50))
            isOver("after a late answer and a level")
            try await everything(model, flow)
            core.listener?.ended(meeting: Meeting(id: "a", title: nil, startedAt: 1, endedAt: 2, durationMs: 1, state: .failed, hasAudio: true, error: "late", folder: nil, event: nil, language: nil, context: nil, enhanced: false, partial: false, tags: []))
            try await everything(model, flow)
            model.load()
            page.load(CountingCore.one)
            for step in [page.transcribe, page.retry, page.enhance, page.summarize, page.goOn, page.cancel, page.findSpeakers, page.newTitle, page.openTags, page.toggleSound] { step() }
            page.save(name: "Ana", for: "1")
            page.merge("1", into: "2")
            page.set(context: "x")
            page.set(language: "en")
            page.add(tag: "x")
            XCTAssertNil(page.transcript, "nothing comes back")
            XCTAssertNil(page.news)
            XCTAssertNil(page.fault)
            inspector.load()
            inspector.go(.summary)
            flow.look()
            flow.start(in: nil)
            try await Task.sleep(for: .milliseconds(1_200)) // longer than one look at a job
            XCTAssertEqual(core.calls, [], late)
            XCTAssertEqual([changes, questions], [0, 0], late)
            isOver("at the end")
            XCTAssertNil(model.watch, late)
        }
    }

    /// The other pages: what the person typed is saved at the end, and then nothing asks the core, also not an answer that comes late.
    func testThePageForQuestionsAfterTheEnd() async throws {
        let core = CountingCore(), model = AskModel(core, board: screen.mac.board)
        var changes = 0
        model.onChanged = { changes += 1 }
        let proposal = AskProposal(id: "p", change: .finishTask(task: "a", done: true), state: .waits, folder: nil)
        func all() {
            model.load()
            model.show(model.scope == .all ? .folder(id: "f") : .all)
            model.open("t")
            model.send("Hi")
            model.stop()
            model.apply(proposal)
            model.refuse(proposal)
            model.rename(CountingCore.thread)
            model.save("x", of: "t")
            model.delete(CountingCore.thread)
            model.begin(.all, draft: "x")
        }
        all()
        let ways: Set = ["folders", "ask threads", "conversation", "ask size", "ask", "stop ask", "apply ask", "refuse ask", "rename ask", "delete ask"]
        XCTAssertEqual(ways.subtracting(core.calls), [], "each way leads to the core")
        XCTAssertEqual(changes, 2)
        model.close()
        core.calls = []
        all()
        XCTAssertEqual(core.calls, [], "nothing asks the core after the end")
        XCTAssertEqual(changes, 2)
    }

    func testTheOtherPagesAfterTheEnd() async throws {
        let core = CountingCore(), devices = screen.app.model.devices
        let settings = SettingsModel(core), words = VocabularyModel(core), tone = ToneModel(core, devices), dictations = DictationsModel(core)
        var changes = 0
        settings.changed = { changes += 1 }
        let entry = VocabularyEntry(id: 1, term: "a", notes: nil, createdAt: "", updatedAt: ""), picker = EventPicker(core, at: .now, title: "", note: "", confirm: "") { _ in }
        func all() async {
            settings.load()
            settings.owner += "x"
            settings.saveOwner()
            settings.set(cues: false)
            settings.set(retention: 7)
            settings.set(hotkey: nil, for: "pt")
            settings.set(askHotkey: nil)
            settings.askAgain(in: AskFolder(id: "f", name: "F"))
            settings.choose("pt")
            settings.clearHistory()
            await settings.set(usesCalendar: true)
            await settings.set(usesCalendar: false)
            await settings.lookAtCalendar()
            words.search += "x"
            words.edit(nil)
            words.draft?.term = "Nguyen"
            words.save()
            words.delete(entry)
            tone.load()
            tone.set(on: true)
            tone.prompt = ""
            tone.choose("custom")
            tone.prompt += "x"
            tone.savePrompt()
            tone.tab = .work
            tone.add(OpenApp(name: "Notes", url: nil))
            dictations.search += "x"
            dictations.load()
            picker.move(1)
            try? await Task.sleep(for: .milliseconds(30))
        }
        await all()
        let ways: Set = ["hotkeys", "own languages", "set languages", "language hotkey", "ask hotkey", "set ask hotkey", "disallow", "set owner_name", "older", "clear", "access", "vocabulary", "add Nguyen", "remove", "rules", "set rules", "preset", "set cleanup_custom_prompt", "history", "events"]
        XCTAssertEqual(ways.subtracting(core.calls), [], "each way leads to the core")

        settings.owner = "Ana"
        words.edit(nil)
        words.draft?.term = "Søren"
        tone.prompt = "Short."
        core.waits = true
        let late = Task { await settings.set(usesCalendar: true) }
        await screen.until("macOS asks") { core.access != nil }
        core.calls = []
        settings.close()
        words.close()
        tone.close()
        dictations.close()
        picker.close()
        for saved in ["set owner_name", "add Søren", "set cleanup_custom_prompt"] { XCTAssertTrue(core.calls.contains(saved), "\(saved) in \(core.calls)") }
        (core.calls, changes) = ([], 0)
        core.access?.resume()
        await late.value
        await all()
        XCTAssertEqual(core.calls, [])
        XCTAssertEqual(changes, 0)
    }

    /// 1,206 meetings: 200 at once, and fast enough that nobody waits.
    func testManyMeetings() throws {
        try fill(1_200)
        XCTAssertEqual([model.own(nil).count, model.groups[nil]?.total], [200, 1_201])
        let clock = ContinuousClock()
        let load = clock.measure { model.load() }
        let show = clock.measure { view.settle() }
        try view.picture("meetings-many")
        XCTAssertTrue(labels().contains { $0.contains("Meeting number 1") })
        let more = clock.measure { for _ in 0 ..< 6 { model.more(nil) } }
        XCTAssertEqual(model.own(nil).count, 1_201)
        XCTAssertFalse(model.lines.contains { if case .more = $0.what { true } else { false } })
        let all = clock.measure { model.load() }
        let scroll = try XCTUnwrap(Self.scrolls(view).first { ($0.documentView?.frame.height ?? 0) > 5_000 })
        var slowest = Duration.zero
        for step in 1 ... 60 {
            slowest = max(slowest, clock.measure {
                scroll.contentView.scroll(to: NSPoint(x: 0, y: step * 400))
                view.layoutSubtreeIfNeeded()
                view.displayIfNeeded()
            })
        }
        XCTContext.runActivity(named: "MEASURE load 200: \(load), first picture: \(show), six times more: \(more), load 1,201: \(all), slowest step of 60: \(slowest)") { _ in }
        XCTAssertLessThan(all, .milliseconds(500))
    }
    private static func scrolls(_ view: NSView) -> [NSScrollView] { ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(scrolls) }

    /// The tray shows the recording, and its coral only while the microphone is open.
    func testTheTray() async throws {
        let holder = NSWindow(contentRect: NSRect(x: 300, y: 500, width: 60, height: 24), styleMask: [.borderless], backing: .buffered, defer: false)
        holder.isReleasedWhenClosed = false
        let button = NSStatusBarButton(frame: NSRect(x: 0, y: 0, width: 24, height: 24))
        holder.contentView?.addSubview(button)
        let tray = screen.app.tray!, before = Set(NSApp.windows)
        tray.show(on: button)
        XCTAssertEqual([button.accessibilityLabel(), button.image?.isTemplate == true ? "template" : "color"], ["Openstyle", "template"])
        tray.toggle(button)
        let content = try XCTUnwrap(NSApp.windows.first { !before.contains($0) && $0.isVisible }?.contentView)
        says("Record a meeting", in: content)
        await start()
        eachControlHasAName("tray", in: content)
        try content.picture("tray-meeting")
        XCTAssertTrue(labels(content).contains("RECORDING"))
        await screen.until("the icon follows") { button.accessibilityLabel() == "Openstyle, recording a meeting" }
        XCTAssertEqual(button.image?.isTemplate, false, "coral")
        content.press("Pause the meeting")
        await screen.until("paused") { self.flow.phase == .paused }
        await screen.until("the icon follows") { button.accessibilityLabel() == "Openstyle" }
        XCTAssertEqual(button.image?.isTemplate, true, "nothing is recorded")
        XCTAssertFalse(labels(content).contains("RECORDING"))
        XCTAssertTrue(labels(content).contains("PAUSED"), "a badge has its name in capitals")
        try content.picture("tray-meeting-paused")
        content.press("Stop meeting")
        await screen.until("saved") { self.flow.phase == .idle }
        says("Record a meeting", in: content)
        XCTAssertEqual(button.accessibilityLabel(), "Openstyle")
    }

    /// At the end of the app, nothing asks the core any more.
    func testNothingWorksOnAfterTheEnd() async throws {
        try fill()
        try screen.use(.llm, "silent") // it never answers, so the summary goes on
        try sql("INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status) VALUES ('s', 'plan', 'mic', 0, 0, 4000, 'We send the offer on Friday.', 'ok')")
        try core.summarizeMeeting(id: "plan")
        model.show(meeting: "plan")
        for id in model.expanded { model.toggle(id) }
        XCTAssertTrue(model.own(model.meeting?.folder).isEmpty, "its folder is closed")
        XCTAssertNotNil(model.jobs["plan"])
        await start()
        XCTAssertNotNil(flow.clock)
        XCTAssertNotNil(model.watch, "a meeting is still at work: \(model.jobs)")
        await screen.model.stop()
        XCTAssertNil(flow.clock)
        XCTAssertNil(model.watch)
        // What still comes from the core starts nothing again.
        model.load()
        flow.look()
        flow.start(in: nil)
        await screen.app.end()
        try await Task.sleep(for: .milliseconds(1_200))
        XCTAssertEqual([flow.clock == nil, model.watch == nil], [true, true])
        XCTAssertEqual(flow.phase, .idle)
        XCTAssertEqual(try stored("SELECT group_concat(status) FROM meetings WHERE audio_dir IS NOT NULL"), "recorded", "the recording is saved")
    }
}
