import Foundation
import Observation
import OpenstyleDesignSystem
import SwiftUI

/// What the meetings of the open folder say together.
@MainActor @Observable final class FolderModel {
    enum Tab { case overview, meetings }
    /// A decision or a question that the person took away, for the way back. `at`: its row in the list.
    struct Hidden: Equatable { let kind: FolderItemKind, key: String, at: Int }
    enum Part { case standing, tasks, decisions, questions }
    /// What did not work, and where: in this part, at the item with this key.
    struct Fault: Equatable { let words: String, part: Part; var key: String? }

    let id: String
    private(set) var overview: FolderOverview?
    /// The app cannot read the folder. It goes away with the next answer.
    private(set) var readFault: String?
    /// It stays until the person does something else.
    private(set) var fault: Fault?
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
    /// All that still works, by its number.
    @ObservationIgnored private var work: [Int: Task<Void, Never>] = [:]
    @ObservationIgnored private var started = 0
    /// The number of the last question to the core, and of the newest answer.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var answered = 0

    init(_ core: OpenstyleCore, _ id: String) { (self.core, self.id) = (core, id) }

    func close() {
        core = nil
        for task in work.values { task.cancel() }
        work = [:]
    }
    var works: Int { work.count }

    /// `nil`: nobody knows yet.
    var tab: Tab? {
        if let chosenTab { return chosenTab }
        if let overview { return overview.summarized > 0 ? .overview : .meetings }
        return readFault == nil ? nil : .overview
    }
    var writes: Bool { asks || overview?.isWriting == true }

    @discardableResult private func run(_ step: @escaping @MainActor (FolderModel, OpenstyleCore) async -> Void) -> Task<Void, Never>? {
        guard core != nil else { return nil }
        started += 1
        let number = started
        let task = Task { [weak self] in
            // The folder can close before this starts.
            if !Task.isCancelled, let self, let core { await step(self, core) }
            self?.work[number] = nil
        }
        work[number] = task
        return task
    }

    func load() { run { model, core in await model.read(core) } }

    private func read(_ core: OpenstyleCore) async {
        asked += 1
        let number = asked
        let answer: Result<FolderOverview, Error>
        do { answer = .success(try await core.folderOverview(id: id)) } catch { answer = .failure(error) }
        take(answer, number)
    }

    /// Two answers can come in the other order. An older one never takes the place of a newer one.
    func take(_ answer: Result<FolderOverview, Error>, _ number: Int) {
        guard core != nil, number > answered else { return }
        answered = number
        switch answer {
        case let .success(now):
            readFault = nil
            if now != overview { overview = now }
            if needsModel, hasModel { needsModel = false }
        case let .failure(error): readFault = DictationFlow.words(error)
        }
    }
    private var hasModel: Bool { (try? core?.defaultModel(kind: .llm)) != nil }

    /// As long as the page is there: a model also writes by itself after a new summary.
    func watch() async {
        let task = run { model, core in
            while !Task.isCancelled {
                await model.read(core)
                try? await Task.sleep(for: .seconds(model.writes ? 1 : 4))
            }
        }
        await withTaskCancellationHandler { await task?.value } onCancel: { task?.cancel() }
    }

    func write() {
        guard core != nil, !writes else { return }
        (asks, fault, needsModel) = (true, nil, false)
        run { model, core in
            var words: String?, needs = false
            do { _ = try await core.writeFolderStanding(id: model.id) } catch CoreError.Cancelled {} catch CoreError.Setup { needs = true } catch { words = DictationFlow.words(error) }
            guard model.core != nil else { return }
            await model.read(core)
            (model.asks, model.needsModel) = (false, needs)
            if let words { model.fault = Fault(words: words, part: .standing) }
        }
    }

    /// The person goes to the models now.
    func choosesModel() { needsModel = false }

    func cancel() { core?.cancelFolderText(id: id) }

    func finish(_ task: FolderItem, _ done: Bool) { change(.tasks, task.key) { try $0.finishFolderTask(folder: $1, key: task.key, done: done) } }

    func hide(_ item: FolderItem, _ kind: FolderItemKind) {
        let at = items(kind).firstIndex { $0.key == item.key } ?? 0
        if change(Self.part(kind), item.key, { try $0.hideFolderItem(folder: $1, kind: kind, key: item.key, hidden: true) }) { hidden = Hidden(kind: kind, key: item.key, at: at) }
    }

    func bringBack() {
        guard let hidden else { return }
        if change(Self.part(hidden.kind), hidden.key, { try $0.hideFolderItem(folder: $1, kind: hidden.kind, key: hidden.key, hidden: false) }) { self.hidden = nil }
    }

    static func part(_ kind: FolderItemKind) -> Part { kind == .decision ? .decisions : .questions }
    private func items(_ kind: FolderItemKind) -> [FolderItem] { (kind == .decision ? overview?.decisions : overview?.questions) ?? [] }

