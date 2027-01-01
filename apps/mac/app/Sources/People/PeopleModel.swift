import Foundation
import Observation
import OpenstyleDesignSystem

/// The persons whose voice the app knows, and what waits for an answer.
@MainActor @Observable final class PeopleModel {
    enum Open: Hashable { case nothing, check, person(String) }
    /// Where a fault shows: where the person did something.
    enum Place: Equatable { case list, person, profile, check, form }
    struct Fault: Equatable { let words: String, place: Place }
    /// A question that takes something away for ever.
    enum Removal: Equatable { case person(Person), all(Int) }
    /// The form for the name of some voices. `from`: the name that they have now.
    struct Naming: Equatable { let places: [VoicePlace]; var from: String? }
    /// Two persons who are one. The second one is chosen in the form.
    struct Merging: Equatable { let first: Person; var second: Person?; var keep: String? }

    private(set) var people: People?
    private(set) var detail: PersonDetail?
    private(set) var profile: PersonProfile?
    private(set) var scan: VoiceScan?
    private(set) var fault: Fault?
    private(set) var news: String?
    private(set) var open = Open.nothing
    var search = ""
    var renames = false { didSet { nameFault = nil } }
    private(set) var nameFault: String?
    var naming: Naming?
    var merging: Merging?
    var toRemove: Removal?
    /// The field for one more other name.
    var editsAliases = false { didSet { alias = "" } }
    var alias = ""
    /// What the person typed, until it is saved.
    var notes = ""
    private(set) var editing: ProfileItem?
    /// The person asked for a profile, and it did not come yet. Its id.
    private(set) var asks: String?
    private(set) var needsModel = false
    private(set) var looks = false
    private(set) var writesByItself = true
    /// The voice that sounds, or that is on its way.
    private(set) var sounds: String?

    /// The meetings show the new names.
    @ObservationIgnored var onChanged: () -> Void = {}
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private let player: SamplePlayer
    @ObservationIgnored private var work: [Int: Task<Void, Never>] = [:]
    @ObservationIgnored private var started = 0
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var answered = 0

    init(_ core: OpenstyleCore, player: SamplePlayer) { (self.core, self.player) = (core, player) }

    func close() {
        saveNotes()
        core = nil
        quiet()
        for task in work.values { task.cancel() }
        work = [:]
        (naming, merging, toRemove) = (nil, nil, nil)
    }

    // MARK: what is there

    var persons: [Person] {
        let words = search.trimmingCharacters(in: .whitespacesAndNewlines)
        let all = people?.persons ?? []
        return words.isEmpty ? all : all.filter { ([$0.name] + $0.aliases + $0.folders).contains { $0.localizedStandardContains(words) } }
    }
    var toCheck: Int { people.map { $0.pairs.count + $0.questions.count + $0.unknown.count } ?? 0 }
    func person(_ id: String) -> Person? { people?.persons.first { $0.id == id } }
    var writes: Bool { asks != nil && asks == detail?.person.id || profile?.isWriting == true }
    /// Names for a voice: those that the app knows.
    func names(_ typed: String) -> [String] {
        let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        return Array((people?.persons ?? []).map(\.name).filter { $0 != typed && $0 != naming?.from && (typed.isEmpty || $0.localizedStandardContains(typed)) }.prefix(6))
    }
    func fault(at place: Place) -> String? { fault?.place == place ? fault?.words : nil }

    // MARK: reading

    @discardableResult private func run(_ step: @escaping @MainActor (PeopleModel, OpenstyleCore) async -> Void) -> Task<Void, Never>? {
        guard core != nil else { return nil }
        started += 1
        let number = started
        let task = Task { [weak self] in
            if !Task.isCancelled, let self, let core { await step(self, core) }
            self?.work[number] = nil
        }
        work[number] = task
        return task
    }

    func load() { run { model, core in await model.read(core) } }

