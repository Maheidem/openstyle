import OpenstyleDesignSystem
import SwiftUI

struct ToneView: View {
    @Bindable var model: ToneModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Cleanup", subtitle: "How much Openstyle corrects what you say, and how it sounds.")
            if let fault = model.fault { OSNotice(fault, tone: .destructive) }
            OSList {
                OSToggle("Clean up with AI", note: model.on ? "Openstyle corrects each dictation with \(model.modelName ?? "your language model")." : "Off: you get the words as you said them. Your choices below stay.", isOn: Binding { model.on } set: { model.set(on: $0) })
                    .padding(OSSpace.space4)
            }
            if model.on, !model.hasModel { OSNotice("There is no language model yet, so the text stays as you said it.", tone: .warning) }
            OSSegments("Part", selection: $model.tab, options: ToneModel.Tab.allCases.map { ($0, $0.title) })
            VStack(alignment: .leading, spacing: OSSpace.space1) {
                Text(model.tab.heading).osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                Text(model.tab.note).osText(.body, OSColor.Neutral.mutedForeground)
            }
            choices
            if model.tab == .cleanup, model.chosen[.cleanup] == "custom" { ownPrompt } else { example }
            if model.tab.target != nil { apps }
        }
    }

    private var choices: some View {
        HStack(alignment: .top, spacing: OSSpace.space3) {
            ForEach(model.tab.choices) { choice in
                // The spacer gives all cards the height of the highest one.
                OSChoiceCard(choice.title, note: choice.note, selected: model.chosen[model.tab] == choice.id) { model.choose(choice.id) } content: { Spacer(minLength: 0) }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var example: some View {
        let choice = model.tab.choices.first { $0.id == model.chosen[model.tab] }
        return VStack(alignment: .leading, spacing: OSSpace.space4) {
            part("You say", model.tab.raw, OSColor.Neutral.mutedForeground)
            part("You get", choice?.sample ?? "", OSColor.Neutral.foreground)
        }
        .osCard()
    }

    private func part(_ title: String, _ text: String, _ ink: OSColorToken) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space1) {
            OSEyebrow(title)
            Text(text).osText(.body, ink).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
    }

    private var ownPrompt: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            OSTextArea("Your instructions", text: $model.prompt, prompt: "Tell the model how your text must read", state: model.promptFault.map(OSFieldState.error) ?? .normal)
                .frame(height: 220)
            HStack(spacing: OSSpace.space2) {
                Text("It starts as the instructions of the strength that you had.").osText(.caption, OSColor.Neutral.mutedForeground)
                Spacer(minLength: 0)
                OSButton(model.promptChanged ? "Save" : "Saved", kind: .primary) { model.savePrompt() }.disabled(!model.promptChanged || model.promptFault != nil)
            }
        }
    }

    private var apps: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            HStack {
                OSEyebrow("Also for these apps")
                Spacer(minLength: 0)
                OSButton("Add app", symbol: .add, size: .sm) { model.addsApp = true }
            }
            if model.ownRules.isEmpty { Text("No other app yet.").osText(.caption, OSColor.Neutral.mutedForeground) } else {
                OSList {
                    ForEach(model.ownRules, id: \.self) { rule in
                        HStack(spacing: 0) {
                            OSAppIcon(model.url(of: rule), fallback: rule.isSite ? .web : .appWindow).padding(.leading, OSSpace.space4)
                            OSRow(rule.label, note: rule.isSite ? "Website. This version looks only at the name of the app." : nil) { EmptyView() } trailing: {
                                OSIconButton("Remove \(rule.label)", symbol: .close) { model.remove(rule) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The open apps, to give one of them this tone.
struct ToneAppsForm: View {
    let model: ToneModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            Text("Add an app to \(model.tab.title)").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            if model.apps.isEmpty { OSEmptyState("No other app is open", note: "Open the app, and come back.", symbol: .appWindow) } else {
                ScrollView {
                    OSList {
                        ForEach(model.apps, id: \.self) { app in
                            HStack(spacing: 0) {
                                OSAppIcon(app.url).padding(.leading, OSSpace.space4)
                                OSRow(app.name, note: model.tone(of: app).map { $0 == model.tab ? "Already here" : "Now in \($0.title)" }) { EmptyView() } trailing: {
                                    OSButton("Add", size: .sm) { model.add(app); model.addsApp = false }
                                        .accessibilityLabel("Add \(app.name)")
                                        .disabled(model.tone(of: app) == model.tab)
                                }
                            }
                        }
                    }
                }
                .frame(maxHeight: 400)
            }
            HStack {
                Spacer(minLength: 0)
                OSButton("Close") { model.addsApp = false }.keyboardShortcut(.cancelAction)
            }
        }
    }
}
