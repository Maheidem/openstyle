import Foundation
import Observation
import OpenstyleDesignSystem

/// The folders and their meetings, what is open, and what the person changes.
@MainActor @Observable final class MeetingsModel {
    /// What the right side shows.
    enum Open: Equatable { case nothing, folder(String), meeting(String) }
    /// A name that the person writes in its place.
    enum Naming: Equatable { case new(parent: String?), rename(String) }
    /// The list of one folder. `nil` as its key: the meetings without a folder.
    struct Group { var items: [Meeting] = [], total = 0 }

    static let size = 200
    private(set) var folders: [MeetingFolder] = []
    private(set) var groups: [String?: Group] = [:]
    /// All meetings, also those in folders.
    private(set) var total = 0
    private(set) var jobs: [String: MeetingJob] = [:]
    private(set) var fault: String?
    /// The folders that show their meetings. `nil`: the meetings without a folder.
    private(set) var expanded: Set<String?> = [nil]
    private(set) var open = Open.nothing
    var naming: Naming? { didSet { nameFault = nil } }
    /// Why the name does not work.
    private(set) var nameFault: String?
    var toDelete: Meeting?
    var folderToDelete: MeetingFolder?
    /// The folder whose description the person writes.
    var describes: MeetingFolder?
    /// A meeting goes away now, which can need a moment.
    private(set) var deletes: Set<String> = []

    private let core: OpenstyleCore
    @ObservationIgnored private var watch: Task<Void, Never>?

    init(_ core: OpenstyleCore) { self.core = core; load() }

    // MARK: reading

    func load() {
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
            if case let .meeting(id) = open, (try? core.meeting(id: id)) == nil { open = .nothing }
            fault = nil
        } catch { fault = DictationFlow.words(error) }
        look()
    }

    /// How many meetings of a folder the person wants to see.
    private func count(of folder: String?) -> Int { max(Self.size, groups[folder]?.items.count ?? 0) }

    private func group(_ folder: String?, _ count: Int) throws -> Group {
        let within = folder.map { MeetingsIn.folder(id: $0) } ?? .noFolder
        var all = Group()
        while all.items.count < count {
            let page = try core.meetings(within: within, limit: UInt32(Self.size), offset: UInt32(all.items.count))
            all.total = Int(page.total)
            all.items += page.items
            if page.items.count < Self.size { break }
        }
        return all
    }

    func more(_ folder: String?) {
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

    // MARK: work in the background

    /// Each second, as long as something works on a meeting in the list.
    private func look() {
        let all = Set(groups.values.flatMap { $0.items.map(\.id) })
        let now = Dictionary(uniqueKeysWithValues: all.compactMap { id in core.meetingJob(id: id).map { (id, $0) } })
        let done = Set(jobs.keys).subtracting(now.keys)
        if jobs != now { jobs = now }
        watch?.cancel()
        // An end changes the state of its meeting.
        if !done.isEmpty { return load() }
        guard !now.isEmpty else { return }
        watch = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { self?.look() }
        }
    }

    // MARK: what is open

    func toggle(_ folder: String?) {
        if expanded.contains(folder) { expanded.remove(folder) } else { expanded.insert(folder) }
        load()
    }

    func show(folder id: String) { (open, naming) = (.folder(id), nil); expanded.insert(id); load() }

    /// Its folder opens too, so that the row is in sight.
    func show(meeting id: String) {
        (open, naming) = (.meeting(id), nil)
        if let meeting = try? core.meeting(id: id) { expand(meeting.folder) }
        load()
    }

    func back() { (open, naming) = (.nothing, nil) }

    private func expand(_ id: String?) {
        expanded.insert(id)
        if let parent = folder(id)?.parent { expanded.insert(parent) }
    }

    /// A new recording goes into the folder that is open, or into that of the open meeting.
    var target: String? {
        switch open {
        case .nothing: nil
        case let .folder(id): id
        case let .meeting(id): (try? core.meeting(id: id))?.folder
        }
    }

    // MARK: changes

    /// The name of the field. A refused name stays in the field, with the reason.
    func save(name: String) {
        guard let naming else { return }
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
            }
        } catch { nameFault = DictationFlow.words(error) }
    }

    func add(in parent: String?) {
        if let parent { expanded.insert(parent); load() }
        naming = .new(parent: parent)
    }

    private func change(_ work: () throws -> Void) {
        do { try work(); load() } catch { load(); fault = DictationFlow.words(error) }
    }

    /// Only after the person chose it.
    func color(_ folder: MeetingFolder, _ color: OSFolderColor?) { change { try core.colorMeetingFolder(id: folder.id, color: color?.savedName) } }
    func describe(_ folder: MeetingFolder, _ text: String) {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        change { try core.describeMeetingFolder(id: folder.id, text: text.isEmpty ? nil : text) }
    }

    /// The places for a folder: the top, and each other folder there. None for a folder that has folders, because there are only two levels.
    func places(for folder: MeetingFolder) -> [MeetingFolder?] {
        guard folder.folders == 0 else { return [] }
        return ([nil] + top.filter { $0.id != folder.id }.map(Optional.some)).filter { $0?.id != folder.parent }
    }
    func move(_ folder: MeetingFolder, to parent: String?) {
        if let parent { expanded.insert(parent) }
        change { try core.moveMeetingFolder(id: folder.id, parent: parent) }
    }
    func move(meetings ids: [String], to folder: String?) {
        change { try core.moveMeetings(ids: ids, folder: folder); expand(folder) }
    }

    func delete(_ folder: MeetingFolder) { change { try core.deleteMeetingFolder(id: folder.id) } }

    /// It ends the work on the meeting first. When its sound cannot go, the meeting stays in the list.
    func delete(_ meeting: Meeting) {
        guard deletes.insert(meeting.id).inserted else { return }
        Task {
            var words: String?
            do { try await core.deleteMeeting(id: meeting.id) } catch { words = DictationFlow.words(error) }
            deletes.remove(meeting.id)
            load()
            if let words { fault = words }
        }
    }
}

extension MeetingFolder: Identifiable {
    var shown: OSFolderColor? { color.flatMap(OSFolderColor.init(saved:)) }
}
extension Meeting: Identifiable {}
