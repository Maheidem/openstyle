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
    // The meetings.
    /// What is in the field. It is stored when the person leaves it.
    var owner = ""
    @ObservationIgnored private var storedOwner = ""
    private(set) var findsSpeakers = true
    private(set) var enhances = false
    private(set) var writesTitles = true
    private(set) var hasLanguageModel = false
    /// Days that the sound of a meeting stays. 0: always.
    private(set) var soundDays = 30
    private(set) var longestHours = 4
    private(set) var usesCalendar = false
    /// Why the calendar does not work, and whether the settings of macOS can help.
    private(set) var calendarFault: (text: String, settings: Bool)?
    /// macOS is asked now.
    private(set) var asksCalendar = false
    /// The question before a shorter time for the sound.
    var shorterSound: Int?
    /// Where Ask changes things without a question.
    private(set) var askFolders: [AskFolder] = []
    private(set) var askHotkey: AskHotkey?
    /// It shows the calls of the AI models.
    private(set) var advanced = false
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
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?

    init(_ core: OpenstyleCore) {
        self.core = core
        allLanguages = core.languages()
        load()
    }

    /// The app ends: a name in the field is saved, and then nothing here asks the core.
    func close() {
        saveOwner()
        core = nil
        changed = {}
        (shorter, shorterSound, asksToClear, asksCalendar) = (nil, nil, false, false)
    }

    func load() {
        guard let core else { return }
        let text = { (key: String) in (try? core.setting(key: key)) ?? nil }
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
        // Another switch must not take away what the person types.
        let name = text("owner_name") ?? ""
        if owner == storedOwner { owner = name }
        storedOwner = name
        findsSpeakers = text("meeting_diarization_enabled") != "false"
        enhances = text("meeting_enhance_auto_run") == "true"
        writesTitles = text("meeting_auto_title") != "false"
        hasLanguageModel = ((try? core.defaultModel(kind: .llm)) ?? nil) != nil
        // As openstyle-db reads them.
        let days = (text("meeting_retention_days") ?? "").trimmingCharacters(in: .whitespaces).lowercased()
        soundDays = ["never", "0"].contains(days) ? 0 : Self.number(days, 3_650) ?? 30
        longestHours = Self.number((text("meeting_max_duration_hours") ?? "").trimmingCharacters(in: .whitespaces), 24) ?? 4
        usesCalendar = text("calendar_enabled") == "true"
        advanced = text("advanced_mode") == "true"
        askFolders = (try? core.askAllowedFolders()) ?? []
        askHotkey = try? core.askHotkey()
    }

    private static func number(_ text: String, _ most: Int) -> Int? { text.allSatisfy { $0.isASCII && $0.isNumber } ? Int(text).flatMap { (1 ... most).contains($0) ? $0 : nil } : nil }

    private func change(_ work: (OpenstyleCore) throws -> Void) {
        guard let core else { return }
        do { try work(core); fault = nil } catch { fault = DictationFlow.words(error) }
        cleared = nil
        load()
        changed()
    }

    private func set(_ values: [String: String?]) {
        change { for (key, value) in values { try $0.setSetting(key: key, value: value) } }
    }

    func set(hotkey: OSHotkey?) { if let hotkey { set(["hotkey": hotkey.accelerator]) } }
    func set(hotkey: OSHotkey?, for language: String) { change { try $0.setLanguageHotkey(language: language, accelerator: hotkey?.accelerator) } }
    func set(asksAnywhere: Bool) { set(["meeting_chat_enabled": String(asksAnywhere)]) }
    /// `nil`: the usual one.
    func set(askHotkey: OSHotkey?) { change { try $0.setAskHotkey(accelerator: askHotkey?.accelerator) } }
    /// It needs a key, and a dictation goes first.
    func isNotForAsk(_ keys: OSHotkey) -> Bool { keys.modifiers.isEmpty || keys.key == nil || isTaken(keys, except: "") }
    func askAgain(in folder: AskFolder) { change { try $0.disallowAskFolder(id: folder.id) } }
    func set(toggles: Bool) { set(["hotkey_mode": toggles ? "toggle" : "hold"]) }
    func set(translates: Bool) { set(["translate_mode": String(translates)]) }
    func set(pastes: Bool) { set(["output_mode": pastes ? "paste" : "clipboard"]) }
    func set(cues: Bool) { set(["sound_enabled": String(cues)]) }
    func set(sound: Sound) { set(["audio_playback_mode": sound.rawValue, "audio_ducking_enabled": String(sound == .duck)]) }
    func set(paused: Bool) { set(["history_paused": String(paused)]) }
    /// Asks first when dictations go away at once.
    func set(retention: Int) {
        guard let core else { return }
        fault = nil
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
        change { try $0.setOwnLanguages(codes: next) }
    }

    // MARK: the meetings

    func saveOwner() {
        let name = owner.trimmingCharacters(in: .whitespacesAndNewlines)
        owner = name
        guard core != nil, name != storedOwner else { return }
        set(["owner_name": name.isEmpty ? nil : name])
    }
    func set(findsSpeakers: Bool) { set(["meeting_diarization_enabled": String(findsSpeakers)]) }
    func set(enhances: Bool) { set(["meeting_enhance_auto_run": String(enhances)]) }
    func set(writesTitles: Bool) { set(["meeting_auto_title": String(writesTitles)]) }
    func set(longestHours: Int) { set(["meeting_max_duration_hours": String(longestHours)]) }
    func set(advanced: Bool) { set(["advanced_mode": String(advanced)]) }
    /// A shorter time takes sound away, so it asks first.
    func set(soundDays days: Int) { if days != 0, soundDays == 0 || days < soundDays { shorterSound = days } else { store(sound: days) } }
    func store(sound days: Int) { shorterSound = nil; set(["meeting_retention_days": days == 0 ? "never" : String(days)]) }

    /// macOS asks the person the first time. Without its yes, the calendar stays off.
    func set(usesCalendar on: Bool) async {
        guard let core else { return }
        calendarFault = nil
        guard on else { return set(["calendar_enabled": "false"]) }
        asksCalendar = true
        defer { asksCalendar = false }
        switch await core.calendarAccess(question: true) {
        case .allowed: set(["calendar_enabled": "true"])
        case let access: calendarFault = Self.words(access)
        }
    }

    /// The person can take the permission away in macOS later.
    func lookAtCalendar() async {
        guard usesCalendar, let core else { return }
        let access = await core.calendarAccess(question: false)
        if usesCalendar, self.core != nil { calendarFault = access == .allowed ? nil : Self.words(access) }
    }

    private static func words(_ access: CalendarAccess?) -> (String, Bool) {
        access == nil ? ("Openstyle could not reach the calendar. Try it again.", false) : ("macOS does not let Openstyle read your calendar. Allow full access in System Settings, then turn this on again.", true)
    }

    var soundTimes: [Int] { Self.with(soundDays, [30, 90, 0]) }
    var longestTimes: [Int] { Self.with(longestHours, [2, 4, 8, 12, 24]) }
    /// Also the stored number, when it is another one.
    private static func with(_ own: Int, _ all: [Int]) -> [Int] { all.contains(own) ? all : [own] + all }

    func clearHistory() {
        var count: UInt32 = 0
        change { count = try $0.clearHistory() }
        if core != nil, fault == nil { cleared = count == 1 ? "1 dictation deleted" : "\(count) dictations deleted" }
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
