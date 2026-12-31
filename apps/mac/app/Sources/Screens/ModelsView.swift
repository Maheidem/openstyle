import OpenstyleDesignSystem
import SwiftUI

struct ModelsView: View {
    @Bindable var model: ModelsModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Models", subtitle: "What turns your voice into text, and what corrects the text.")
            if let fault = model.fault ?? model.keyFault { OSNotice(fault, tone: .destructive) }
            OSList {
                chosen(.voice, "Voice", "No model yet. A dictation gives no text without one.")
                chosen(.llm, "Language, for the cleanup", "No model. You get the words as you said them.")
            }
            OSSection("API keys") {
                OSList {
                    ForEach(model.providers) { provider in
                        OSRow(provider.name, note: provider.hint.map { "Key \($0)" }) { EmptyView() } trailing: {
                            if provider.hint == nil {
                                OSButton("Add key", symbol: .key, size: .sm) { model.form = .key(provider: provider.id) }.accessibilityLabel("Add key for \(provider.name)")
                            } else {
                                OSButton("Change", size: .sm) { model.form = .key(provider: provider.id) }.accessibilityLabel("Change key for \(provider.name)")
                                OSIconButton("Remove key for \(provider.name)", symbol: .trash) { model.toRemove = .key(provider: provider.id) }
                            }
                        }
                    }
                }
            }
            OSSection("Your servers") {
                if model.servers.isEmpty {
                    Text("Use models on another computer, for example with oMLX, LM Studio or vLLM.").osText(.body, OSColor.Neutral.mutedForeground)
                } else {
                    OSList {
                        ForEach(model.servers) { server in
                            let status = model.status(server)
                            OSRow(ModelsModel.host(server.address), note: server.hasKey ? "With an API key" : nil, symbol: .server) { EmptyView() } trailing: {
                                OSStatus(status.text, tone: status.tone)
                                OSIconButton("Remove \(ModelsModel.host(server.address))", symbol: .trash) { model.toRemove = .server(id: server.id, address: server.address) }
                            }
                        }
                    }
                }
            } actions: { OSButton("Add server", symbol: .add, size: .sm) { model.form = .server } }
            OSList {
                OSDisclosure("Memory", note: "How long a model of this Mac stays ready after its last use", isOpen: $model.showsMemory) {
                    VStack(alignment: .leading, spacing: OSSpace.space5) {
                        memory(.voice, "Voice model")
                        memory(.llm, "Language model")
                    }
                }
            }
        }
        .task { await model.askServers() }
    }

    private func chosen(_ kind: ModelKind, _ title: String, _ none: String) -> some View {
        let problem = model.problem(kind)
        return OSRow(model.chosen[kind]?.name ?? "Not chosen", note: model.chosen[kind] == nil ? "\(title) · \(none)" : title, symbol: kind == .voice ? .mic : .sparkles) { EmptyView() } trailing: {
            if let problem { OSStatus(problem, tone: .warning) }
            OSButton(model.chosen[kind] == nil ? "Choose" : "Change", kind: kind == .voice && model.chosen[kind] == nil ? .primary : .outline, size: .sm) { model.picks = kind }
                .accessibilityLabel(kind == .voice ? "Choose the voice model" : "Choose the language model")
        }
    }

    private func memory(_ kind: ModelKind, _ title: String) -> some View {
        HStack(spacing: OSSpace.space4) {
            Text(title).osText(.label, OSColor.Neutral.foreground).frame(width: 120, alignment: .leading).accessibilityHidden(true)
            OSSlider(title, value: Binding { model.keeps[kind] ?? 0 } set: { model.keep(kind, $0) }, in: 0 ... ModelsModel.forever, step: 1).frame(width: 240)
                .accessibilityValue(model.keepText(kind))
            Text(model.keepText(kind)).osText(.monoLabel, OSColor.Neutral.mutedForeground).accessibilityHidden(true)
        }
    }
}

