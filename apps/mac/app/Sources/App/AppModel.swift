import AppKit
import Observation
import OpenstyleDesignSystem

enum Page: Int, CaseIterable {
    case home, dictations, meetings, ask, people, importing, vocabulary, tone, models, settings, help

    var title: String { ["Home", "Dictations", "Meetings", "Ask", "People", "Import", "Vocabulary", "Cleanup", "Models", "Settings", "Help"][rawValue] }
    /// With ⌘. ⌘, opens the settings as in each app of the Mac.
    var key: String? { ["1", "2", "3", "4", "5", "6", "7", "8", "9", ",", nil][rawValue] }
    /// At the bottom of the sidebar.
    var isLast: Bool { self == .settings || self == .help }
    var symbol: OSSymbol { [.home, .mic, .meetings, .ask, .people, .importFile, .vocabulary, .tone, .models, .settings, .help][rawValue] }
}

/// The state of the app. The windows only show it, so it stays when they close.
@MainActor @Observable final class AppModel {
    let core: OpenstyleCore, devices: Devices, output: TextOutput, flow: DictationFlow, meeting: MeetingFlow
    let dictations: DictationsModel, vocabulary: VocabularyModel, tone: ToneModel, settings: SettingsModel, models: ModelsModel, meetings: MeetingsModel, people: PeopleModel, ask: AskModel, imports: ImportModel, agents: AgentsModel
    /// The question in the small window over the other apps.
    let quick: AskModel
    /// The sound of a meeting does not go on without its page.
    var page = Page.home { didSet { if page != .meetings { meetings.page?.quiet() }; if page != .people { people.quiet() } } }
    /// The step of the first run. `nil`: the normal window.
    var setup: SetupView.Step? { didSet { if let setup, setup.rawValue >= SetupView.Step.model.rawValue, agents.rows == nil { agents.look() } } }
    private(set) var hotkeys: [DictationHotkey] = []
    private(set) var microphoneAllowed: Bool?
    private(set) var accessibilityAllowed = false
    private(set) var hasVoiceModel = false
    /// The hotkey does not work now.
    private(set) var hotkeyFault = false
    /// The main window. The tray calls it.
    @ObservationIgnored var openWindow: () -> Void = {}
    /// The main window is there.
    @ObservationIgnored var hasWindow: () -> Bool = { false }
    /// The hotkey of Ask does not work now.
    private(set) var askHotkeyFault = false
    @ObservationIgnored var toggleBubble: () -> Void = {}
    @ObservationIgnored var closeBubble: () -> Void = {}
    /// The small window closed before its answer was complete.
    @ObservationIgnored private var isUnseen = false
    @ObservationIgnored private var isHandedOver = false
    @ObservationIgnored private var stops: [() -> Void] = []
    /// What the app listens to. `ask`: the hotkey for the small window.
    private struct Listening: Equatable { var all: [DictationHotkey] = [], ask: AskHotkey? }
    @ObservationIgnored private var listening = Listening()
    @ObservationIgnored private let hold = HotkeyGuard()

    init(_ core: OpenstyleCore, _ devices: Devices) {
        (self.core, self.devices) = (core, devices)
        output = TextOutput(devices.board, press: devices.paste)
        flow = DictationFlow(core, devices, output)
        meeting = MeetingFlow(core, microphoneAllowed: devices.microphoneAllowed)
        meetings = MeetingsModel(core, player: devices.player)
        people = PeopleModel(core, player: devices.samples())
        ask = AskModel(core, board: devices.board)
        quick = AskModel(core, board: devices.board)
        (dictations, vocabulary) = (DictationsModel(core), VocabularyModel(core))
        (imports, agents) = (ImportModel(core), AgentsModel(core))
        (tone, settings, models) = (ToneModel(core, devices), SettingsModel(core), ModelsModel(core))
        setup = ((try? core.setting(key: "native_setup_done")) ?? nil) == "true" ? nil : .welcome
        models.changed = { [weak self] in self?.refresh(); self?.tone.load() }
        settings.changed = { [weak self] in self?.settingsChanged() }
        meetings.inSight = { [weak self] in self?.page == .meetings }
        meeting.onChanged = { [weak self] in self?.meetings.load() }
        for model in [ask, quick] { model.onChanged = { [weak self] in self?.meetings.load(); self?.settings.load() } }
        meeting.onStart = { [weak self] in self?.meetings.page?.quiet(); self?.people.quiet() }
        meeting.onAttention = { [weak self] in self?.open(.meetings) }
        flow.onSaved = { [weak self] in self?.dictations.load() }
        imports.onSaved = { [weak self] in self?.dictations.load() }
        refresh()
        agents.open = { [weak self] in
            do { try core.openToAgents(listener: AgentCalls { self?.agentChanged() }) } catch { return DictationFlow.words(error) }
            return nil
        }
        agents.onOff = { [weak self] in self?.agentChanged() }
        agents.connect()
    }

