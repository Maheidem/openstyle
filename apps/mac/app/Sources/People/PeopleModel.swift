import Foundation
import Observation
import OpenstyleDesignSystem

/// The persons whose voice the app knows, and what waits for an answer.
@MainActor @Observable final class PeopleModel {
    enum Open: Hashable { case nothing, check, person(String) }
    /// The part of the page where the person did something, and the row in it.
    struct Spot: Equatable {
        enum Part: Equatable { case list, person, profile, items(ProfileSection), notes, aliases, similar, meetings, questions, unknown, pairs, form, sound }
        let part: Part
        var key: String?
        init(_ part: Part, _ key: String? = nil) { (self.part, self.key) = (part, key) }
    }
    /// What the app says about it, at the same place. It stays until the person does something else.
    struct Answer: Equatable { let words: String, spot: Spot, isFault: Bool }
    /// An item that the person took away, for the way back. `at`: its row.
    struct Hidden: Equatable { let section: ProfileSection, id: String, at: Int, item: HiddenItem }
    /// A question that takes something away for ever.
    enum Removal: Equatable { case person(Person), all(Int) }
    /// The form for the name of some voices. `from`: the name that they have now.
    struct Naming: Equatable { let places: [VoicePlace]; var from: String?; var spot = Spot(.person) }
    /// Two persons who are one. The second one is chosen in the form.
    struct Merging: Equatable { let first: Person; var second: Person?; var keep: String?; var spot = Spot(.person) }

    private(set) var people: People?
    private(set) var detail: PersonDetail?
    private(set) var profile: PersonProfile?
    private(set) var scan: VoiceScan?
    private(set) var answer: Answer?
    /// The app cannot read the persons. It goes away with the next answer of the core.
    private(set) var readFault: String?
    private(set) var hidden: Hidden?
    private(set) var open = Open.nothing
    var search = ""
    var renames = false { didSet { nameFault = nil } }
    private(set) var nameFault: String?
    var naming: Naming? { didSet { if naming != nil { answer = nil } } }
    var merging: Merging? { didSet { if oldValue == nil, merging != nil { answer = nil } } }
    var toRemove: Removal?
    /// The field for one more other name.
    var editsAliases = false { didSet { alias = ""; if answer?.spot.part == .aliases { answer = nil } } }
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

    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private let player: SamplePlayer
    @ObservationIgnored private var work: [Int: Task<Void, Never>] = [:]
    @ObservationIgnored private var started = 0
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var answered = 0
    @ObservationIgnored private var listens = 0

    init(_ core: OpenstyleCore, player: SamplePlayer) { (self.core, self.player) = (core, player) }

