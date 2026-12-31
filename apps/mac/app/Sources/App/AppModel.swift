import AppKit
import Observation
import OpenstyleDesignSystem

enum Page: Int, CaseIterable {
    case home, dictations, vocabulary

    var title: String { ["Home", "Dictations", "Vocabulary"][rawValue] }
    var symbol: OSSymbol { [.home, .mic, .vocabulary][rawValue] }
}

/// The state of the app. The windows only show it, so it stays when they close.
@MainActor @Observable final class AppModel {
    let core: OpenstyleCore, devices: Devices, output: TextOutput, flow: DictationFlow
    let dictations: DictationsModel, vocabulary: VocabularyModel
    var page = Page.home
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
        (dictations, vocabulary) = (DictationsModel(core), VocabularyModel(core))
        flow.onSaved = { [weak self] in self?.dictations.load() }
        refresh()
    }

    /// Reads what can change outside this app or in the settings. The app calls it when it comes to the front.
    func refresh() {
        (microphoneAllowed, accessibilityAllowed) = (devices.microphoneAllowed(), devices.accessibilityAllowed())
        hasVoiceModel = ((try? core.defaultModel(kind: .voice)) ?? nil) != nil
        hotkeys = (try? core.dictationHotkeys()) ?? []
        listen()
    }

    /// Without the permission, the helper would start and hear nothing.
    private func listen() {
        let wanted = accessibilityAllowed ? hotkeys : []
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

    func open(_ page: Page) {
        self.page = page
        openWindow()
    }

    /// A dictation can work.
    var ready: Bool { microphoneAllowed == true && accessibilityAllowed && hasVoiceModel }

    /// The keys of the hotkey, for OSKeys.
    var caps: [String] { hotkeys.first.flatMap { OSHotkey(accelerator: $0.accelerator) }?.caps ?? [] }
    /// Press to start and press to stop, and not hold.
    var toggles: Bool { ((try? core.setting(key: "hotkey_mode")) ?? nil) == "toggle" }
    var hint: String { toggles ? "Press \(caps.joined()) to dictate" : "Hold \(caps.joined()) to dictate" }

    /// Before the app ends: what the person typed is saved, the other apps get their sound back, and no process stays.
    func stop() async {
        vocabulary.saveDraft()
        await flow.stop()
        stops.forEach { $0() }
        (stops, listening) = ([], [])
        await output.settle()
        await devices.releaseSound() // again, when the first one failed
    }
}
