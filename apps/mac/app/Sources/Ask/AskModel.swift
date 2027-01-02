import AppKit
import Foundation
import Observation
import OpenstyleDesignSystem

/// Questions about the meetings. The core writes each answer also when this page is away.
@MainActor @Observable final class AskModel {
    /// Where a fault shows: below the last question, or above the list of the conversations.
    enum Place: Equatable { case answer, list }
    struct Fault: Equatable {
        let words: String, place: Place
        /// An AI model is missing.
        var needsModel = false
        /// The change that did not work. Its card says it.
        var proposal: String?
    }

    /// The most characters of a question.
    static let limit = 1_000

    private(set) var scope = AskScope.all
    private(set) var threads: [AskThread] = []
    /// `nil`: a new conversation.
    private(set) var open: String?
    private(set) var conversation: AskConversation?
    /// The answer that comes now.
    private(set) var live: AskLive?
    /// How many meetings the scope has.
    private(set) var size = 0
    private(set) var folders: [MeetingFolder] = []
    /// A meeting in the choice of the scope: the one that the person asked about last.
    private(set) var meeting: Meeting?
    /// It stays until the person does something else.
    private(set) var fault: Fault?
    /// The app cannot read the conversations. It goes away with the next answer of the core.
    private(set) var readFault: String?
    private(set) var renames: String?
    private(set) var nameFault: String?
    var toDelete: AskThread?
    /// "Always in <folder>" asks first.
    var toAllow: AskProposal?
    /// What the person writes now.
    var text = ""
    var search = ""
    /// In a narrow window, the list takes the place of the conversation.
    var showsList = false
    /// The answers with their sources open.
    private(set) var opened: Set<Int64> = []
    private(set) var copied: Int64?
    /// The model needs long for its first word.
    private(set) var isSlow = false

    /// Ask changed a meeting or a folder.
    @ObservationIgnored var onChanged: () -> Void = {}
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private let board: NSPasteboard
    /// What was open last in each scope. An empty id is a new conversation.
    @ObservationIgnored private var last: [AskScope: String] = [:]
    @ObservationIgnored private var follows: (thread: String, task: Task<Void, Never>)?
    @ObservationIgnored private var waits: Task<Void, Never>?
    @ObservationIgnored private var copies: Task<Void, Never>?

    init(_ core: OpenstyleCore, board: NSPasteboard) { (self.core, self.board) = (core, board) }

    func close() {
        core = nil
        onChanged = {}
        stopFollowing()
        copies?.cancel()
        (toDelete, toAllow, renames) = (nil, nil, nil)
    }

    // MARK: what is there

    var isBusy: Bool { conversation?.isAnswering == true }
    var messages: [AskMessage] { conversation?.messages ?? [] }
    var shown: [AskThread] {
        let words = search.trimmingCharacters(in: .whitespacesAndNewlines)
        return words.isEmpty ? threads : threads.filter { $0.name.localizedStandardContains(words) }
    }
    /// "Work" or "Work / Clients".
    func name(of folder: String) -> String {
        guard let own = folders.first(where: { $0.id == folder }) else { return "A folder" }
        return folders.first { $0.id == own.parent }.map { "\($0.name) / \(own.name)" } ?? own.name
    }
    var scopeName: String { name(of: scope) }
    func name(of scope: AskScope) -> String {
        switch scope {
        case .all: "all meetings"
        case let .folder(id): name(of: id)
        case .meeting: meeting?.name ?? "this meeting"
        }
    }
    /// The last question has no answer, and none comes.
    var unanswered: String? { isBusy ? nil : messages.last.flatMap { $0.isUser ? $0.text : nil } }

    /// The card of the change says it. Without the card, for example in a conversation that is gone, the page does.
    func hasCard(_ fault: Fault) -> Bool { messages.contains { $0.proposals.contains { $0.id == fault.proposal } } }

    // MARK: reading

    /// The page came, or something changed outside it.
    func load() {
        guard let core else { return }
        do {
            folders = try core.meetingFolders()
            // The name can be another one now, or the meeting is gone.
            if case let .meeting(id) = scope { meeting = try core.meeting(id: id) }
            if case let .folder(id) = scope, !folders.contains(where: { $0.id == id }) { return show(.all) }
            threads = try core.askThreads(scope: scope)
            size = Int(try core.askScopeSize(scope: scope))
            if let open, !threads.contains(where: { $0.id == open }) { self.open = nil }
            try read(core)
            readFault = nil
            if fault?.needsModel == true, ((try? core.defaultModel(kind: .llm)) ?? nil) != nil { fault = nil }
        } catch {
            // The meeting or the folder is gone.
            if scope != .all, case CoreError.Invalid = error { meeting = nil; return show(.all) }
            readFault = DictationFlow.words(error)
        }
    }

