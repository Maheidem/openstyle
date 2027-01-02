import Foundation
import Observation
import OpenstyleDesignSystem

/// The folders and their meetings, what is open, and what the person changes.
@MainActor @Observable final class MeetingsModel {
    /// What the right side shows.
    enum Open: Hashable { case nothing, folder(String), meeting(String) }
    /// A name that the person writes in its place.
    enum Naming: Equatable { case new(parent: String?), rename(String), meeting(String) }
    /// The list of one folder. `nil` as its key: the meetings without a folder.
    struct Group { var items: [Meeting] = [], total = 0 }

    /// One row of the list.
    struct Line: Identifiable {
        enum What { case folder(MeetingFolder), noFolder, meeting(Meeting), name(String, String), empty(String), more(String?) }
        let id: String, level: Int, what: What
    }

    static let size = 200
    /// Before the id, so that a text from another app is no meeting.
    static let drag = "openstyle-meeting:"
    private(set) var folders: [MeetingFolder] = []
    private(set) var groups: [String?: Group] = [:]
    /// All meetings, also those in folders.
    private(set) var total = 0
    private(set) var jobs: [String: MeetingJob] = [:]
    private(set) var fault: String?
    /// The open meeting as it is now.
    private(set) var meeting: Meeting?
    /// Its page.
    private(set) var page: MeetingPageModel?
    /// What the meetings of the open folder say together.
    private(set) var about: FolderModel?
    /// The folders that show their meetings. `nil`: the meetings without a folder.
    private(set) var expanded: Set<String?> = [nil]
    private(set) var open = Open.nothing
    var naming: Naming? { didSet { nameFault = nil; if naming != oldValue { namings += 1; reveal() } } }
    /// Each field for a name is a new one. With the same identity, macOS 15 gave the next field the text of the last one.
    private var namings = 0
    /// Why the name does not work.
    private(set) var nameFault: String?
    var toDelete: Meeting?
    var folderToDelete: MeetingFolder? {
        didSet { folderHasTalks = folderToDelete.map { folder in (try? core?.askThreads(scope: .folder(id: folder.id)))?.isEmpty == false } ?? false }
    }
    /// Conversations of Ask about the folder. They go away with it.
    private(set) var folderHasTalks = false
    /// What goes to another folder. The person chooses it in a form.
    enum Moves: Equatable { case folder(MeetingFolder), meeting(Meeting) }
    var moves: Moves?
    /// The folder whose description the person writes.
    var describes: MeetingFolder? { didSet { if describes == nil { endSuggestion() } } }
    private var suggestion: Task<Void, Never>?
    var suggests: Bool { suggestion != nil }
    @ObservationIgnored private var stopSuggestion: (() -> Void)?
    // The same work on many meetings.
    private(set) var batch: MeetingBatch?
    /// The person closed the result of this one.
    private var closedBatch: UInt32 = 0
    /// What is left in the open folder.
    private(set) var left: [FolderWork] = []
    /// What the person wants to start. It asks first.
    struct Wish: Equatable { let work: MeetingWork, of: BatchOf, count: Int }
    var wish: Wish?
    /// The person chooses meetings in the open folder.
    var chooses = false { didSet { if !chooses { (chosen, lastChosen) = ([], nil) } } }
    private(set) var chosen: Set<String> = []
    private var lastChosen: String?
    /// The question which event of the calendar a meeting is.
    var picker: EventPicker?
    let imports: MeetingImport, search: MeetingSearch
    /// A meeting goes away now, which can need a moment.
    private(set) var deletes: Set<String> = []
    /// The page of the meetings is in sight.
    @ObservationIgnored var inSight: () -> Bool = { true }
    /// What was open when the import began.
    @ObservationIgnored private var importedFrom = Open.nothing

    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    /// `nil`: no job is watched.
    @ObservationIgnored private(set) var watch: Task<Void, Never>?

    @ObservationIgnored private let player: @MainActor () -> SoundPlayer

    init(_ core: OpenstyleCore, player: @escaping @MainActor () -> SoundPlayer = { MacPlayer() }) {
        (self.core, self.player, imports, search) = (core, player, MeetingImport(core), MeetingSearch(core))
        imports.ask = { [weak self] in self?.picker = $0 }
        imports.onStart = { [weak self] in if let self { importedFrom = open } }
        imports.onImported = { [weak self] in self?.imported($0) }
        search.onShow = { [weak self] in self?.page?.quiet() } // its player is out of sight
        load()
    }

