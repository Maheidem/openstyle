import AppKit
@testable import OpenstyleDesignSystem
import SwiftUI
import XCTest
@testable import Openstyle

/// The page of the persons as a person uses it. The voices are made numbers, and the model is a false one. All names are fictional.
@MainActor final class PeopleTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var model: PeopleModel { screen.model.people }
    private let day = Calendar.current.date(from: DateComponents(year: 2026, month: 3, day: 3, hour: 12))!

    override func setUp() async throws {
        screen = try Screen()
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
    private func picture(_ name: String, height: CGFloat = 1_500) throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        window.setContentSize(NSSize(width: 1_080, height: height)); view.settle()
        try view.picture(name)
        window.setContentSize(NSSize(width: 760, height: 480)); view.settle()
        try view.picture(name + "-small")
        window.setContentSize(size); view.settle()
    }
    private func form(_ name: String) throws {
        let window = screen.app.window!, size = window.contentView!.frame.size
        for (end, small) in [("", NSSize(width: 1_080, height: 760)), ("-small", NSSize(width: 760, height: 480))] { window.setContentSize(small); view.settle(); try view.picture(name + end) }
        window.setContentSize(size); view.settle()
    }
    private func eachControlHasAName(_ place: String) {
        for control in view.voices where control.isControl { XCTAssertFalse(control.label.isEmpty, "\(place): \(control.role?.rawValue ?? "") without a name") }
    }
    /// Numbers near one of four directions, as SQL.
    private func voice(_ at: Int, _ other: Float = 0) -> String {
        var v = [Float](repeating: 0.05, count: 8)
        (v[at], v[(at + 1) % 8]) = (1, v[(at + 1) % 8] + other)
        let length = v.map { $0 * $0 }.reduce(0, +).squareRoot()
        return "X'" + v.map { $0 / length }.flatMap { withUnsafeBytes(of: $0.bitPattern.littleEndian, Array.init) }.map { String(format: "%02x", $0) }.joined() + "'"
    }

    /// Five meetings with a sound, four persons, one question, one voice without a name in two meetings, and two persons who sound alike.
    private func fill() async throws {
        var sql = "INSERT INTO meeting_folders (id, name, created_at, updated_at) VALUES ('work', 'Spring launch', 1, 1), ('art', 'Museum', 1, 1);"
        for (at, title) in ["Kickoff of the spring launch", "Weekly plan", "A call with Bartholomew Featherstonehaugh-Cholmondeley about the long list of samples", "Product review", "Talk about the exhibition"].enumerated() {
            let id = "m\(at)", folder = try screen.sound(id)
            sql += "INSERT INTO meetings (id, title, title_source, status, folder_id, audio_dir, started_at, duration_ms, created_at) VALUES ('\(id)', '\(title)', 'user', 'summarized', '\(at == 4 ? "art" : "work")', '\(folder)', \(day.ms + Int64(at) * 86_400_000), 3600000, 5);"
            for label in 1 ... 3 { sql += "INSERT INTO meeting_segments (id, meeting_id, source, idx, start_ms, end_ms, text, status, speaker_label) VALUES ('\(id)-\(label)', '\(id)', 'system', \(label), \(label * 100), \(label * 100 + 300 + at * 40), 'We send the offer on Friday, and the lamp comes in May.', 'ok', '\(label)');" }
        }
        let persons: [(String, String, String, Int, Int, String)] = [
            ("ana", "Ana Souza", "[\"ana@example.com\"]", 1, 840_000, voice(0)), ("soren", "Søren Lind", "[]", 0, 95_000, voice(2)),
            ("lind", "S. Lind", "[]", 0, 21_000, voice(2, 0.3)), ("bart", "Bartholomew Featherstonehaugh-Cholmondeley", "[]", 0, 12_100_000, voice(4)),
        ]
        for (at, (id, name, aliases, owner, speech, numbers)) in persons.enumerated() {
            sql += "INSERT INTO speaker_voiceprints (id, display_name, name_norm, aliases_json, is_owner, embedding, sample_count, total_speech_ms, updated_at, created_at) VALUES ('\(id)', '\(name)', '\(name.lowercased())', '\(aliases)', \(owner), \(numbers), 2, \(speech), \(100 - at), 1);"
        }
        let speakers: [(String, String, String?, String?, Bool)] = [("m0", "1", "Ana Souza", nil, true), ("m1", "1", "Ana Souza", nil, true), ("m2", "1", "Ana Souza", nil, false), ("m0", "2", "Søren Lind", nil, true), ("m3", "2", nil, "Søren Lind", false), ("m2", "2", "Bartholomew Featherstonehaugh-Cholmondeley", nil, true), ("m4", "2", "S. Lind", nil, true)]
        for (meeting, label, name, asked, sure) in speakers {
            sql += "INSERT INTO meeting_speakers (meeting_id, speaker_label, display_name, suggested_name, confirmed_at, auto_source, auto_confidence, updated_at) VALUES ('\(meeting)', '\(label)', \(name.map { "'\($0)'" } ?? "NULL"), \(asked.map { "'\($0)'" } ?? "NULL"), \(sure ? "1" : "NULL"), \(sure ? "NULL" : "'voiceprint'"), \(sure ? "NULL" : "0.72"), 1);"
        }
        for (meeting, label, numbers) in [("m0", "1", voice(0)), ("m1", "1", voice(0, 0.1)), ("m2", "1", voice(0)), ("m0", "2", voice(2)), ("m3", "2", voice(2, 0.1)), ("m2", "2", voice(4)), ("m1", "3", voice(6)), ("m3", "3", voice(6, 0.1))] {
            sql += "INSERT INTO meeting_speaker_embeddings (meeting_id, speaker_label, embedding, speech_ms, created_at) VALUES ('\(meeting)', '\(label)', \(numbers), 40000, 1);"
        }
        try screen.sql(sql)
        screen.model.page = .people
        await screen.until("the persons") { self.model.people?.persons.count == 4 }
        view.settle()
    }
    private func profile() throws {
        let item = { (id: String, text: String, meeting: String) in "{\"id\":\"\(id)\",\"text\":\"\(text)\",\"meetingIds\":[\"\(meeting)\"]}" }
        try screen.sql("INSERT INTO person_dossiers (voiceprint_id, input_hash, role_summary, expertise_json, style_json, open_loops_theirs_json, open_loops_yours_json, user_notes, dismissed_keys_json, meeting_count_processed, generated_at, updated_at) VALUES ('soren', 'old', 'Leads the work with the printer for the spring launch.', '[\(item("e1", "Prices and delivery of the printer", "m0"))]', '[\(item("s1", "Asks for a number before each decision", "m3"))]', '[\(item("t1", "Send the contract to the printer", "m0")),\(item("t2", "Ask for a quote with four colors", "m3"))]', '[\(item("y1", "Send the final text for the product page", "m0"))]', 'Is in Lisbon. Likes short calls.', '[]', 2, \(day.ms), 1);")
    }

    func testTheListAndAPerson() async throws {
        try await fill()
        says("What Openstyle learns about a voice stays on this Mac.")
        says("Bartholomew Featherstonehaugh-Cholmondeley")
        says("To check (3)")
        says("Nobody is open")
        eachControlHasAName("list")
        try picture("people-list", height: 760)
        try profile()
        try press("Søren Lind")
        await screen.until("the person") { self.model.profile?.writtenAt != nil }
        view.settle()
        says("Leads the work with the printer")
        says("Something changed after that")
        says("Send the contract to the printer")
        says("Knows the voice well")
        says("NOT SURE · 72% ALIKE")
        XCTAssertEqual(model.notes, "Is in Lisbon. Likes short calls.")
        eachControlHasAName("person")
        try picture("people-person")
        // The search also looks at the other names and the folders.
        model.search = "example.com"
        XCTAssertEqual(model.persons.map(\.name), ["Ana Souza"])
        model.search = "museum"
        XCTAssertEqual(model.persons.map(\.name), ["S. Lind"])
        model.search = "nobody"
        view.settle()
        says("Nobody matches")
        model.search = ""
        // The way to a meeting.
        try press("Product review")
    }

    func testWhatToCheck() async throws {
        try await fill()
        model.show(.check)
        view.settle()
        says("Is this right?".uppercased()); says("Who is this?".uppercased()); says("Is this one person?".uppercased())
        says("S. Lind"); says("A voice in 2 meetings")
        eachControlHasAName("check")
        try picture("people-check", height: 760)
        try press("Yes, this is Søren Lind")
        await screen.until("no question") { self.model.people?.questions.isEmpty == true }
        XCTAssertEqual(model.answer, .init(words: "Openstyle learned the voice of Søren Lind.", spot: .init(.questions, "m3 2"), isFault: false))
        view.settle()
        says("Openstyle learned the voice of Søren Lind.") // its part has no row any more
        XCTAssertEqual(try core.transcript(id: "m3").speakers.first { $0.label == "2" }?.name, "Søren Lind")

        try press("Name the voice in 2 meetings")
        await screen.until("the form") { self.view.voices.contains { $0.label == "Name" && $0.isControl } }
        await screen.until("the cursor is in the field") { self.screen.app.window?.firstResponder is NSTextView }
        try form("people-name")
        // No sound is no fault of the name.
        screen.mac.samples.works = false
        try press("Listen")
        await screen.until("a fault") { self.model.answer != nil }
        XCTAssertNotNil(model.fault(at: .sound))
        XCTAssertNil(model.fault(at: .form))
        view.settle()
        says("The sound of this voice is not there any more.")
        try form("people-name-no-sound")
        model.save(name: "Zoe")
        await screen.until("a new person") { self.model.people?.persons.contains { $0.name == "Zoe" && $0.meetings == 2 } == true }
        XCTAssertNil(model.naming)
        XCTAssertEqual(model.people?.unknown.count, 0)
        XCTAssertEqual(model.answer?.words, "2 voices have the name “Zoe” now.")

        view.settle()
        try press("are not the same")
        await screen.until("nothing to check") { self.model.toCheck == 0 }
        view.settle()
        says("Nothing to check")
        try view.picture("people-check-nothing")
    }

    func testTwoPersonsBecomeOne() async throws {
        try await fill()
        try profile()
        try screen.sql("INSERT INTO person_dossiers (voiceprint_id, user_notes, updated_at) VALUES ('lind', 'Calls on Friday.', 1);")
        model.show(.person("lind"))
        await screen.until("the person") { self.model.detail != nil }
        view.settle()
        try press("Merge S. Lind and Søren Lind")
        await screen.until("the form") { self.labels().contains { $0.contains("Are they one person?") } }
        XCTAssertNil(model.merging?.keep, "the person chooses")
        XCTAssertEqual(view.voices.first { $0.label == "Merge" && $0.isControl }?.enabled, false)
        try form("people-merge")
        model.merging?.keep = "soren"
        view.settle()
        try press("Merge")
        await screen.until("one person") { self.model.people?.persons.count == 3 }
        XCTAssertEqual(model.open, .person("soren"))
        XCTAssertEqual(model.person("soren")?.aliases, ["S. Lind"])
        await screen.until("the notes of both") { self.model.notes == "Is in Lisbon. Likes short calls.\n\nCalls on Friday." }
        view.settle()
        says("They are one person now.")
        XCTAssertNil(model.merging)

        // From the menu: first the other person.
        model.merging = .init(first: try XCTUnwrap(model.person("ana")))
        await screen.until("the choice") { self.labels().contains { $0.contains("Who is the same person as Ana Souza?") } }
        try form("people-merge-who")
        model.merging = nil
    }

    func testNamesNotesAndTheEnd() async throws {
        try await fill()
        model.show(.person("soren"))
        await screen.until("the person") { self.model.profile != nil }
        model.renames = true
        view.settle()
        try view.picture("people-rename")
        model.rename("soren", "Ana Souza")
        XCTAssertEqual(model.nameFault, "There is a person with this name already.")
        XCTAssertTrue(model.renames)
        model.rename("soren", "Søren B. Lind")
        await screen.until("the new name") { self.model.detail?.person.name == "Søren B. Lind" }
        XCTAssertFalse(model.renames)
        XCTAssertEqual(model.detail?.meetings.count, 2, "the meetings stay")
        let person = try XCTUnwrap(model.detail?.person)
        view.settle()
        XCTAssertFalse(screen.app.window?.firstResponder is NSTextView, "no field takes the cursor by itself")
        try press("Change the other names")
        XCTAssertTrue(model.editsAliases)
        try await Task.sleep(for: .milliseconds(300))
        try editor("people-names-none", Person(id: "x", name: "Zoe", aliases: [], isOwner: false, strength: .weak, speechMs: 0, samples: 0, meetings: 0, folders: [], hasSound: false, lastSeenAt: nil))
        // A name that another person has stays in the field, with the reason. A read does not take it away.
        model.alias = "Ana Souza"
        model.setAliases(person, person.aliases + ["Ana Souza"])
        XCTAssertEqual(model.fault(at: .aliases), "Another person has this name already.")
        XCTAssertEqual(model.alias, "Ana Souza")
        model.load()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNotNil(model.fault(at: .aliases))
        try editor("people-names-fault", person, says: "Another person has this name already.")
        model.setAliases(person, person.aliases + ["soren@example.com"])
        XCTAssertNil(model.answer)
        XCTAssertEqual(model.alias, "")
        await screen.until("the names") { self.model.detail?.person.aliases.count == 2 }
        try editor("people-names", try XCTUnwrap(model.detail?.person))
        model.editsAliases = false
        model.setOwner(person, true)
        await screen.until("me") { self.model.people?.persons.first?.id == "soren" }
        XCTAssertEqual(model.people?.persons.filter(\.isOwner).count, 1)

        // The notes are saved when the person goes away, and a read does not take away what is not saved.
        model.notes = "Likes tea."
        model.load()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(model.notes, "Likes tea.")
        XCTAssertTrue(model.notesChanged)
        model.show(.person("ana"))
        let saved = try await core.personProfile(id: "soren").notes
        XCTAssertEqual(saved, "Likes tea.")

        model.toRemove = .person(try XCTUnwrap(model.person("soren")))
        view.settle()
        try form("people-forget")
        try press("Forget")
        await screen.until("forgotten") { self.model.people?.persons.contains { $0.id == "soren" } == false }
        XCTAssertEqual(model.open, .nothing)
        XCTAssertEqual(try core.transcript(id: "m0").speakers.first { $0.label == "2" }?.name, "Søren Lind", "the name in the meeting stays")
        model.remove(.all(3))
        await screen.until("nobody") { self.model.people?.persons.isEmpty == true }
        view.settle()
        says("Nobody yet")
        try picture("people-nobody", height: 760)
        // In one column, the list says it, and what the look found.
        screen.app.window!.setContentSize(NSSize(width: 760, height: 480))
        view.settle()
        says("Nobody yet")
        model.findKnown()
        await screen.until("it looked") { self.model.answer != nil }
        view.settle()
        says("No voice without a name is one that Openstyle knows.")
        XCTAssertEqual(labels().filter { $0.contains("No voice without a name") }.count, 1)
        try view.picture("people-news-small")
    }

    func testAModelWrites() async throws {
        try await fill()
        model.show(.person("soren"))
        await screen.until("the person") { self.model.profile != nil }
        view.settle()
        says("Nothing is written yet")
        model.write()
        await screen.until("the notice") { self.model.needsModel }
        view.settle()
        says("This needs an AI model.")
        try view.picture("people-no-model")
        let server = try core.addServer(address: screen.fake.url.absoluteString, key: nil)
        let use = { (name: String) in try self.core.setDefaultModel(kind: .llm, model: ModelChoice(provider: "server", id: "server/\(server)/\(name)", name: name)) }
        try use("notes-20000")
        model.write()
        await screen.until("it writes") { self.model.profile?.isWriting == true }
        view.settle()
        says("An AI model reads the meetings")
        try view.picture("people-writes")
        model.cancelWriting()
        await screen.until("the end") { !self.model.writes }
        XCTAssertNil(model.answer)
        XCTAssertNil(model.profile?.writtenAt)
        try use("notes")
        for id in ["soren", "ana", "bart", "lind"] where model.profile?.writtenAt == nil { // the false model fails for some questions
            model.show(.person(id))
            await screen.until("the person") { self.model.profile != nil }
            model.write()
            await screen.until("the end") { !self.model.writes }
        }
        XCTAssertNotNil(model.profile?.writtenAt, model.answer?.words ?? "no fault")
        XCTAssertFalse(model.needsModel)
    }

    func testAProfileItemAndItsFault() async throws {
        try await fill()
        try profile()
        model.show(.person("soren"))
        await screen.until("the profile") { self.model.profile?.theirs.count == 2 }
        let item = try XCTUnwrap(model.profile?.theirs.first)
        model.edit(item)
        view.settle()
        try view.picture("people-edit")
        model.save("  ", .theirs)
        XCTAssertNotNil(model.fault(at: .items(.theirs), item.id))
        XCTAssertNotNil(model.editing)
        model.save("Send the new contract", .theirs)
        await screen.until("the new text") { self.model.profile?.theirs.first?.text == "Send the new contract" }
        XCTAssertNil(model.editing)
        // Away, and back at the same place.
        let first = try XCTUnwrap(model.profile?.theirs.first), before = model.profile
        view.settle()
        try press("Do not show “Send the new contract”")
        await screen.until("it is away") { self.model.profile?.theirs.count == 1 }
        XCTAssertEqual(model.rows(.theirs).map { $0?.id }, [nil, "t2"])
        view.settle()
        says("This does not show any more.")
        try picture("people-undo")
        // The same place in the small window.
        let window = screen.app.window!
        window.setContentSize(NSSize(width: 760, height: 480)); view.settle()
        let scroll = try XCTUnwrap(scrolls(view).max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) })
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 420)); scroll.reflectScrolledClipView(scroll.contentView); view.settle()
        try view.picture("people-undo-place-small")
        window.setContentSize(NSSize(width: 1_080, height: 1_900)); view.settle()
        try press("Undo")
        await screen.until("it is back") { self.model.profile?.theirs.count == 2 }
        XCTAssertEqual(model.profile, before)
        XCTAssertNil(model.hidden)
        // The only row of a part: the part stays for the way back.
        model.hide(try XCTUnwrap(model.profile?.yours.first), .yours)
        await screen.until("it is away") { self.model.profile?.yours.isEmpty == true }
        view.settle()
        says("This does not show any more.")
        // What does not work says it at its row, and the way back stays.
        try screen.sql("UPDATE person_dossiers SET open_loops_theirs_json = '[]'")
        model.hide(first, .theirs)
        XCTAssertNotNil(model.fault(at: .items(.theirs), first.id))
        XCTAssertNotNil(model.hidden)