    private func read(_ core: OpenstyleCore) throws {
        let now = try open.map(core.askConversation)
        if conversation != now { conversation = now }
        if let now, now.isAnswering { follow(now.thread.id) } else { stopFollowing() }
    }

    /// Shows the answer as it grows, until it is complete.
    private func follow(_ thread: String) {
        guard follows?.thread != thread else { return }
        stopFollowing()
        waits = Task { [weak self] in
            guard (try? await Task.sleep(for: .seconds(3))) != nil else { return }
            self?.isSlow = true
        }
        let task = Task { [weak self] in
            while !Task.isCancelled, let core = self?.core {
                let next = await core.askLive(thread: thread, number: self?.live?.number ?? 0)
                guard !Task.isCancelled, let self else { return }
                guard let next else { return ended(thread) }
                live = next
                if !next.text.isEmpty { isSlow = false }
            }
        }
        follows = (thread, task)
    }

    private func stopFollowing() {
        follows?.task.cancel()
        waits?.cancel()
        (follows, waits, live, isSlow) = (nil, nil, nil, false)
    }

    private func ended(_ thread: String) {
        guard core != nil, follows?.thread == thread else { return }
        load()
        if messages.last?.proposals.contains(where: { $0.state == .done(byItself: true) }) == true { onChanged() }
    }

    // MARK: what is open

    func show(_ scope: AskScope) {
        guard self.scope != scope else { return }
        self.scope = scope
        (search, fault, renames) = ("", nil, nil)
        // The one that was open here, else the newest one.
        let all = (try? core?.askThreads(scope: scope)) ?? []
        let known = last[scope]
        open = known == "" ? nil : all.first { $0.id == known }?.id ?? all.first?.id
        load()
    }

    func open(_ thread: String?) {
        (open, fault, renames, showsList) = (thread, nil, nil, false)
        last[scope] = thread ?? ""
        load()
    }

    /// From another page, as a new conversation. `draft`: a question that the person can still change.
    func begin(_ scope: AskScope, draft: String = "") {
        show(scope)
        open(nil)
        self.draft(draft)
    }

