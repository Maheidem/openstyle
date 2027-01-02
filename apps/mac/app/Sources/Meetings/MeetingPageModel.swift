import Foundation
import Observation
import OpenstyleDesignSystem

/// One open meeting: its transcript, speakers, summary, tags and sound, and what the person does with them.
@MainActor @Observable final class MeetingPageModel {
    enum Tab { case transcript, summary }
    /// What needs a yes first, because it takes something away.
    enum Question { case transcribe, speakers }
    enum Form: Equatable { case speakers, context, language }

    let id: String
    private(set) var meeting: Meeting
    private(set) var transcript: Transcript?
    private(set) var notes: MeetingNotes?
    private(set) var versions: [SummaryVersion] = []
    private(set) var hasModel = false
    private(set) var usesCalendar = false
    private(set) var advanced = false
    /// The calls of the models, in the place of the page.
    private(set) var inspector: InspectorModel?
    private(set) var fault: String?
    /// A short result, for example after the search for the speakers.
    private(set) var news: String?
    var tab = Tab.transcript
    /// The corrected texts, where there are any.
    var corrected = true
    /// The older summary that is open.
    var version: Int64?
    var question: Question?
    var form: Form?

    // The sound.
    private(set) var length: Double?
    private(set) var position = 0.0
    private(set) var plays = false
    private(set) var opens = false
    var rate = 1.0 { didSet { if plays { player.play(rate: rate) } } }
    /// The turn that a search found, and how often one was shown: the same one can come again.
    private(set) var found: (id: String, number: Int)?
    /// Counts them, so that the same place can come again.
    @ObservationIgnored private var shown = 0
    /// The turn that is heard now. It changes more seldom than the position.
    private(set) var heard: String?

    // The editor of one speaker.
    /// The number of the voice. In the form with all speakers, or at the name in the transcript.
    private(set) var editing: String?
    /// The turn whose name was clicked. `nil`: the editor is in the form.
    private(set) var editingAt: String?
    private(set) var nameFault: String?

    // The editor of the tags.
    var editsTags = false { didSet { (tagText, tagFault) = ("", nil) } }
    var tagText = "" { didSet { if tagText != oldValue { tagFault = nil } } }
    private(set) var tagFault: String?
    private(set) var allTags: [MeetingTag] = []

    /// The list reads the jobs and the states again.
    @ObservationIgnored var onChanged: () -> Void = {}
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private let player: SoundPlayer
    @ObservationIgnored private var opening: Task<Void, Never>?
    @ObservationIgnored private var files: [String] = []
    /// Waits for an answer of the core.
    @ObservationIgnored private var asks: [Task<Void, Never>] = []

    init(_ core: OpenstyleCore, _ meeting: Meeting, _ player: SoundPlayer) {
        (self.core, self.meeting, id, self.player) = (core, meeting, meeting.id, player)
        player.onChange = { [weak self] in self?.moved($0, $1) }
        load(meeting)
    }

    func close() {
        core = nil
        closeInspector()
        onChanged = {}
        ([opening].compactMap { $0 } + asks).forEach { $0.cancel() }
        asks = []
        player.close()
        (plays, opens, length, heard) = (false, false, nil, nil)
        (transcript, notes, versions) = (nil, nil, [])
        (question, form, editsTags, found) = (nil, nil, false, nil)
        stopEditing()
    }

    func load(_ meeting: Meeting) {
        guard let core else { return }
        self.meeting = meeting
        do {
            let new = (try core.transcript(id: id), try core.meetingNotes(id: id), try core.summaryVersions(id: id))
            if new.0 != transcript { transcript = new.0 }
            if new.1 != notes { notes = new.1 }
            if new.2 != versions { versions = new.2 }
            hasModel = try core.defaultModel(kind: .llm) != nil
            usesCalendar = core.usesCalendar
            advanced = try core.setting(key: "advanced_mode") == "true"
        } catch { fault = DictationFlow.words(error) }
        openSound()
        inspector?.load()
    }

    /// Goes to the place that a search found.
    func show(_ hit: SearchHit, for words: [String]) {
        guard core != nil else { return }
        closeInspector()
        found = nil // the mark of the last one goes, also when this one is a title
        switch hit.place {
        case .title: return
        case .summary: (tab, version) = (.summary, nil)
        case let .transcript(start, _):
            (tab, corrected) = (.transcript, true)
            let there = lines.filter { hit.segments.contains($0.id) }
            // A place is some texts long. The best one has the most words of the question.
            func count(_ line: TranscriptLine) -> Int { let own = text(line); return words.filter { own.hasWord($0) }.count }
            let best = there.reduce(nil as TranscriptLine?) { best, line in best.map { count($0) >= count(line) } ?? false ? best : line }
            guard let line = best ?? lines.last(where: { $0.startMs <= start }) else { return }
            shown += 1
            found = (line.id, shown)
        }
    }

