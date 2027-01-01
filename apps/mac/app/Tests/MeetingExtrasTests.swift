import AppKit
import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// Import, the calendar and the settings of the meetings, as a person uses them. The calendar and ffmpeg are false programs. All names are fictional.
@MainActor final class MeetingExtrasTests: XCTestCase {
    private var screen: Screen!, tools: URL!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var model: MeetingsModel { screen.model.meetings }
    private var settings: SettingsModel { screen.model.settings }
    /// 3 March 2026 at noon, here.
    private let day = Calendar.current.date(from: DateComponents(year: 2026, month: 3, day: 3, hour: 12))!

    override func setUp() async throws {
        tools = FileManager.default.temporaryDirectory.appending(path: "openstyle-tools-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tools, withIntermediateDirectories: true)
        let fake = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "fake-providers", withExtension: nil))
        for name in ["macos-calendar", "ffmpeg"] { try FileManager.default.createSymbolicLink(at: tools.appending(path: name), withDestinationURL: fake) }
        screen = try Screen(Programs(helpers: tools.path, ffmpeg: tools.appending(path: "ffmpeg").path))
        try screen.use(.voice, "speech")
        screen.model.page = .meetings
    }
    override func tearDown() async throws {
        screen.close()
        try? FileManager.default.removeItem(at: tools)
    }

    private func put(_ name: String, _ data: Data) throws { try data.write(to: tools.appending(path: name)) }
    /// What the calendar says. `events`: the title, the hour and the guests.
    private func calendar(_ status: String, _ events: [(String, Int, [String])] = [], on day: Date? = nil) throws {
        let iso = { (hour: Int, minute: Int) in Calendar.current.date(bySettingHour: hour, minute: minute, second: 0, of: day ?? self.day)!.formatted(.iso8601) }
        var all: [[String: Any]] = []
        for (i, event) in events.enumerated() {
            var guests: [[String: Any]] = []
            for name in event.2 { guests.append(["name": name, "email": "guest@example.com", "isOrganizer": false]) }
            var one: [String: Any] = ["id": "event-\(i)", "title": event.0, "isAllDay": false, "attendees": guests]
            one["start"] = iso(event.1, 0)
            one["end"] = iso(event.1, 30)
            one["meetingUrl"] = "https://meet.google.com/abc-defg-hij"
            one["meetingPlatform"] = "meet"
            all.append(one)
        }
        try put("calendar", JSONSerialization.data(withJSONObject: ["status": status, "events": all]))
    }
    /// A file with one second of silence, from that day.
    private func file(_ name: String) throws -> URL {
        func bytes<T: FixedWidthInteger>(_ n: T) -> Data { withUnsafeBytes(of: n.littleEndian) { Data($0) } }
        let size: UInt32 = 32_000
        var wav = Data()
        let parts: [Data] = [Data("RIFF".utf8), bytes(size + 36), Data("WAVEfmt ".utf8), bytes(UInt32(16)), bytes(UInt16(1)), bytes(UInt16(1)), bytes(UInt32(16_000)), bytes(UInt32(32_000)), bytes(UInt16(2)), bytes(UInt16(16)), Data("data".utf8), bytes(size), Data(count: Int(size))]
        for part in parts { wav.append(part) }
        try put("sound", wav) // what ffmpeg gives
        let url = tools.appending(path: name)
        // A plain WAV is copied, and all others go through ffmpeg.
        try (url.pathExtension.lowercased() == "wav" ? wav : Data("compressed".utf8)).write(to: url)
        try FileManager.default.setAttributes([.modificationDate: day], ofItemAtPath: url.path)
        return url
    }
    private func meeting(_ extra: String = "") throws {
        try screen.sql("INSERT INTO meetings (id, title, title_source, status, started_at, duration_ms, created_at) VALUES ('review', 'Product review', 'user', 'recorded', \(day.ms), 1800000, \(day.ms));" + extra)
        model.load()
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
    private var folders: [String] { ((try? FileManager.default.contentsOfDirectory(atPath: screen.dir.appending(path: "meetings").path)) ?? []).filter { !$0.hasPrefix(".") } }

    // MARK: import

    func testAnImport() async throws {
        says("Start a recording, or drop a sound or video file here")
        eachControlHasAName("import")
        try view.picture("import-empty")
        XCTAssertEqual(labels().filter { $0 == "Import a file…" }.count, 1)
        try small("import-empty")
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        XCTAssertEqual(labels().filter { $0 == "Import a file…" }.count, 1, "also with one column")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 720))
        view.settle()
        view.press("Import a file…") // and the person chooses none
        await screen.until("asked") { self.screen.mac.done.contains("choose") }
        XCTAssertNil(model.imports.file)

        screen.mac.file = try file("Weekly plan.wav")
        view.press("Import a file…")
        await screen.until("the meeting") { self.model.total == 1 && self.model.imports.file == nil }
        let new = try XCTUnwrap(model.meeting)
        XCTAssertEqual(new.startedAt, day.ms, "the time of the file")
        XCTAssertEqual(new.durationMs, 1_000)
        says("Weekly plan")
        await screen.until("the transcript") { self.model.load(); return self.model.meeting?.state == .transcribed }
        XCTAssertTrue(FileManager.default.fileExists(atPath: screen.mac.file!.path), "the file of the person stays")
        try view.picture("import-done")
    }

    func testAnImportIntoAFolder() async throws {
        let id = try core.addMeetingFolder(name: "Work", description: nil, color: nil, parent: nil)
        model.load()
        model.show(folder: id)
        model.imports.take(try file("Weekly plan.WAV"), in: model.target)
        await screen.until("the meeting") { self.model.meeting != nil }
        XCTAssertEqual(model.meeting?.folder, id)
    }

    /// A cancel leaves nothing, and the next file works.
    func testACancelledImport() async throws {
        try meeting()
        try put("ffmpeg.mode", Data("wait".utf8))
        let long = try file("A long talk with the whole team.m4a")
        model.imports.take(long, in: nil)
        await screen.until("at work") { FileManager.default.fileExists(atPath: self.tools.appending(path: "ffmpeg.calls").path) }
        says("Importing A long talk with the whole team.m4a")
        model.imports.take(try file("second.wav"), in: nil)
        XCTAssertEqual(model.imports.file, long.lastPathComponent, "one at a time")
        try view.picture("import-runs")
        try small("import-runs")
        view.press("Cancel")
        await screen.until("the end") { self.model.imports.file == nil }
        XCTAssertEqual(model.total, 1)
        XCTAssertNil(model.imports.fault, "a cancel is no fault")
        XCTAssertEqual(folders, [], "nothing stays of it")
        model.imports.take(try file("second.wav"), in: nil)
        await screen.until("the next one") { self.model.total == 2 }
    }

    /// The cancel comes before the core begins with the file.
    func testACancelAtOnce() async throws {
        try meeting()
        for calendar in ["false", "true"] {
            try core.setSetting(key: "calendar_enabled", value: calendar)
            try self.calendar("fullAccess")
            model.imports.take(try file("second.wav"), in: nil)
            model.imports.cancel()
            await screen.until("the end") { self.model.imports.file == nil }
            try await Task.sleep(for: .milliseconds(200))
            XCTAssertEqual([model.total, folders.count], [1, 0])
            XCTAssertNil(model.picker)
            XCTAssertNil(model.imports.fault)
        }
    }

    /// The import can take minutes. What the person does in the meantime stays, and the transcription starts all the same.
    func testTheEndOfAnImportDisturbsNobody() async throws {
        try meeting()
        let work = try core.addMeetingFolder(name: "Work", description: nil, color: nil, parent: nil)
        model.load()
        let folder = try XCTUnwrap(model.folder(work))
        let others: [(String, () -> Void, () -> Bool)] = [
            ("another meeting", { self.model.show(meeting: "review") }, { self.model.open == .meeting("review") }),
            ("another page", { self.screen.model.page = .tone }, { self.screen.model.page == .tone && self.model.open == .nothing }),
            ("a form", { self.model.describes = folder }, { self.model.describes == folder && self.model.open == .nothing }),
            ("a name", { self.model.naming = .new(parent: nil) }, { self.model.naming == .new(parent: nil) && self.model.open == .nothing }),
            ("a question", { self.model.folderToDelete = folder }, { self.model.folderToDelete == folder && self.model.open == .nothing }),
        ]
        for (i, (name, act, stays)) in others.enumerated() {
            model.back()
            screen.model.page = .meetings
            model.imports.take(try file("\(name).wav"), in: nil)
            act()
            await screen.until("the import: \(name)") { self.model.imports.file == nil }
            XCTAssertEqual(model.total, i + 2)
            XCTAssertTrue(stays(), name)
            await screen.until("its transcript: \(name)") { self.model.load(); return self.model.own(nil).first { $0.title == name }?.state == .transcribed }
            (model.describes, model.naming, model.folderToDelete) = (nil, nil, nil)
        }
        // An editor, a form and the calls in the page of a meeting that was open all the time.
        screen.model.page = .meetings
        try core.setSetting(key: "advanced_mode", value: "true")
        let editors: [(String, (MeetingPageModel) -> Void, (MeetingPageModel) -> Bool)] = [
            ("the tags", { $0.openTags() }, { $0.editsTags }), ("the context", { $0.form = .context }, { $0.form == .context }), ("the calls", { $0.inspect(.runs) }, { $0.inspector != nil }),
        ]
        for (name, act, stays) in editors {
            model.back()
            model.show(meeting: "review")
            let page = try XCTUnwrap(model.page)
            model.imports.take(try file("\(name).wav"), in: nil)
            act(page)
            await screen.until("the import: \(name)") { self.model.imports.file == nil }
            XCTAssertTrue(model.page === page && stays(page), name)
        }
        // Nothing is open any more: the new meeting comes.
        model.page?.closeInspector()
        model.imports.take(try file("last.wav"), in: nil)
        await screen.until("the last one") { self.model.meeting?.title == "last" }
    }

    /// In one column the list is not there, so what is open tells about the import.
    func testAnImportInASmallWindow() async throws {
        try meeting("INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('work', 'Work', 1, 1);")
        let window = screen.app.window!
        for (name, open) in [("folder", { self.model.show(folder: "work") }), ("meeting", { self.model.show(meeting: "review") })] {
            window.setContentSize(NSSize(width: 760, height: 480))
            try put("ffmpeg.mode", Data("wait".utf8))
            open()
            model.imports.take(try file("A long talk with the whole team.m4a"), in: nil)
            view.settle()
            says("Importing A long talk with the whole team.m4a")
            try view.picture("import-runs-in-\(name)-small")
            view.press("Cancel")
            await screen.until("the end") { self.model.imports.file == nil }
            try put("ffmpeg.mode", Data("fail".utf8))
            model.imports.take(try file("broken.mp3"), in: nil)
            await screen.until("the end") { self.model.imports.file == nil }
            says("This file has no sound that Openstyle can read.")
            try view.picture("import-failed-in-\(name)-small")
        }
    }

    /// Two columns, an empty folder and no meeting at all: the button must be in the list.
    func testTheImportButtonNextToAnEmptyFolder() throws {
        let id = try core.addMeetingFolder(name: "Work", description: nil, color: nil, parent: nil)
        model.load()
        XCTAssertEqual(labels().filter { $0 == "Import a file…" }.count, 1)
        model.show(folder: id)
        XCTAssertEqual(labels().filter { $0 == "Import a file…" }.count, 1)
        try view.picture("import-empty-folder")
    }

    func testAFileThatDoesNotWork() async throws {
        try meeting()
        model.imports.take(try file("Notes.txt"), in: nil)
        says("Openstyle cannot import this kind of file. It takes wav, mp3")
        try view.picture("import-refused")
        try put("ffmpeg.mode", Data("fail".utf8))
        model.imports.take(try file("broken.mp3"), in: nil)
        await screen.until("the end") { self.model.imports.file == nil }
        says("This file has no sound that Openstyle can read.")
        XCTAssertEqual(model.total, 1)
        XCTAssertEqual(folders, [])
    }

    // MARK: the calendar

    func testTheEventOfAnImport() async throws {
        try core.setSetting(key: "calendar_enabled", value: "true")
        try calendar("fullAccess", [("Lunch", 9, []), ("Weekly Plan", 11, ["Ana Souza", "Søren"])])
        let url = try file("weekly_plan (1).wav")
        model.imports.take(url, in: nil)
        await screen.until("the question") { self.model.picker?.events != nil }
        let picker = try XCTUnwrap(model.picker)
        XCTAssertEqual(picker.events?.map(\.event.title), ["Weekly Plan", "Lunch"], "the one like the file is first")
        XCTAssertEqual(picker.events?.map(\.matches), [true, false])
        XCTAssertNil(picker.chosen, "the person chooses")
        says("Which meeting is this?")
        says("Matches the file name")
        eachControlHasAName("event")
        try view.picture("import-event")
        try small("import-event")
        try calendar("fullAccess", [])
        view.press("Next day")
        await screen.until("the next day") { self.model.picker?.events?.isEmpty == true }
        says("No events on this day.")
        try view.picture("import-event-none")
        // A calendar that cannot be read is another thing than a day without events.
        try put("calendar", Data("broken".utf8))
        view.press("Next day")
        await screen.until("the fault") { self.model.picker?.fault != nil }
        view.settle()
        says("Openstyle could not read the calendar. Try it again.")
        XCTAssertFalse(labels().contains { $0.contains("No events on this day.") })
        try view.picture("import-event-fault")
        try calendar("denied")
        view.press("Try again")
        await screen.until("the other fault") { self.model.picker?.fault?.contains("macOS does not let Openstyle read your calendar.") == true }
        try calendar("fullAccess", [])
        view.settle()
        view.press("Try again")
        await screen.until("no fault") { self.model.picker?.events?.isEmpty == true && self.model.picker?.fault == nil }
        view.press("Previous day")
        try calendar("fullAccess", [("Weekly Plan", 11, ["Ana Souza", "Søren"])])
        view.press("Previous day")
        await screen.until("the day") { self.model.picker?.events?.count == 1 }
        picker.chosen = picker.events?.first?.id
        view.press("Import and link")
        await screen.until("the meeting") { self.model.meeting != nil }
        let new = try XCTUnwrap(model.meeting)
        XCTAssertEqual([new.title, new.event?.title], ["Weekly Plan", "Weekly Plan"])
        XCTAssertEqual(new.startedAt, new.event?.start, "the time of the event, and not of the file")
        XCTAssertNil(model.picker)

        model.imports.take(url, in: nil)
        await screen.until("the question") { self.model.picker?.events != nil }
        view.settle()
        view.press("Cancel")
        XCTAssertNil(model.imports.file)
        XCTAssertEqual(model.total, 1, "a cancel imports nothing")
        model.imports.take(url, in: nil)
        await screen.until("the question") { self.model.picker?.events != nil }
        view.settle()
        view.press("Without an event")
        await screen.until("the meeting") { self.model.total == 2 }
        XCTAssertNil(model.meeting?.event)
        XCTAssertEqual(model.meeting?.startedAt, day.ms)
    }

    /// macOS says no, or the person turned it off: the import asks nothing.
    func testAnImportWithoutTheCalendar() async throws {
        try calendar("denied")
        try core.setSetting(key: "calendar_enabled", value: "true")
        model.imports.take(try file("one.wav"), in: nil)
        await screen.until("the meeting") { self.model.total == 1 }
        XCTAssertNil(model.picker)
    }

    func testTheEventOfAMeeting() async throws {
        try meeting()
        model.show(meeting: "review")
        XCTAssertFalse(labels().contains("Link calendar event"), "the calendar is off")
        try core.setSetting(key: "calendar_enabled", value: "true")
        try calendar("fullAccess", [("Product review with the design and the research team", 12, ["Ana Souza", "Søren", "Bartholomew Featherstonehaugh-Cholmondeley"]), ("Lunch", 13, [])])
        model.load()
        try view.picture("event-none")
        view.press("Link calendar event")
        await screen.until("the events") { self.model.picker?.events?.count == 2 }
        XCTAssertEqual(model.picker.map { Calendar.current.isDate($0.day, inSameDayAs: day) }, true, "the day of the meeting, and not today")
        says("Link a calendar event")
        XCTAssertFalse(labels().contains("Without an event"))
        XCTAssertEqual(view.voices.first { $0.label == "Link" }?.enabled, false, "first the person chooses one")
        model.picker?.chosen = model.picker?.events?.first?.id
        try view.picture("event-choice")
        try small("event-choice")
        view.press("Link")
        XCTAssertEqual(try core.meeting(id: "review").event?.guests.count, 3)
        XCTAssertEqual(model.meeting?.title, "Product review", "a typed title stays")
        XCTAssertNil(model.picker)
        XCTAssertTrue(model.page!.suggestions(for: "1", "").contains("Ana Souza"), "the guests are names for the speakers")
        try view.picture("event-linked")
        try small("event-linked")

        let button = "Calendar event: Product review with the design and the research team"
        view.press(button)
        await screen.until("the popover") { self.popover != nil }
        let panel = try XCTUnwrap(popover)
        let texts = panel.voices.flatMap { [$0.label, $0.value] }
        XCTAssertTrue(texts.contains { $0.contains("Ana Souza, Søren") }, "\(texts)")
        XCTAssertFalse(texts.contains { $0.contains("@") }, "no address of a person with a name")
        try panel.picture("event-details")
        panel.press("Open the video call")
        XCTAssertEqual(screen.mac.done.last, "open abc-defg-hij")
        view.press(button)
        await screen.until("the popover") { self.popover != nil }
        popover?.press("Unlink")
        XCTAssertNil(try core.meeting(id: "review").event)
        says("Link calendar event")
    }
    private var popover: NSView? { NSApp.windows.first { $0.isVisible && $0 !== screen.app.window && $0.contentView?.voices.contains { $0.label == "Unlink" } == true }?.contentView }

    /// The address comes from the calendar, where others can write.
    func testOnlyAPageOfTheWebOpens() {
        func link(_ url: String?) -> URL? { MeetingEvent(id: "a", title: "", start: 0, end: 0, url: url, guests: []).link }
        XCTAssertNotNil(link("https://meet.google.com/abc"))
        XCTAssertNotNil(link("HTTPS://meet.google.com/abc"), "the same in capitals")
        XCTAssertNotNil(link("http://localhost:8080/x"))
        for bad in ["file:///Applications/Notes.app", "ssh://server", "openstyle://x", "javascript:alert(1)", "data:text/html,x", "https://", "https:///path", "https:meet.google.com", "https://meet google.com/a", "https://meet.google.com/a b", " https://meet.google.com", "https://[::1", "meet.google.com", "//meet.google.com", "", nil] { XCTAssertNil(link(bad), bad ?? "nil") }
    }

    func testTitlesThatAreLikeTheFile() {
        for (title, file, like) in [("Weekly Plan", "weekly_plan (1)", true), ("Weekly plan with Ana", "2026-03-03 weekly plan with ana final", true), ("Reunião de produto", "reunia\u{303}o-de-produto", true), ("IT", "Kitchen", false), ("Lunch", "Weekly plan", false), ("", "Weekly plan", false), ("!!", "??", false)] {
            XCTAssertEqual(EventPicker.similar(title, file), like, "\(title) / \(file)")
        }
    }

    // MARK: the calls of the models

    // Each in small steps and with its types: the compiler of the CI needs too long for one large expression.
    private func quoted(_ text: String?) -> String { text.map { "'" + $0 + "'" } ?? "NULL" }
    private func insert(_ table: String, _ values: [(String, String)]) -> String {
        let names: String = values.map(\.0).joined(separator: ", "), all: String = values.map(\.1).joined(separator: ", ")
        return "INSERT INTO \(table) (\(names)) VALUES (\(all));\n"
    }
    private func segment(_ id: Int, _ label: String, _ text: String, _ better: String?) -> String {
        let start = String(id * 5_000), end = String(id * 5_000 + 4_000)
        return insert("meeting_segments", [("id", quoted("s\(id)")), ("meeting_id", "'review'"), ("source", "'system'"), ("idx", String(id)), ("start_ms", start), ("end_ms", end), ("text", quoted(text)), ("status", "'ok'"), ("speaker_label", quoted(label)), ("enhanced_text", quoted(better))])
    }
    private func run(_ id: String, _ kind: String, _ state: String, at: Int, fault: String?) -> String {
        insert("llm_runs", [("id", quoted(id)), ("scope", "'meeting'"), ("scope_id", "'review'"), ("meeting_id", "'review'"), ("kind", quoted(kind)), ("started_by", "'user'"), ("status", quoted(state)), ("graph_version", "1"), ("resume_count", "0"), ("lost_records", fault == nil ? "0" : "1"), ("error_kind", quoted(fault)), ("started_at", String(at)), ("updated_at", String(at)), ("finished_at", String(at + 65_000))])
    }
    private func step(_ run: String, _ key: String, _ node: String, seq: Int, _ state: String, tries: Int, fault: String?, why: String?) -> String {
        insert("llm_run_steps", [("run_id", quoted(run)), ("step_key", quoted(key)), ("node", quoted(node)), ("seq", String(seq)), ("status", quoted(state)), ("attempts", String(tries)), ("error_kind", quoted(fault)), ("error_detail", quoted(why)), ("started_at", "1"), ("finished_at", "2")])
    }
    private static let parameters = #"{"topLevel":{"temperature":0.2,"max_tokens":2048},"extraBody":{"chat_template_kwargs":{"enable_thinking":false}},"dropped":[{"name":"top_k","value":40,"reason":"sdk_unsupported"}],"source":{"mode":"auto"},"structuredMode":"json_schema","capturedFrom":"wire","warnings":[]}"#
    private static let messages = #"[{"role":"system","content":"Correct the words. Change nothing else."},{"role":"user","content":"[s0] We send the offer on Fryday."}]"#
    private func call(_ id: Int, _ run: String, _ step: String, _ node: String, attempt: Int, raw: String?, fault: String?) -> String {
        var all: [(String, String)] = [("id", String(id)), ("run_id", quoted(run)), ("scope", "'meeting'"), ("scope_id", "'review'"), ("step_key", quoted(step)), ("node", quoted(node)), ("attempt", String(attempt))]
        all += [("provider", "'mlx'"), ("requested_model", "'gemma-4-e2b'"), ("served_model", id == 2 ? "'gemma-4-e4b'" : "'gemma-4-e2b'")]
        all += [("messages_json", quoted(Self.messages)), ("schema_name", "'corrections'"), ("schema_version", "2"), ("schema_json", quoted(#"{"type":"object"}"#)), ("params_json", quoted(Self.parameters))]
        all += [("raw_text", quoted(raw)), ("parsed_json", quoted(fault == nil ? raw : nil)), ("finish_unified", "'stop'"), ("finish_raw", "'stop'")]
        all += [("input_tokens", "1234"), ("output_tokens", "56"), ("reasoning_tokens", "0"), ("queued_ms", "12"), ("latency_ms", "2500")]
        all += [("error_kind", quoted(fault)), ("error_detail", quoted(fault == nil ? nil : "The answer ends too early.")), ("started_at", String(id * 1_000)), ("finished_at", String(id * 1_000 + 2_500))]
        return insert("llm_calls", all)
    }
    private func link(_ call: Int, _ target: String, _ id: String, applied: Bool, reason: String? = nil, text: String? = nil, verdict: String? = nil) -> String {
        var all: [(String, String)] = [("call_id", String(call)), ("scope", "'meeting'"), ("scope_id", "'review'"), ("target_type", quoted(target)), ("target_id", quoted(id)), ("seq", applied ? "0" : "1")]
        all += [("outcome", applied ? "'applied'" : "'dropped'"), ("reason", quoted(reason)), ("applied_text", quoted(text)), ("verdict_json", quoted(verdict)), ("created_at", "5")]
        return insert("llm_call_links", all)
    }

    /// Two runs: one that went well after a second try, and one that failed.
    private func calls() throws {
        let good = "We send the offer on Friday.", answer = #"{"items":[{"id":"s0","text":"We send the offer on Friday."}]}"#
        var all = "UPDATE meetings SET status = 'summarized', enhanced_at = 5;\n"
        all += segment(0, "1", "We send the offer on Fryday.", good)
        all += segment(1, "2", "Hi, this is Søren.", nil)
        all += "INSERT INTO meeting_speakers (meeting_id, speaker_label, suggested_name, updated_at) VALUES ('review', '2', 'Søren', 5);\n"
        all += run("good", "enhance", "succeeded", at: 1_772_000_000_000, fault: nil)
        all += run("bad", "summarize", "failed", at: 1_772_100_000_000, fault: "schema")
        all += step("good", "chunk:0", "correctChunk", seq: 0, "succeeded", tries: 2, fault: nil, why: nil)
        all += step("good", "speakers", "identifySpeakers", seq: 1, "succeeded", tries: 1, fault: nil, why: nil)
        all += step("good", "title", "suggestTitle", seq: 2, "skipped", tries: 0, fault: "skipped", why: "title_kept")
        all += step("bad", "actionItems", "summarize", seq: 0, "failed", tries: 3, fault: "schema", why: "The answer ends too early.")
        all += call(1, "good", "chunk:0", "correctChunk", attempt: 1, raw: "{broken", fault: "schema")
        all += call(2, "good", "chunk:0", "correctChunk", attempt: 2, raw: answer, fault: nil)
        all += call(3, "good", "speakers", "identifySpeakers", attempt: 1, raw: #"{"names":[]}"#, fault: nil)
        all += call(4, "bad", "actionItems", "summarize", attempt: 1, raw: nil, fault: "schema")
        all += link(2, "segment", "s0", applied: true, text: good)
        all += link(2, "segment", "s1", applied: false, reason: "format_only")
        all += link(3, "speaker", "2", applied: true, text: "Søren", verdict: #"{"proposedName":"Soren","finalName":"Søren","quote":"Hi, this is Søren.","evidenceType":"self_introduction","respelledFrom":"Soren","winnerCallId":null}"#)
        all += link(3, "speaker", "2", applied: false, reason: "conflict_lost", verdict: #"{"proposedName":"Ana","finalName":null,"quote":"Thanks, Ana.","evidenceType":null,"reason":"conflict_lost"}"#)
        try meeting(all)
        model.show(meeting: "review")
    }
    private var inspector: InspectorModel { model.page!.inspector! }

    func testTheCallsOfTheModels() async throws {
        try calls()
        XCTAssertFalse(model.page!.advanced)
        try core.setSetting(key: "advanced_mode", value: "true")
        model.load()
        XCTAssertTrue(model.page!.advanced)
        model.page!.inspect(.runs)
        says("Model calls")
        says("WHAT FAILED")
        says("Summarize: action items")
        says("The answer did not have the form that Openstyle asked for.")
        eachControlHasAName("runs")
        try view.picture("inspector-runs")
        try small("inspector-runs")

        inspector.go(.run("good"))
        says("Correct the transcript: part 1")
        says("The meeting has a title already.")
        says("2 tries")
        try view.picture("inspector-run")
        inspector.go(.step(run: "good", key: "chunk:0"))
        XCTAssertEqual(inspector.call?.id, 2, "the last try")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 2_200))
        says("It changed 1 text")
        XCTAssertFalse(labels().contains { $0.contains("sdk_") || $0.contains("This provider does not take it") || $0.contains("Correct the words.") }, "these parts are closed at first")
        try view.picture("inspector-call-first")
        for part in ["Not used", "Question", "Parameters"] {
            let row = try XCTUnwrap(view.voices.first { $0.role == .disclosureTriangle && $0.label.hasPrefix(part) }, part)
            XCTAssertFalse(row.expanded)
            XCTAssertTrue(row.press())
            view.settle()
        }
        for text in ["Another model answered: gemma-4-e4b.", "Correct the words. Change nothing else.", "We send the offer on Friday.", "Before: We send the offer on Fryday.", "Only the format is different.", "chat_template_kwargs.enable_thinking", "40 · This provider does not take it", "0.2", "false", "1,234", "2.5 s"] { says(text) }
        eachControlHasAName("call")
        try view.picture("inspector-call")
        view.press("Copy the answer")
        XCTAssertEqual(screen.mac.board.string(forType: .string), #"{"items":[{"id":"s0","text":"We send the offer on Friday."}]}"#)
        inspector.turn(to: 1)
        says("The answer ends too early.")
        says("Correct the words. Change nothing else.") // the parts that the person opened stay open
        try view.picture("inspector-call-failed")
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 720))
        try small("inspector-call")
        view.press("Back")
        XCTAssertEqual(inspector.place, .run("good"), "a try is no step of the way")
        inspector.go(.step(run: "good", key: "title"))
        says("The meeting has a title already.")
        XCTAssertNil(inspector.call)
        for _ in 0 ..< 2 { view.press("Back") }
        view.press("Back to the meeting")
        XCTAssertNil(model.page!.inspector)

        model.page!.inspect(.speaker("2"))
        for text in ["Names for", "Søren", "The speaker said their own name.", "The model wrote “Soren”.", "Another name has better evidence."] { says(text) }
        try view.picture("inspector-names")
        try small("inspector-names")
        model.page!.closeInspector()
        model.page!.inspect(.summary)
        says("No record")
        try view.picture("inspector-none")
        model.back()
        XCTAssertNil(model.page)
    }

    /// The person cancelled it: that is no fault, and nothing is red.
    func testACancelledRun() throws {
        try calls()
        var all = run("stopped", "summarize", "cancelled", at: 1_772_200_000_000, fault: "cancelled")
        all += step("stopped", "single", "summarize", seq: 0, "cancelled", tries: 1, fault: "cancelled", why: nil)
        all += step("stopped", "actionItems", "summarize", seq: 1, "cancelled", tries: 0, fault: "cancelled", why: nil)
        all += call(9, "stopped", "single", "summarize", attempt: 1, raw: nil, fault: "cancelled")
        all += link(9, "summary", "review", applied: false)
        try screen.sql(all)
        try core.setSetting(key: "advanced_mode", value: "true")
        model.load()
        model.page!.inspect(.runs)
        func calm(_ place: String) {
            let all = labels()
            XCTAssertTrue(all.contains { $0.lowercased().contains("cancelled") }, "\(place): \(all)")
            for bad in ["The cause is not known", "WHAT FAILED"] { XCTAssertFalse(all.contains { $0.contains(bad) }, "\(place): \(bad)") }
        }
        calm("runs")
        try view.picture("inspector-cancelled-runs")
        inspector.go(.run("stopped"))
        calm("run")
        XCTAssertFalse(labels().contains { $0.contains("Failed") }, "\(labels())")
        says("The run was cancelled.")
        try view.picture("inspector-cancelled")
        inspector.go(.step(run: "stopped", key: "actionItems"))
        says("The run was cancelled during this step.")
        inspector.go(.step(run: "stopped", key: "single"))
        says("The run was cancelled during this call.")
        XCTAssertFalse(labels().contains { $0.contains("Failed") })
        try view.picture("inspector-cancelled-call")
        inspector.go(.summary)
        XCTAssertFalse(labels().contains { $0.contains("Failed") }, "\(labels())")
        for (kind, text) in [(nil, "Done"), ("cancelled", "Cancelled"), ("schema", "Failed")] { XCTAssertEqual(LlmWords.end(kind).text, text) }
        XCTAssertEqual([LlmWords.end("cancelled").tone, LlmWords.end("schema").tone], [.neutral, .destructive])
    }

    /// A new call shows while the run works, and nothing stays after the page.
    func testTheCallsOfARunThatWorks() async throws {
        try screen.use(.llm, "silent")
        try meeting("INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status) VALUES ('s', 'review', 'mic', 0, 0, 4000, 'We send the offer on Friday.', 'ok'); UPDATE meetings SET status = 'transcribed';")
        model.show(meeting: "review")
        model.page!.inspect(.runs)
        says("No calls yet")
        try view.picture("inspector-empty")
        try core.summarizeMeeting(id: "review")
        model.load()
        await screen.until("its run") { self.inspector.runs.first?.state == "running" }
        // Nobody loads the page again: as long as the work goes on, the list looks each second.
        try screen.sql(run("later", "title", "running", at: 4_000_000_000_000, fault: nil))
        XCTAssertFalse(inspector.runs.contains { $0.id == "later" })
        await screen.until("the new one") { self.inspector.runs.contains { $0.id == "later" } }
        _ = core.cancelMeetingJob(id: "review")
        await screen.until("the end") { self.inspector.runs.contains { $0.state == "cancelled" } }
    }

    func testTheImportantCallOfAStep() {
        func call(_ id: Int64, _ step: String, _ fault: String? = nil) -> LlmCall {
            LlmCall(id: id, run: "r", step: step, node: "summarize", attempt: 1, again: nil, provider: nil, requested: nil, served: nil, finish: nil, finishRaw: nil, inputTokens: nil, outputTokens: nil, reasoningTokens: nil, cachedTokens: nil, queuedMs: nil, latencyMs: nil, errorKind: fault, error: nil, startedAt: id, finishedAt: id, links: [], text: nil)
        }
        XCTAssertNil(InspectorModel.important([]))
        XCTAssertEqual(InspectorModel.important([call(1, "a", "schema"), call(2, "a")])?.id, 2, "a later try went well")
        XCTAssertEqual(InspectorModel.important([call(1, "a/0"), call(2, "a/1", "length"), call(3, "a/1", "schema"), call(4, "a/2")])?.id, 3)
    }

    // MARK: the settings

    func testTheSettingsOfTheMeetings() async throws {
        func stored(_ key: String) -> String? { (try? core.setting(key: key)) ?? nil }
        screen.model.page = .settings
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 1_900))
        says("First choose an AI model in Models.")
        try screen.use(.llm, "chat")
        settings.load()
        eachControlHasAName("settings")
        try view.picture("settings-meetings")
        XCTAssertEqual([settings.soundDays, settings.longestHours], [30, 4], "as the core, without a setting")

        settings.owner = "  Ana Silva "
        settings.saveOwner()
        XCTAssertEqual([stored("owner_name"), settings.owner], ["Ana Silva", "Ana Silva"])
        settings.owner = " "
        settings.saveOwner()
        XCTAssertNil(stored("owner_name"))
        // Another switch does not take away what is in the field.
        settings.owner = "Ana Silva"
        view.press("Write titles")
        view.press("Write titles")
        XCTAssertEqual([settings.owner, stored("owner_name")], ["Ana Silva", nil])
        settings.saveOwner()
        XCTAssertEqual(stored("owner_name"), "Ana Silva")
        says("If you use an online model, its provider gets the name too.")
        for label in ["Find the speakers", "Enhance by itself", "Write titles", "Advanced mode"] { view.press(label) }
        XCTAssertEqual(["meeting_diarization_enabled", "meeting_enhance_auto_run", "meeting_auto_title", "advanced_mode"].map(stored), ["false", "true", "false", "true"])
        settings.set(longestHours: 8)
        XCTAssertEqual(stored("meeting_max_duration_hours"), "8")

        settings.set(soundDays: 0)
        XCTAssertEqual(stored("meeting_retention_days"), "never")
        settings.set(soundDays: 90)
        XCTAssertEqual(stored("meeting_retention_days"), "never", "a shorter time asks first")
        says("Delete the sound after 90 days?")
        try view.picture("settings-sound-question")
        view.press("Cancel")
        XCTAssertEqual(settings.soundDays, 0)
        settings.set(soundDays: 90)
        view.settle()
        view.press("Delete after 90 days")
        XCTAssertEqual(stored("meeting_retention_days"), "90")
        try core.setSetting(key: "meeting_retention_days", value: "45")
        settings.load()
        XCTAssertEqual(settings.soundTimes, [45, 30, 90, 0], "another number stays a choice")
    }

    func testTheCalendarIsOnlyOnWithAPermission() async throws {
        func on() -> String? { (try? core.setting(key: "calendar_enabled")) ?? nil }
        screen.model.page = .settings
        screen.app.window!.setContentSize(NSSize(width: 1_080, height: 1_900))
        XCTAssertFalse(FileManager.default.fileExists(atPath: tools.appending(path: "calendar.calls").path), "nobody asks the calendar before")
        try calendar("denied")
        view.press("Use my calendar")
        await screen.until("the answer") { self.settings.calendarFault != nil && !self.settings.asksCalendar }
        XCTAssertNotEqual(on(), "true")
        says("macOS does not let Openstyle read your calendar.")
        try view.picture("settings-calendar-refused")
        view.press("Open System Settings")
        XCTAssertEqual(screen.mac.done.last, "settings calendar")
        try calendar("fullAccess")
        view.press("Use my calendar")
        await screen.until("on") { on() == "true" }
        XCTAssertNil(settings.calendarFault)
        // The person takes it away in macOS.
        try calendar("denied")
        await settings.lookAtCalendar()
        XCTAssertNotNil(settings.calendarFault)
        await settings.set(usesCalendar: false)
        XCTAssertEqual(on(), "false")
        XCTAssertNil(settings.calendarFault)
    }
}
