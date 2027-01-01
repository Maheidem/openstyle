import Foundation
import Observation
import OpenstyleDesignSystem
import SwiftUI

/// Finds places in the meetings by their meaning.
@MainActor @Observable final class MeetingSearch {
    /// What the results belong to.
    struct Asked: Equatable {
        let question: String, folder: MeetingFolder?
        /// Those that say something: not "the" and "of".
        let words: [String]
    }

    var text = "" { didSet { if text.isEmpty { close(results: true) } } }
    private(set) var asked: Asked?
    /// `nil`: the search runs, or it did not work.
    private(set) var hits: [SearchHit]?
    private(set) var fault: String?
    /// The results are in the place of what is open.
    private(set) var shows = false { didSet { if shows, !oldValue { onShow() } } }
    /// The open meeting goes out of sight.
    @ObservationIgnored var onShow: () -> Void = {}
    /// The most places of one search.
    static let most = 20
    private(set) var status: SearchStatus?
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private(set) var watch: Task<Void, Never>?

    init(_ core: OpenstyleCore) { self.core = core }

    func close() {
        core = nil
        onShow = {}
        work?.cancel()
        watch?.cancel()
        (work, watch, text, status) = (nil, nil, "", nil)
    }

    var ready: Bool { status?.model != nil }
    /// "12 of 30": some meetings cannot be found yet.
    var building: String? { status.flatMap { $0.model != nil && $0.ready + $0.failed < $0.meetings ? "Openstyle prepares your meetings: \($0.ready) of \($0.meetings)." : nil } }

    /// Some did not work. They come again by themselves, or after a change of their text.
    var failed: String? { status.flatMap { $0.failed == 0 ? nil : $0.failed == 1 ? "The search cannot find 1 meeting now." : "The search cannot find \($0.failed) meetings now." } }

    /// Each second, as long as the index grows. The page of the meetings calls it.
    func look() {
        guard let core else { return }
        let now = try? core.searchStatus()
        if now != status { status = now }
        watch?.cancel()
        watch = building == nil ? nil : Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { self?.look() }
        }
    }
    /// The page is away.
    func rest() { watch?.cancel(); watch = nil }

    /// In this folder and the folders in it, or in all meetings.
    func ask(in folder: MeetingFolder?) { ask(text.trimmingCharacters(in: .whitespacesAndNewlines), in: folder) }
    /// The same question, also when the person wrote something else in the field since then.
    func askAgain() { if let asked { ask(asked.question, in: asked.folder) } }

    private func ask(_ question: String, in folder: MeetingFolder?) {
        guard let core, ready, !question.isEmpty else { return }
        (asked, hits, fault, shows) = (Asked(question: question, folder: folder, words: core.searchWords(question: question)), nil, nil, true)
        work?.cancel()
        work = Task { [weak self] in
            // The app can end before this starts.
            guard !Task.isCancelled, let core = self?.core else { return }
            var found: [SearchHit]?, words: String?
            do { found = try await core.searchMeetings(question: question, within: folder.map { .folder(id: $0.id) } ?? .all, tags: [], most: UInt32(Self.most)) } catch { words = DictationFlow.words(error) }
            // The person asked something else, or the app ends.
            guard !Task.isCancelled, let self, self.core != nil else { return }
            (hits, fault) = (found, words)
            look()
        }
    }

    /// Something else opens. The results stay, so that the person can come back to them.
    func leave() { shows = false }
    func comeBack() { if asked != nil { shows = true } }
    func close(results: Bool) {
        work?.cancel()
        (asked, hits, fault, shows) = (nil, nil, nil, false)
    }
}

/// The field above the list of meetings, and why it does not work.
struct SearchBar: View {
    let app: AppModel
    @Bindable var search: MeetingSearch
    /// The open folder.
    let folder: MeetingFolder?

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space2) {
            OSSearchField(folder.map { "Search in \($0.name)" } ?? "Search all meetings", text: $search.text, clearLabel: "Clear search")
                .onSubmit { search.ask(in: folder) }
                .disabled(!search.ready)
            if let status = search.status, status.model == nil {
                OSNotice("The search needs a small model on this Mac.", tone: .neutral) { OSButton("Open Models", size: .xs) { app.page = .models } }
            } else if let news = search.building ?? search.failed {
                Text(news).osText(.caption, OSColor.Neutral.mutedForeground)
            }
            // Here, because the head of a meeting goes away when the page shows the place.
            if search.asked != nil, !search.shows { HStack { OSButton("Back to the results", symbol: .chevronLeft, kind: .ghost, size: .xs) { search.comeBack() } } }
        }
    }
}

/// What a search found.
struct SearchResults: View {
    let model: MeetingsModel, search: MeetingSearch, asked: MeetingSearch.Asked

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSMeetingHeader("“\(asked.question)”", details: [count].compactMap { $0 }) {
                if let folder = asked.folder { HStack(spacing: OSSpace.space1) { OSFolderDot(folder.shown); Text(model.path(folder.id) ?? folder.name).osText(.label, OSColor.Neutral.foreground).lineLimit(1) } } else { Text("All meetings").osText(.label, OSColor.Neutral.foreground) }
            } actions: { OSIconButton("Close search", symbol: .close) { search.text = "" } }
            if let fault = search.fault {
                OSNotice(fault, tone: .destructive) { OSButton("Try again", size: .xs) { search.askAgain() } }
            } else if let hits = search.hits {
                if hits.isEmpty {
                    OSEmptyState("Nothing found", note: search.building ?? search.failed ?? "No text of these meetings is near to your question.", symbol: .search)
                } else {
                    OSList { ForEach(hits, id: \.id) { hit in OSSearchHit(hit.name, details: hit.details, text: hit.text, query: asked.words.joined(separator: " ")) { model.open(hit) } } }
                }
            } else {
                HStack(spacing: OSSpace.space2) { OSSpinner(); Text("Searching").osText(.label, OSColor.Neutral.foreground) }.accessibilityElement(children: .combine)
            }
        }
    }

    private var count: String? { search.hits.map { $0.count == 1 ? "1 place" : $0.count == MeetingSearch.most ? "First \($0.count) places" : "\($0.count) places" } }
}

extension SearchHit {
    var name: String { title.flatMap { $0.isEmpty ? nil : $0 } ?? "Untitled meeting" }
    /// The day, and where in the meeting.
    var details: [String] {
        let day = startedAt.map { Date(ms: $0).formatted(.dateTime.day().month(.abbreviated).year()) }
        let place = switch place {
        case let .transcript(start, _): Duration.milliseconds(start).formatted(start >= 3_600_000 ? .time(pattern: .hourMinuteSecond) : .time(pattern: .minuteSecond(padMinuteToLength: 2)))
        case .title: "Title"
        case .summary: "Summary"
        }
        return [day, place].compactMap { $0 }
    }
}
