import OpenstyleDesignSystem
import SwiftUI

/// The conversations at the left, and the open one at the right. In a narrow window there is one column, as in the meetings.
struct AskView: View {
    let app: AppModel
    let model: AskModel
    private static let column: CGFloat = 300

    var body: some View {
        GeometryReader { box in
            if box.size.width >= MeetingsView.narrow {
                HStack(spacing: 0) {
                    ThreadList(model: model, back: false).frame(width: Self.column)
                    Rectangle().fill(OSColor.Neutral.border).frame(width: OSSize.hairline)
                    Conversation(app: app, model: model, narrow: false)
                }
            } else if model.showsList {
                ThreadList(model: model, back: true)
            } else {
                Conversation(app: app, model: model, narrow: true)
            }
        }
        .onAppear { model.load() }
    }
}

/// The left column. Its scroll bar stays while a modal is open, as in the meetings.
private struct ThreadList: View {
    @Environment(\.isEnabled) private var enabled
    @Bindable var model: AskModel
    let back: Bool

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: OSSpace.space4) {
                if back { HStack { OSButton("Back", symbol: .chevronLeft, kind: .ghost, size: .sm) { model.showsList = false } } }
                HStack(spacing: OSSpace.space2) {
                    Text("Ask").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    OSButton("New", symbol: .add, size: .sm) { model.open(nil) }.accessibilityLabel("New conversation").disabled(model.open == nil && !model.showsList)
                }
                Text("Conversations about \(model.scopeName)").osText(.caption, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true)
                if let fault = model.readFault { OSNotice(fault, tone: .destructive) }
                if let fault = model.fault, fault.place == .list { OSNotice(fault.words, tone: .destructive) }
                if model.threads.isEmpty {
                    OSEmptyState("No conversations yet", note: "Your questions stay here.", symbol: .ask)
                } else {
                    if model.threads.count > 5 { OSSearchField("Search conversations", text: $model.search, clearLabel: "Clear search") }
                    let shown = model.shown
                    if shown.isEmpty { OSEmptyState("Nothing matches", note: "No conversation has “\(model.search)” in its name.", symbol: .search) }
                    LazyVStack(alignment: .leading, spacing: OSSpace.space05) { ForEach(shown, id: \.id) { row($0) } }
                }
            }
            .padding(OSSpace.space4)
            .padding(.top, OSSpace.space4)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .disabled(!enabled)
        }
        .environment(\.isEnabled, true)
        .background { OSPaneBackground(.window) }
    }

    @ViewBuilder private func row(_ thread: AskThread) -> some View {
        if model.renames == thread.id {
            OSNameField("Name of the conversation", name: thread.name, save: "Save", cancel: "Cancel", state: model.nameFault.map(OSFieldState.error) ?? .normal) { model.save($0, of: thread.id) } onCancel: { model.stopRenaming() }
        } else {
            OSThreadRow(thread.name, selected: model.open == thread.id, more: "Actions for \(thread.name)") { model.open(thread.id) } items: {
                OSMenuItem("Rename", symbol: .edit) { model.rename(thread) }
                OSMenuItem("Delete", symbol: .trash, role: .destructive) { model.toDelete = thread }
            }
        }
    }
}

/// The questions and answers, and the field for the next question. The newest one is at the bottom.
private struct Conversation: View {
    @Environment(\.isEnabled) private var enabled
    let app: AppModel
    @Bindable var model: AskModel
    let narrow: Bool
    /// Longer lines are hard to read.
    private static let column: CGFloat = 820

    var body: some View {
        VStack(spacing: 0) {
            if narrow { back }
            ScrollView {
                VStack(alignment: .leading, spacing: OSSpace.space6) {
                    if model.messages.isEmpty { start } else { all }
                    if narrow, let fault = model.readFault { OSNotice(fault, tone: .destructive) }
                    if let fault = model.fault, fault.place == .answer, !model.hasCard(fault) { AskFault(fault: fault) { app.page = .models } }
                }
                .padding(.horizontal, OSSpace.space8)
                .padding(.vertical, OSSpace.space8)
                .frame(maxWidth: Self.column, alignment: .topLeading)
                .frame(maxWidth: .infinity)
                .disabled(!enabled)
            }
            // The end of the answer stays in sight while it grows, until the person scrolls.
            .defaultScrollAnchor(model.messages.isEmpty ? .top : .bottom)
            .defaultScrollAnchor(.top, for: .alignment)
            .environment(\.isEnabled, true)
            .id(model.open)
            composer
        }
        .background { OSPaneBackground(.window) }
    }