// The buttons of a row show while the pointer or the keyboard is in it. No window of a test has a pointer, so the row gets the sign of the keyboard.
        let row = OSItemRow(first.text, sources: first.meetings.map(\.source)) { ProfileItemActions(item: first, onEdit: {}, onHide: {}).preference(key: FocusInside.self, value: true) }
        try alone("people-item", NSSize(width: 560, height: 110), row)
    }

    func testHowAVoiceSounds() async throws {
        try await fill()
        let samples = screen.mac.samples
        model.show(.person("soren"))
        await screen.until("the person") { self.model.detail != nil }
        view.settle()
        try press("Listen")
        await screen.until("a sound") { samples.played.count == 1 }
        XCTAssertEqual(model.sounds, "soren")
        samples.ended?()
        XCTAssertNil(model.sounds)
        let place = try XCTUnwrap(model.detail?.meetings.first?.place)
        model.play(place, .init(.meetings, place.key))
        await screen.until("another sound") { samples.played.count == 2 }
        model.play(place, .init(.meetings, place.key))
        XCTAssertNil(model.sounds, "a second press stops it")
        XCTAssertNil(samples.ended)
        model.play(place, .init(.meetings, place.key))
        await screen.until("a third sound") { samples.played.count == 3 }
        screen.model.page = .home
        XCTAssertNil(model.sounds, "another page is quiet")
        screen.model.page = .people
        samples.works = false
        model.play(place, .init(.meetings, place.key))
        await screen.until("a fault") { self.model.answer != nil }
        XCTAssertNil(model.sounds)
        XCTAssertNotNil(model.fault(at: .meetings, place.key))
        // The app reads again all the time. That takes no answer away.
        model.load()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNotNil(model.answer)
        view.settle()
        says("The sound of this voice is not there any more.")
        try picture("people-no-sound")
    }

    func testTheLookIntoOlderMeetings() async throws {
        try await fill()
        XCTAssertEqual(model.people?.notLookedAt, 1)
        says("did not look for voices in 1 meeting yet")
        model.startScan() // this build has no helper for the voices
        await screen.until("the end") { self.model.scan?.ended != nil }
        XCTAssertEqual(model.scan?.ended, .failed)
        view.settle()
        says("The look for voices did not work.")
        try screen.sql("UPDATE meeting_speakers SET suggested_name = NULL WHERE meeting_id = 'm3';")
        model.findKnown()
        // At the moment when it is free again, the words are there.
        var words: String?
        withObservationTracking { _ = model.looks } onChange: { MainActor.assumeIsolated { words = self.model.answer?.words } }
        await screen.until("it looked") { !self.model.looks }
        XCTAssertNotNil(words)
        XCTAssertEqual(model.answer?.spot, .init(.list))
        model.load()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNotNil(model.answer, "a read does not take it away")
        model.setWritesByItself(false)
        XCTAssertEqual(try core.setting(key: "people_dossier_auto_enabled"), "false")
    }

    func testWordsForOneAndMore() {
        let words = { (named: UInt32, asked: UInt32) in Person.found(VoicesFound(meetings: 9, named: named, asked: asked)) }
        XCTAssertNil(words(0, 0))
        XCTAssertEqual(words(1, 0), "1 voice has a name now.")
        XCTAssertEqual(words(2, 1), "2 voices have a name now, and 1 waits for your answer.")
        XCTAssertEqual(words(1, 2), "1 voice has a name now, and 2 wait for your answer.")
        XCTAssertEqual(words(0, 1), "1 voice waits for your answer.")
        XCTAssertEqual(words(0, 3), "3 voices wait for your answer.")
    }

    /// Each page has its own key, and the menu and the sidebar show the same one.
    func testTheKeysOfThePages() throws {
        XCTAssertEqual(Page.allCases.map { "\($0.title) \($0.key ?? "-")" }, ["Home 1", "Dictations 2", "Meetings 3", "Ask 4", "People 5", "Import 6", "Vocabulary 7", "Cleanup 8", "Models 9", "Settings ,", "Help -"])
        let go = try XCTUnwrap(Menus.make(screen.app).items.first { $0.submenu?.title == "Go" }?.submenu)
        for item in go.items {
            XCTAssertEqual(item.keyEquivalentModifierMask, .command)
            screen.app.go(item)
            XCTAssertEqual(screen.model.page.title, item.title)
            XCTAssertEqual(screen.model.page.key, item.keyEquivalent)
            view.settle()
            XCTAssertTrue(labels().contains { $0.contains("⌘\(item.keyEquivalent)") } || view.voices.contains { $0.label.contains(item.title) })
        }
        screen.model.page = .home
        let window = screen.app.window!
        for (name, size) in [("people-sidebar", NSSize(width: 1_080, height: 760)), ("people-sidebar-small", NSSize(width: 760, height: 480))] { window.setContentSize(size); view.settle(); try view.picture(name) }
    }

    /// A task that still works when the app ends changes nothing any more.
    func testTheEnd() async throws {
        try await fill()
        model.show(.person("soren"))
        await screen.until("the person") { self.model.detail != nil }
        model.findKnown(); model.load(); model.play(person: "soren")
        XCTAssertGreaterThan(model.works, 0)
        let people = model.people
        model.close()
        XCTAssertEqual(model.works, 0)
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertTrue(screen.mac.samples.played.isEmpty)
        XCTAssertNil(model.answer)
        XCTAssertFalse(model.looks)
        model.load(); model.findKnown(); model.startScan(); model.write(); model.bringBack(); model.setWritesByItself(false)
        XCTAssertEqual(model.works, 0)
        XCTAssertEqual(model.people, people)
        XCTAssertNil(try core.setting(key: "people_dossier_auto_enabled"))
    }

    /// The same voice two times: the sound of the first press never starts after the second one.
    func testOnlyTheLastPressSounds() async throws {
        try await fill()
        model.show(.person("soren"))
        await screen.until("the person") { self.model.detail != nil }
        for _ in 0 ..< 3 { model.play(person: "soren") }
        await screen.until("a sound") { self.screen.mac.samples.played.count == 1 }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(screen.mac.samples.played.count, 1)
        XCTAssertEqual(model.sounds, "soren")
    }

    private func scrolls(_ view: NSView) -> [NSScrollView] { (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(scrolls) }
    /// A popover is a window of its own, so the pictures show its content alone.
    private func editor(_ name: String, _ person: Person, says words: String? = nil) throws { try alone(name, NSSize(width: 320, height: 260), AliasEditor(model: model, person: person), says: words) }
    private func alone(_ name: String, _ size: NSSize, _ content: some View, says words: String? = nil) throws {
        let host = NSHostingView(rootView: content.padding(OSSpace.space4).frame(width: size.width, height: size.height, alignment: .topLeading).background(OSColor.Neutral.background))
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.settle()
        if let words { XCTAssertTrue(host.voices.contains { $0.label.contains(words) || $0.value.contains(words) }, words) }
        try host.picture(name)
        window.close()
    }
}

