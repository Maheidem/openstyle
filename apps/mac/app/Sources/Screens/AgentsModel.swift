import Foundation
import Observation
import OpenstyleDesignSystem
import SwiftUI

extension AgentApp: @retroactive CaseIterable {
    public static var allCases: [AgentApp] { [.claude, .pi, .codex] }
    var name: String { switch self { case .claude: "Claude Code"; case .pi: "pi"; case .codex: "Codex" } }
    /// How it sees Openstyle after an add.
    var loads: String {
        switch self {
        case .claude: "Start a new Claude Code session to load it."
        case .pi: "Run /reload in pi to load it."
        case .codex: "Start a new Codex session to load it."
        }
    }
}

/// The other AI apps of the person, and if they may use this one.
@MainActor @Observable final class AgentsModel {
    struct Row: Identifiable {
        let app: AgentApp
        var state: AgentAppState, add: String, remove: String
        /// The command of the app runs.
        var isBusy = false
        /// It was added now, so an open session does not have it yet.
        var isNew = false
        var fault: Fault?
        var id: AgentApp { app }
    }
    enum Fault { case add, remove }

    private(set) var isOn = true
    /// Why they cannot reach this app.
    private(set) var fault: String?
    /// `nil`: nobody looked yet.
    private(set) var rows: [Row]?
    private(set) var looks = false
    /// The questions of the first run.
    var shows = false
    /// Opens the door. It says why it stays closed.
    @ObservationIgnored var open: () -> String? = { nil }
    /// The access went off. A delete of an agent can come to its end in this moment.
    @ObservationIgnored var onOff: () -> Void = {}
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?

    init(_ core: OpenstyleCore) { self.core = core; load() }

    func close() {
        core = nil
        (open, onOff, shows) = ({ nil }, {}, false)
    }

    /// No row in the settings means on, as in the Electron app.
    func load() { if let core { isOn = ((try? core.setting(key: "mcp_enabled")) ?? nil) != "false" } }

    func set(on: Bool) {
        guard let core else { return }
        do { try core.setSetting(key: "mcp_enabled", value: String(on)) } catch { fault = DictationFlow.words(error) }
        load()
        if !isOn { onOff() }
    }

    func connect() { fault = open() }

    var found: [Row] { rows?.filter { $0.state != .notFound } ?? [] }

    /// It asks the command of each app, so only a screen that needs it calls this.
    func look() {
        guard let core, !looks else { return }
        looks = true
        Task { [weak self] in
            let all = await core.agentApps()
            guard let self, self.core != nil else { return }
            looks = false
            rows = all.map { new in
                let old = rows?.first { $0.app == new.app }
                if let old, old.isBusy { return old }
                return Row(app: new.app, state: new.state, add: new.add, remove: new.remove, isNew: old?.isNew == true && new.state == .added)
            }
        }
    }

    func add(_ app: AgentApp) {
        let replaces = rows?.first { $0.app == app }?.state == .other
        change(app, .add) { try await $0.addAgentApp(app: app, replaces: replaces) }
    }
    func remove(_ app: AgentApp) { change(app, .remove) { try await $0.removeAgentApp(app: app) } }

    private func change(_ app: AgentApp, _ what: Fault, _ work: @escaping (OpenstyleCore) async throws -> AgentAppRow) {
        guard let core, let at = rows?.firstIndex(where: { $0.app == app }), rows?[at].isBusy == false else { return }
        rows?[at].isBusy = true
        rows?[at].fault = nil
        rows?[at].isNew = false
        Task { [weak self] in
            let new = try? await work(core)
            guard let self, let at = rows?.firstIndex(where: { $0.app == app }) else { return }
            rows?[at].isBusy = false
            guard let new else { rows?[at].fault = what; return }
            rows?[at].state = new.state
            rows?[at].isNew = what == .add && new.state == .added
        }
    }
}

