import AppKit
import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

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