    var hasText: Bool { !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    /// What the person wrote stays.
    func draft(_ draft: String) { if !draft.isEmpty, !hasText { text = draft } }

    /// One step wider: a meeting, its folder, the folder around it, all meetings. `nil`: nothing is wider.
    var wider: AskScope? {
        let folder: String? = switch scope {
        case .all: nil
        case .meeting: meeting?.folder
        case let .folder(id): folders.first { $0.id == id }?.parent
        }
        return scope == .all ? nil : folder.map { .folder(id: $0) } ?? .all
    }
    /// Looks there, as a new conversation. The last question goes again.
    func widen() {
        guard let wider, !isBusy else { return }
        let question = messages.last(where: \.isUser)?.text
        begin(wider)
        if let question { send(question) }
    }

    // MARK: a question

    func send(_ question: String) {
        guard let core, !isBusy else { return }
        fault = nil
        do {
            let isNew = open == nil
            let thread = try open ?? core.newAskThread(scope: scope).id
            do { _ = try core.ask(thread: thread, question: question) } catch {
                // An empty conversation is of no use.
                if isNew { try? core.deleteAskThread(thread: thread) }
                throw error
            }
            if question == text.trimmingCharacters(in: .whitespacesAndNewlines) { text = "" }
            open = thread
            last[scope] = thread
            load()
        } catch {
            let isSetup = if case CoreError.Setup = error { true } else { false }
            fault = Fault(words: DictationFlow.words(error), place: .answer, needsModel: isSetup)
        }
    }

    func stop() { if let open { core?.stopAsk(thread: open) } }

    func copy(_ message: AskMessage) {
        board.clearContents()
        // The marks mean nothing in another app.
        board.setString(message.text.replacing(/[ \t]*\[S\d+\]/, with: ""), forType: .string)
        copied = message.id
        copies?.cancel()
        copies = Task { [weak self] in
            guard (try? await Task.sleep(for: .seconds(2))) != nil else { return }
            self?.copied = nil
        }
    }

    func toggleSources(of message: AskMessage) { if opened.remove(message.id) == nil { opened.insert(message.id) } }

    // MARK: what Ask wants to change

    func apply(_ proposal: AskProposal, always: Bool = false) { decide(proposal) { try $0.applyAskChange(thread: $1, id: proposal.id, always: always) } }
    func refuse(_ proposal: AskProposal) { decide(proposal) { try $0.refuseAskChange(thread: $1, id: proposal.id) } }

    private func decide(_ proposal: AskProposal, _ step: (OpenstyleCore, String) throws -> AskMessage) {
        guard let core, let open else { return }
        fault = nil
        do { _ = try step(core, open) } catch { fault = Fault(words: DictationFlow.words(error), place: .answer, proposal: proposal.id) }
        load()
        onChanged()
    }

    // MARK: the conversations

    func rename(_ thread: AskThread) { (renames, nameFault, fault) = (thread.id, nil, nil) }
    func stopRenaming() { renames = nil }
    func save(_ name: String, of thread: String) {
        guard let core else { return }
        do { try core.renameAskThread(thread: thread, title: name); renames = nil; load() } catch { nameFault = DictationFlow.words(error) }
    }

    func delete(_ thread: AskThread) {
        guard let core else { return }
        do {
            try core.deleteAskThread(thread: thread.id)
            if open == thread.id { open = nil }
            if last[scope] == thread.id { last[scope] = nil }
            load()
        } catch { fault = Fault(words: DictationFlow.words(error), place: .list) }
    }
}

extension AskThread {
    var name: String { title ?? "New conversation" }
}

extension AskMessage {
    /// "gemma-4-e2b" and "1.4 s".
    var details: [String] {
        let model = model?.split(separator: "/").last.map(String.init)
        let time = ms.map { Duration.milliseconds($0).formatted(.units(allowed: [.minutes, .seconds], width: .narrow, fractionalPart: .show(length: $0 < 10_000 ? 1 : 0))) }
        return [model, time].compactMap { $0 }
    }
}

extension String {
    /// The button next to it says the same.
    var beforeTryAgain: String { hasSuffix(" Try again.") ? String(dropLast(" Try again.".count)) : self }
}

extension [AskSource] {
    /// With their numbers. The core keeps their order while an answer comes, so a number never changes.
    var cites: [OSCite] { enumerated().map { $1.shown($0 + 1) } }
}

extension AskSource {
    func shown(_ number: Int) -> OSCite {
        let kind = switch kind {
        case .transcript: "Transcript"
        case .summary: "Summary"
        case .task: "Task"
        case .decision: "Decision"
        case .question: "Question"
        }
        let time = startMs.map { Duration.milliseconds($0).formatted($0 >= 3_600_000 ? .time(pattern: .hourMinuteSecond) : .time(pattern: .minuteSecond(padMinuteToLength: 2))) }
        let name = title.flatMap { $0.isEmpty ? nil : $0 } ?? "Untitled meeting"
        let day = startedAt.map { Date(ms: $0).formatted(.dateTime.day().month(.abbreviated).year()) }
        return OSCite(id: label, title: [name, day].compactMap { $0 }.joined(separator: " · "), kind: kind, time: time, snippet: text, number: number, removed: !isThere)
    }
}

extension AskProposal {
    var title: String {
        switch change {
        case let .finishTask(_, done): done ? "Mark a task as done" : "Open a task again"
        case .tags: "Change the tags"
        case let .move(meetings, _, _): meetings.count == 1 ? "Move a meeting" : "Move \(meetings.count) meetings"
        case .renameMeeting: "Rename a meeting"
        case .nameSpeaker: "Name a speaker"
        case .joinSpeakers: "Two speakers are one person"
        }
    }
    var detail: String {
        func named(_ title: String?) -> String { title.flatMap { $0.isEmpty ? nil : $0 } ?? "Untitled meeting" }
        switch change {
        case let .finishTask(task, _): return task
        case let .tags(meeting, add, remove):
            let parts = [add.isEmpty ? nil : "add \(add.joined(separator: ", "))", remove.isEmpty ? nil : "remove \(remove.joined(separator: ", "))"]
            return "\(named(meeting)): \(parts.compactMap { $0 }.joined(separator: "; "))"
        case let .move(meetings, folder, isNew): return "\(meetings.joined(separator: ", ")) → \(folder.map { isNew ? "\($0) (new folder)" : $0 } ?? "No folder")"
        case let .renameMeeting(from, to): return "\(named(from)) → \(to)"
        case let .nameSpeaker(from, to): return "\(from) → \(to)"
        case let .joinSpeakers(from, into): return "\(from) → \(into)"
        }
    }
    var symbol: OSSymbol {
        switch change {
        case .finishTask: .success
        case .tags: .tag
        case .move: .folder
        case .renameMeeting: .edit
        case .nameSpeaker, .joinSpeakers: .people
        }
    }
    /// After the decision.
    var status: String? {
        switch state {
        case .waits, .failed: nil
        case let .done(byItself): byItself ? "Done automatically" : "Done"
        case .refused: "Not done"
        }
    }
    var problem: String? { if case let .failed(text) = state { text } else { nil } }
}
