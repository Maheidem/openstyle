import Foundation
import Observation
import OpenstyleDesignSystem
import SwiftUI

/// What the meetings of the open folder say together.
@MainActor @Observable final class FolderModel {
    enum Tab { case overview, meetings }
    /// A decision or a question that the person took away, for the way back.
    struct Hidden: Equatable { let kind: FolderItemKind, key: String }

    let id: String
    private(set) var overview: FolderOverview?
    private(set) var fault: String?
    /// The person asked for a text, and no model is there.
    private(set) var needsModel = false
    /// The person asked for a text, and it did not come yet.
    private(set) var asks = false
    private(set) var hidden: Hidden?
    /// `nil`: the person did not choose. The overview comes first as soon as it can say something.
    var chosenTab: Tab?
    /// Here and not in the views: a small window has other views.
    var showsDone = false
    /// The lists that show all of their rows.
    var long: Set<String> = []
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private var work: [Task<Void, Never>] = []

    init(_ core: OpenstyleCore, _ id: String) { (self.core, self.id) = (core, id) }

    func close() {
        core = nil
        for task in work { task.cancel() }
        work = []
    }

    var tab: Tab { chosenTab ?? ((overview?.summarized ?? 0) > 0 ? .overview : .meetings) }
    var writes: Bool { asks || overview?.isWriting == true }

    private func run(_ step: @escaping @MainActor (FolderModel, OpenstyleCore) async -> Void) {
        work = work.suffix(8) + [Task { [weak self] in
            // The folder can close before this starts.
            guard !Task.isCancelled, let self, let core else { return }
            await step(self, core)
        }]
    }

    func load() { run { model, core in await model.read(core) } }

    private func read(_ core: OpenstyleCore) async {
        do {
            let now = try await core.folderOverview(id: id)
            if self.core != nil, now != overview { overview = now }
        } catch { if self.core != nil, overview == nil { fault = DictationFlow.words(error) } }
    }

    /// As long as the page is there: a model also writes by itself after a new summary.
    func watch() async {
        while !Task.isCancelled, let core {
            await read(core)
            try? await Task.sleep(for: .seconds(writes ? 1 : 4))
        }
    }

    func write() {
        guard core != nil, !writes else { return }
        (asks, fault, needsModel) = (true, nil, false)
        run { model, core in
            var words: String?, needs = false
            do { _ = try await core.writeFolderStanding(id: model.id) } catch CoreError.Cancelled {} catch CoreError.Setup { needs = true } catch { words = DictationFlow.words(error) }
            guard model.core != nil else { return }
            await model.read(core)
            (model.asks, model.fault, model.needsModel) = (false, words, needs)
        }
    }

    func cancel() { core?.cancelFolderText(id: id) }

    func finish(_ task: FolderItem, _ done: Bool) { change { try $0.finishFolderTask(folder: $1, key: task.key, done: done) } }

    func hide(_ item: FolderItem, _ kind: FolderItemKind) {
        if change({ try $0.hideFolderItem(folder: $1, kind: kind, key: item.key, hidden: true) }) { hidden = Hidden(kind: kind, key: item.key) }
    }

    func bringBack() {
        guard let hidden else { return }
        if change({ try $0.hideFolderItem(folder: $1, kind: hidden.kind, key: hidden.key, hidden: false) }) { self.hidden = nil }
    }

    @discardableResult private func change(_ step: (OpenstyleCore, String) throws -> Void) -> Bool {
        guard let core else { return false }
        hidden = nil
        do { try step(core, id); fault = nil } catch { fault = DictationFlow.words(error); return false }
        load()
        return true
    }
}

/// Where the folder stands, what is to do, and what was decided and asked.
struct FolderOverviewView: View {
    let model: FolderModel
    let onOpen: (String) -> Void, onModels: () -> Void

    var body: some View {
        if model.needsModel { OSNotice("This needs an AI model.", tone: .neutral) { OSButton("Choose a model", size: .xs, action: onModels) } }
        if let fault = model.fault { OSNotice(fault, tone: .destructive) }
        if let all = model.overview {
            if all.summarized == 0 {
                OSEmptyState("Nothing to show yet", note: "Summarize a meeting of this folder. Then its tasks, decisions and questions come here.", symbol: .document)
            } else {
                standing(all)
                Tasks(model: model, tasks: all.tasks, onOpen: onOpen)
                list("Decisions", all.decisions, .decision, "No decisions yet.")
                list("Open questions", all.questions, .question, "No open questions.")
                if let hidden = model.hidden { OSNotice(hidden.kind == .decision ? "The decision does not show any more." : "The question does not show any more.", tone: .neutral) { OSButton("Undo", size: .xs) { model.bringBack() } } }
                OSSection("Latest meetings") {
                    Short(all.moments.filter { $0.text != nil }, id: \.meeting.id, what: "meetings", in: model) { OSItemRow($0.text ?? "", sources: [$0.meeting.source], onOpen: { onOpen($0.id) }) }
                }
                if !all.people.isEmpty { OSSection("People") { counts(all.people) } }
                if !all.tags.isEmpty { OSSection("Tags") { counts(all.tags) } }
            }
        }
    }