    func close() {
        saveNotes()
        core = nil
        quiet()
        for task in work.values { task.cancel() }
        work = [:]
        (naming, merging, toRemove, hidden, looks, asks) = (nil, nil, nil, nil, false, nil)
    }
    var works: Int { work.count }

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
    func fault(at part: Spot.Part, _ key: String? = nil) -> String? { answer?.isFault == true && answer?.spot == Spot(part, key) ? answer?.words : nil }
    /// What the list shows. `nil`: the place of the item that the person took away.
    func rows(_ section: ProfileSection) -> [ProfileItem?] {
        let all: [ProfileItem] = switch section {
        case .expertise: profile?.expertise ?? []
        case .style: profile?.style ?? []
        case .theirs: profile?.theirs ?? []
        case .yours: profile?.yours ?? []
        }
        guard let hidden, hidden.section == section else { return all }
        var rows: [ProfileItem?] = all.filter { $0.id != hidden.id }
        rows.insert(nil, at: min(hidden.at, rows.count))
        return rows
    }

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
            readFault = nil
            // The person can be at another one by now.
            guard let id, open == .person(id) else { return }
            guard let one else { return show(.nothing) }
            let isNew = detail?.person.id != id
            if detail != one.0 { detail = one.0 }
            let edited = profile.map { notes != $0.notes } ?? false
            if profile != one.1 { profile = one.1 }
            if isNew || !edited { notes = one.1.notes }
        } catch {
            if self.core != nil, number > answered { (answered, readFault) = (number, DictationFlow.words(error)) }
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
        (open, detail, profile, notes, editsAliases, editing, renames, answer, hidden, needsModel) = (next, nil, nil, "", false, nil, false, nil, nil, false)
        load()
    }

    // MARK: voices

    func quiet() { if sounds != nil { player.stop() }; sounds = nil }

    /// A second press stops it.
    func play(_ place: VoicePlace, _ spot: Spot) { play(place.key, spot) { try await $0.voiceSample(meeting: place.meeting, label: place.label) } }
    func play(person id: String, _ spot: Spot = Spot(.person)) { play(id, spot) { try await $0.personSample(id: id) } }

    private func play(_ key: String, _ spot: Spot, _ sample: @escaping (OpenstyleCore) async throws -> Data?) {
        let was = sounds
        quiet()
        guard was != key else { return }
        if answer?.spot == spot { answer = nil }
        sounds = key
        listens += 1
        let number = listens
        run { model, core in
            let sound = try? await sample(core)
            // The person stopped it, or wants another one or the same one again.
            guard model.sounds == key, model.listens == number else { return }
            guard let sound, model.player.play(sound, ended: { [weak model] in if model?.listens == number { model?.sounds = nil } }) else {
                model.sounds = nil
                return model.fail("The sound of this voice is not there any more.", spot)
            }
        }
    }

    // MARK: what the person does

    private func fail(_ words: String, _ spot: Spot) { answer = Answer(words: words, spot: spot, isFault: true) }
    private func tell(_ words: String, _ spot: Spot) { answer = Answer(words: words, spot: spot, isFault: false) }

    /// When it does not work, all stays as it is, also the way back.
    @discardableResult private func change(_ spot: Spot, _ step: (OpenstyleCore) throws -> Void) -> Bool {
        guard let core else { return false }
        do { try step(core) } catch { fail(DictationFlow.words(error), spot); return false }
        (answer, hidden) = (nil, nil)
        load()
        return true
    }

    /// Yes, this voice is the one that the app found.
    func confirm(_ place: VoicePlace, _ name: String, _ spot: Spot) {
        var learned = VoiceLearned.learned
        if change(spot, { learned = try $0.confirmVoice(meeting: place.meeting, label: place.label, name: name) }) { tell(Self.words(learned, name), spot) }
    }
    func refuse(_ place: VoicePlace, _ spot: Spot) { change(spot) { try $0.refuseVoice(meeting: place.meeting, label: place.label) } }
    func refuse(question: VoiceQuestion) { change(Spot(.questions, question.place.key)) { try $0.refuseQuestion(meeting: question.place.meeting, label: question.place.label) } }
    func noise(_ places: [VoicePlace], _ spot: Spot) { change(spot) { try $0.voicesAreNoise(places: places) } }

    func save(name: String) {
        guard let naming else { return }
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        var words = "\(naming.places.count) voices have the name “\(name)” now."
        let done = change(Spot(.form)) { core in
            if naming.places.count == 1, let place = naming.places.first {
                words = Self.words(try core.confirmVoice(meeting: place.meeting, label: place.label, name: name), name)
            } else {
                _ = try core.confirmVoices(places: naming.places, name: name)
            }
        }
        guard done else { return }
        self.naming = nil
        tell(words, naming.spot)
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
    func setAliases(_ person: Person, _ all: [String]) { if change(Spot(.aliases), { try $0.setPersonAliases(id: person.id, aliases: all) }) { alias = "" } }
    func setOwner(_ person: Person, _ on: Bool) { change(Spot(.person)) { try $0.setOwner(id: on ? person.id : nil) } }
    func areDifferent(_ pair: PersonPair, _ spot: Spot) { change(spot) { try $0.personsAreDifferent(a: pair.first, b: pair.second) } }

    func merge(from: String, into: String) {
        guard let spot = merging?.spot, change(Spot(.form), { try $0.mergePersons(from: from, into: into) }) else { return }
        merging = nil
        if open == .person(from) { show(.person(into)) }
        if case .person = open { tell("They are one person now.", Spot(.person)) } else { tell("They are one person now.", spot) }
    }

    func remove(_ what: Removal) {
        switch what {
        case let .person(person): if change(Spot(.person), { try $0.forgetPerson(id: person.id) }) { show(.nothing) }
        case .all: if change(Spot(.list), { try $0.forgetAllPersons() }) { show(.nothing) }
        }
    }

    // MARK: the look through the library

    func startScan() { change(Spot(.list)) { scan = try $0.scanVoices() } }
    func cancelScan() { core?.cancelVoiceScan() }
    /// Only with what the app knows already.
    func findKnown() {
        guard !looks else { return }
        (looks, answer) = (true, nil)
        run { model, core in
            // Busy until the page says what it found, so that no second look starts before.
            defer { model.looks = false }
            let found = try? await core.findKnownVoices()
            guard model.core != nil else { return }
            await model.read(core)
            if let found { model.tell(Person.found(found) ?? "No voice without a name is one that Openstyle knows.", Spot(.list)) } else { model.fail("The look for voices did not work.", Spot(.list)) }
        }
    }

    // MARK: the profile

    func setWritesByItself(_ on: Bool) { if change(Spot(.list), { try $0.setSetting(key: "people_dossier_auto_enabled", value: on ? "true" : "false") }) { writesByItself = on } }

    func write() {
        guard case let .person(id) = open, !writes else { return }
        saveNotes()
        (asks, answer, hidden, needsModel) = (id, nil, nil, false)
        run { model, core in
            var words: String?, needs = false
            do { try await core.writePersonProfile(id: id) } catch CoreError.Cancelled {} catch CoreError.Setup { needs = true } catch { words = DictationFlow.words(error) }
            guard model.core != nil else { return }
            await model.read(core)
            if model.asks == id { model.asks = nil }
            guard model.open == .person(id) else { return }
            model.needsModel = needs
            if let words { model.fail(words, Spot(.profile)) }
        }
    }
    func cancelWriting() { if case let .person(id) = open { core?.cancelPersonProfile(id: id) } }
    func choosesModel() { needsModel = false }

    func edit(_ item: ProfileItem?) { (editing, answer) = (item, nil) }
    func save(_ text: String, _ section: ProfileSection) {
        guard case let .person(id) = open, let item = editing else { return }
        if change(Spot(.items(section), item.id), { try $0.changeProfileItem(id: id, section: section, item: item.id, text: text) }) { editing = nil }
    }
    func hide(_ item: ProfileItem, _ section: ProfileSection) {
        guard case let .person(id) = open else { return }
        let at = rows(section).compactMap { $0 }.firstIndex { $0.id == item.id } ?? 0
        var gone: HiddenItem?
        if change(Spot(.items(section), item.id), { gone = try $0.hideProfileItem(id: id, section: section, item: item.id) }), let gone { hidden = Hidden(section: section, id: item.id, at: at, item: gone) }
    }
    func bringBack() {
        guard case let .person(id) = open, let hidden else { return }
        change(Spot(.items(hidden.section), hidden.id)) { try $0.showProfileItem(id: id, section: hidden.section, hidden: hidden.item) }
    }

    var notesChanged: Bool { profile.map { $0.notes != notes } ?? false }
    /// Also when the person goes to another page.
    func saveNotes() {
        guard let core, notesChanged, let id = detail?.person.id else { return }
        do { try core.setPersonNotes(id: id, text: notes); load() } catch { fail(DictationFlow.words(error), Spot(.notes)) }
    }
}

extension VoicePlace {
    var key: String { "\(meeting) \(label)" }
    var name: String { title ?? "Untitled meeting" }
}