    /// Its transcription starts. Its page opens only when the person still waits for it: an import can take minutes, and what the person writes in the meantime stays.
    private func imported(_ id: String) {
        if inSight(), open == importedFrom, !isBusy { show(meeting: id) }
        // A fault shows where the person looks.
        if let page, page.id == id { page.transcribe() } else { change { try $0.transcribeMeeting(id: id) } }
    }

    /// A form, a question, an editor or the calls of the models are open.
    private var isBusy: Bool {
        if naming != nil || moves != nil || describes != nil || toDelete != nil || folderToDelete != nil || wish != nil || picker != nil || chooses { return true }
        guard let page else { return false }
        return page.form != nil || page.question != nil || page.editing != nil || page.editsTags || page.inspector != nil
    }

    /// The person chooses the event of this meeting, first from its day.
    func pickEvent(for page: MeetingPageModel) {
        guard let core else { return }
        picker = EventPicker(core, at: page.meeting.startedAt.map(Date.init(ms:)) ?? .now, title: "Link a calendar event", note: "The meeting gets the people of the event, and its title when you typed none.", confirm: "Link") { [weak page] in page?.set(event: $0) }
    }

    // MARK: reading

    func load() {
        guard let core else { return }
        do {
            folders = try core.meetingFolders()
            let known = Set(folders.map(\.id))
            expanded = expanded.filter { $0 == nil || known.contains($0!) }
            var shown = expanded
            if case let .folder(id) = open {
                if known.contains(id) { shown.insert(id) } else { open = .nothing }
            }
            groups = try Dictionary(uniqueKeysWithValues: shown.map { ($0, try group($0, count(of: $0))) })
            total = Int(try core.meetings(within: .all, limit: 1, offset: 0).total)
            if case let .meeting(id) = open { meeting = try? core.meeting(id: id) } else { meeting = nil }
            if case .meeting = open, meeting == nil { open = .nothing }
            turnPage()
            if case let .folder(id) = open { left = try core.folderWork(folder: id) } else { left = [] }
            if !chosen.isEmpty { chosen.formIntersection(groups.values.flatMap { $0.items.map(\.id) }) }
            fault = nil
        } catch { fault = DictationFlow.words(error) }
        look()
    }

    /// Another meeting gets another page, and the old one stops its sound.
    private func turnPage() {
        if case let .folder(id) = open, let core {
            if about?.id != id { about?.close(); about = FolderModel(core, id) }
            about?.load()
        } else { about?.close(); about = nil }
        if let meeting, page?.id == meeting.id { page?.load(meeting); return }
        page?.close()
        page = nil
        guard let meeting, let core else { return }
        let new = MeetingPageModel(core, meeting, player())
        new.onChanged = { [weak self] in self?.load() }
        page = new
    }

    /// How many meetings of a folder the person wants to see.
    private func count(of folder: String?) -> Int { max(Self.size, groups[folder]?.items.count ?? 0) }

    private func group(_ folder: String?, _ count: Int) throws -> Group {
        let within = folder.map { MeetingsIn.folder(id: $0) } ?? .noFolder
        var all = Group()
        while let core, all.items.count < count {
            let page = try core.meetings(within: within, limit: UInt32(Self.size), offset: UInt32(all.items.count))
            all.total = Int(page.total)
            all.items += page.items
            if page.items.count < Self.size { break }
        }
        return all
    }

    func more(_ folder: String?) {
        guard core != nil else { return }
        do { groups[folder] = try group(folder, count(of: folder) + Self.size) } catch { fault = DictationFlow.words(error) }
        look()
    }

    /// Only those that are in this folder itself, and not in a folder in it.
    func own(_ folder: String?) -> [Meeting] { groups[folder]?.items.filter { $0.folder == folder } ?? [] }
    /// A folder whose parent is gone is at the top.
    var top: [MeetingFolder] { folders.filter { folder in !folders.contains { $0.id == folder.parent } } }
    func inside(_ id: String) -> [MeetingFolder] { folders.filter { $0.parent == id } }
    func folder(_ id: String?) -> MeetingFolder? { folders.first { $0.id == id } }
    /// "Work / Clients"
    func path(_ id: String?) -> String? {
        guard let own = folder(id) else { return nil }
        return folder(own.parent).map { "\($0.name) / \(own.name)" } ?? own.name
    }

