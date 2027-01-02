import AppKit
import Observation
import OpenstyleDesignSystem

enum Page: Int, CaseIterable {
    case home, dictations, meetings, ask, people, vocabulary, tone, models, settings

    var title: String { ["Home", "Dictations", "Meetings", "Ask", "People", "Vocabulary", "Cleanup", "Models", "Settings"][rawValue] }
    /// With ⌘. ⌘6 is free for the next page, and ⌘, opens the settings as in each app of the Mac.
    var key: String { ["1", "2", "3", "4", "5", "7", "8", "9", ","][rawValue] }
    var symbol: OSSymbol { [.home, .mic, .meetings, .ask, .people, .vocabulary, .tone, .models, .settings][rawValue] }
}

/// The state of the app. The windows only show it, so it stays when they close.
@MainActor @Observable final class AppModel {
    let core: OpenstyleCore, devices: Devices, output: TextOutput, flow: DictationFlow, meeting: MeetingFlow
    let dictations: DictationsModel, vocabulary: VocabularyModel, tone: ToneModel, settings: SettingsModel, models: ModelsModel, meetings: MeetingsModel, people: PeopleModel, ask: AskModel
    /// The sound of a meeting does not go on without its page.
    var page = Page.home { didSet { if page != .meetings { meetings.page?.quiet() }; if page != .people { people.quiet() } } }
    /// The step of the first run. `nil`: the normal window.
    var setup: SetupView.Step?
    private(set) var hotkeys: [DictationHotkey] = []
    private(set) var microphoneAllowed: Bool?
    private(set) var accessibilityAllowed = false
    private(set) var hasVoiceModel = false
    /// The hotkey does not work now.
    private(set) var hotkeyFault = false
    /// The main window. The tray calls it.
    @ObservationIgnored var openWindow: () -> Void = {}
    @ObservationIgnored private var stops: [() -> Void] = []
    @ObservationIgnored private var listening: [DictationHotkey] = []

    init(_ core: OpenstyleCore, _ devices: Devices) {
        (self.core, self.devices) = (core, devices)
        output = TextOutput(devices.board, press: devices.paste)
        flow = DictationFlow(core, devices, output)
        meeting = MeetingFlow(core, microphoneAllowed: devices.microphoneAllowed)
        meetings = MeetingsModel(core, player: devices.player)
        people = PeopleModel(core, player: devices.samples())
        ask = AskModel(core, board: devices.board)
        (dictations, vocabulary) = (DictationsModel(core), VocabularyModel(core))
        (tone, settings, models) = (ToneModel(core, devices), SettingsModel(core), ModelsModel(core))
        setup = ((try? core.setting(key: "native_setup_done")) ?? nil) == "true" ? nil : .welcome
        models.changed = { [weak self] in self?.refresh(); self?.tone.load() }
        settings.changed = { [weak self] in self?.settingsChanged() }
        meetings.inSight = { [weak self] in self?.page == .meetings }
        meeting.onChanged = { [weak self] in self?.meetings.load() }
        ask.onChanged = { [weak self] in self?.meetings.load(); self?.settings.load() }
        meeting.onStart = { [weak self] in self?.meetings.page?.quiet(); self?.people.quiet() }
        meeting.onAttention = { [weak self] in self?.open(.meetings) }
        flow.onSaved = { [weak self] in self?.dictations.load() }
        refresh()
    }

    /// The person comes back to the app, perhaps after a change in System Settings or in the Keychain.
    func comeBack() { refresh(); models.askKeychainAgain() }

    /// Reads what can change outside this app or in the settings. The app calls it when it comes to the front.
    func refresh() {
        if stopped { return }
        (microphoneAllowed, accessibilityAllowed) = (devices.microphoneAllowed(), devices.accessibilityAllowed())
        hasVoiceModel = ((try? core.defaultModel(kind: .voice)) ?? nil) != nil
        hotkeys = (try? core.dictationHotkeys()) ?? []
        listen()
    }

