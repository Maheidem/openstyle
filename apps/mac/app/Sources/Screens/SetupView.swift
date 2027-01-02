import OpenstyleDesignSystem
import SwiftUI

/// The first run: five short steps. Each one can wait, and all of it is also in the settings.
struct SetupView: View {
    enum Step: Int, CaseIterable {
        case welcome, language, permissions, model, ready
        var name: String { ["Welcome", "Language", "Permissions", "Voice model", "Ready"][rawValue] }
    }

    let app: AppModel
    @State private var choosesLanguage = false

    var body: some View {
        let step = app.setup ?? .welcome
        OSPage(width: .narrow) {
            VStack(alignment: .leading, spacing: OSSpace.space5) {
                OSSteps(step: step.rawValue + 1, of: Step.allCases.count, text: "Step \(step.rawValue + 1) of \(Step.allCases.count) · \(step.name)")
                switch step {
                case .welcome: welcome
                case .language: language
                case .permissions: permissions
                case .model: voice
                case .ready: ready
                }
                HStack(spacing: OSSpace.space2) {
                    if step != .welcome { OSButton("Back") { app.setup = Step(rawValue: step.rawValue - 1) } }
                    Spacer(minLength: 0)
                    if step == .ready { OSButton("Open Openstyle", kind: .primary) { app.finishSetup() } } else {
                        OSButton("Finish later", kind: .ghost) { app.finishSetup() }
                        OSButton(step == .welcome ? "Start" : "Continue", kind: .primary) { app.setup = Step(rawValue: step.rawValue + 1) }.keyboardShortcut(.defaultAction)
                    }
                }
            }
        }
        .id(step) // each step starts at its top
    }

    @ViewBuilder private var welcome: some View {
        OSPageHeader("Talk. Openstyle writes.", subtitle: "Hold a key, speak, and the text appears in any app. Your voice can stay on this Mac.")
        OSList {
            OSRow("Say which languages you speak", symbol: .language)
            OSRow("Allow the microphone and the paste", symbol: .accessibility)
            OSRow("Choose what turns your voice into text", symbol: .models)
        }
        Text("You can change everything later. Nothing downloads before you say so.").osText(.caption, OSColor.Neutral.mutedForeground)
    }

    @ViewBuilder private var language: some View {
        let settings = app.settings
        OSPageHeader("Which languages do you speak?", subtitle: "Choose up to \(SettingsModel.mostLanguages). One language gives the best result.")
        OSFlow {
            ForEach(settings.languages, id: \.self) { code in OSToken(settings.name(code), removeLabel: "Remove \(settings.name(code))") { settings.choose(code) } }
            if settings.languages.count < SettingsModel.mostLanguages {
                OSButton("Add language", symbol: .add, size: .sm) { choosesLanguage = true }
                    .osPopover(isPresented: $choosesLanguage) {
                        OSChoiceList(search: "Search languages", clear: "Clear search", empty: "No language matches", options: settings.allLanguages.map { ($0.code, $0.name) }, selected: Set(settings.languages)) {
                            settings.choose($0)
                            choosesLanguage = false
                        }
                    }
            }
        }
        Text(settings.languageNote).osText(.caption, OSColor.Neutral.mutedForeground)
    }

    @ViewBuilder private var permissions: some View {
        OSPageHeader("Let Openstyle hear you", subtitle: "macOS asks one time for each permission.")
        OSList {
            OSRow("Microphone", note: "To hear your voice, only while you dictate.", symbol: .mic) { EmptyView() } trailing: {
                if app.microphoneAllowed == true { OSStatus("Allowed", tone: .success) } else {
                    OSButton(app.microphoneAllowed == nil ? "Allow microphone" : "Open System Settings", size: .sm) { Task { await app.allowMicrophone() } }
                }
            }
            OSRow("Accessibility", note: "To hear your shortcut and to paste into other apps.", symbol: .accessibility) { EmptyView() } trailing: {
                if app.accessibilityAllowed { OSStatus("Allowed", tone: .success) } else {
                    OSButton("Open Accessibility settings", size: .sm) { app.devices.openSettings(.accessibility) }
                }
            }
        }
        if app.microphoneAllowed == false { OSNotice("The microphone is off for Openstyle. macOS does not ask again, so turn it on in System Settings.", tone: .warning) }
        if !app.accessibilityAllowed { Text("Turn on Openstyle in the list, and come back. This page sees it by itself.").osText(.caption, OSColor.Neutral.mutedForeground) }
    }

    @ViewBuilder private var voice: some View {
        OSPageHeader("What turns your voice into text?", subtitle: "A model on this Mac keeps your voice here. A cloud needs its API key.")
        if let name = app.models.chosen[.voice]?.name { OSStatus("\(name) is in use", tone: .success) }
        ModelList(model: app.models, kind: .voice)
        HStack { OSButton("Add server", symbol: .server, size: .sm) { app.models.form = .server } }
    }

    @ViewBuilder private var ready: some View {
        OSPageHeader(app.ready ? "Everything is ready" : "Almost ready", subtitle: app.ready ? "\(app.hint). It works in each app." : "Home shows what is still missing.")
        OSList {
            row("Microphone", app.microphoneAllowed == true, .mic)
            row("Accessibility", app.accessibilityAllowed, .accessibility)
            row("Voice model", app.hasVoiceModel, .models)
            OSRow("Shortcut", symbol: .keyboard) { EmptyView() } trailing: { OSKeys(app.caps) }
            if !app.agents.found.isEmpty {
                OSRow("Use it with your AI apps", note: "Optional. Found on this Mac: \(app.agents.found.map(\.app.name).joined(separator: ", ")).", symbol: .terminal) { EmptyView() } trailing: { OSButton("Set up…", size: .sm) { app.agents.shows = true } }
            }
        }
    }

    private func row(_ title: String, _ done: Bool, _ symbol: OSSymbol) -> some View {
        OSRow(title, symbol: symbol) { EmptyView() } trailing: { OSStatus(done ? "Ready" : "Missing", tone: done ? .success : .warning) }
    }
}
