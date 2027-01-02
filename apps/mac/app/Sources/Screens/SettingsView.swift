import OpenstyleDesignSystem
import SwiftUI

struct SettingsView: View {
    let app: AppModel
    let model: SettingsModel
    @State private var choosesLanguage = false
    @FocusState private var writesName: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Settings").task { await model.lookAtCalendar() }
            if let fault = model.fault { OSNotice(fault, tone: .destructive) }
            OSSection("Dictation") { OSList(framed: false) { dictation } }
            OSSection("Languages") { OSList(framed: false) { languages } }
            OSSection("Meetings") { OSList(framed: false) { meetings } }
            OSSection("Ask") { OSList(framed: false) { ask } }
            OSSection("Agents (MCP)") { agents }
            OSSection("Permissions") { OSList(framed: false) { permissions } }
            OSSection("History") { OSList(framed: false) { history } }
            OSSection("General") {
                OSList(framed: false) {
                    OSSettingRow("First steps", note: "Go through them again. Nothing changes by itself.") { OSButton("Show again", size: .sm) { app.setup = .welcome } }
                    OSSettingRow("Advanced mode", note: "Shows the calls of the AI models in each meeting.") { OSToggle("Advanced mode", isOn: Binding { model.advanced } set: { model.set(advanced: $0) }, labelHidden: true) }
                    OSSettingRow("Theme", note: "Light, dark, or the look of your Mac.") {
                        OSSegments("Theme", selection: Binding { model.theme } set: { model.set(theme: $0) }, options: [(.system, "System"), (.light, "Light"), (.dark, "Dark")])
                    }
                }
            }
        }
    }

    @ViewBuilder private var dictation: some View {
        OSSettingRow("Shortcut", note: model.toggles ? "Press it to start, and press it again to stop." : "Hold it to speak, and let it go to get the text.") {
            OSHotkeyRecorder("Shortcut", hotkey: Binding { model.hotkey } set: { model.set(hotkey: $0) }, texts: texts(model.hotkey), isTaken: { model.isTaken($0, except: nil) }, onRecording: { app.records($0, for: nil) })
        }
        OSSettingRow("Activation") {
            OSSegments("Activation", selection: Binding { model.toggles } set: { model.set(toggles: $0) }, options: [(false, "Hold"), (true, "Toggle")])
        }
        OSSettingRow("Text goes to", note: model.pastes ? "Openstyle pastes the text into the app in front." : "Openstyle copies the text. You paste it.") {
            OSSegments("Text goes to", selection: Binding { model.pastes } set: { model.set(pastes: $0) }, options: [(true, "App in front"), (false, "Clipboard")])
        }
        OSSettingRow("Other sound", note: "What happens to music and videos while you speak.") {
            OSSegments("Other sound", selection: Binding { model.sound } set: { model.set(sound: $0) }, options: [(.off, "Keep"), (.duck, "Quieter"), (.pause, "Pause")])
        }
        OSSettingRow("Sounds of Openstyle", note: "A soft tone at the start and at the end of a recording.") { OSToggle("Sounds of Openstyle", isOn: Binding { model.cues } set: { model.set(cues: $0) }, labelHidden: true) }
    }

    @ViewBuilder private var languages: some View {
        OSSettingRow("Languages you speak", note: model.languageNote, stacked: true) {
            OSFlow {
                ForEach(model.languages, id: \.self) { code in OSToken(model.name(code), removeLabel: "Remove \(model.name(code))") { model.choose(code) } }
                if model.languages.count < SettingsModel.mostLanguages {
                    OSButton("Add language", symbol: .add, size: .sm) { choosesLanguage = true }
                        .osPopover(isPresented: $choosesLanguage) {
                            OSChoiceList(search: "Search languages", clear: "Clear search", empty: "No language matches", options: model.allLanguages.map { ($0.code, $0.name) }, selected: Set(model.languages)) {
                                model.choose($0)
                                choosesLanguage = false
                            }
                        }
                }
            }
        }
        if model.languages.count == 1 {
            OSSettingRow("Translate", note: "Write in \(model.name(model.languages[0])) also when you speak another language.") { OSToggle("Translate", isOn: Binding { model.translates } set: { model.set(translates: $0) }, labelHidden: true) }
        }
        // With one language there is nothing to choose with a hotkey.
        if model.languages.count > 1 {
            ForEach(model.languages, id: \.self) { code in
                OSSettingRow("Dictate in \(model.name(code))", note: "Optional. Only for this language.") {
                    OSHotkeyRecorder("Shortcut for \(model.name(code))", hotkey: Binding { model.languageHotkeys[code] } set: { model.set(hotkey: $0, for: code) }, texts: texts(model.languageHotkeys[code]), canClear: true, isTaken: { model.isTaken($0, except: code) }, onRecording: { app.records($0, for: code) })
                }
            }
        }
    }

    @ViewBuilder private var meetings: some View {
        OSSettingRow("Your name", note: "Openstyle writes it correctly in the transcript. If you use an online model, its provider gets the name too.") {
            OSTextField("Your name", text: Binding { model.owner } set: { model.owner = $0 }, prompt: "For example: Ana Silva").frame(width: 220)
                .focused($writesName)
                .onSubmit { model.saveOwner() }
                .onChange(of: writesName) { if !writesName { model.saveOwner() } }
                .onDisappear { model.saveOwner() }
        }
        OSSettingRow("Use my calendar", note: "Links a recording to the event that runs. Openstyle only reads your calendar. macOS asks you first.", stacked: model.calendarFault != nil) {
            VStack(alignment: .leading, spacing: OSSpace.space2) {
                OSToggle("Use my calendar", isOn: Binding { model.usesCalendar } set: { on in Task { await model.set(usesCalendar: on) } }, labelHidden: true).disabled(model.asksCalendar)
                if let fault = model.calendarFault {
                    OSNotice(fault.text, tone: .warning) { if fault.settings { OSButton("Open System Settings", size: .xs) { app.devices.openSettings(.calendar) } } }
                }
            }
        }
        OSSettingRow("Find the speakers", note: "Says who spoke in the sound of the Mac, after the transcription.") { OSToggle("Find the speakers", isOn: Binding { model.findsSpeakers } set: { model.set(findsSpeakers: $0) }, labelHidden: true) }
        OSSettingRow("Enhance by itself", note: model.hasLanguageModel ? "Each new transcript gets corrections, names and a summary at once." : "First choose an AI model in Models.") {
            OSToggle("Enhance by itself", isOn: Binding { model.enhances } set: { model.set(enhances: $0) }, labelHidden: true).disabled(!model.hasLanguageModel && !model.enhances)
        }
        OSSettingRow("Write titles", note: "After a summary, a meeting without a title gets one. A title that you typed stays.") { OSToggle("Write titles", isOn: Binding { model.writesTitles } set: { model.set(writesTitles: $0) }, labelHidden: true) }
        OSSettingRow("Longest recording", note: "Then it stops by itself and is saved.") {
            OSSelect("Longest recording", selection: Binding { model.longestHours } set: { model.set(longestHours: $0) }, options: model.longestTimes.map { ($0, $0 == 1 ? "1 hour" : "\($0) hours") })
        }
        OSSettingRow("Delete the sound of meetings", note: "The transcripts and the summaries stay.") {
            OSSelect("Delete the sound of meetings", selection: Binding { model.soundDays } set: { model.set(soundDays: $0) }, options: model.soundTimes.map { ($0, $0 == 0 ? "Never" : $0 == 1 ? "After 1 day" : "After \($0) days") })
        }
    }

    @ViewBuilder private var permissions: some View {
        OSSettingRow("Microphone", note: "To hear your voice.") {
            if app.microphoneAllowed == true { OSStatus("Allowed", tone: .success) } else {
                OSButton(app.microphoneAllowed == nil ? "Allow microphone" : "Open System Settings", size: .sm) { Task { await app.allowMicrophone() } }
            }
        }
        OSSettingRow("Accessibility", note: "To hear the shortcut and to paste into other apps.") {
            if app.accessibilityAllowed { OSStatus("Allowed", tone: .success) } else {
                OSButton("Open Accessibility settings", size: .sm) { app.devices.openSettings(.accessibility) }
            }
        }
    }

    @ViewBuilder private var history: some View {
        OSSettingRow("Pause the history", note: "New dictations are not saved until you turn this off.") { OSToggle("Pause the history", isOn: Binding { model.paused } set: { model.set(paused: $0) }, labelHidden: true) }
        OSSettingRow("Delete old dictations", note: "Openstyle deletes them when they are older than this.") {
            OSSelect("Delete old dictations", selection: Binding { model.retention } set: { model.set(retention: $0) }, options: model.retentions.map { ($0, $0 == 0 ? "Never" : $0 == 1 ? "After 1 day" : "After \($0) days") })
        }
        OSSettingRow("All dictations", note: "You cannot get them back.") {
            HStack(spacing: OSSpace.space3) {
                OSButton("Delete all…", symbol: .trash, kind: .destructive, size: .sm) { model.asksToClear = true }
                if let cleared = model.cleared { OSStatus(cleared, tone: .success) }
            }
        }
    }

    /// The words of the recorder. An empty one says "Set".
    @ViewBuilder private var ask: some View {
        OSSettingRow("Ask from any app", note: "A shortcut opens a small window for a question about your meetings.") { OSToggle("Ask from any app", isOn: Binding { model.askHotkey?.isOn == true } set: { model.set(asksAnywhere: $0) }, labelHidden: true) }
        if let hotkey = model.askHotkey, hotkey.isOn {
            let keys = OSHotkey(accelerator: hotkey.accelerator), works = !hotkey.isTaken && !app.askHotkeyFault && app.accessibilityAllowed
            OSSettingRow("Shortcut for Ask", note: !works ? nil : hotkey.after.isEmpty ? "Press it again to close the window." : "A dictation starts a moment later, because its shortcut begins with the same keys.") {
                VStack(alignment: .leading, spacing: OSSpace.space2) {
                    OSHotkeyRecorder("Shortcut for Ask", hotkey: Binding { keys } set: { model.set(askHotkey: $0) }, texts: .init(change: "Change", clear: "Use ⌃⌥K", cancel: "Cancel", press: "Press the keys. Esc cancels", release: "Let go to save", needsModifier: "Add a modifier", taken: "Use a modifier and a key that no dictation has"), canClear: keys?.caps != ["⌃", "⌥", "K"], isTaken: { model.isNotForAsk($0) }, onRecording: { app.records($0, for: "ask") })
                    if hotkey.isTaken { OSNotice("A dictation has this shortcut now, so it does not open Ask.", tone: .warning) } else if !app.accessibilityAllowed {
                        OSNotice("Turn on Accessibility. This shortcut needs it.", tone: .warning) { OSButton("Open Accessibility settings", size: .sm) { app.devices.openSettings(.accessibility) } }
                    } else if app.askHotkeyFault { OSNotice("This shortcut does not work now. Openstyle tries it again.", tone: .warning) }
                }
            }
        }
        if !model.askFolders.isEmpty {
            OSSettingRow("Changes without a question", note: "In these folders and the folders in them, Ask changes titles, tags, folders, speakers and tasks at once.", stacked: true) {
                OSFlow { ForEach(model.askFolders, id: \.id) { folder in OSToken(folder.name, removeLabel: "Ask me again in \(folder.name)") { model.askAgain(in: folder) } } }
            }
        }
    }

    @ViewBuilder private var agents: some View {
        let agents = app.agents
        OSList(framed: false) {
            OSSettingRow("Agent access", note: "Lets AI apps on this Mac work with Openstyle.") {
                HStack(spacing: OSSpace.space3) {
                    OSToggle("Agent access", isOn: Binding { agents.isOn } set: { agents.set(on: $0) }, labelHidden: true)
                    if agents.isOn, agents.fault == nil { OSStatus("Ready", tone: .success) }
                }
            }
        }
        if agents.isOn, let fault = agents.fault { OSNotice(fault, tone: .warning) { OSButton("Try again", size: .xs) { agents.connect() } } }
        AgentsNote()
        AgentRows(app: app, model: agents)
    }

    private func texts(_ shortcut: OSHotkey?) -> OSHotkeyRecorder.Texts {
        .init(change: shortcut == nil ? "Set" : "Change", clear: "Clear", cancel: "Cancel", press: "Press the keys. Esc cancels", release: "Let go to save", needsModifier: "Add a modifier", taken: "Another dictation shortcut uses these keys")
    }
}