    private func settingsChanged() {
        refresh()
        showTheme()
        dictations.load()
    }

    /// The look of all windows. `nil`: that of macOS.
    func showTheme() { NSApp.appearance = settings.theme.look.flatMap(NSAppearance.init) }

    /// While the person records a hotkey, the old one must not start a dictation.
    var recordsHotkey: Bool { !recorders.isEmpty }
    /// The recorders that are open, each with its language. `nil`: the one for all languages.
    private var recorders: Set<String?> = [] { didSet {
        rearm?.cancel()
        // A change from one recorder to another is empty for a moment. So the hotkeys come back only in the next turn.
        if recorders.isEmpty { rearm = Task { [weak self] in if !Task.isCancelled { self?.listen() } } } else { listen() }
    } }
    @ObservationIgnored private var rearm: Task<Void, Never>?
    @ObservationIgnored private var stopped = false

    func records(_ on: Bool, for language: String?) {
        if on { recorders.insert(language) } else { recorders.remove(language) }
    }

    /// Without the permission, the helper would start and hear nothing.
    private func listen() {
        if stopped { return }
        let wanted = accessibilityAllowed && !recordsHotkey ? hotkeys : []
        guard wanted != listening else { return }
        stops.forEach { $0() }
        (listening, hotkeyFault) = (wanted, false)
        stops = wanted.map { hotkey in
            devices.listen(hotkey.accelerator, HotkeyCalls(key: { [weak self] in self?.flow.key(down: $0, language: hotkey.language) }, fault: { [weak self] in
                if hotkey.language == nil { self?.hotkeyFault = $0 != nil }
            }))
        }
    }

    func allowMicrophone() async {
        if microphoneAllowed == nil { microphoneAllowed = await devices.askForMicrophone() } else { devices.openSettings(.microphone) }
    }

    func finishSetup() {
        if stopped { return }
        try? core.setSetting(key: "native_setup_done", value: "true")
        (setup, page) = (nil, .home)
    }

    /// From another page, with its way to the meeting.
    func show(meeting id: String) { page = .meetings; meetings.show(meeting: id) }

    /// The place behind a mark of an answer.
    func show(_ source: AskSource) { if source.isThere { page = .meetings; meetings.show(source) } }
    func show(source label: String, of message: AskMessage) { if let source = message.sources.first(where: { $0.label == label }) { show(source) } }
    /// Goes to the page for questions, from a meeting, a folder or a person.
    func ask(about scope: AskScope, draft: String = "") { ask.begin(scope, draft: draft); page = .ask }

    func open(_ page: Page) {
        self.page = page
        openWindow()
    }

    /// A dictation can work.
    var ready: Bool { microphoneAllowed == true && accessibilityAllowed && hasVoiceModel }

    /// The keys of the hotkey, for OSKeys.
    var caps: [String] { hotkeys.first.flatMap { OSHotkey(accelerator: $0.accelerator) }?.caps ?? [] }
    /// Press to start and press to stop, and not hold.
    var toggles: Bool { !stopped && ((try? core.setting(key: "hotkey_mode")) ?? nil) == "toggle" }
    var hint: String { toggles ? "Press \(caps.joined()) to dictate" : "Hold \(caps.joined()) to dictate" }

    /// Before the app ends: what the person typed is saved, the other apps get their sound back, and no process stays.
    func stop() async {
        stopped = true // nothing listens again while the rest ends
        rearm?.cancel()
        meeting.close()
        meetings.close()
        models.close()
        people.close()
        ask.close()
        // These save first what the person typed.
        settings.close()
        vocabulary.close()
        tone.close()
        await flow.stop() // it can save a dictation
        dictations.close()
        stops.forEach { $0() }
        (stops, listening) = ([], [])
        await output.settle()
        await devices.releaseSound() // again, when the first one failed
    }
}