    private func read(_ core: OpenstyleCore) async {
        asked += 1
        let number = asked, id: String? = if case let .person(id) = open { id } else { nil }
        do {
            let all = try await core.people()
            let one: (PersonDetail, PersonProfile)? = if let id, all.persons.contains(where: { $0.id == id }) { (try await core.person(id: id), try await core.personProfile(id: id)) } else { nil }
            guard self.core != nil, number > answered else { return }
            answered = number
            if people != all { people = all }
            let now = core.voiceScan()
            if scan != now { scan = now }
            writesByItself = ((try? core.setting(key: "people_dossier_auto_enabled")) ?? nil) != "false"
            if needsModel, ((try? core.defaultModel(kind: .llm)) ?? nil) != nil { needsModel = false }
            if fault?.place == .list { fault = nil }
            // The person can be at another one by now.
            guard let id, open == .person(id) else { return }
            guard let one else { return show(.nothing) }
            let isNew = detail?.person.id != id
            if detail != one.0 { detail = one.0 }
            let edited = profile.map { notes != $0.notes } ?? false
            if profile != one.1 { profile = one.1 }
            if isNew || !edited { notes = one.1.notes }
        } catch {
            if self.core != nil, number > answered { (answered, fault) = (number, Fault(words: DictationFlow.words(error), place: .list)) }
        }
    }

    /// As long as the page is there.
    func watch() async {
        let task = run { model, core in
            while !Task.isCancelled {
                await model.read(core)
                try? await Task.sleep(for: .seconds(model.scan?.runs == true || model.writes ? 1 : 4))
            }
        }
        await withTaskCancellationHandler { await task?.value } onCancel: { task?.cancel() }
    }

    // MARK: what is open

    func show(_ next: Open) {
        guard open != next else { return }
        saveNotes()
        quiet()
        (open, detail, profile, notes, editsAliases, editing, renames, news, fault, needsModel) = (next, nil, nil, "", false, nil, false, nil, nil, false)
        load()
    }

    // MARK: voices

    func quiet() { if sounds != nil { player.stop() }; sounds = nil }

    /// A second press stops it.
    func play(_ place: VoicePlace) { play(place.key) { try await $0.voiceSample(meeting: place.meeting, label: place.label) } }
    func play(person id: String) { play(id) { try await $0.personSample(id: id) } }

    private func play(_ key: String, _ sample: @escaping (OpenstyleCore) async throws -> Data?) {
        let was = sounds
        quiet()
        guard was != key else { return }
        sounds = key
        run { model, core in
            let sound = try? await sample(core)
            guard model.sounds == key else { return }
            guard let sound, model.player.play(sound, ended: { [weak model] in if model?.sounds == key { model?.sounds = nil } }) else {
                model.sounds = nil
                return model.fail("The sound of this voice is not there any more.", model.here)
            }
        }
    }

    // MARK: what the person does

    private var here: Place { if naming != nil || merging != nil { .form } else if open == .check { .check } else if open == .nothing { .list } else { .person } }
    private func fail(_ words: String, _ place: Place) { fault = Fault(words: words, place: place) }

    @discardableResult private func change(_ place: Place, _ step: (OpenstyleCore) throws -> Void) -> Bool {
        guard let core else { return false }
        (fault, news) = (nil, nil)
        do { try step(core) } catch { fail(DictationFlow.words(error), place); return false }
        load()
        onChanged()
        return true
    }

    /// Yes, this voice is the one that the app found.
    func confirm(_ place: VoicePlace, _ name: String) { change(here) { news = Self.words(try $0.confirmVoice(meeting: place.meeting, label: place.label, name: name), name) } }
    func refuse(_ place: VoicePlace) { change(here) { try $0.refuseVoice(meeting: place.meeting, label: place.label) } }
    func refuse(question: VoiceQuestion) { change(here) { try $0.refuseQuestion(meeting: question.place.meeting, label: question.place.label) } }
    func noise(_ places: [VoicePlace]) { change(here) { try $0.voicesAreNoise(places: places) } }

    func save(name: String) {
        guard let naming else { return }
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let done = change(.form) { core in
            if naming.places.count == 1, let place = naming.places.first {
                news = Self.words(try core.confirmVoice(meeting: place.meeting, label: place.label, name: name), name)
            } else {
                _ = try core.confirmVoices(places: naming.places, name: name)
                news = "“\(name)” has a name in \(Meeting.count(naming.places.count)) now."
            }
        }
        if done { self.naming = nil }
    }