    private func standing(_ all: FolderOverview) -> some View {
        OSSection("Where it stands") {
            if model.writes {
                OSJobCard("An AI model reads the summaries", progress: nil, cancel: "Cancel") { model.cancel() }
            } else if let s = all.standing {
                OSStanding(s.points, note: "Written on \(Meeting.day(s.writtenAt)).\(s.isOld ? " Something changed after that." : "")")
            } else {
                OSList { OSRow("Nothing is written yet", note: all.canWrite ? "An AI model can write it from the summaries." : "The summaries have no open task, decision or question.") }
            }
        } actions: {
            if !model.writes, all.canWrite { OSButton(all.standing == nil ? "Write" : "Write again", symbol: .sparkles, size: .xs) { model.write() } }
        }
    }

    private func list(_ title: String, _ items: [FolderItem], _ kind: FolderItemKind, _ empty: String) -> some View {
        OSSection(title) {
            if items.isEmpty { Text(empty).osText(.body, OSColor.Neutral.mutedForeground) } else {
                Short(items, id: \.key, what: title.lowercased(), in: model) { item in
                    OSItemRow(item.text, details: item.more, sources: item.sources, onOpen: { onOpen($0.id) }) { OSIconButton("Do not show “\(item.text)”", symbol: .close, size: .xs) { model.hide(item, kind) } }
                }
            }
        }
    }

    private func counts(_ all: [FolderCount]) -> some View {
        Text(all.map { "\($0.name) (\($0.meetings))" }.joined(separator: ", ")).osText(.body, OSColor.Neutral.foreground).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }

    private struct Tasks: View {
        let model: FolderModel, tasks: [FolderItem]
        let onOpen: (String) -> Void
        var body: some View {
            let done = tasks.filter(\.done), open = tasks.filter { !$0.done }
            OSSection("To do") {
                if open.isEmpty { Text(done.isEmpty ? "No tasks yet." : "All tasks are done.").osText(.body, OSColor.Neutral.mutedForeground) } else { list(open, "tasks") }
                // Below the open ones, so that they never hide behind "Show all".
                if model.showsDone, !done.isEmpty { list(done, "done tasks") }
            } actions: {
                if !done.isEmpty { OSButton(model.showsDone ? "Hide done" : "Show \(done.count) done", kind: .ghost, size: .xs) { model.showsDone.toggle() } }
            }
        }

        private func list(_ tasks: [FolderItem], _ what: String) -> some View {
            Short(tasks, id: \.key, what: what, in: model) { task in
                OSItemRow(task.text, details: [task.owner, task.due].compactMap { $0 } + task.more, sources: task.sources, done: Binding { task.done } set: { model.finish(task, $0) }, onOpen: { onOpen($0.id) })
            }
        }
    }

    /// The first five, and all of them when the person wants it.
    private struct Short<Item, ID: Hashable, Row: View>: View {
        static var most: Int { 5 }
        let items: [Item], id: KeyPath<Item, ID>
        /// What they are, for VoiceOver.
        let what: String
        let row: (Item) -> Row
        let model: FolderModel
        private var all: Bool { model.long.contains(what) }

        init(_ items: [Item], id: KeyPath<Item, ID>, what: String, in model: FolderModel, @ViewBuilder row: @escaping (Item) -> Row) { (self.items, self.id, self.what, self.model, self.row) = (items, id, what, model, row) }

        var body: some View {
            VStack(alignment: .leading, spacing: OSSpace.space2) {
                OSList { ForEach(all ? items : Array(items.prefix(Self.most)), id: id, content: row) }
                if items.count > Self.most { OSButton(all ? "Show fewer" : "Show all \(items.count)", kind: .ghost, size: .xs) { if all { model.long.remove(what) } else { model.long.insert(what) } }.accessibilityLabel(all ? "Show fewer \(what)" : "Show all \(items.count) \(what)") }
            }
        }
    }
}

extension ItemMeeting {
    var source: OSItemSource { OSItemSource(id: id, title: [title.flatMap { $0.isEmpty ? nil : $0 } ?? "Meeting", startedAt.map(Meeting.day)].compactMap { $0 }.joined(separator: " · ")) }
}

extension FolderItem {
    static let shownMeetings = 3
    var sources: [OSItemSource] { meetings.prefix(Self.shownMeetings).map(\.source) }
    /// Many meetings can say the same.
    var more: [String] { meetings.count > Self.shownMeetings ? ["\(meetings.count) meetings"] : [] }
}
