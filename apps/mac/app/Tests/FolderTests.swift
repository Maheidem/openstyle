import AppKit
import SwiftUI
import XCTest
@testable import Openstyle
@testable import OpenstyleDesignSystem

/// The overview of a folder as a person uses it. Its model is a false one. All names are fictional.
@MainActor final class FolderTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var model: MeetingsModel { screen.model.meetings }
    private var about: FolderModel { model.about! }
    private let day = Calendar.current.date(from: DateComponents(year: 2026, month: 3, day: 3, hour: 12))!

    override func setUp() async throws {
        screen = try Screen()
        screen.model.page = .meetings
        // The page makes only the rows in sight.
        screen.app.window?.setContentSize(NSSize(width: 1_080, height: 1_900))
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
        let button = try XCTUnwrap(view.voices.first { $0.isControl && $0.label.contains(label) }, "\(label) in \(labels())", file: file, line: line)
        XCTAssertTrue(button.press(), label, file: file, line: line)
    }
    private func useModel(_ name: String) throws {
        let server = try core.servers().first?.id ?? core.addServer(address: screen.fake.url.absoluteString, key: nil)
        try core.setDefaultModel(kind: .llm, model: ModelChoice(provider: "server", id: "server/\(server)/\(name)", name: name))
    }

    /// Four talks about one launch. Two say the same in other words.
    private func fill(standing: Bool = true) throws {
        let talks: [(String, String, String)] = [
            ("one", "Kickoff of the spring launch", #"{"overview":"The team agreed on a launch in spring. Ana leads it.","decisions":["The launch is on Friday, 20 March.","The price of the lamp stays at 90 euros."],"actionItems":[{"task":"Send the contract to the printer","owner":"Søren","due":"Monday"},{"task":"Write the text for the product page","owner":"Ana Souza"}],"openQuestions":["Who pays for the samples?"]}"#),
            ("two", "Weekly plan", #"{"overview":"The printer needs one more week.","decisions":["Agreed: the launch is on Friday, 20 March"],"actionItems":[{"task":"Send the contract to the printer","owner":"Søren","due":null},{"task":"Ask the office in Lisbon for a room"}],"openQuestions":["Does the page need a Portuguese text on the first day?"]}"#),
            ("three", "A call with Bartholomew Featherstonehaugh-Cholmondeley about the long list of samples and colors", #"{"overview":"All colors are there but the yellow one.","decisions":["We show only four colors on the page, because the yellow one comes in May and nobody wants to explain an empty place to the customers."],"actionItems":[{"task":"Order the yellow samples","due":"April"}],"openQuestions":[]}"#),
            ("four", "Product review", #"{"overview":"The page is almost ready.","decisions":["The page gets a short film.","Zoe answers the questions of the press.","The film has no music."],"actionItems":[{"task":"Cut the film to 30 seconds","owner":"Zoe"},{"task":"Ask three customers for a quote"}],"openQuestions":["Where does the film live?"]}"#),
        ]
        var sql = "INSERT INTO meeting_folders (id, name, color, description, created_at, updated_at) VALUES ('work', 'Spring launch', 'teal', 'The new lamp and its launch in spring.', 1, 1), ('empty', 'Empty', NULL, NULL, 1, 1); INSERT INTO tags (id, name, created_at) VALUES ('t1', 'lamp', 1), ('t2', 'press', 1);"
        for (at, (id, title, summary)) in talks.enumerated() {
            let (start, text) = (day.ms + Int64(at) * 86_400_000, summary.replacingOccurrences(of: "'", with: "''"))
            sql += "INSERT INTO meetings (id, title, title_source, status, folder_id, started_at, duration_ms, created_at) VALUES ('\(id)', '\(title)', 'user', 'summarized', 'work', \(start), 3600000, 5);"
            sql += "INSERT INTO meeting_summaries (meeting_id, summary_json, markdown, created_at) VALUES ('\(id)', '\(text)', 'x', 1);"
            sql += "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, updated_at) VALUES ('\(id)', '1', 'Ana Souza', 1), ('\(id)', '2', '\(at % 2 == 0 ? "Søren" : "Zoe")', 1);"
            sql += "INSERT INTO meeting_tags (meeting_id, tag_id, source, created_at) VALUES ('\(id)', '\(at == 3 ? "t2" : "t1")', 'user', 1);"
        }
        if standing {
            sql += "INSERT INTO folder_standing (folder_id, input_hash, bullets_json, generated_at) VALUES ('work', 'old', '[\"The launch is on Friday, 20 March, and the price stays at 90 euros.\",\"The contract for the printer and the yellow samples are still open.\",\"Next comes the short film for the page.\"]', \(day.ms + 3 * 86_400_000));"
        }
        try screen.sql(sql)
        model.load()
        model.show(folder: "work")
    }
    private func shown() async throws {
        await screen.until("the overview") { self.model.about?.overview != nil }
        try await Task.sleep(for: .milliseconds(150))
        view.settle()
    }
    private func picture(_ name: String, height: CGFloat = 1_900) throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        window.setContentSize(NSSize(width: 1_080, height: height))
        view.settle()
        try view.picture(name)
        window.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        try view.picture(name + "-small")
        window.setContentSize(size)
        view.settle()
    }

    func testWhatTheFolderSays() async throws {
        try fill()
        try await shown()
        XCTAssertEqual(about.tab, .overview, "there is something to say")
        says("The launch is on Friday, 20 March, and the price stays")
        says("Something changed after that")
        says("Ana Souza (4), Søren (2), Zoe (2)")
        says("lamp (3), press (1)")
        let all = try XCTUnwrap(about.overview)
        XCTAssertEqual(all.tasks.filter { $0.text.contains("contract") }.map(\.meetings.count), [2], "two meetings say the same")
        XCTAssertEqual(all.decisions.filter { $0.text.contains("launch") }.map(\.meetings.count), [2])
        for control in view.voices where control.isControl { XCTAssertFalse(control.label.isEmpty, "\(control.role?.rawValue ?? "") without a name") }
        try picture("folder-overview")

        // More than five: the others come when the person wants them.
        XCTAssertEqual(all.decisions.count, 6)
        says("The price of the lamp stays", false)
        try press("Show all 6 decisions")
        view.settle()
        says("The price of the lamp stays")

        // The way back to the meeting.
        try press("Product review")
        view.settle()
        XCTAssertEqual(model.open, .meeting("four"))
        XCTAssertNil(model.about)
    }

    func testTasksAndItems() async throws {
        try fill()
        try await shown()
        let task = try XCTUnwrap(about.overview?.tasks.first { $0.text.contains("yellow samples") })
        try press("Order the yellow samples")
        await screen.until("it is done") { self.about.overview?.tasks.first { $0.key == task.key }?.done == true }
        try await shown()
        says("Order the yellow samples", false)
        try press("Show 1 done")
        view.settle()
        says("Order the yellow samples")
        try picture("folder-overview-done")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 1_900))
        try await shown()
        says("Hide done") // also after the small window
        try press("Order the yellow samples")
        await screen.until("it is open again") { self.about.overview?.tasks.first { $0.key == task.key }?.done == false }

        try press("Do not show “Who pays for the samples?”")
        await screen.until("it is away") { self.about.overview?.questions.contains { $0.text.contains("Who pays") } == false }
        try await shown()
        says("The question does not show any more.")
        try press("Undo")
        await screen.until("it is back") { self.about.overview?.questions.contains { $0.text.contains("Who pays") } == true }
        XCTAssertNil(about.hidden)
    }

    func testAModelWrites() async throws {
        try fill(standing: false)
        try await shown()
        says("Nothing is written yet")
        // Without a model the page says what to do.
        try press("Write")
        await screen.until("an answer") { self.about.needsModel }
        try await shown()
        says("This needs an AI model.")
        XCTAssertNil(about.fault, "nothing is broken")
        try picture("folder-overview-new")

        try useModel("notes-3000")
        about.write()
        await screen.until("it writes") { self.about.writes }
        try await shown()
        says("An AI model reads the summaries")
        says("This needs an AI model.", false)
        try view.picture("folder-overview-writes")
        try press("Cancel")
        await screen.until("the end") { !self.about.writes }
        XCTAssertNil(about.fault, "the person knows that it was cancelled")
        XCTAssertNil(about.overview?.standing)

        try useModel("notes")
        about.write()
        await screen.until("the text") { self.about.overview?.standing != nil && !self.about.writes }
        XCTAssertEqual(about.overview?.standing?.isOld, false)
        XCTAssertEqual(about.overview?.curated, true)
        XCTAssertFalse(about.needsModel)
    }

    func testTheSuggestedDescription() async throws {
        try fill()
        try await shown()
        model.describes = model.folder("work")
        await screen.until("the form") { self.view.voices.contains { $0.label == "Suggest" } }
        try press("Suggest")
        await screen.until("a fault") { self.labels().contains { $0.contains("This needs an AI model. Choose one under Models.") } }
        try view.picture("folder-description-no-model")
        try useModel("notes")
        try press("Suggest")
        await screen.until("a text") { self.labels().contains { $0.contains("The team plans") } }
        view.settle()
        try view.picture("folder-description-suggested")
        XCTAssertEqual(model.folder("work")?.description, "The new lamp and its launch in spring.", "nothing is saved yet")
        try press("Save")
        XCTAssertTrue(model.folder("work")?.description?.hasPrefix("The team plans") == true)
    }

    private func stored(_ query: String) throws -> String {
        let p = Process(), output = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        (p.arguments, p.standardOutput) = ([screen.dir.appending(path: "openstyle-native.sqlite").path, query], output)
        try p.run()
        p.waitUntilExit()
        return String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    }

    // MARK: the small window

    private var page: NSScrollView? {
        func all(_ view: NSView) -> [NSScrollView] { ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap(all) }
        return all(view).max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) }
    }
    private func scroll(_ y: CGFloat) {
        guard let page else { return }
        page.contentView.scroll(to: NSPoint(x: 0, y: y))
        page.reflectScrolledClipView(page.contentView)
        view.settle()
    }
    private func control(_ label: String) -> Voice? { view.voices.first { $0.isControl && $0.label.contains(label) } }
    /// Where it is in the window. The page shows it without a scroll.
    private func frame(_ label: String) -> CGRect? {
        guard let window = screen.app.window, let found = control(label)?.element.accessibilityFrame?() else { return nil }
        return window.convertFromScreen(found)
    }
    private func inSight(_ label: String) -> Bool {
        guard let page, let frame = frame(label), frame.height > 0 else { return false }
        return page.convert(page.bounds, to: nil).contains(frame)
    }
    private func scroll(to label: String, file: StaticString = #filePath, line: UInt = #line) {
        for y in stride(from: CGFloat(0), through: page?.documentView?.frame.height ?? 0, by: 60) {
            scroll(y)
            if inSight(label) { return scroll(y + 60) } // with something above it
        }
        XCTFail("“\(label)” never comes", file: file, line: line)
    }

    /// The way back is in the place of the row, so the person sees it without a scroll.
    func testUndoIsWhereTheItemWas() async throws {
        try fill()
        try await shown()
        about.long = ["decisions"]
        let all = try XCTUnwrap(about.overview).decisions
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        for (name, item) in [("first", all[0]), ("last", all[all.count - 1])] {
            scroll(to: "Do not show “\(item.text)”")
            try press("Do not show “\(item.text)”")
            await screen.until("it is away") { self.about.overview?.decisions.count == all.count - 1 }
            view.settle()
            XCTAssertTrue(inSight("Undo"), "\(name): \(String(describing: frame("Undo")))")
            try view.picture("folder-overview-undo-\(name)-small")
            XCTAssertEqual(about.rows(.decision).firstIndex { $0 == nil }, name == "first" ? 0 : all.count - 1)
            try press("Undo")
            await screen.until("it is back") { self.about.overview?.decisions.map(\.key) == all.map(\.key) }
            XCTAssertNil(about.hidden)
        }
        // The only one of its list: the list stays for the way back.
        try screen.sql("UPDATE meeting_summaries SET summary_json = json_set(summary_json, '$.openQuestions', json('[]')) WHERE meeting_id <> 'one';")
        about.load()
        await screen.until("one question") { self.about.overview?.questions.count == 1 }
        scroll(to: "Do not show “Who pays")
        try press("Do not show “Who pays")
        await screen.until("none") { self.about.overview?.questions.isEmpty == true }
        view.settle()
        XCTAssertTrue(inSight("Undo"))
    }

    func testTheEndOfThePage() async throws {
        try fill()
        try await shown()
        for (name, size) in [("", NSSize(width: 1_080, height: 760)), ("-small", NSSize(width: 760, height: 480))] {
            screen.app.window!.setContentSize(size)
            view.settle()
            // The page gets longer as its rows come.
            for _ in 0 ..< 4 { scroll(max(0, (page?.documentView?.frame.height ?? 0) - (page?.contentView.bounds.height ?? 0))) }
            says("Ana Souza (4), Søren (2), Zoe (2)")
            try view.picture("folder-overview-end\(name)")
        }
    }

    /// The button of a row, as with the pointer or the keyboard in the row. A test has no pointer, so this is the row alone.
    func testTheButtonOfARow() throws {
        let row = { (active: Bool) in
            OSItemRow("The film has no music.", sources: [OSItemSource(id: "four", title: "Product review · 6 Mar 2026")], onOpen: { _ in }) {
                OSIconButton("Do not show “The film has no music.”", symbol: .close, size: .xs) {}.transformPreference(FocusInside.self) { $0 = active }
            }
        }
        let host = NSHostingView(rootView: VStack { OSList { row(true); row(false) } }.padding(OSSpace.space6).frame(width: 526).background(OSColor.Neutral.background))
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: host.fittingSize), styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.close() }
        host.settle()
        try host.picture("folder-overview-row-button")
    }

    /// A fault is where the person did something, and a new answer of the core does not take it away.
    func testFaultsAreAtTheirPlace() async throws {
        try fill()
        try await shown()
        let task = try XCTUnwrap(about.overview?.tasks.first { $0.text.contains("yellow samples") })
        let decision = try XCTUnwrap(about.overview?.decisions.first { $0.text.contains("no music") })
        about.hide(decision, .decision)
        await screen.until("it is away") { self.about.overview?.decisions.contains { $0.key == decision.key } == false }
        XCTAssertNotNil(about.hidden)
        // Another app took the texts away in the meantime.
        try screen.sql("CREATE TABLE kept AS SELECT * FROM meeting_summaries; UPDATE meeting_summaries SET summary_json = NULL;")
        about.finish(task, true)
        XCTAssertEqual(about.fault, .init(words: try XCTUnwrap(about.fault).words, part: .tasks, key: task.key))
        XCTAssertNotNil(about.hidden, "the way back stays after a fault")
        try screen.sql("UPDATE meeting_summaries SET summary_json = (SELECT k.summary_json FROM kept k WHERE k.meeting_id = meeting_summaries.meeting_id); DROP TABLE kept;")
        about.load()
        try await shown()
        let words = try XCTUnwrap(about.fault).words
        says(words)
        try view.picture("folder-overview-fault")
        about.finish(task, true)
        XCTAssertNil(about.fault, "the next try works")
        await screen.until("done") { self.about.overview?.tasks.first { $0.key == task.key }?.done == true }

        // The app cannot read: this fault goes away by itself, and the other one stays.
        let question = try XCTUnwrap(about.overview?.questions.first)
        try screen.sql("UPDATE meeting_summaries SET summary_json = json_set(summary_json, '$.openQuestions', json('[]')) WHERE json_valid(summary_json);")
        about.hide(question, .question)
        XCTAssertEqual(about.fault?.part, .questions)
        try screen.sql("ALTER TABLE folder_item_dismissals RENAME TO away;")
        about.load()
        await screen.until("a read fault") { self.about.readFault != nil }
        XCTAssertNotNil(about.overview, "what is there stays")
        try screen.sql("ALTER TABLE away RENAME TO folder_item_dismissals;")
        about.load()
        await screen.until("it reads again") { self.about.readFault == nil }
        XCTAssertEqual(about.fault?.part, .questions)
        // Its row is gone, so it is at the top of its part.
        try await shown()
        says(try XCTUnwrap(about.fault).words)
    }

    /// The notice about the model is over as soon as there is one.
    func testAfterTheChoiceOfAModel() async throws {
        try fill(standing: false)
        try await shown()
        try press("Write")
        await screen.until("the notice") { self.about.needsModel }
        try useModel("notes")
        about.load()
        await screen.until("no notice") { !self.about.needsModel }
        try screen.sql("DELETE FROM model_configs;")
        about.write()
        await screen.until("the notice again") { self.about.needsModel }
        try await shown()
        try press("Choose a model")
        XCTAssertEqual(screen.model.page, .models)
        try useModel("notes")
        screen.model.page = .meetings
        try await shown()
        says("This needs an AI model.", false)
    }

    /// Before the first answer nobody knows which page comes first, so none shows and nothing jumps.
    func testNothingJumpsWhenTheFolderOpens() async throws {
        try fill()
        let new = FolderModel(core, "work")
        XCTAssertNil(new.tab)
        new.chosenTab = .meetings
        XCTAssertEqual(new.tab, .meetings)
        new.chosenTab = nil
        new.load()
        await screen.until("the answer") { new.overview != nil }
        XCTAssertEqual(new.tab, .overview)
        new.close()
        let gone = FolderModel(core, "gone")
        gone.load()
        await screen.until("a fault") { gone.readFault != nil }
        XCTAssertEqual(gone.tab, .overview, "the fault shows there")
        gone.close()
    }

    func testAnOlderAnswerComesLater() async throws {
        try fill()
        let old = try await core.folderOverview(id: "empty"), now = try await core.folderOverview(id: "work")
        let new = FolderModel(core, "work")
        new.take(.success(now), 2)
        new.take(.success(old), 1)
        XCTAssertEqual(new.overview, now)
        new.take(.failure(CoreError.Cancelled), 1)
        XCTAssertNil(new.readFault)
        new.take(.success(old), 3)
        XCTAssertEqual(new.overview, old)
        new.close()
        new.take(.success(now), 4)
        XCTAssertEqual(new.overview, old, "nothing changes after the end")
    }

    /// After the end nothing works on, and no step gets lost before it.
    func testTheEndOfTheModel() async throws {
        try fill()
        let new = FolderModel(core, "work")
        let watch = Task { await new.watch() }
        await screen.until("the first answer") { new.overview != nil }
        for _ in 0 ..< 20 { new.load() }
        XCTAssertEqual(new.works, 21, "the watch and all steps")
        await screen.until("only the watch is there") { new.works == 1 }
        new.close()
        XCTAssertEqual(new.works, 0)
        let began = ContinuousClock.now
        await watch.value
        XCTAssertLessThan(began.duration(to: .now), .seconds(1), "the watch ends at once")
        new.load(); new.write()
        XCTAssertEqual(new.works, 0)
        // The page goes away, and the model stays.
        let other = FolderModel(core, "work")
        let second = Task { await other.watch() }
        await screen.until("the first answer") { other.overview != nil }
        second.cancel()
        await second.value
        await screen.until("no watch") { other.works == 0 }
        other.close()
    }

    /// The form closes while a model writes.
    func testASuggestionEndsWithItsForm() async throws {
        try fill()
        try await shown()
        try useModel("notes-20000")
        let runs = { try self.stored("SELECT status FROM llm_runs WHERE kind = 'folderDescription' ORDER BY rowid").split(separator: "\n").map(String.init) }
        model.describes = model.folder("work")
        await screen.until("the form") { self.control("Suggest") != nil }
        try press("Suggest")
        await screen.until("a run") { (try? runs().count) == 1 }
        view.settle()
        XCTAssertTrue(model.suggests)
        XCTAssertEqual(control("Save")?.enabled, false, "the text is not there yet")
        try view.picture("folder-description-writes")
        try press("Cancel")
        XCTAssertNil(model.describes)
        XCTAssertFalse(model.suggests)
        await screen.until("the first run ends") { (try? runs()) == ["cancelled"] }

        // A new form gets only its own text.
        try useModel("notes")
        model.describes = model.folder("work")
        await screen.until("the form") { self.control("Suggest") != nil }
        try press("Suggest")
        await screen.until("the text") { !self.model.suggests }
        XCTAssertEqual(try runs(), ["cancelled", "succeeded"])
        XCTAssertEqual(control("Save")?.enabled, true)

        // The app ends.
        try useModel("notes-20000")
        try press("Suggest")
        await screen.until("a run") { (try? runs().count) == 3 }
        model.close()
        XCTAssertFalse(model.suggests)
        await screen.until("the third run ends") { (try? runs()[2]) == "cancelled" }
    }

    func testAFolderWithoutSummaries() async throws {
        try fill()
        try screen.sql("DELETE FROM meeting_summaries;")
        model.load()
        try await shown()
        await screen.until("no summary") { self.about.overview?.summarized == 0 }
        XCTAssertEqual(about.tab, .meetings, "the meetings come first when there is nothing to say")
        about.chosenTab = .overview
        try await shown()
        says("Nothing to show yet")
        try view.picture("folder-overview-nothing")
        model.show(folder: "empty")
        view.settle()
        says("This folder is empty")
    }
}