    /// Meetings without a folder, also while their row is closed.
    var loose: Int { max(0, total - top.reduce(0) { $0 + Int($1.meetings) }) }

    /// The list from the top to the bottom. A flat list, so that SwiftUI makes only the rows in sight.
    var lines: [Line] {
        var all: [Line] = []
        func name(_ id: String, _ level: Int, _ label: String, _ text: String = "") { all.append(Line(id: "name \(namings) " + id, level: level, what: .name(label, text))) }
        func meetings(_ folder: String?, _ level: Int, _ empty: String) {
            let (own, key) = (own(folder), folder ?? "")
            for meeting in own {
                if naming == .meeting(meeting.id) { name(meeting.id, level, "Title of the meeting", meeting.title ?? "") } else { all.append(Line(id: meeting.id, level: level, what: .meeting(meeting))) }
            }
            let group = groups[folder] ?? Group()
            if group.total > group.items.count { all.append(Line(id: "more " + key, level: level, what: .more(folder))) }
            if own.isEmpty, folder.map({ inside($0).isEmpty && naming != .new(parent: $0) }) ?? true { all.append(Line(id: "empty " + key, level: level, what: .empty(empty))) }
        }
        func add(_ folder: MeetingFolder, _ level: Int) {
            if naming == .rename(folder.id) { name(folder.id, level, "Folder name", folder.name) } else { all.append(Line(id: "folder " + folder.id, level: level, what: .folder(folder))) }
            guard expanded.contains(folder.id) else { return }
            if naming == .new(parent: folder.id) { name("new", level + 1, "Folder name") }
            if level == 0 { inside(folder.id).forEach { add($0, 1) } }
            meetings(folder.id, level + 1, "No meetings. Drag one here.")
        }
        if naming == .new(parent: nil) { name("new", 0, "Folder name") }
        top.forEach { add($0, 0) }
        all.append(Line(id: "no folder", level: 0, what: .noFolder))
        if expanded.contains(nil) { meetings(nil, 1, total == 0 ? "No meetings yet." : "All meetings are in folders.") }
        return all
    }

    // MARK: work in the background