    /// Above the answers, so that it stays in sight when they move.
    private var back: some View {
        HStack { OSButton("All conversations", symbol: .chevronLeft, kind: .ghost, size: .sm) { model.showsList = true } }
            .padding(.horizontal, OSSpace.space8)
            .padding(.top, OSSpace.space8)
            .padding(.bottom, OSSpace.space2)
            .frame(maxWidth: Self.column, alignment: .leading)
            .frame(maxWidth: .infinity)
    }

    private var composer: some View {
        OSComposer(text: $model.text, limit: AskModel.limit, busy: model.isBusy, texts: .init(label: "Your question", prompt: "Ask about \(model.scopeName)", send: "Ask", stop: "Stop"), onSend: { model.send($0) }, onStop: { model.stop() }) { ScopeSelect(app: app, model: model) }
            .padding(.horizontal, OSSpace.space8)
            .padding(.bottom, OSSpace.space5)
            .frame(maxWidth: Self.column)
            .frame(maxWidth: .infinity)
    }

    @ViewBuilder private var start: some View {
        if model.size == 0 {
            OSEmptyState("No meetings here", note: "Ask answers from your meetings. Record or import one first.", symbol: .ask)
        } else {
            OSEmptyState("Ask about \(model.scopeName)", note: "Openstyle reads \(model.size == 1 ? "the transcript and the summary of 1 meeting" : "the transcripts and summaries of \(model.size) meetings"), and shows where each answer comes from. If you use an online model, its provider gets these texts.", symbol: .ask)
            OSFlow {
                ForEach(["What did we decide?", "Who does what next?", "Write a follow-up email"], id: \.self) { example in OSButton(example, size: .sm) { model.draft(example) } }
            }
            .frame(maxWidth: .infinity)
            // An example never takes the place of what the person wrote.
            .disabled(model.hasText)
        }
    }

    @ViewBuilder private var all: some View {
        let last = model.messages.last { !$0.isUser }?.id
        ForEach(model.messages, id: \.id) { message in
            if message.isUser { OSQuestion(message.text) } else { AnswerView(model: model, message: message, isLast: message.id == last) { app.show($0) } }
        }
        if model.isBusy { LiveAnswer(model: model) { app.show($0) } } else { NoAnswer(model: model) }
    }
}

/// The last question has no answer, and none comes.
struct NoAnswer: View {
    let model: AskModel

    var body: some View {
        if let question = model.unanswered, model.fault?.place != .answer {
            if let why = model.conversation?.failure {
                OSNotice(why.beforeTryAgain, tone: .destructive) { OSButton("Try again", size: .xs) { model.send(question) } }
            } else {
                OSNotice("This question has no answer.", tone: .neutral) { OSButton("Ask again", size: .xs) { model.send(question) } }
            }
        }
    }
}

/// Why a question did not go, or what did not work.
struct AskFault: View {
    let fault: AskModel.Fault
    let onModels: () -> Void

    var body: some View {
        OSNotice(fault.words, tone: fault.needsModel ? .neutral : .destructive) {
            if fault.needsModel { OSButton("Open Models", size: .xs, action: onModels) }
        }
    }
}

/// Where Ask looks: all meetings, a folder, or the meeting that the person came from.
private struct ScopeSelect: View {
    let app: AppModel
    let model: AskModel

    var body: some View {
        OSSelect("Where to look", selection: Binding { model.scope } set: { model.show($0) }, groups: groups)
    }