    static func words(_ learned: VoiceLearned, _ name: String) -> String {
        switch learned {
        case .learned: "Openstyle learned the voice of \(name)."
        case .role: "The name is saved. “\(name)” is no person, so Openstyle does not learn the voice."
        case .tooShort: "The name is saved. \(name) speaks too little in this meeting to learn the voice."
        case .noVoice: "The name is saved. Openstyle did not look at the voices of this meeting yet."
        case .otherVoice: "The name is saved for this meeting. This voice sounds very different, so Openstyle did not learn it."
        }
    }

    func rename(_ id: String, _ name: String) {
        guard let core else { return }
        do { try core.renamePerson(id: id, name: name); renames = false; load() } catch { nameFault = DictationFlow.words(error) }
    }
    func setAliases(_ person: Person, _ all: [String]) { if change(.person, { try $0.setPersonAliases(id: person.id, aliases: all) }) { alias = "" } }
    func setOwner(_ person: Person, _ on: Bool) { change(.person) { try $0.setOwner(id: on ? person.id : nil) } }
    func areDifferent(_ pair: PersonPair) { change(here) { try $0.personsAreDifferent(a: pair.first, b: pair.second) } }

    func merge(from: String, into: String) {
        guard change(.form, { try $0.mergePersons(from: from, into: into) }) else { return }
        merging = nil
        if open == .person(from) { show(.person(into)) }
        news = "They are one person now."
    }

    func remove(_ what: Removal) {
        switch what {
        case let .person(person): if change(.person, { try $0.forgetPerson(id: person.id) }) { show(.nothing) }
        case .all: if change(.list, { try $0.forgetAllPersons() }) { show(.nothing) }
        }
    }

    // MARK: the look through the library

    func startScan() { change(.list) { scan = try $0.scanVoices() } }
    func cancelScan() { core?.cancelVoiceScan() }
    /// Only with what the app knows already.
    func findKnown() {
        guard !looks else { return }
        looks = true
        run { model, core in
            let found = try? await core.findKnownVoices()
            model.looks = false
            guard model.core != nil else { return }
            await model.read(core)
            if let found { model.news = found.named + found.asked == 0 ? "No voice without a name is one that Openstyle knows." : "\(found.named) voices have a name now, and \(found.asked) wait for your answer." } else { model.fail("The look for voices did not work.", .list) }
            model.onChanged()
        }
    }

    // MARK: the profile

    func setWritesByItself(_ on: Bool) { change(.list) { try $0.setSetting(key: "people_dossier_auto_enabled", value: on ? "true" : "false") }; writesByItself = on }

    func write() {
        guard case let .person(id) = open, !writes else { return }
        saveNotes()
        (asks, fault, needsModel) = (id, nil, false)
        run { model, core in
            var words: String?, needs = false
            do { try await core.writePersonProfile(id: id) } catch CoreError.Cancelled {} catch CoreError.Setup { needs = true } catch { words = DictationFlow.words(error) }
            guard model.core != nil else { return }
            await model.read(core)
            if model.asks == id { model.asks = nil }
            guard model.open == .person(id) else { return }
            model.needsModel = needs
            if let words { model.fail(words, .profile) }
        }
    }
    func cancelWriting() { if case let .person(id) = open { core?.cancelPersonProfile(id: id) } }
    func choosesModel() { needsModel = false }

    func edit(_ item: ProfileItem?) { editing = item }
    func save(_ text: String, _ section: ProfileSection) {
        guard case let .person(id) = open, let item = editing else { return }
        if change(.profile, { try $0.changeProfileItem(id: id, section: section, item: item.id, text: text) }) { editing = nil }
    }
    func hide(_ item: ProfileItem, _ section: ProfileSection) {
        guard case let .person(id) = open else { return }
        change(.profile) { try $0.hideProfileItem(id: id, section: section, item: item.id) }
    }

    var notesChanged: Bool { profile.map { $0.notes != notes } ?? false }
    /// Also when the person goes to another page.
    func saveNotes() {
        guard let core, notesChanged, let id = detail?.person.id else { return }
        do { try core.setPersonNotes(id: id, text: notes); load() } catch { fail(DictationFlow.words(error), .profile) }
    }
}

extension VoicePlace {
    var key: String { "\(meeting) \(label)" }
    var name: String { title ?? "Untitled meeting" }
}