    /// Each second, as long as something works on a meeting in the list, or on the open one: its folder can be closed.
    private func look() {
        guard let core else { return }
        let all = Set(groups.values.flatMap { $0.items.map(\.id) } + [meeting?.id].compactMap { $0 })
        let now = Dictionary(uniqueKeysWithValues: all.compactMap { id in core.meetingJob(id: id).map { (id, $0) } })
        let done = Set(jobs.keys).subtracting(now.keys)
        if jobs != now { jobs = now }
        let many = core.meetingBatch()
        if batch != many { batch = many }
        watch?.cancel()
        watch = nil
        if let page, now[page.id] != nil { page.inspector?.load() }
        // An end changes the state of its meeting, and its texts.
        if !done.isEmpty { search.look(); return load() }
        guard !now.isEmpty || batch?.active == true else { return }
        watch = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { self?.look() }
        }
    }

    /// The app ends: from now on nothing here asks the core.
    func close() {
        core = nil
        imports.close()
        search.close()
        picker?.close()
        (picker, naming, nameFault, toDelete, folderToDelete, moves, describes, wish) = (nil, nil, nil, nil, nil, nil, nil, nil)
        (chooses, batch, left, jobs, deletes) = (false, nil, [], [:], [])
        page?.close()
        about?.close()
        (page, about, meeting, open) = (nil, nil, nil, .nothing)
        watch?.cancel()
        watch = nil
    }

    // MARK: what is open

    func toggle(_ folder: String?) {
        if expanded.contains(folder) { expanded.remove(folder) } else { expanded.insert(folder) }
        load()
    }

    /// The place that a search found.
    func open(_ hit: SearchHit) {
        show(meeting: hit.meeting)
        page?.show(hit, for: search.asked?.words ?? [])
    }

    /// The place behind a mark of an answer.
    func show(_ source: AskSource) {
        show(meeting: source.meeting)
        page?.show(at: source.startMs)
    }

    func show(folder id: String) { search.leave(); chooses = false; (open, naming) = (.folder(id), nil); expanded.insert(id); load() }

    /// Its folder opens too, so that the row is in sight.
    func show(meeting id: String) {
        search.leave()
        (open, naming) = (.meeting(id), nil)
        if let meeting = try? core?.meeting(id: id) { expand(meeting.folder) }
        load()
    }

    func back() { search.leave(); (open, naming, meeting) = (.nothing, nil, nil); turnPage() }

    private func expand(_ id: String?) {
        expanded.insert(id)
        if let parent = folder(id)?.parent { expanded.insert(parent) }
    }

    /// A new recording goes into the folder that is open, or into that of the open meeting.
    var target: String? {
        switch open {
        case .nothing: nil
        case let .folder(id): id
        case .meeting: meeting?.folder
        }
    }

    // MARK: work on many meetings

    /// The batch that runs, or its result until the person closes it.
    var shownBatch: MeetingBatch? { batch.flatMap { $0.number > 0 && ($0.active || $0.number != closedBatch) ? $0 : nil } }
    func closeBatch() { closedBatch = batch?.number ?? 0 }
    func startBatch(_ wish: Wish) {
        guard let core else { return }
        do {
            batch = try core.startMeetingBatch(work: wish.work, of: wish.of)
            if case .meetings = wish.of { chooses = false }
            load()
        } catch { fault = DictationFlow.words(error) }
    }
    func cancelBatch() {
        guard let core else { return }
        batch = core.cancelMeetingBatch()
        load()
    }
    /// `range`: all from the last click to this one.
    func choose(_ id: String, range: Bool, in order: [String]) {
        if range, let from = lastChosen.flatMap(order.firstIndex(of:)), let to = order.firstIndex(of: id) {
            chosen.formUnion(order[min(from, to) ... max(from, to)])
        } else if chosen.remove(id) == nil { chosen.insert(id) }
        lastChosen = id
    }
    func chooseAll(_ ids: [String]) { chosen = Set(ids) }

    // MARK: changes

    /// The row of the field for a name. The list scrolls to it.
    var namingLine: String? {
        switch naming {
        case .new: "name \(namings) new"
        case let .rename(id), let .meeting(id): "name \(namings) " + id
        case nil: nil
        }
    }

    /// The field is in the list, so its folder opens, and the list goes on until the meeting is in it.
    private func reveal() {
        switch naming {
        case let .rename(id):
            guard let parent = folder(id)?.parent, !expanded.contains(parent) else { return }
            expanded.insert(parent)
            load()
        case let .meeting(id):
            guard let meeting = try? core?.meeting(id: id) else { return }
            let folder = meeting.folder
            if !expanded.contains(folder) || groups[folder] == nil { expand(folder); load() }
            while let group = groups[folder], group.items.count < group.total, !group.items.contains(where: { $0.id == id }) {
                let count = group.items.count
                more(folder)
                if groups[folder]?.items.count == count { break }
            }
        case .new, nil: break
        }
    }

    /// The name of the field. A refused name stays in the field, with the reason.
    func save(name: String) {
        guard let naming, let core else { return }
        do {
            switch naming {
            case let .new(parent):
                let id = try core.addMeetingFolder(name: name, description: nil, color: nil, parent: parent)
                self.naming = nil
                // A folder in a folder shows under its parent, and what is open stays.
                if let parent { expanded.insert(parent); load() } else { show(folder: id) }
            case let .rename(id):
                // Only the name: the database can have a color that this app shows as another one.
                try core.renameMeetingFolder(id: id, name: name)
                self.naming = nil
                load()
            case let .meeting(id):
                try core.renameMeeting(id: id, title: name)
                self.naming = nil
                load()
            }
        } catch { nameFault = DictationFlow.words(error) }
    }

    func add(in parent: String?) {
        if let parent { expanded.insert(parent); load() }
        naming = .new(parent: parent)
    }

    private func change(_ work: (OpenstyleCore) throws -> Void) {
        guard let core else { return }
        do { try work(core); load() } catch { load(); fault = DictationFlow.words(error) }
    }

    /// Only after the person chose it.
    func color(_ folder: MeetingFolder, _ color: OSFolderColor?) { change { try $0.colorMeetingFolder(id: folder.id, color: color?.savedName) } }
    func describe(_ folder: MeetingFolder, _ text: String) {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        change { try $0.describeMeetingFolder(id: folder.id, text: text.isEmpty ? nil : text) }
    }

    /// From the summaries, for the person to change.
    func suggestDescription(_ folder: MeetingFolder, _ end: @escaping @MainActor (Result<String, Fault>) -> Void) {
        guard let core, suggestion == nil else { return }
        stopSuggestion = { core.cancelFolderDescription(id: folder.id) }
        suggestion = Task { [weak self] in
            guard !Task.isCancelled else { return }
            let result: Result<String, Fault>
            do { result = .success(try await core.suggestFolderDescription(id: folder.id)) } catch CoreError.Setup { result = .failure(Fault(words: "This needs an AI model. Choose one under Models.", isBroken: false)) } catch { result = .failure(Fault(words: DictationFlow.words(error))) }
            // After the form closed, nobody waits for it, and another suggestion can be there.
            guard !Task.isCancelled, let self else { return }
            (suggestion, stopSuggestion) = (nil, nil)
            end(result)
        }
    }
    /// The form is away: the model stops too.
    private func endSuggestion() {
        suggestion?.cancel()
        stopSuggestion?()
        (suggestion, stopSuggestion) = (nil, nil)
    }
    struct Fault: Error { let words: String; var isBroken = true }

    /// The places for a folder: the top, and each other folder there. None for a folder that has folders, because there are only two levels.
    func places(for folder: MeetingFolder) -> [MeetingFolder?] {
        guard folder.folders == 0 else { return [] }
        return ([nil] + top.filter { $0.id != folder.id }.map(Optional.some)).filter { $0?.id != folder.parent }
    }
    /// Where the thing in the form can go. `nil`: the top level, or no folder.
    var destinations: [(value: String?, title: String)] {
        switch moves {
        case let .folder(folder): places(for: folder).map { ($0?.id, $0?.name ?? "Top level") }
        case let .meeting(meeting): (meeting.folder == nil ? [] : [(nil, "No folder")]) + folders.filter { $0.id != meeting.folder }.map { ($0.id, path($0.id) ?? $0.name) }
        case nil: []
        }
    }
    func move(to folder: String?) {
        let what = moves
        moves = nil
        switch what {
        case let .folder(own): move(own, to: folder)
        case let .meeting(meeting): move(meetings: [meeting.id], to: folder)
        case nil: break
        }
    }
    func move(_ folder: MeetingFolder, to parent: String?) {
        if let parent { expanded.insert(parent) }
        change { try $0.moveMeetingFolder(id: folder.id, parent: parent) }
    }
    func move(meetings ids: [String], to folder: String?) {
        change { try $0.moveMeetings(ids: ids, folder: folder); expand(folder) }
    }

    /// The person lets a meeting go over a folder. False: it is not one of ours.
    func drop(_ texts: [String], on folder: String?) -> Bool {
        let ids = texts.filter { $0.hasPrefix(Self.drag) }.map { String($0.dropFirst(Self.drag.count)) }
        let moved = ids.compactMap { try? core?.meeting(id: $0) }.filter { $0.folder != folder }
        guard !moved.isEmpty else { return false }
        move(meetings: moved.map(\.id), to: folder)
        return true
    }

    func delete(_ folder: MeetingFolder) { change { try $0.deleteMeetingFolder(id: folder.id) } }

    /// It ends the work on the meeting first. When its sound cannot go, the meeting stays in the list.
    func delete(_ meeting: Meeting) {
        guard core != nil, deletes.insert(meeting.id).inserted else { return }
        Task {
            var words: String?
            do { try await core?.deleteMeeting(id: meeting.id) } catch { words = DictationFlow.words(error) }
            deletes.remove(meeting.id)
            load()
            if let words, core != nil { fault = words }
        }
    }
}

extension MeetingFolder: Identifiable {
    var shown: OSFolderColor? { color.flatMap(OSFolderColor.init(saved:)) }
}
extension Meeting: Identifiable {}