    private var groups: [(title: String, options: [(value: AskScope, title: String)])] {
        var all: [(title: String, options: [(value: AskScope, title: String)])] = [("", [(.all, "All meetings")])]
        if let meeting = model.meeting { all.append(("Meeting", [(.meeting(id: meeting.id), meeting.name)])) }
        if !model.folders.isEmpty {
            let folders = model.folders.map { (value: AskScope.folder(id: $0.id), title: model.name(of: $0.id)) }
            all.append(("Folders", folders.sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }))
        }
        return all
    }
}

/// An answer that is complete.
struct AnswerView: View {
    let model: AskModel
    let message: AskMessage
    let isLast: Bool
    var compact = false
    let onSource: (AskSource) -> Void

    var body: some View {
        let cites = message.sources.cites
        let question = model.messages.last { $0.isUser && $0.id < message.id }?.text
        OSAnswer("Openstyle", details: message.details) {
            if !message.text.isEmpty { OSAnswerText(message.text, cites: cites, compact: compact) { show($0) } }
            if message.end == .stopped { Text("You stopped this answer.").osText(.caption, OSColor.Neutral.mutedForeground) }
            if message.end == .cut { OSNotice("The AI model did not finish this answer.", tone: .warning) }
            ForEach(message.proposals, id: \.id) { ProposalView(model: model, proposal: $0, compact: compact) }
            if model.opened.contains(message.id) {
                ForEach(cites) { cite in OSSourceCard(cite, open: "Open", removed: "This meeting was deleted") { show($0) } }
            }
        } actions: {
            if !message.text.isEmpty { OSIconButton(model.copied == message.id ? "Copied" : "Copy the answer", symbol: model.copied == message.id ? .check : .copy) { model.copy(message) } }
            if isLast, let question, !model.isBusy { OSIconButton("Ask again", symbol: .refresh) { model.send(question) } }
            if !cites.isEmpty {
                let count = cites.count == 1 ? "1 source" : "\(cites.count) sources"
                OSButton(model.opened.contains(message.id) ? "Hide the sources" : count, kind: .ghost, size: .sm) { model.toggleSources(of: message) }
            }
        }
    }

    private func show(_ cite: OSCite) { if let source = message.sources.first(where: { $0.label == cite.id }) { onSource(source) } }
}

/// An answer that still comes.
struct LiveAnswer: View {
    let model: AskModel
    var compact = false
    let onSource: (AskSource) -> Void

    var body: some View {
        OSAnswer("Openstyle", status: status) {
            if let live = model.live, !live.text.isEmpty {
                OSAnswerText(live.text, cites: live.sources.cites, streaming: true, compact: compact) { cite in
                    if let source = live.sources.first(where: { $0.label == cite.id }) { onSource(source) }
                }
            }
        }
    }

    private var status: String {
        switch model.live?.stage ?? .reading {
        case .reading: model.size == 1 ? "Reads the meeting" : "Reads your meetings"
        case let .searching(what): what.map { "Looks for “\($0)”" } ?? "Looks for more"
        case .thinking: model.live?.text.isEmpty == false ? "Writes" : model.isSlow ? "The AI model starts" : "Thinks"
        }
    }
}

/// A change that waits for the person, or what became of it.
private struct ProposalView: View {
    let model: AskModel, proposal: AskProposal
    /// The small window has no room for the question before "Always". The page has.
    let compact: Bool

    var body: some View {
        let problem = proposal.problem ?? (model.fault?.proposal == proposal.id ? model.fault?.words : nil)
        if let status = proposal.status {
            OSProposalCard(proposal.title, detail: proposal.detail, symbol: proposal.symbol, status: status)
        } else {
            OSProposalCard(proposal.title, detail: proposal.detail, symbol: proposal.symbol, problem: problem) {
                OSButton(problem == nil ? "Do it" : "Try again", kind: .primary, size: .sm) { model.apply(proposal) }.accessibilityLabel("\(problem == nil ? "Do it" : "Try again"): \(proposal.title)")
                if let folder = proposal.folder, problem == nil, !compact { OSButton("Always in \(folder)", size: .sm) { model.toAllow = proposal }.accessibilityLabel("Always in \(folder): \(proposal.title)") }
                OSButton("No", kind: .ghost, size: .sm) { model.refuse(proposal) }.accessibilityLabel("No: \(proposal.title)")
            }
        }
    }
}
