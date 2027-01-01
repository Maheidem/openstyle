import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// Settings and Cleanup, pressed through VoiceOver. With OPENSTYLE_EVIDENCE, the pictures for the design review.
@MainActor final class SettingsTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var settings: SettingsModel { screen.model.settings }
    private var tone: ToneModel { screen.model.tone }

    override func setUp() async throws {
        screen = try Screen()
        try screen.use(.voice, "speech")
        try screen.use(.llm, "chat")
        screen.model.tone.load()
    }
    override func tearDown() async throws { screen.close(); NSApp.appearance = nil }

    private func stored(_ key: String) -> String? { (try? core.setting(key: key)) ?? nil }
    private func show(_ page: Page, height: CGFloat = 720) { screen.model.page = page; screen.app.window?.setContentSize(NSSize(width: 1_080, height: height)); view.settle() }
    private func eachControlHasAName(_ place: String, in view: NSView, file: StaticString = #filePath, line: UInt = #line) {
        let controls = view.voices.filter(\.isControl)
        XCTAssertGreaterThan(controls.count, 5, place, file: file, line: line)
        for control in controls where control.label.isEmpty { XCTFail("\(place): \(control.role?.rawValue ?? "") without a name", file: file, line: line) }
    }

    func testEachChoiceOfTheSettingsIsStored() throws {
        show(.settings, height: 1_500)
        eachControlHasAName("settings", in: view)
        try view.picture("settings")
        view.press("Toggle")
        view.press("Clipboard")
        view.press("Quieter")
        view.press("Dark")
        XCTAssertEqual([stored("hotkey_mode"), stored("output_mode"), stored("audio_playback_mode"), stored("audio_ducking_enabled"), stored("theme")], ["toggle", "clipboard", "duck", "true", "dark"])
        XCTAssertEqual(NSApp.appearance?.name, .darkAqua)
        XCTAssertTrue(screen.model.toggles, "the other pages know it at once")
        view.press("System")
        XCTAssertNil(NSApp.appearance)
        settings.set(cues: false)
        settings.set(paused: true)
        settings.set(retention: 30)
        XCTAssertEqual([stored("sound_enabled"), stored("history_paused"), stored("history_retention_days")], ["false", "true", "30"])
        settings.set(retention: 0)
        XCTAssertNil(stored("history_retention_days"))
        // Another number, for example from the old app, stays a choice.
        try core.setSetting(key: "history_retention_days", value: "45")
        settings.load()
        XCTAssertEqual(settings.retentions, [0, 7, 30, 90, 45])
    }

    func testLanguagesAndTheirHotkeys() async throws {
        for code in ["pt", "en", "es"] { settings.choose(code) }
        XCTAssertEqual(settings.languages, ["pt", "en", "es"])
        show(.settings, height: 1_700)
        settings.set(hotkey: OSHotkey(accelerator: "Control+Alt+P"), for: "pt")
        view.settle()
        try view.picture("settings-languages")
        XCTAssertNotNil(screen.mac.hotkeys["Control+Alt+P"], "it works at once")
        XCTAssertTrue(settings.isTaken(try XCTUnwrap(OSHotkey(accelerator: "Alt+Control+P")), except: nil))
        XCTAssertFalse(settings.isTaken(try XCTUnwrap(OSHotkey(accelerator: "Alt+Control+P")), except: "pt"))
        settings.set(hotkey: OSHotkey(accelerator: "Control+Alt+P"), for: "en")
        XCTAssertNotNil(settings.fault, "the core also refuses it")
        view.press("Remove Portuguese")
        XCTAssertEqual(settings.languages, ["en", "es"])
        XCTAssertNil(screen.mac.hotkeys["Control+Alt+P"], "the hotkey goes with its language")
        settings.choose("es")
        settings.set(translates: true)
        XCTAssertEqual(settings.languageNote, "Always written in English, whatever you speak.")
        settings.choose("fr")
        XCTAssertFalse(settings.translates)
    }

    /// The old hotkey must not start a dictation while the person records a new one, and it always comes back.
    func testNoGlobalHotkeyWhileOneIsRecorded() throws {
        show(.settings)
        let ends: [(String, () -> Void)] = [
            ("cancel", { self.view.press("Cancel") }),
            ("another page", { self.show(.home) }),
            ("first steps", { self.screen.model.setup = .welcome; self.view.settle(); self.screen.model.setup = nil }),
            ("another app", { NotificationCenter.default.post(name: NSApplication.didResignActiveNotification, object: NSApp); self.view.settle() }),
            ("closed window", { self.screen.app.window?.close(); RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.2)) }),
        ]
        for (name, end) in ends {
            screen.app.openWindow()
            show(.settings)
            XCTAssertNotNil(screen.mac.hotkeys["Control+Alt"], name)
            view.press("Shortcut")
            XCTAssertTrue(screen.model.recordsHotkey && screen.mac.hotkeys.isEmpty, name)
            if name == "cancel" { try view.picture("settings-records-shortcut") }
            end()
            RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.1))
            XCTAssertFalse(screen.model.recordsHotkey, name)
            XCTAssertEqual(screen.mac.hotkeys.count, 1, name)
        }
        settings.set(hotkey: OSHotkey(accelerator: "Control+Shift+D"))
        XCTAssertEqual(Array(screen.mac.hotkeys.keys), ["Control+Shift+D"])
        XCTAssertEqual(stored("hotkey"), "Control+Shift+D")
    }

    /// Two recorders can be open. The hotkeys come back only after the last one.
    func testTwoRecordersAtOnce() throws {
        try screen.app.core.setOwnLanguages(codes: ["en", "pt"])
        settings.load()
        show(.settings, height: 1_500)
        let model = screen.model
        let count = screen.mac.hotkeys.count
        XCTAssertGreaterThan(count, 0)
        for order in [["pt", nil], [nil, "pt"]] {
            model.records(true, for: nil)
            model.records(true, for: "pt")
            XCTAssertTrue(screen.mac.hotkeys.isEmpty)
            model.records(false, for: order[0])
            XCTAssertTrue(model.recordsHotkey && screen.mac.hotkeys.isEmpty, "the other one is still open")
            model.records(false, for: order[0]) // a cancel, and then it goes away
            XCTAssertTrue(screen.mac.hotkeys.isEmpty)
            model.records(false, for: order[1])
            view.settle()
            XCTAssertEqual(screen.mac.hotkeys.count, count)
        }
        // On the page: the second one goes away with its language, in the middle of a recording.
        let second = "Shortcut for \(settings.name("pt"))"
        view.press("Shortcut")
        let listens = screen.mac.listens
        for name in [second, "Shortcut", second] {
            view.press(name)
            view.settle()
            XCTAssertTrue(model.recordsHotkey && screen.mac.hotkeys.isEmpty, name)
        }
        XCTAssertEqual(screen.mac.listens, listens, "not even for a moment")
        try view.picture("settings-two-recorders")
        settings.choose("pt")
        view.settle()
        XCTAssertNil(view.voices.first { $0.label == second })
        XCTAssertFalse(model.recordsHotkey, "nothing records")
        XCTAssertEqual(screen.mac.hotkeys.count, count)
        XCTAssertEqual(screen.mac.listens, listens + count, "one time each")
    }

    /// The app ends directly after a recording of keys: no helper starts again.
    func testNothingListensAfterTheEnd() async {
        let model = screen.model
        model.records(true, for: nil)
        model.records(false, for: nil)
        let listens = screen.mac.listens
        await model.stop()
        model.refresh()
        try? await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(screen.mac.listens, listens)
        XCTAssertTrue(screen.mac.hotkeys.isEmpty)
    }

    /// A shorter time deletes dictations at once, so it asks first.
    func testAShorterTimeAsksBeforeItDeletes() async throws {
        await screen.dictate()
        await screen.until("saved") { self.screen.model.dictations.total == 1 }
        func run(_ sql: String) throws {
            let sqlite = Process()
            sqlite.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
            sqlite.arguments = [screen.dir.appending(path: "openstyle-native.sqlite").path, "PRAGMA trusted_schema = ON; \(sql)"]
            try sqlite.run()
            sqlite.waitUntilExit()
            XCTAssertEqual(sqlite.terminationStatus, 0, sql)
        }
        try run("UPDATE transcription_history SET created_at = datetime('now', '-20 days')")
        show(.settings, height: 1_500)
        settings.set(retention: 90)
        XCTAssertNil(settings.shorter, "nothing goes away")
        // The number is not known: it says so, and saves nothing.
        try run("ALTER TABLE transcription_history RENAME TO away")
        settings.set(retention: 7)
        XCTAssertNotNil(settings.fault)
        XCTAssertNil(settings.shorter)
        XCTAssertEqual(stored("history_retention_days"), "90")
        try run("ALTER TABLE away RENAME TO transcription_history")
        settings.set(retention: 7)
        XCTAssertEqual(settings.shorter?.count, 1)
        XCTAssertNil(settings.fault, "the old fault is gone")
        XCTAssertEqual(stored("history_retention_days"), "90")
        view.settle()
        try view.picture("settings-shorter-time")
        view.press("Cancel")
        XCTAssertNil(settings.shorter)
        XCTAssertEqual([stored("history_retention_days"), "\(settings.retention)", "\(screen.model.dictations.total)"], ["90", "90", "1"], "all as before")
        settings.set(retention: 7)
        view.settle()
        view.press("Delete")
        XCTAssertEqual(stored("history_retention_days"), "7")
        XCTAssertEqual(screen.model.dictations.total, 0)
        settings.set(retention: 0)
        XCTAssertNil(settings.shorter)
    }

    func testAllDictationsAreDeletedOnlyAfterAQuestion() async throws {
        await screen.dictate()
        await screen.until("saved") { self.screen.model.dictations.total == 1 }
        show(.settings, height: 1_500)
        view.press("Delete all…")
        XCTAssertEqual(screen.model.dictations.total, 1)
        try view.picture("settings-delete-all")
        view.press("Delete all")
        XCTAssertEqual(settings.cleared, "1 dictation deleted")
        XCTAssertEqual(screen.model.dictations.total, 0, "the other page knows it")
    }

    func testTheCleanupAndItsTones() throws {
        show(.tone, height: 900)
        eachControlHasAName("tone", in: view)
        XCTAssertFalse(tone.on)
        try view.picture("tone-off")
        XCTAssertFalse(try XCTUnwrap(view.voices.first { $0.label.hasPrefix("High") }).enabled, "without the cleanup it does nothing")
        tone.set(on: true)
        view.settle()
        try view.picture("tone-cleanup")
        view.press("High, Rewritten, so that it reads well.")
        XCTAssertEqual(stored("cleanup_intensity"), "high")
        for (tab, id) in [(ToneModel.Tab.personal, "casual"), (.work, "formal"), (.email, "warm"), (.overall, "neutral")] {
            view.press(tab.title)
            XCTAssertEqual(tone.tab, tab)
            tone.choose(id)
            XCTAssertEqual(stored("cleanup_\(tab.rawValue)_tone"), id)
            view.settle()
            try view.picture("tone-\(tab.rawValue)")
        }
        XCTAssertNil(tone.fault)
    }

    /// Each choice of the page must be one that the core takes.
    func testTheCoreKnowsEachTone() {
        for tab in ToneModel.Tab.allCases {
            for choice in tab.choices {
                tone.tab = tab
                tone.choose(choice.id)
                XCTAssertNil(tone.fault, "\(tab) \(choice.id)")
                XCTAssertEqual(tone.chosen[tab], choice.id)
            }
        }
    }

    func testAnOwnPrompt() async throws {
        show(.tone, height: 900)
        tone.set(on: true)
        tone.choose("high")
        tone.choose("custom")
        view.settle()
        XCTAssertEqual(tone.prompt, core.presetPrompt(intensity: "high"), "it starts as the last strength")
        try view.picture("tone-custom")
        tone.prompt = String(repeating: "x", count: ToneModel.longestPrompt + 1)
        tone.savePrompt()
        XCTAssertNil(stored("cleanup_custom_prompt"))
        XCTAssertNotNil(tone.promptFault)
        tone.prompt = "Write like a pirate."
        view.settle()
        view.press("Save")
        XCTAssertEqual(stored("cleanup_custom_prompt"), "Write like a pirate.")
        // The app ends with text that nobody saved.
        tone.prompt = "Write like a poet."
        await screen.app.end()
        XCTAssertEqual(stored("cleanup_custom_prompt"), "Write like a poet.")
    }

    func testAnAppGetsATone() throws {
        show(.tone, height: 900)
        tone.set(on: true)
        tone.tab = .work
        view.settle()
        view.press("Add app")
        try view.picture("tone-add-app")
        view.press("Add Linear")
        XCTAssertEqual(try core.toneRules(), [ToneRule(pattern: "linear", label: "Linear", isSite: false, target: .work)])
        tone.tab = .personal
        tone.add(OpenApp(name: "Linear", url: nil))
        XCTAssertEqual(try core.toneRules().map(\.target), [.personal], "an app has one tone")
        try core.setToneRules(rules: core.toneRules() + [ToneRule(pattern: "mail.x", label: "mail.x", isSite: true, target: .personal)])
        tone.load()
        view.settle()
        try view.picture("tone-apps")
        view.press("Remove Linear")
        XCTAssertEqual(try core.toneRules().map(\.label), ["mail.x"], "a rule for a website stays")
    }

    /// An error of the Keychain is not "no key", and it changes nothing.
    func testAKeychainThatFails() throws {
        var status = errSecItemNotFound, item: Data?, services: Set<String> = [], accessible: [String] = []
        let calls = Keychain(
            copy: { query, found in
                services.insert((query as NSDictionary)[kSecAttrService] as? String ?? "")
                if status == errSecSuccess { found?.pointee = item as CFTypeRef? }
                return status
            },
            add: { all, _ in item = (all as NSDictionary)[kSecValueData] as? Data; accessible.append((all as NSDictionary)[kSecAttrAccessible] as? String ?? ""); return errSecSuccess },
            update: { _, new in
                XCTAssertEqual((new as NSDictionary).allKeys as? [String], [kSecValueData as String], "macOS can refuse a change of the access")
                if status == errSecSuccess { item = (new as NSDictionary)[kSecValueData] as? Data }
                return status
            },
            delete: { _ in status }
        )
        func store(_ dir: String = "a") -> KeychainSecrets { KeychainSecrets(screen.dir.appending(path: dir), service: "test", keychain: calls) }
        XCTAssertNil(try store().get(name: "a"), "not there")
        for fault in [errSecInteractionNotAllowed, errSecAuthFailed, errSecUserCanceled] {
            status = fault
            XCTAssertThrowsError(try store().get(name: "a"), "locked is not empty")
            XCTAssertThrowsError(try store().set(name: "a", value: nil))
        }
        // The person removed the key: an empty secret. A later change that fails does not lose it.
        status = errSecItemNotFound
        let own = store()
        try own.set(name: "a", value: "")
        XCTAssertEqual(accessible, [kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String])
        status = errSecInteractionNotAllowed
        XCTAssertThrowsError(try own.set(name: "a", value: "new"))
        XCTAssertThrowsError(try own.set(name: "a", value: nil))
        XCTAssertEqual(try own.get(name: "a"), "")
        XCTAssertEqual(item, Data())
        // What is no text is an error too.
        (status, item) = (errSecSuccess, Data([0xFF, 0xFE]))
        XCTAssertThrowsError(try store().get(name: "a"))
        _ = try? store("b").get(name: "a")
        XCTAssertEqual(services.count, 2, "each data folder has its own")
        XCTAssertTrue(services.allSatisfy { $0.wholeMatch(of: /test\.[0-9a-f]{16}/) != nil }, "\(services)")
        // The same folder through a link, before and after it is there.
        try FileManager.default.createSymbolicLink(at: screen.dir.appending(path: "link"), withDestinationURL: screen.dir)
        services = []
        for path in ["link/new", "link/new", "new", "./new/"] { _ = try? store(path).get(name: "a") }
        XCTAssertEqual(services.count, 1, "\(services)")
    }

    /// Only with OPENSTYLE_KEYCHAIN=1: it writes one item of the tests into the Keychain and removes it.
    func testTheKeychain() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["OPENSTYLE_KEYCHAIN"] == "1", "it uses the real Keychain")
        let service = "com.openstyle.app.native-dev.tests", dir = screen.dir, store = KeychainSecrets(screen.dir, service: service)
        defer { try? store.set(name: "a", value: nil) }
        XCTAssertNil(try store.get(name: "a"))
        for value in ["one", "", "two"] {
            try store.set(name: "a", value: value)
            XCTAssertEqual(try store.get(name: "a"), value)
            XCTAssertEqual(try KeychainSecrets(dir, service: service).get(name: "a"), value, "also after a new start")
        }
        try store.set(name: "a", value: nil)
        XCTAssertNil(try KeychainSecrets(dir, service: service).get(name: "a"))
        try store.set(name: "a", value: nil)
    }
}
