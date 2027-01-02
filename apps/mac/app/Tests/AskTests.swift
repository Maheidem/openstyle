import AppKit
@testable import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// The page for questions as a person uses it, with a false model. All names are fictional.
@MainActor final class AskTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var model: AskModel { screen.model.ask }
    private let day = Calendar.current.date(from: DateComponents(year: 2026, month: 3, day: 3, hour: 12))!

    override func setUp() async throws {
        screen = try Screen()
        screen.app.window?.setContentSize(NSSize(width: 1_080, height: 1_400))
    }
    override func tearDown() async throws {
        await screen.app.end()
        screen.close()
    }

    private func labels() -> [String] { view.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } }
    private func says(_ text: String, _ there: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        let all = labels()
        XCTAssertEqual(all.contains { $0.contains(text) }, there, "“\(text)” in \(all)", file: file, line: line)
    }
    private func press(_ label: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let button = try XCTUnwrap(view.voices.first { $0.isControl && $0.enabled && $0.label.contains(label) }, "\(label) in \(labels())", file: file, line: line)
        XCTAssertTrue(button.press(), label, file: file, line: line)
    }
    private func picture(_ name: String, height: CGFloat = 900) throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        for (end, small) in [("", NSSize(width: 1_080, height: height)), ("-small", NSSize(width: 760, height: 480))] { window.setContentSize(small); view.settle(); view.settle(); try view.picture(name + end) }
        window.setContentSize(size); view.settle()
    }
    private func eachControlHasAName(_ place: String) {
        for control in view.voices where control.isControl { XCTAssertFalse(control.label.isEmpty, "\(place): \(control.role?.rawValue ?? "") without a name") }
    }

    private func fill(meetings: Bool = true) throws {
        var sql = "INSERT INTO meeting_folders (id, name, parent_id, created_at, updated_at) VALUES ('work', 'Spring launch', NULL, 1, 1), ('shop', 'Shop', 'work', 1, 1), ('art', 'Museum', NULL, 1, 1);"
        let titles = ["Kickoff of the spring launch", "Weekly plan", "Talk about the exhibition"]
        for (at, title) in titles.enumerated() where meetings {
            let id = "m\(at)", folder = try screen.sound(id)
            sql += "INSERT INTO meetings (id, title, title_source, status, folder_id, audio_dir, started_at, duration_ms, created_at) VALUES ('\(id)', '\(title)', 'user', 'summarized', '\(["work", "shop", "art"][at])', '\(folder)', \(day.ms + Int64(at) * 86_400_000), 3600000, 5);"
            for n in 0 ..< 30 { sql += "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('\(id)-\(n)', '\(id)', 'system', \(n), \(n * 60_000), \(n * 60_000 + 30_000), 'Part \(n): we send the offer on Friday, and the lamp costs ninety euros.', 'ok', '1');" }
            sql += "INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('\(id)', '{\"overview\":\"The team plans the launch.\",\"keyPoints\":[],\"decisions\":[\"We ship on Friday\"],\"actionItems\":[{\"task\":\"Send the offer\",\"owner\":\"Ana\"}],\"openQuestions\":[]}', 'The team plans the launch.', 1);"
        }
        try screen.sql(sql)
    }
    private func begin() async throws {
        try fill()
        try screen.use(.llm, "gemma-4-e2b")
        screen.model.page = .ask
        await screen.until("the folders") { self.model.folders.count == 3 }
        view.settle()
    }
    /// A question that tells the false model what to say.
    private func question(_ text: String, _ script: [[String: Any]]) throws -> String {
        "\(text) <say>\(String(decoding: try JSONSerialization.data(withJSONObject: script), as: UTF8.self))</say>"
    }
    /// The next pictures show no script.
    private func clean() throws {
        try screen.sql("UPDATE chat_messages SET content = trim(substr(content, 1, instr(content, '<say>') - 1)) WHERE instr(content, '<say>') > 0; UPDATE chat_threads SET title = trim(substr(title, 1, instr(title, '<say>') - 1)) WHERE instr(title, '<say>') > 0; UPDATE chat_messages SET ms = 1400;")
        model.load()
        view.settle()
    }
    private func answered(file: StaticString = #filePath, line: UInt = #line) async { await screen.until("an answer", file: file, line: line) { !self.model.isBusy && self.model.messages.last?.isUser == false }; view.settle() }

    func testAQuestionAndItsSources() async throws {
        try await begin()
        says("Ask about all meetings")
        says("summaries of 3 meetings")
        says("No conversations yet")
        says("If you use an online model, its provider gets these texts.")
        eachControlHasAName("start")
        try picture("ask-start")
        try press("What did we decide?")
        XCTAssertEqual(model.text, "What did we decide?")
        // What the person wrote stays, also when the question comes from another page.
        model.text = "My own words"
        view.settle()
        XCTAssertFalse(try XCTUnwrap(view.voices.first { $0.label == "Who does what next?" }).enabled)
        screen.model.ask(about: .all, draft: "What about Ana?")
        XCTAssertEqual(model.text, "My own words")
        model.text = " "
        screen.model.ask(about: .all, draft: "What about Ana?")
        XCTAssertEqual(model.text, "What about Ana?")
        let typed = try question("And what now?", [["content": "Fine."]])
        model.text = typed
        model.send(typed)
        XCTAssertEqual(model.text, "", "it is a question now")
        await answered()
        model.delete(try XCTUnwrap(model.threads.first))
        XCTAssertTrue(model.threads.isEmpty)

        let parts = ["## The launch\n\nWe ship **on Friday** [S1]. The lamp costs 90 euros ", "[S2].\n\n", "| What | Who |\n|---|---|\n| The offer | Ana |\n\n", "1. Send the offer [S3]\n2. Ask for a quote"]
        model.send(try question("What did we decide about the launch, and who sends the offer to the printer?", [["content": parts, "gap": 400]]))
        XCTAssertTrue(model.isBusy)
        XCTAssertEqual(model.threads.count, 1)
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        view.settle()
        says("Writes")
        try clean()
        try view.picture("ask-live")
        // Each mark has its number from its first moment.
        await screen.until("the second source") { (self.model.live?.sources.count ?? 2) >= 2 }
        let numbers = model.live?.sources.cites.map { [$0.id, "\($0.number ?? 0)"] } ?? []
        XCTAssertNotNil(view.voices.first { $0.label == "Stop" && $0.isControl })
        await answered()
        try clean()
        says("gemma-4-e2b")
        says("We ship on Friday")
        XCTAssertEqual(model.messages.last?.sources.map(\.label), ["S1", "S2", "S3"])
        let final = try XCTUnwrap(model.messages.last?.sources.cites.map { [$0.id, "\($0.number ?? 0)"] })
        XCTAssertEqual(final, [["S1", "1"], ["S2", "2"], ["S3", "3"]])
        XCTAssertEqual(Array(final.prefix(numbers.count)), numbers)
        eachControlHasAName("answer")
        try picture("ask-answer")
        try press("3 sources")
        view.settle()
        says("Hide the sources")
        says("DECISION")
        says("[decision]", false)
        try picture("ask-sources", height: 1_400)

        // The copy has no marks.
        try press("Copy the answer")
        let copy = screen.mac.board.string(forType: .string) ?? ""
        XCTAssertTrue(copy.contains("**on Friday**. The lamp"), copy)
        XCTAssertFalse(copy.contains("[S"))

        // A summary and a task have no time. Both open the summary.
        let first = try XCTUnwrap(model.messages.last), summary = try XCTUnwrap(first.sources.first { $0.startMs == nil })
        screen.model.show(summary)
        XCTAssertEqual(screen.model.meetings.page?.id, summary.meeting)
        XCTAssertEqual(screen.model.meetings.page?.tab, .summary)

        // A mark opens the place, and the page stays as it is for the way back.
        screen.model.ask(about: .meeting(id: "m1"))
        model.send(try question("What does the lamp cost?", [["content": "Ninety euros [S2][S5]."]]))
        await answered()
        let answer = try XCTUnwrap(model.messages.last), source = try XCTUnwrap(answer.sources.first { $0.kind == .transcript })
        try clean()
        // VoiceOver hears which one a button opens, with its number and its time.
        try press("\(answer.sources.count) source")
        view.settle()
        let time = try XCTUnwrap(answer.sources.cites.first { $0.id == source.label }?.time), number = try XCTUnwrap(answer.sources.firstIndex { $0.label == source.label }) + 1
        XCTAssertNotNil(view.voices.first { $0.label.hasPrefix("Open: \(number) · Transcript \(time), ") && $0.isControl }, "\(labels())")
        try picture("ask-source-time")
        screen.model.show(source)
        XCTAssertEqual(screen.model.page, .meetings)
        await screen.until("the meeting") { self.screen.model.meetings.page?.id == source.meeting }
        let page = try XCTUnwrap(screen.model.meetings.page), line = try XCTUnwrap(page.lines.first { $0.id == page.found?.id })
        XCTAssertEqual(line.startMs, source.startMs)
        screen.model.page = .ask
        view.settle()
        XCTAssertEqual(model.messages.count, 2)

        // A meeting that is gone is no way any more, and its conversation goes with it.
        try await core.deleteMeeting(id: "m1")
        model.load()
        XCTAssertEqual(model.scope, .all)
        let gone = try XCTUnwrap(model.messages.last?.sources.first { $0.meeting == "m1" })
        XCTAssertFalse(gone.isThere)
        screen.model.show(gone)
        XCTAssertEqual(screen.model.page, .ask)
        view.settle()
        says("This meeting was deleted")
        try picture("ask-source-gone", height: 1_400)
    }

    func testAStopAndAFault() async throws {
        try await begin()
        model.send(try question("A long answer", [["content": ["One ", "two ", "three ", "four ", "five "], "gap": 500]]))
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        // The answer goes on without the page.
        screen.model.page = .home
        view.settle()
        screen.model.page = .ask
        view.settle()
        XCTAssertTrue(model.isBusy)
        try press("Stop")
        await answered()
        says("You stopped this answer")
        XCTAssertTrue(model.messages.last?.text.hasPrefix("One") == true)

        model.send(try question("Is the server there?", [["status": 400, "content": "no such model"], ["content": "Now it works."]]))
        await screen.until("a fault") { self.model.conversation?.failure != nil }
        try clean()
        says("could not answer (HTTP 400)")
        says("(HTTP 400). Try again.", false)
        try picture("ask-fault")
        try press("Try again")
        await answered()
        model.send(try question("Half", [["content": "Half of it", "finish": "length"]]))
        await answered()
        try clean()
        says("did not finish this answer")
        try picture("ask-cut")
    }

    func testWithoutAModelTheQuestionStays() async throws {
        try fill()
        screen.model.page = .ask
        view.settle()
        model.text = "What did we decide?"
        model.send(model.text)
        view.settle()
        XCTAssertEqual(model.text, "What did we decide?")
        XCTAssertTrue(try core.askThreads(scope: .all).isEmpty, "no empty conversation")
        says("No AI model is set up yet")
        try picture("ask-no-model")
        try press("Open Models")
        XCTAssertEqual(screen.model.page, .models)
        try screen.use(.llm, "x")
        screen.model.page = .ask
        view.settle()
        says("No AI model", false)
    }

    func testChangesThatWaitForAYes() async throws {
        try await begin()
        model.show(.folder(id: "shop"))
        view.settle()
        says("Ask about Spring launch / Shop")
        func fence(_ action: String) -> String { "```openstyle-action\n\(action)\n```\n" }
        let all = [fence(#"{"type":"rename_meeting","meeting":"M1","title":"Plan of the week"}"#), fence(#"{"type":"set_meeting_tags","meeting":"M1","add":["plan","launch"]}"#), fence(#"{"type":"move_meeting","meetings":["M1"],"create_folder":"Done"}"#), fence(#"{"type":"set_action_item_done","item":"A1"}"#), fence(#"{"type":"rename_speaker","speaker":"SP1","name":"Søren Lind"}"#)]
        model.send(try question("rename the meeting and clean up", [["content": "I can do this:\n\n" + all.joined()]]))
        await answered()
        try clean()
        XCTAssertEqual(model.messages.last?.proposals.count, 5)
        for text in ["Rename a meeting", "Weekly plan → Plan of the week", "add plan, launch", "Done (new folder)", "Mark a task as done", "Them 1 → Søren Lind"] { says(text) }
        eachControlHasAName("proposals")
        XCTAssertEqual(try core.meeting(id: "m1").title, "Weekly plan")
        try picture("ask-proposals", height: 1_400)

        try press("No: Change the tags")
        view.settle()
        says("Not done".uppercased())
        try press("Do it: Rename a meeting")
        view.settle()
        XCTAssertEqual(try core.meeting(id: "m1").title, "Plan of the week")
        XCTAssertEqual(try core.meeting(id: "m1").tags, [])
        // A change that does not work says why, and the person can try it again.
        try screen.sql("DELETE FROM meeting_segments WHERE meeting_id = 'm1'")
        try press("Do it: Name a speaker")
        view.settle()
        says("not in the meeting any more")
        XCTAssertNotNil(view.voices.first { $0.label == "Try again: Name a speaker" && $0.isControl })
        // Also when the app cannot save it: the card says it, and a read does not take it away.
        try screen.sql("CREATE TRIGGER no BEFORE UPDATE ON chat_messages BEGIN SELECT RAISE(ABORT, 'the disk is full'); END")
        let task = try XCTUnwrap(model.messages.last?.proposals.first { $0.title == "Mark a task as done" })
        model.apply(task)
        let fault = try XCTUnwrap(model.fault)
        XCTAssertEqual(fault.proposal, task.id)
        XCTAssertTrue(model.hasCard(fault))
        model.load()
        XCTAssertEqual(model.fault, fault)
        view.settle()
        let said = view.voices.filter { $0.label.contains(fault.words) || $0.value.contains(fault.words) }.map { "\($0.role?.rawValue ?? "-")|\($0.label)|\($0.value)" }
        XCTAssertEqual(said.count, 1, "“\(fault.words)” \(said)")
        try screen.sql("DROP TRIGGER no")
        model.open(model.open)
        view.settle()
        // "Always" asks first. A Cancel changes nothing, and the card still waits.
        try press("Always in Shop: Mark a task as done")
        view.settle()
        says("Let Ask make changes in Shop without asking?")
        says("You can stop this in Settings.")
        try picture("ask-always")
        try press("Cancel")
        view.settle()
        XCTAssertTrue(try core.askAllowedFolders().isEmpty)
        XCTAssertNotNil(view.voices.first { $0.label == "Do it: Mark a task as done" && $0.isControl })
        try press("Always in Shop: Mark a task as done")
        view.settle()
        try press("Always allow")
        view.settle()
        XCTAssertEqual(try core.askAllowedFolders().map(\.name), ["Shop"])
        try picture("ask-decided", height: 1_400)

        model.send(try question("rename it again", [["content": "Sure.\n\n" + fence(#"{"type":"rename_meeting","meeting":"M1","title":"Plan"}"#)]]))
        await answered()
        says("Done automatically".uppercased())
        XCTAssertEqual(try core.meeting(id: "m1").title, "Plan")
        try clean()
        try picture("ask-by-itself", height: 1_400)

        // The way back is in the settings.
        screen.model.page = .settings
        view.settle()
        says("Changes without a question")
        says("In these folders and the folders in them, Ask changes titles, tags, folders, speakers and tasks at once.")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 2_400)); view.settle()
        try view.picture("ask-settings")
        try press("Ask me again in Shop")
        view.settle()
        XCTAssertTrue(try core.askAllowedFolders().isEmpty)
        says("Changes without a question", false)
    }

    func testTheConversations() async throws {
        try await begin()
        for name in ["The price of the lamp", "Who is in the team?", "A very long question about the contract with the printer, the delivery, and all that we said about it"] {
            model.open(nil)
            model.send(try question(name, [["content": "Fine."]]))
            await answered()
        }
        try clean()
        XCTAssertEqual(model.threads.count, 3)
        eachControlHasAName("list")
        try picture("ask-list")
        // Another scope has its own, and the way back opens the same one.
        let open = try XCTUnwrap(model.threads.last?.id)
        model.open(open)
        model.show(.folder(id: "art"))
        XCTAssertTrue(model.threads.isEmpty && model.open == nil && model.size == 1)
        model.show(.all)
        XCTAssertEqual(model.open, open)
        // A name.
        let thread = try XCTUnwrap(model.threads.last)
        model.rename(thread)
        view.settle()
        await screen.until("the cursor is in the name", .seconds(3)) { (self.screen.app.window?.firstResponder as? NSTextView)?.string == thread.name }
        try picture("ask-rename")
        model.save("  ", of: thread.id)
        XCTAssertNotNil(model.nameFault)
        model.save("The lamp", of: thread.id)
        XCTAssertNil(model.renames)
        XCTAssertEqual(model.threads.last?.name, "The lamp")
        // In a narrow window the list is behind a button.
        let window = screen.app.window!
        window.setContentSize(NSSize(width: 760, height: 480)); view.settle()
        try press("All conversations")
        view.settle()
        says("The lamp")
        try view.picture("ask-list-narrow")
        try press("The lamp")
        view.settle()
        XCTAssertFalse(model.showsList)
        window.setContentSize(NSSize(width: 1_080, height: 1_400)); view.settle()
        // What does not work stays until the person does something else.
        try screen.sql("CREATE TRIGGER no BEFORE DELETE ON chat_threads BEGIN SELECT RAISE(ABORT, 'the disk is full'); END")
        model.delete(thread)
        model.load()
        XCTAssertEqual(model.fault?.place, .list)
        XCTAssertEqual(model.threads.count, 3)
        try screen.sql("DROP TRIGGER no")
        // Delete asks first.
        model.toDelete = thread
        view.settle()
        says("Delete this conversation?")
        try picture("ask-delete")
        try press("Delete")
        await screen.until("gone") { self.model.threads.count == 2 }
        XCTAssertNil(model.open)
    }

    /// The conversation goes away while its answer comes: the page goes on without it.
    func testADeleteInTheMiddleOfAnAnswer() async throws {
        try await begin()
        let long = [["content": "word ", "repeat": 100, "gap": 200] as [String: Any]]
        screen.model.ask(about: .meeting(id: "m1"))
        model.send(try question("About the meeting", long))
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        try await core.deleteMeeting(id: "m1")
        await screen.until("the page without the meeting") { self.model.scope == .all && self.model.live == nil && !self.model.isBusy }
        view.settle()
        says("Ask about all meetings")
        says("Writes", false)
        XCTAssertNil(model.fault)
        XCTAssertNil(model.readFault)

        model.send(try question("About all", long))
        await screen.until("the first words") { self.model.live?.text.isEmpty == false }
        model.toDelete = try XCTUnwrap(model.threads.first)
        view.settle()
        try press("Delete")
        await screen.until("gone") { self.model.threads.isEmpty && self.model.live == nil && !self.model.isBusy }
        XCTAssertNil(model.open)
        XCTAssertNil(model.fault)
        // The model is free for the next question.
        model.send(try question("Once more", [["content": "Here it is."]]))
        await answered()
        XCTAssertEqual(model.messages.last?.text, "Here it is.")
    }

    /// The conversations about a meeting or a folder go away with it, and the question says so.
    func testADeleteNamesTheConversations() async throws {
        try await begin()
        try screen.sql("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('old', 'Old ideas', 1, 1), ('bare', 'Nothing', 1, 1); INSERT INTO chat_threads (id, folder_id, title, created_at, updated_at) VALUES ('t', 'old', 'What was it?', 1, 1);")
        screen.model.page = .meetings
        let meetings = screen.model.meetings
        await screen.until("the folders") { meetings.folders.count == 5 }
        meetings.folderToDelete = meetings.folders.first { $0.id == "bare" }
        view.settle()
        says("“Nothing” is empty. No meeting is deleted.")
        says("The conversations about this folder", false)
        meetings.folderToDelete = nil
        view.settle()
        meetings.folderToDelete = meetings.folders.first { $0.id == "old" }
        view.settle()
        says("“Old ideas” is empty. No meeting is deleted. The conversations about this folder are deleted, and you cannot get them back.")
        try picture("ask-delete-folder")
        try press("Delete")
        await screen.until("the folder is gone") { meetings.folders.count == 4 }
        XCTAssertTrue(try core.askThreads(scope: .folder(id: "bare")).isEmpty)
        meetings.toDelete = try core.meeting(id: "m1")
        view.settle()
        says("its sound, transcript, summary and the conversations about it leave this Mac. You cannot get them back.")
        try picture("ask-delete-meeting")
    }

    /// In a small window: the way to the list is there in each state, and a new name gets the keys.
    func testASmallWindow() async throws {
        try await begin()
        let window = screen.app.window!
        window.setContentSize(NSSize(width: 760, height: 480))
        func hasList(_ when: String) { view.settle();
            let button = view.voices.first { $0.label == "All conversations" && $0.isControl && $0.enabled }
            XCTAssertTrue(button.map { window.frame.contains($0.frame) } == true, "\(when): \(button?.frame ?? .zero) in \(window.frame)")
        }
        hasList("the start")
        model.send(try question("Write it all down", [["content": "We ship on Friday [S1], and Ana sends the offer.\n\n", "repeat": 30, "gap": 80]]))
        await screen.until("a long text") { (self.model.live?.text.count ?? 0) > 600 }
        try clean()
        hasList("a live answer")
        try view.picture("ask-live-narrow")
        await answered()
        try clean()
        hasList("a long answer")
        try press("1 source")
        hasList("the sources")
        try view.picture("ask-sources-narrow")

        try press("All conversations")
        view.settle()
        window.makeKeyAndOrderFront(nil)
        model.rename(try XCTUnwrap(model.threads.first))
        await screen.until("the cursor in the name") {
            self.view.settle()
            guard let editor = window.firstResponder as? NSTextView, editor.isEditable else { return false }
            return editor.string == "Write it all down"
        }
        try view.picture("ask-rename-narrow")
    }

    func testTheWaysToThePage() async throws {
        try await begin()
        screen.model.ask(about: .meeting(id: "m2"))
        view.settle()
        XCTAssertEqual(screen.model.page, .ask)
        says("Ask about Talk about the exhibition")
        says("summary of 1 meeting")
        // The meeting goes away, and the page does not break.
        try screen.sql("PRAGMA foreign_keys = ON; DELETE FROM meetings WHERE id = 'm2'")
        model.load()
        XCTAssertEqual(model.scope, .all)
        screen.model.ask(about: .all, draft: "What about Ana?")
        XCTAssertEqual(model.text, "What about Ana?")
        XCTAssertNil(model.open)
    }

    func testWithoutMeetings() async throws {
        screen.model.page = .ask
        view.settle()
        says("No meetings here")
        try picture("ask-empty")
    }

    func testThePersonCanTypeAtOnce() async throws {
        try await begin()
        let window = screen.app.window!
        window.makeKeyAndOrderFront(nil)
        await screen.until("the cursor") { self.view.settle(); return (window.firstResponder as? NSTextView)?.isEditable == true }
    }
}