/// All models of one kind, in groups. The page shows it in a panel, and the first run shows it in the window.
struct ModelList: View {
    @Bindable var model: ModelsModel
    let kind: ModelKind
    /// The person can type at once. Not on the page of the first run.
    var startsInSearch = false
    @FocusState private var searches: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            OSSearchField("Search models", text: $model.search, clearLabel: "Clear search")
                .focused($searches)
                .onAppear { searches = startsInSearch }
            let groups = model.groups(kind)
            if groups.isEmpty { OSEmptyState("No model matches", note: "Nothing matches “\(model.search)”.", symbol: .search) }
            OSModalScroll {
                VStack(alignment: .leading, spacing: OSSpace.space5) {
                    ForEach(groups) { group in
                        VStack(alignment: .leading, spacing: OSSpace.space2) {
                            OSEyebrow(group.title)
                            OSList { ForEach(group.lines) { line($0) } }
                        }
                    }
                }
            }
        }
    }

    private func line(_ line: ModelsModel.Line) -> some View {
        let chosen = model.isChosen(line, kind)
        return OSRow(line.choice.name, note: line.details.joined(separator: " · "), selected: chosen) {
            switch line.state {
            case .downloading(let done, let total, _): OSProgress("Download of \(line.choice.name)", value: total == 0 ? 0 : Double(done) / Double(total))
            case .failed(let text): OSStatus(text, tone: .destructive)
            default: if let notice = line.notice { OSStatus(notice, tone: .warning) }
            }
        } trailing: {
            if chosen { OSActiveBadge("In use") } else if !line.runsHere { OSStatus("Not available yet", tone: .neutral) } else {
                switch line.state {
                case .ready: button("Use", line, .primary) { model.use(line, kind) }
                case .notDownloaded: button("Download", line) { model.download(line) }
                case .downloading: button("Cancel", line) { model.cancel(line) }
                case .failed: button("Try again", line) { model.download(line) }
                case .needsKey: button("Add key", line) { model.form = .key(provider: line.choice.provider) }
                }
            }
        }
    }

    private func button(_ title: String, _ line: ModelsModel.Line, _ look: OSButtonKind = .outline, _ action: @escaping () -> Void) -> some View {
        OSButton(title, kind: look, size: .sm, action: action).accessibilityLabel("\(title) \(line.choice.name)")
    }
}

struct ModelPicker: View {
    let model: ModelsModel, kind: ModelKind

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            Text(kind == .voice ? "Voice model" : "Language model").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            ModelList(model: model, kind: kind, startsInSearch: true)
            HStack {
                Spacer(minLength: 0)
                OSButton("Close") { model.picks = nil }.keyboardShortcut(.cancelAction)
            }
        }
    }
}

/// An API key, or a server.
struct ModelForm: View {
    @Bindable var model: ModelsModel
    let form: ModelsModel.Form
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            Text(title).osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            if form == .server {
                field("Address") { OSTextField("Address", text: $model.address, prompt: "http://192.168.1.20:8000", state: model.formFault.map(OSFieldState.error) ?? .normal).focused($focused) }
                field("API key, optional") { OSSecretField("API key, optional", text: $model.secret, show: "Show the key", hide: "Hide the key") }
                Text("Your voice and your texts go to this address.").osText(.caption, OSColor.Neutral.mutedForeground)
            } else {
                field("API key") { OSSecretField("API key", text: $model.secret, show: "Show the key", hide: "Hide the key", state: model.formFault.map(OSFieldState.error) ?? .normal).focused($focused) }
                Text("The key stays in the Keychain of this Mac.").osText(.caption, OSColor.Neutral.mutedForeground)
            }
            HStack(spacing: OSSpace.space2) {
                // Without a connection nobody can check a key.
                if model.formFault != nil, form != .server { OSButton("Save without a check", kind: .ghost) { model.saveForm(anyway: true) } }
                Spacer(minLength: 0)
                OSButton("Cancel") { model.form = nil }.keyboardShortcut(.cancelAction)
                OSButton(form == .server ? "Connect" : "Save", kind: .primary, loading: model.checking) { model.saveForm() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(needed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || model.checking)
            }
        }
        .onAppear { focused = true }
    }

    private var needed: String { form == .server ? model.address : model.secret }
    private var title: String { if case .key(let provider) = form { "API key for \(model.name(provider))" } else { "Add a server" } }

    private func field(_ label: String, @ViewBuilder control: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space1) {
            Text(label).osText(.label, OSColor.Neutral.mutedForeground).accessibilityHidden(true)
            control()
        }
    }
}
