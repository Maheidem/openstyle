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

    /// The old hotkey must not start a dictation while the person records a new one.
    func testNoGlobalHotkeyWhileOneIsRecorded() throws {
        show(.settings)
        XCTAssertNotNil(screen.mac.hotkeys["Control+Alt"])
        view.press("Hotkey")
        XCTAssertTrue(screen.mac.hotkeys.isEmpty)
        try view.picture("settings-records-hotkey")
        view.press("Cancel")
        XCTAssertNotNil(screen.mac.hotkeys["Control+Alt"])
        settings.set(hotkey: OSHotkey(accelerator: "Control+Shift+D"))
        XCTAssertEqual(Array(screen.mac.hotkeys.keys), ["Control+Shift+D"])
        XCTAssertEqual(stored("hotkey"), "Control+Shift+D")
        // The page goes away in the middle of it.
        view.press("Hotkey")
        XCTAssertTrue(screen.mac.hotkeys.isEmpty)
        show(.home)
        XCTAssertEqual(screen.mac.hotkeys.count, 1)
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

    /// Only with OPENSTYLE_KEYCHAIN=1: it writes one item of the tests into the Keychain and removes it.
    func testTheKeychain() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["OPENSTYLE_KEYCHAIN"] == "1", "it uses the real Keychain")
        let service = "com.openstyle.app.native-dev.tests", store = KeychainSecrets(service: service)
        defer { try? store.set(name: "a", value: nil) }
        XCTAssertNil(store.get(name: "a"))
        for value in ["one", "", "two"] {
            try store.set(name: "a", value: value)
            XCTAssertEqual(store.get(name: "a"), value)
            XCTAssertEqual(KeychainSecrets(service: service).get(name: "a"), value, "also after a new start")
        }
        try store.set(name: "a", value: nil)
        XCTAssertNil(KeychainSecrets(service: service).get(name: "a"))
        try store.set(name: "a", value: nil)
    }
}