    /// Goes to the text of this time. `nil`: the summary.
    func show(at start: Int64?) {
        guard core != nil else { return }
        closeInspector()
        found = nil
        guard let start else { (tab, version) = (.summary, nil); return }
        (tab, corrected) = (.transcript, true)
        guard let line = lines.last(where: { $0.startMs <= start }) else { return }
        shown += 1
        found = (line.id, shown)
    }

    func inspect(_ place: InspectorModel.Place) {
        guard let core else { return }
        stopEditing()
        player.pause()
        form = nil
        inspector = InspectorModel(core, meeting: id, at: place)
    }
    func closeInspector() {
        inspector?.close()
        inspector = nil
    }

    // MARK: the transcript

    var lines: [TranscriptLine] { transcript?.lines ?? [] }
    var speakers: [MeetingSpeaker] { transcript?.speakers ?? [] }
    var hasTranscript: Bool { [.transcribed, .summarized].contains(meeting.state) }
    var hasCorrections: Bool { lines.contains { $0.enhanced != nil } }

    /// A voice that is the same person as another one has the number of that one.
    func voice(_ label: String) -> String { speakers.first { $0.label == label }?.mergedInto ?? label }
    func name(_ label: String) -> String {
        let voice = voice(label)
        return speakers.first { $0.label == voice }?.name ?? "Them \(voice)"
    }

    var turns: [TranscriptTurn] {
        // Many lines and few voices.
        let voices = Dictionary(uniqueKeysWithValues: Set(lines.compactMap(\.speaker)).map { ($0, (name($0), Int(voice($0)) ?? 1)) })
        let quiet = editingAt != nil // then no turn is marked but the one with the editor
        // Never two marks: the one of the sound goes before the one of the search.
        let isHeard = plays && heard != nil, marked = isHeard ? heard : found?.id
        return lines.map { line in
            let known = line.isMe ? nil : line.speaker.flatMap { voices[$0] }
            return TranscriptTurn(
                id: line.id,
                name: line.isMe ? "Me" : known?.0 ?? "Unidentified",
                speaker: line.isMe ? .me : known.map { .voice($0.1) } ?? .unknown,
                nameAction: known.map { "Correct the name of \($0.0)" } ?? "",
                selected: editingAt == line.id,
                text: text(line),
                startMs: line.startMs,
                state: quiet ? .normal : line.id == marked ? (isHeard ? .playing : .found) : .normal
            )
        }
    }
    private func text(_ line: TranscriptLine) -> String { corrected ? line.enhanced ?? line.text : line.text }

    var wholeTextIsEmpty: Bool { tab == .transcript ? lines.isEmpty : notes?.summary == nil }
    /// For the clipboard.
    var wholeText: String {
        switch tab {
        case .transcript: turns.map { "\($0.name): \($0.text)" }.joined(separator: "\n")
        case .summary: notes?.summary?.markdown ?? ""
        }
    }

    // MARK: the sound

    private func openSound() {
        guard let core else { return }
        let sound = (try? core.meetingSound(id: id)) ?? nil
        let now = [sound?.microphone, sound?.others].compactMap { $0 }
        guard now != files else { return }
        files = now
        opening?.cancel()
        player.pause()
        (length, heard) = (nil, nil)
        guard !now.isEmpty else { return }
        opens = true
        opening = Task { [weak self, player] in
            let length = await player.open(now.map { URL(fileURLWithPath: $0) })
            guard let self, !Task.isCancelled else { return }
            (self.length, opens) = (length, false)
        }
    }

    private func moved(_ seconds: Double, _ playing: Bool) {
        position = seconds
        if plays != playing { plays = playing }
        let now = lines.last { Double($0.startMs) / 1_000 <= seconds + 0.01 }?.id
        if heard != now { heard = now }
    }

    /// The person leaves the page, or a recording starts.
    func quiet() { if plays { player.pause() } }
    func toggleSound() { if plays { player.pause() } else if length != nil { player.play(rate: rate) } }
    func seek(to seconds: Double) { player.seek(to: seconds) }
    /// The time of a turn: it plays from there, and a click on the one that plays stops.
    func play(_ turn: String) {
        guard length != nil, let line = lines.first(where: { $0.id == turn }) else { return }
        if plays, heard == turn { return player.pause() }
        player.seek(to: Double(line.startMs) / 1_000)
        player.play(rate: rate)
    }

    // MARK: work

    private func run(_ work: (OpenstyleCore) throws -> Void) {
        guard let core else { return }
        (fault, news) = (nil, nil)
        do { try work(core) } catch { fault = DictationFlow.words(error) }
        onChanged()
    }

    /// A new transcript takes the old one away, so it asks first.
    func askToTranscribe() { if hasTranscript { question = .transcribe } else { transcribe() } }
    func transcribe() { stopEditing(); run { try $0.transcribeMeeting(id: id) } }
    func retry() { run { _ = try $0.retryFailed(id: id) } }
    func enhance() { run { try $0.enhanceMeeting(id: id) } }
    func summarize() { run { try $0.summarizeMeeting(id: id) } }
    func goOn() { run { try $0.resumeMeeting(id: id) } }
    func cancel() { run { _ = $0.cancelMeetingJob(id: id) } }