/// The look through older meetings while it works: a false helper never answers.
@MainActor final class PeopleScanTests: XCTestCase {
    func testALookThatWorks() async throws {
        let tools = FileManager.default.temporaryDirectory.appending(path: "openstyle-tools-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tools) }
        try FileManager.default.createDirectory(at: tools.appending(path: "models/silero-vad"), withIntermediateDirectories: true)
        let helper = tools.appending(path: "fluidaudio-diarize")
        try Data("#!/bin/sh\nexec /bin/sleep 60\n".utf8).write(to: helper)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: helper.path)
        let screen = try Screen(Programs(helpers: tools.path, voiceModels: tools.appending(path: "models").path))
        let window = screen.app.window!, view = window.contentView!, model = screen.model.people
        for (id, title) in [("a", "A call with Bartholomew Featherstonehaugh-Cholmondeley about the long list of samples"), ("b", "Weekly plan")] {
            let folder = try screen.sound(id)
            try screen.sql("INSERT INTO meetings (id, title, title_source, status, audio_dir, started_at, duration_ms, created_at) VALUES ('\(id)', '\(title)', 'user', 'summarized', '\(folder)', \(id == "a" ? 2 : 1), 3600000, 5); INSERT INTO speaker_voiceprints (id, display_name, name_norm, embedding, sample_count, total_speech_ms, updated_at, created_at) VALUES ('\(id)', 'Person \(id)', 'person \(id)', X'0000803f', 1, 90000, 1, 1);")
        }
        screen.model.page = .people
        await screen.until("the meetings") { model.people?.notLookedAt == 2 }
        model.startScan()
        await screen.until("it works") { model.scan?.title != nil }
        for (name, size) in [("people-scan", NSSize(width: 1_080, height: 760)), ("people-scan-small", NSSize(width: 760, height: 480))] {
            window.setContentSize(size); view.settle()
            XCTAssertTrue(view.voices.contains { $0.label.contains("Looks at A call with Bartholomew") || $0.value.contains("Looks at A call with Bartholomew") })
            try view.picture(name)
        }
        model.cancelScan()
        await screen.until("the end") { model.load(); return model.scan?.ended == .cancelled }
        await screen.app.end()
        screen.close()
    }
}
