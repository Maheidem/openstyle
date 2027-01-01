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
        let all = events.enumerated().map { i, event in
            ["id": "event-\(i)", "title": event.0, "start": iso(event.1, 0), "end": iso(event.1, 30), "isAllDay": false, "meetingUrl": "https://meet.google.com/abc-defg-hij", "meetingPlatform": "meet",
             "attendees": event.2.map { ["name": $0, "email": "\($0.lowercased().prefix(3))@example.com", "isOrganizer": false] as [String: Any] }] as [String: Any]
        }
        try put("calendar", JSONSerialization.data(withJSONObject: ["status": status, "events": all]))
    }
    /// A file with one second of silence, from that day.
    private func file(_ name: String) throws -> URL {
        func bytes<T: FixedWidthInteger>(_ n: T) -> Data { withUnsafeBytes(of: n.littleEndian) { Data($0) } }
        let size: UInt32 = 32_000
        var wav = Data("RIFF".utf8) + bytes(size + 36) + Data("WAVEfmt ".utf8) + bytes(UInt32(16)) + bytes(UInt16(1)) + bytes(UInt16(1))
        wav += bytes(UInt32(16_000)) + bytes(UInt32(32_000)) + bytes(UInt16(2)) + bytes(UInt16(16)) + Data("data".utf8) + bytes(size) + Data(count: Int(size))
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
        says("Like the file name")
        eachControlHasAName("event")
        try view.picture("import-event")
        try small("import-event")
        try calendar("fullAccess", [])
        view.press("Next day")
        await screen.until("the next day") { self.model.picker?.events?.isEmpty == true }
        says("No events on this day.")
        try view.picture("import-event-none")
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
        for bad in ["file:///Applications/Notes.app", "ssh://server", "openstyle://x", "", nil] { XCTAssertNil(link(bad), bad ?? "nil") }
    }

    func testTitlesThatAreLikeTheFile() {
        for (title, file, like) in [("Weekly Plan", "weekly_plan (1)", true), ("Weekly plan with Ana", "2026-03-03 weekly plan with ana final", true), ("Reunião de produto", "reunia\u{303}o-de-produto", true), ("IT", "Kitchen", false), ("Lunch", "Weekly plan", false), ("", "Weekly plan", false), ("!!", "??", false)] {
            XCTAssertEqual(EventPicker.similar(title, file), like, "\(title) / \(file)")
        }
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