    var confirmedNames: [String] { speakers.compactMap(\.name) }
    /// The numbers of the voices are new then, so the names go away.
    func askToFindSpeakers() { if speakers.contains(where: { $0.name != nil || $0.mergedInto != nil }) { question = .speakers } else { findSpeakers() } }
    func findSpeakers() {
        stopEditing()
        ask { core in
            let saved = try await core.identifySpeakers(id: self.id)
            guard self.core != nil else { return }
            let count = (try? core.transcript(id: self.id))?.speakers.count ?? 0
            if saved { self.news = count == 1 ? "One other speaker was found." : "\(count) other speakers were found." } else { self.fault = "The new speakers could not be saved. The old ones stay." }
        }
    }
    func newTitle() { ask { _ = try await $0.newMeetingTitle(id: self.id) } }

    /// The answer comes later. After `close` it changes nothing.
    private func ask(_ work: @escaping @MainActor (OpenstyleCore) async throws -> Void) {
        guard let core else { return }
        (fault, news) = (nil, nil)
        asks.append(Task {
            guard !Task.isCancelled else { return }
            do { try await work(core) } catch CoreError.Cancelled {} catch { if self.core != nil { fault = DictationFlow.words(error) } }
            if self.core != nil { onChanged() }
        })
        onChanged() // the job is there at once
    }
    func set(event: MeetingEvent?) { run { try $0.setMeetingEvent(id: id, event: event) } }
    func set(context: String) { run { try $0.setMeetingContext(id: id, text: context) } }
    func set(language: String?) { run { try $0.setMeetingLanguage(id: id, language: language) } }
    var languages: [Language] { core?.languages() ?? [] }

    // MARK: the speakers

    /// `turn`: the editor is at its name. Else it is in the form.
    func edit(_ label: String, at turn: String? = nil) { (editing, editingAt, nameFault) = (label, turn, nil) }
    /// The name of a turn: a second click closes the editor.
    func editName(of turn: String) {
        guard let label = lines.first(where: { $0.id == turn })?.speaker else { return }
        if editingAt == turn { stopEditing() } else { edit(voice(label), at: turn) }
    }
    func stopEditing() { (editing, editingAt, nameFault) = (nil, nil, nil) }

    /// At most five names: the guess of a model, the guests of the event, and the other speakers.
    func suggestions(for label: String, _ typed: String) -> [String] {
        let typed = typed.trimmingCharacters(in: .whitespaces)
        let all = [speakers.first { $0.label == label }?.suggested].compactMap { $0 } + (meeting.event?.guests.compactMap(\.name) ?? []) + confirmedNames
        var seen = Set([speakers.first { $0.label == label }?.name?.lowercased() ?? ""])
        return Array(all.filter { !$0.isEmpty && seen.insert($0.lowercased()).inserted && (typed.isEmpty || $0.localizedStandardContains(typed)) }.prefix(5))
    }
    func others(than label: String) -> [MeetingSpeaker] { speakers.filter { $0.label != label && $0.mergedInto == nil } }

    /// An empty name takes the name away. A refused one stays in the field.
    func save(name: String, for label: String) {
        guard let core else { return }
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            try core.nameSpeaker(id: id, label: label, name: name.isEmpty ? nil : name)
            stopEditing()
        } catch { nameFault = DictationFlow.words(error) }
        load(meeting)
    }
    func merge(_ label: String, into other: String?) {
        guard let core else { return }
        do {
            try core.mergeSpeaker(id: id, label: label, into: other)
            stopEditing()
        } catch { nameFault = DictationFlow.words(error) }
        load(meeting)
    }

    // MARK: the tags

    func openTags() {
        allTags = (try? core?.meetingTags()) ?? []
        editsTags = true
    }
    var tagSuggestions: [String] {
        let typed = tagText.trimmingCharacters(in: .whitespaces), own = Set(notes?.tags ?? [])
        return Array(allTags.sorted { $0.meetings > $1.meetings }.map(\.name).filter { !own.contains($0) && (typed.isEmpty || $0.localizedStandardContains(typed)) }.prefix(5))
    }
    func add(tag: String) { save(tags: (notes?.tags ?? []) + [tag]) }
    func remove(tag: String) { save(tags: (notes?.tags ?? []).filter { $0 != tag }) }
    private func save(tags: [String]) {
        guard let core else { return }
        do {
            _ = try core.setMeetingTags(id: id, tags: tags)
            tagText = ""
            load(meeting)
            onChanged()
        } catch { tagFault = DictationFlow.words(error) }
    }
}

extension String {
    /// The start of a word is the word, as in the marks of `OSSearchHit`: without case and accents, and "art" is not in "party".
    func hasWord(_ word: String) -> Bool {
        var from = startIndex
        while from < endIndex, let place = range(of: word, options: [.caseInsensitive, .diacriticInsensitive], range: from ..< endIndex) {
            if place.lowerBound == startIndex || !self[index(before: place.lowerBound)].isLetter { return true }
            from = place.upperBound
        }
        return false
    }
}
