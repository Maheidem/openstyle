import AppKit
import Observation
import OpenstyleDesignSystem

/// What the settings page reads and changes. Each change is stored at once.
@MainActor @Observable final class SettingsModel {
    enum Theme: String, CaseIterable {
        case system, light, dark
        var look: NSAppearance.Name? { [.system: nil, .light: .aqua, .dark: .darkAqua][self] ?? nil }
    }
    enum Sound: String { case off, duck, pause }

    private(set) var hotkey: OSHotkey?
    private(set) var toggles = false
    private(set) var languages: [String] = []
    private(set) var languageHotkeys: [String: OSHotkey] = [:]
    private(set) var translates = false
    private(set) var pastes = true
    private(set) var cues = true
    private(set) var sound = Sound.off
    private(set) var paused = false
    /// Days. 0: never.
    private(set) var retention = 0
    private(set) var theme = Theme.system
    private(set) var fault: String?
    /// After "Delete all".
    private(set) var cleared: String?
    var asksToClear = false
    /// The question before a shorter time: the days, and the dictations that go away now.
    var shorter: (days: Int, count: Int)?
    let allLanguages: [Language]
    static let mostLanguages = 5
    /// The other parts of the app read their settings again.
    @ObservationIgnored var changed: () -> Void = {}
    private let core: OpenstyleCore

    init(_ core: OpenstyleCore) {
        self.core = core
        allLanguages = core.languages()
        load()
    }

    func load() {
        let text = { [core] (key: String) in (try? core.setting(key: key)) ?? nil }
        let all = (try? core.dictationHotkeys()) ?? []
        hotkey = all.first.flatMap { OSHotkey(accelerator: $0.accelerator) }
        languageHotkeys = all.reduce(into: [:]) { found, one in
            if let language = one.language { found[language] = OSHotkey(accelerator: one.accelerator) }
        }
        toggles = text("hotkey_mode") == "toggle"
        languages = (try? core.ownLanguages()) ?? []
        translates = text("translate_mode") == "true"
        pastes = text("output_mode") != "clipboard"
        cues = text("sound_enabled") != "false"
        // The new setting first, then the two old ones: as DictationFlow reads them.
        sound = text("audio_playback_mode").map { Sound(rawValue: $0) ?? .off } ?? (text("pause_playback_while_recording") == "true" ? .pause : text("audio_ducking_enabled") == "true" ? .duck : .off)
        paused = text("history_paused") == "true"
        retention = text("history_retention_days").flatMap { Int($0.trimmingCharacters(in: .whitespaces)) } ?? 0
        theme = text("theme").flatMap(Theme.init) ?? .system
    }

    private func change(_ work: () throws -> Void) {
        do { try work(); fault = nil } catch { fault = DictationFlow.words(error) }
        cleared = nil
        load()
        changed()
    }

    private func set(_ values: [String: String?]) {
        change { for (key, value) in values { try core.setSetting(key: key, value: value) } }
    }

    func set(hotkey: OSHotkey?) { if let hotkey { set(["hotkey": hotkey.accelerator]) } }
    func set(hotkey: OSHotkey?, for language: String) { change { try core.setLanguageHotkey(language: language, accelerator: hotkey?.accelerator) } }
    func set(toggles: Bool) { set(["hotkey_mode": toggles ? "toggle" : "hold"]) }
    func set(translates: Bool) { set(["translate_mode": String(translates)]) }
    func set(pastes: Bool) { set(["output_mode": pastes ? "paste" : "clipboard"]) }
    func set(cues: Bool) { set(["sound_enabled": String(cues)]) }
    func set(sound: Sound) { set(["audio_playback_mode": sound.rawValue, "audio_ducking_enabled": String(sound == .duck)]) }
    func set(paused: Bool) { set(["history_paused": String(paused)]) }
    /// Asks first when dictations go away at once.
    func set(retention: Int) {
        do {
            let count = retention == 0 ? 0 : try core.dictationsOlderThan(days: UInt32(retention))
            if count > 0 { shorter = (retention, Int(count)) } else { store(retention) }
        } catch { fault = DictationFlow.words(error) } // not known is not 0, so nothing is saved
    }

    /// The person said yes.
    func shorten(to days: Int) { shorter = nil; store(days) }

    private func store(_ days: Int) { set(["history_retention_days": days == 0 ? nil : String(days)]) }
    func set(theme: Theme) { set(["theme": theme.rawValue]) }

    /// Adds the language, or takes it away.
    func choose(_ language: String) {
        let next = languages.contains(language) ? languages.filter { $0 != language } : languages + [language]
        change { try core.setOwnLanguages(codes: next) }
    }

    func clearHistory() {
        var count: UInt32 = 0
        change { count = try core.clearHistory() }
        if fault == nil { cleared = count == 1 ? "1 dictation deleted" : "\(count) dictations deleted" }
    }

    func name(_ language: String) -> String { allLanguages.first { $0.code == language }?.name ?? language }

    /// Another dictation hotkey has these keys, in any order. `language`: `nil` for the main one.
    func isTaken(_ keys: OSHotkey, except language: String?) -> Bool {
        (language != nil && keys == hotkey) || languageHotkeys.contains { $0.key != language && $0.value == keys }
    }

    /// The days that a person can choose, and the stored number when it is another one.
    var retentions: [Int] { ([0, 7, 30, 90] + [retention]).reduce(into: []) { if !$0.contains($1) { $0.append($1) } } }

    var languageNote: String {
        switch languages.count {
        case 0: "Detected for each dictation."
        case 1 where translates: "Always written in \(name(languages[0])), whatever you speak."
        case 1: "Tuned for \(name(languages[0])). If you speak another language, you get that one."
        default: "Tuned for these languages. Speak any of them."
        }
    }
}
