import AppKit
import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// The search in the meetings as a person uses it. Its model is a false one: it finds the words of a text. All names are fictional.
@MainActor final class SearchTests: XCTestCase {
    private var screen: Screen!, hub: Fake!, tools: URL!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var model: MeetingsModel { screen.model.meetings }
    private var search: MeetingSearch { model.search }
    private var models: ModelsModel { screen.model.models }
    private let day = Calendar.current.date(from: DateComponents(year: 2026, month: 3, day: 3, hour: 12))!

    override func setUp() async throws {
        tools = FileManager.default.temporaryDirectory.appending(path: "openstyle-search-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tools, withIntermediateDirectories: true)
        let fake = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "fake-providers", withExtension: nil))
        try FileManager.default.createSymbolicLink(at: tools.appending(path: "worker"), withDestinationURL: fake)
        hub = try Fake()
        screen = try Screen(Programs(mlxWorker: tools.appending(path: "worker").path, falseCloud: hub.url.absoluteString + "/v1", hfHome: tools.appending(path: "models").path))
        screen.model.page = .meetings
    }
    override func tearDown() async throws {
        await screen.app.end()
        screen.close()
        hub.stop()
        try? FileManager.default.removeItem(at: tools)
    }

    private func mode(_ mode: String) throws { try Data(mode.utf8).write(to: tools.appending(path: "finder.mode")) }
    private func hub(_ mode: String) async throws {
        var request = URLRequest(url: hub.url.appending(path: "hub/\(mode)"))
        request.httpMethod = "POST"
        _ = try await URLSession.shared.data(for: request)
    }
    private func labels() -> [String] { view.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty } }
    private func says(_ text: String, file: StaticString = #filePath, line: UInt = #line) {
        let all = labels()
        XCTAssertTrue(all.contains { $0.contains(text) }, "no “\(text)” in \(all)", file: file, line: line)
    }
    private func eachControlHasAName(_ place: String, file: StaticString = #filePath, line: UInt = #line) {
        for control in view.voices where control.isControl && control.label.isEmpty { XCTFail("\(place): \(control.role?.rawValue ?? "") without a name", file: file, line: line) }
    }
    private func small(_ name: String) throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        window.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        try view.picture(name + "-small")
        window.setContentSize(size)
        view.settle()
    }

    /// Three meetings, one of them in a folder. The price is in the middle of a long talk.
    private func fill() throws {
        var sql = "INSERT INTO meeting_folders (id, name, color, created_at, updated_at) VALUES ('work', 'Work', 'teal', 1, 1), ('empty', 'Empty', NULL, 1, 1);"
        for (id, title, folder) in [("review", "Product review with the design and the research team", "'work'"), ("plan", "Weekly plan", "NULL"), ("class", "Portuguese class", "NULL")] {
            sql += "INSERT INTO meetings (id, title, title_source, status, folder_id, started_at, duration_ms, created_at) VALUES ('\(id)', '\(title)', 'user', 'summarized', \(folder), \(day.ms), 3600000, 5);"
        }
        for i in 0 ..< 60 {
            let text = i == 40 ? "The price of the yellow lamp goes up to 90 euros in autumn." : i == 41 ? "O preço sobe, e a equipe precisa de um plano." : "We go on with point number \(i) of the long list for the garden and the gate, and nobody is against it."
            sql += "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status) VALUES ('r\(i)', 'review', 'mic', \(i), \(i * 9_000), \(i * 9_000 + 8_000), '\(text)', 'ok');"
        }
        sql += "UPDATE meeting_segments SET enhanced_text = text || ' Yes.' WHERE id = 'r2'; UPDATE meetings SET audio_dir = '\(try screen.sound("review"))' WHERE id = 'review';"
        sql += "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status) VALUES ('p', 'plan', 'mic', 0, 0, 8000, 'The budget waits for the new office.', 'ok');"
        sql += "INSERT INTO meeting_summaries (meeting_id, markdown, created_at) VALUES ('class', 'We learned the words for fruit: abacaxi and morango.', 1);"
        try screen.sql(sql)
        model.load()
    }
    /// With the model of the search, and all meetings in the index.
    private func ready() async throws {
        try fill()
        try core.downloadModel(provider: "local-mlx-embed", id: XCTUnwrap(core.searchModels().first).id)
        await screen.until("the model") { self.core.searchModels().first?.state == .ready }
        try await core.useSearchModel(id: core.searchModels().first?.id)
        await screen.until("the index") { (try? self.core.searchStatus().ready) == 3 }
        search.look()
        view.settle()
    }
    private var transcript: NSScrollView? {
        func find(_ v: NSView) -> NSTableView? { v as? NSTableView ?? v.subviews.lazy.compactMap(find).first }
        return find(view)?.enclosingScrollView
    }
    /// The text of a turn, below the bar with the tabs.
    private func inSight(_ text: String) -> Bool {
        func texts(_ v: NSView) -> [NSTextView] { ((v as? NSTextView).map { [$0] } ?? []) + v.subviews.flatMap(texts) }
        guard let scroll = transcript, let found = texts(scroll).first(where: { $0.string.hasPrefix(text) }) else { return false }
        let place = scroll.convert(found.bounds, from: found)
        return place.minY >= 40 && place.maxY <= scroll.bounds.height
    }
    /// Real time: the table goes to its place in the main queue, and `settle` blocks that in an async test.
    private func shown() async { try? await Task.sleep(for: .milliseconds(400)) }
    /// It comes there, however much this Mac has to do, and then nothing moves it away.
    private func staysInSight(_ what: String, file: StaticString = #filePath, line: UInt = #line) async {
        await screen.until(what, file: file, line: line) { self.inSight("The price of the yellow lamp") }
        await shown()
        XCTAssertTrue(inSight("The price of the yellow lamp"), what, file: file, line: line)
    }
    private func ask(_ question: String, in folder: MeetingFolder? = nil) async {
        search.text = question
        search.ask(in: folder)
        await screen.until("an answer to \(question)") { self.search.hits != nil || self.search.fault != nil }
        view.settle()
    }

    func testFromAQuestionToItsPlace() async throws {
        try await ready()
        XCTAssertFalse(labels().contains { $0.contains("small model") })
        // As a person: into the field, and Return.
        func fields(_ v: NSView) -> [NSTextField] { ((v as? NSTextField).map { [$0] } ?? []) + v.subviews.flatMap(fields) }
        let field = try XCTUnwrap(fields(view).first(where: \.isEditable))
        screen.app.window!.makeFirstResponder(field)
        let editor = try XCTUnwrap(screen.app.window!.firstResponder as? NSTextView)
        editor.insertText("price of the yellow lamp", replacementRange: NSRange(location: 0, length: 0))
        editor.insertNewline(nil)
        await screen.until("the results") { self.search.hits != nil }
        view.settle()
        let first = try XCTUnwrap(search.hits?.first)
        XCTAssertEqual(first.meeting, "review")
        XCTAssertTrue(first.segments.contains("r40"), "\(first.segments)")
        says("“price of the yellow lamp”")
        says("All meetings")
        eachControlHasAName("results")
        try view.picture("search-results")
        try small("search-results")

        let row = try XCTUnwrap(view.voices.first { $0.label.contains("yellow lamp goes up") }, "\(labels())")
        XCTAssertTrue(row.press())
        XCTAssertEqual(model.open, .meeting("review"))
        XCTAssertFalse(search.shows)
        XCTAssertEqual(model.page?.found?.id, "r40", "the text itself, and not the start of its piece")
        XCTAssertEqual(model.page?.turns.first { $0.id == "r40" }?.state, .found)
        await staysInSight("the page shows the place")
        try view.picture("search-found")
        let window = screen.app.window!
        window.setContentSize(NSSize(width: 760, height: 480))
        await staysInSight("also in a small window")
        try view.picture("search-found-small")
        // There is no list beside it, so the way back is in the bar.
        XCTAssertEqual(labels().filter { $0 == "Back to the results" }.count, 1)
        view.press("Back to the results")
        XCTAssertTrue(search.shows)
        model.open(first)
        await shown()
        window.setContentSize(NSSize(width: 1_080, height: 720))
        await staysInSight("the same place")
        window.setContentSize(NSSize(width: 1_080, height: 440)) // the head stays as high as it was
        await staysInSight("the same place")
        window.setContentSize(NSSize(width: 1_080, height: 720))
        await shown()
        // Who scrolls away stays away, also when the window gets another size.
        let scroll = try XCTUnwrap(transcript)
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: scroll)
        scroll.contentView.scroll(to: .zero)
        scroll.reflectScrolledClipView(scroll.contentView)
        window.setContentSize(NSSize(width: 900, height: 600))
        await shown()
        XCTAssertFalse(inSight("The price of the yellow lamp"))
        // The same place again, after the person went away from it.
        let number = try XCTUnwrap(model.page?.found?.number)
        view.press("Back to the results")
        XCTAssertTrue(search.shows)
        model.open(first)
        XCTAssertEqual(model.page?.found?.number, number + 1)
        await staysInSight("the same place")

        // A summary opens in its own tab.
        await ask("abacaxi")
        let summary = try XCTUnwrap(search.hits?.first { $0.place == .summary })
        model.open(summary)
        XCTAssertEqual([model.page?.id, model.page?.tab == .summary ? "summary" : "transcript"], ["class", "summary"])
        try view.picture("search-found-summary")
        // The cross ends the search.
        view.press("Clear search")
        XCTAssertNil(search.asked)
        XCTAssertFalse(labels().contains("Back to the results"))
        XCTAssertEqual(model.open, .meeting("class"), "what was open stays")
    }

    func testASearchInAFolder() async throws {
        try await ready()
        model.show(folder: "work")
        XCTAssertTrue(view.voices.contains { $0.label == "Search in Work" }, "\(labels())")
        await ask("budget for the office", in: model.folder("work"))
        XCTAssertEqual(Set(search.hits?.map(\.meeting) ?? []), ["review"], "only inside")
        says("Work")
        try view.picture("search-in-folder")
        view.press("Close search")
        XCTAssertFalse(search.shows)
        XCTAssertEqual(model.open, .folder("work"))
    }

    func testWhatTheSearchSaysWhenItCannotWork() async throws {
        try fill()
        search.look()
        view.settle()
        says("The search needs a small model on this Mac.")
        XCTAssertEqual(view.voices.first { $0.label == "Search all meetings" }?.enabled, false)
        try view.picture("search-off")
        search.text = "lamp"
        search.ask(in: nil)
        XCTAssertNil(search.asked)
        view.press("Open Models")
        XCTAssertEqual(screen.model.page, .models)
        screen.model.page = .meetings

        search.text = ""
        try core.downloadModel(provider: "local-mlx-embed", id: XCTUnwrap(core.searchModels().first).id)
        await screen.until("the model") { self.core.searchModels().first?.state == .ready }
        try await core.useSearchModel(id: core.searchModels().first?.id)
        try mode("short")
        try screen.sql("UPDATE meeting_index_state SET source_hash = 'old'; UPDATE meetings SET title = 'Another plan' WHERE id = 'plan'")
        search.look()
        await ask("lamp")
        says("The model of the search did not answer. Try it again.")
        try view.picture("search-fault")
        try mode("")
        search.text = "something else"
        view.press("Try again")
        XCTAssertEqual(search.asked?.question, "lamp", "the question that did not work")
        await screen.until("an answer") { self.search.hits != nil }
        XCTAssertNil(search.fault)
        XCTAssertEqual(search.text, "something else")
    }

    /// While the index grows, the page says how far it is, and a search finds what is there.
    func testAnIndexThatGrows() async throws {
        try await ready()
        try mode("short")
        for i in 0 ..< 4 { try screen.sql("INSERT INTO meetings (id, title, status, started_at, created_at) VALUES ('new\(i)', 'New talk \(i)', 'transcribed', 9, 9)") }
        model.load()
        search.look()
        view.settle()
        says("Openstyle prepares your meetings: 3 of 7.")
        XCTAssertNotNil(search.watch)
        try view.picture("search-grows")
        await ask("zzz")
        XCTAssertNotNil(search.fault ?? search.hits?.description)
        // All of them failed: that is no progress, and nobody looks each second any more.
        await screen.until("the end") { self.search.status?.failed == 4 }
        view.settle()
        says("The search cannot find 4 meetings now.")
        XCTAssertFalse(labels().contains { $0.contains("prepares your meetings") })
        XCTAssertNil(search.watch)
        try view.picture("search-some-failed")
    }

    private func hit(_ place: SearchPlace, _ segments: [String] = []) -> SearchHit { SearchHit(id: 1, meeting: "review", title: nil, startedAt: 1, folder: nil, place: place, segments: segments, text: "", score: 1) }

    /// The sound and the search each mark a turn. Two marks at once would say nothing.
    func testOnlyOneMark() async throws {
        try fill()
        model.show(meeting: "review")
        let page = try XCTUnwrap(model.page)
        await screen.until("the sound") { page.length != nil }
        func marks() -> [String] { page.turns.filter { $0.state != .normal }.map { "\($0.id) \($0.state)" } }
        page.show(hit(.transcript(startMs: 0, endMs: 1), ["r39", "r40"]), for: ["lamp"])
        XCTAssertEqual(marks(), ["r40 found"])
        page.play("r2")
        XCTAssertEqual(marks(), ["r2 playing"])
        page.quiet()
        XCTAssertEqual(marks(), ["r40 found"], "it comes back when the sound stops")
        page.show(hit(.title), for: ["lamp"])
        XCTAssertEqual(marks(), [])
        XCTAssertNil(page.found)
        // As the marks in the results: without accents, and only the start of a word.
        page.show(hit(.transcript(startMs: 0, endMs: 1), ["r39", "r40", "r41"]), for: ["preco"])
        XCTAssertEqual(marks(), ["r41 found"])
        XCTAssertFalse("The party".hasWord("art"))
        XCTAssertTrue("party, Árt".hasWord("art"))
    }

    /// The player goes out of sight with the meeting, so its sound stops.
    func testTheResultsAreQuiet() async throws {
        try await ready()
        await ask("lamp")
        model.open(try XCTUnwrap(search.hits?.first { $0.meeting == "review" }))
        let page = try XCTUnwrap(model.page)
        await screen.until("the sound") { page.length != nil }
        for (name, show) in [("back", { self.search.comeBack() }), ("another search", { self.search.ask(in: nil) })] {
            page.play("r2")
            XCTAssertTrue(page.plays, name)
            show()
            XCTAssertTrue(search.shows, name)
            XCTAssertFalse(page.plays, name)
            XCTAssertEqual(screen.mac.players.last?.calls.last, "pause", name)
            search.leave()
        }
    }

    func testWhileItSearchesAndWhatItFinds() async throws {
        try await ready()
        try mode("slow")
        search.text = "the yellow lamp"
        search.ask(in: nil)
        view.settle()
        says("Searching")
        try view.picture("search-runs")
        await screen.until("the results") { self.search.hits != nil }
        try mode("")
        await ask("the yellow lamp", in: model.folder("empty"))
        says("Nothing found")
        says("No text of these meetings is near to your question.")
        try view.picture("search-nothing")
        // More than it shows.
        for i in 0 ..< 15 { try screen.sql("INSERT INTO meetings (id, title, status, started_at, created_at) VALUES ('lamp\(i)', 'Lamp \(i)', 'transcribed', 9, 9)") }
        await screen.until("the index", .seconds(20)) { (try? self.core.searchStatus().ready) == 18 }
        await ask("lamp")
        XCTAssertEqual(search.hits?.count, MeetingSearch.most)
        says("First 20 places")
        try view.picture("search-many")
    }

    /// In Models: one click, and after the download the model is in use.
    func testTheModelOfTheSearch() async throws {
        try await hub("slow")
        screen.model.page = .models
        view.settle()
        says("Search in your meetings")
        eachControlHasAName("models")
        try view.picture("models-search")
        view.press("Download the search model")
        await screen.until("on its way") { if case .downloading = self.models.finder?.state { true } else { false } }
        view.settle()
        try view.picture("models-search-downloads")
        view.press("Cancel the download of the search model")
        XCTAssertEqual(models.finder?.state, .notDownloaded)
        try await hub("gone")
        view.press("Download the search model")
        await screen.until("the fault") { if case .failed = self.models.finder?.state { true } else { false } }
        view.settle()
        says("This model is not there any more. Update Openstyle.")
        try view.picture("models-search-failed")
        try await hub("ok")
        view.press("Download the search model again")
        await screen.until("in use") { self.models.finder?.chosen == true }
        view.settle()
        try view.picture("models-search-in-use")
        try small("models-search-in-use")
        view.press("Turn off the search model")
        await screen.until("off") { self.models.finder?.chosen == false && !self.models.startsFinder }
        view.press("Use the search model")
        await screen.until("in use") { self.models.finder?.chosen == true }
        XCTAssertNil(models.fault)
    }
}