    @ObservationIgnored private var fresh: Task<Void, Never>?
    /// An agent changed something. Many changes at once are one new look. What the person types stays.
    private func agentChanged() {
        if stopped || fresh != nil { return }
        fresh = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(200))
            guard let self, !Task.isCancelled else { return }
            fresh = nil
            settings.load()
            settingsChanged()
            (tone.load(), vocabulary.load(), meetings.load(), people.load(), ask.load())
            models.load()
        }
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
        var wanted = Listening()
        if accessibilityAllowed, !recordsHotkey {
            wanted = Listening(all: hotkeys, ask: (try? core.askHotkey()).flatMap { $0.isOn && !$0.isTaken ? $0 : nil })
        }
        guard wanted != listening else { return }
        stops.forEach { $0() }
        hold.cancel() // the key-up would never come
        (listening, hotkeyFault, askHotkeyFault) = (wanted, false, false)
        stops = wanted.all.map { hotkey in
            devices.listen(hotkey.accelerator, HotkeyCalls(key: { [weak self] in self?.dictationKey(down: $0, hotkey) }, fault: { [weak self] in
                if hotkey.language == nil { self?.hotkeyFault = $0 != nil }
            }))
        }
        if let ask = wanted.ask {
            stops.append(devices.listen(ask.accelerator, HotkeyCalls(key: { [weak self] in if $0 { self?.askKey() } }, fault: { [weak self] in
                self?.askHotkeyFault = $0 != nil
                if $0 != nil { self?.hold.release() } // the last key cannot come
            })))
        }
    }

    private func dictationKey(down: Bool, _ hotkey: DictationHotkey) {
        let waits = !askHotkeyFault && listening.ask?.after.contains(hotkey.accelerator) == true
        // The end of a dictation never waits.
        if down, waits, !flow.recording { return hold.hold { [weak self] in self?.flow.key(down: true, language: hotkey.language) } }
        hold.release()
        flow.key(down: down, language: hotkey.language)
    }

    /// A dictation that runs keeps its keys.
    private func askKey() { if hold.cancel() || !flow.recording { toggleBubble() } }

    /// What the person looks at: the open meeting or folder, else all meetings.
    var inSight: AskScope {
        guard page == .meetings, hasWindow() else { return .all }
        return switch meetings.open {
        case let .meeting(id): .meeting(id: id)
        case let .folder(id): .folder(id: id)
        case .nothing: .all
        }
    }
    /// The same conversation with all its room. A question that did not go yet comes along. The small window closes when the main one gets the keyboard.
    func openInAsk() {
        ask.show(quick.scope)
        ask.open(quick.open)
        // What the person wrote on the page stays there, and the other words stay in the small window.
        if quick.hasText, !ask.hasText { (ask.text, quick.text) = (quick.text, "") }
        isHandedOver = true
        open(.ask)
    }
    /// The page can show what the small window wrote.
    func bubbleClosed() {
        // The page has the conversation now, so the small window lets it go.
        if isHandedOver { quick.open(nil) }
        (isUnseen, isHandedOver) = (quick.isBusy, false)
        if page == .ask { ask.load() }
    }
    /// The small window opens. An answer that still comes, or that ended without the window, is there first.
    func beginQuick() {
        if !quick.isBusy, !isUnseen || quick.open == nil { quick.begin(inSight) }
        isUnseen = false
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
        fresh?.cancel()
        hold.cancel()
        closeBubble()
        quick.close()
        rearm?.cancel()
        meeting.close()
        meetings.close()
        models.close()
        people.close()
        ask.close()
        imports.close()
        agents.close()
        // These save first what the person typed.
        settings.close()
        vocabulary.close()
        tone.close()
        await flow.stop() // it can save a dictation
        dictations.close()
        stops.forEach { $0() }
        (stops, listening) = ([], Listening())
        await output.settle()
        await devices.releaseSound() // again, when the first one failed
    }
}

/// The calls of Rust, on the main thread.
private final class AgentCalls: AgentListener {
    private let onChange: @MainActor () -> Void
    init(_ onChange: @escaping @MainActor () -> Void) { self.onChange = onChange }
    func changed() { DispatchQueue.main.async { MainActor.assumeIsolated { self.onChange() } } }
}