    /// What the list shows. `nil`: the place of the item that the person took away.
    func rows(_ kind: FolderItemKind) -> [FolderItem?] {
        let all = items(kind)
        guard let hidden, hidden.kind == kind else { return all }
        var rows: [FolderItem?] = all.filter { $0.key != hidden.key }
        rows.insert(nil, at: min(hidden.at, rows.count))
        return rows
    }

    /// When it does not work, all stays as it is, also the way back.
    @discardableResult private func change(_ part: Part, _ key: String, _ step: (OpenstyleCore, String) throws -> Void) -> Bool {
        guard let core else { return false }
        do { try step(core, id) } catch { fault = Fault(words: DictationFlow.words(error), part: part, key: key); return false }
        (hidden, fault) = (nil, nil)
        load()
        return true
    }
}

/// Where the folder stands, what is to do, and what was decided and asked.
struct FolderOverviewView: View {
    let model: FolderModel
    let onOpen: (String) -> Void, onModels: () -> Void

    var body: some View {
        if let fault = model.readFault { OSNotice(fault, tone: .destructive) }
        if let all = model.overview {
            if all.summarized == 0 {
                OSEmptyState("Nothing to show yet", note: "Summarize a meeting of this folder. Then its tasks, decisions and questions come here.", symbol: .document)
            } else {
                standing(all)
                Tasks(model: model, tasks: all.tasks, onOpen: onOpen)
                list("Decisions", all.decisions, .decision, "No decisions yet.")
                list("Open questions", all.questions, .question, "No open questions.")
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
            if model.needsModel { OSNotice("This needs an AI model.", tone: .neutral) { OSButton("Choose a model", size: .xs) { model.choosesModel(); onModels() } } }
            Broken(model: model, part: .standing)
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
        let rows = model.rows(kind), part = FolderModel.part(kind)
        return OSSection(title) {
            Broken(model: model, part: part, besides: rows.map { $0?.key ?? model.hidden?.key })
            if rows.isEmpty { Text(empty).osText(.body, OSColor.Neutral.mutedForeground) } else {
                Short(rows, id: \.rowKey, count: items.count, what: title.lowercased(), in: model) { item in
                    if let item {
                        OSItemRow(item.text, details: item.more, sources: item.sources, onOpen: { onOpen($0.id) }) { OSIconButton("Do not show “\(item.text)”", symbol: .close, size: .xs) { model.hide(item, kind) } }
                        Broken(model: model, part: part, key: item.key)
                    } else {
                        // Where the person looks: in the place of the row that went away.
                        OSRow(kind == .decision ? "The decision does not show any more." : "The question does not show any more.") { EmptyView() } trailing: { OSButton("Undo", size: .xs) { model.bringBack() } }
                        Broken(model: model, part: part, key: model.hidden?.key)
                    }
                }
            }
        }
    }

    /// What did not work: below the row of its item, or at the top of its part when the item has no row (any more).
    private struct Broken: View {
        let model: FolderModel, part: FolderModel.Part
        var key: String?, besides: [String?] = []
        var body: some View {
            if let fault = model.fault, fault.part == part, key == nil ? !besides.contains(fault.key) || fault.key == nil : key == fault.key {
                // In the list, the notice keeps away from its lines.
                if key == nil { OSNotice(fault.words, tone: .destructive) } else { OSNotice(fault.words, tone: .destructive).padding(OSSpace.space3) }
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
                Broken(model: model, part: .tasks, besides: tasks.map(\.key))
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
                Broken(model: model, part: .tasks, key: task.key)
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
        /// Without the place of an item that went away.
        let count: Int
        private var all: Bool { model.long.contains(what) }

        init(_ items: [Item], id: KeyPath<Item, ID>, count: Int? = nil, what: String, in model: FolderModel, @ViewBuilder row: @escaping (Item) -> Row) { (self.items, self.id, self.count, self.what, self.model, self.row) = (items, id, count ?? items.count, what, model, row) }

        var body: some View {
            VStack(alignment: .leading, spacing: OSSpace.space2) {
                OSList { ForEach(all ? items : Array(items.prefix(Self.most)), id: id, content: { item in VStack(alignment: .leading, spacing: 0) { row(item) } }) }
                if items.count > Self.most { OSButton(all ? "Show fewer" : "Show all \(count)", kind: .ghost, size: .xs) { if all { model.long.remove(what) } else { model.long.insert(what) } }.accessibilityLabel(all ? "Show fewer \(what)" : "Show all \(count) \(what)") }
            }
        }
    }
}

extension ItemMeeting {
    var source: OSItemSource { OSItemSource(id: id, title: [title.flatMap { $0.isEmpty ? nil : $0 } ?? "Meeting", startedAt.map(Meeting.day)].compactMap { $0 }.joined(separator: " · ")) }
}

private extension FolderItem? {
    var rowKey: String { self?.key ?? "away" }
}

extension FolderItem {
    static let shownMeetings = 3
    var sources: [OSItemSource] { meetings.prefix(Self.shownMeetings).map(\.source) }
    /// Many meetings can say the same.
    var more: [String] { meetings.count > Self.shownMeetings ? ["\(meetings.count) meetings"] : [] }
}