/// What these apps can do, always in sight.
struct AgentsNote: View {
    var body: some View {
        Text("They can read your meetings, dictations, Ask conversations, vocabulary and settings, and change or delete things. Openstyle tells them to ask you before they delete something, but it cannot check that they did. If such an app uses an online model, its provider gets what the app reads.")
            .osText(.caption, OSColor.Neutral.mutedForeground)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One row for each app, in the settings and in the first run.
struct AgentRows: View {
    let app: AppModel, model: AgentsModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            if let rows = model.rows, rows.isEmpty {
                Text("This build of Openstyle cannot add itself to other apps.").osText(.caption, OSColor.Neutral.mutedForeground)
            } else if let rows = model.rows {
                OSList { ForEach(rows) { row in VStack(alignment: .leading, spacing: 0) { line(row); if let fault = row.fault { failed(row, fault) } } } }
            } else {
                HStack(spacing: OSSpace.space2) { OSSpinner(); Text("Looks for your AI apps").osText(.body, OSColor.Neutral.mutedForeground) }
                    .accessibilityElement(children: .combine)
            }
            HStack(alignment: .top, spacing: OSSpace.space3) {
                Text("Openstyle adds itself with the command of each app. Openstyle must be open.").osText(.caption, OSColor.Neutral.mutedForeground)
                Spacer(minLength: 0)
                OSButton("Check again", size: .sm) { model.look() }.disabled(model.looks).fixedSize()
            }
        }
        .task { if model.rows == nil { model.look() } }
    }

    private func line(_ row: AgentsModel.Row) -> some View {
        OSRow(row.app.name, note: note(row), symbol: .terminal) { EmptyView() } trailing: {
            if row.isBusy { OSSpinner() }
            switch row.state {
            case .notFound: EmptyView()
            case .notAdded: OSButton("Add", size: .sm) { model.add(row.app) }.accessibilityLabel("Add to \(row.app.name)").disabled(row.isBusy || !model.isOn)
            case .other: OSButton("Use this one", size: .sm) { model.add(row.app) }.accessibilityLabel("Use this one in \(row.app.name)").disabled(row.isBusy || !model.isOn)
            case .added:
                OSStatus("Added", tone: .success)
                OSButton("Remove", kind: .ghost, size: .sm) { model.remove(row.app) }.accessibilityLabel("Remove from \(row.app.name)").disabled(row.isBusy)
            }
        }
    }

    private func note(_ row: AgentsModel.Row) -> String? {
        switch row.state {
        case .notFound: "Not found on this Mac. Install it, then press Check again."
        case .added: row.isNew ? row.app.loads : nil
        case .other: model.isOn ? "Another Openstyle is added here." : "Another Openstyle is added here. Turn on Agent access first."
        case .notAdded: model.isOn ? nil : "Turn on Agent access first."
        }
    }

    private func failed(_ row: AgentsModel.Row, _ fault: AgentsModel.Fault) -> some View {
        let command = fault == .add ? row.add : row.remove
        return VStack(alignment: .leading, spacing: OSSpace.space2) {
            OSNotice(fault == .add ? "Openstyle could not add itself. Run this command in Terminal." : "Openstyle could not remove itself. Run this command in Terminal.", tone: .destructive) {
                OSButton("Try again", size: .xs) { if fault == .add { model.add(row.app) } else { model.remove(row.app) } }.disabled(row.isBusy || fault == .add && !model.isOn)
            }
            HStack {
                Text("Command").osText(.label, OSColor.Neutral.foreground)
                Spacer(minLength: 0)
                OSCopyButton("Copy the command for \(row.app.name)", done: "Copied") { app.output.copy(command) }
            }
            OSCodeBlock("Command for \(row.app.name)", text: command)
        }
        .padding(.horizontal, OSSpace.space4)
        .padding(.bottom, OSSpace.space3)
    }
}

/// The same rows over the first run.
struct AgentsForm: View {
    let app: AppModel, model: AgentsModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            Text("Use it with your AI apps").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            OSModalScroll { VStack(alignment: .leading, spacing: OSSpace.space4) { AgentsNote(); AgentRows(app: app, model: model) } }
            HStack { Spacer(minLength: 0); OSButton("Done", kind: .primary) { model.shows = false }.keyboardShortcut(.defaultAction) }
        }
    }
}
