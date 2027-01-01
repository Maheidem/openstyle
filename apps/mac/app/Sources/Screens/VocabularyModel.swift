import Foundation
import Observation

/// The names and words that the speech model must know.
@MainActor @Observable final class VocabularyModel {
    /// The form. `id` is `nil` for a new term.
    struct Draft: Equatable { var id: Int64?, term = "", notes = "" }

    static let size = 50
    var search = "" { didSet { if search != oldValue { page = 0; load() } } }
    private(set) var page = 0
    private(set) var total = 0
    private(set) var entries: [VocabularyEntry] = []
    private(set) var fault: String?
    var draft: Draft? { didSet { if draft?.term != oldValue?.term { formFault = nil } } }
    private(set) var formFault: String?
    var toDelete: VocabularyEntry?
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private var before: Draft?

    var pages: Int { max(1, (total + Self.size - 1) / Self.size) }

    init(_ core: OpenstyleCore) { self.core = core; load() }

    func turn(_ by: Int) { page = min(max(page + by, 0), pages - 1); load() }

    func load() {
        guard let core else { return }
        do {
            let found = try core.vocabulary(search: search, limit: UInt32(Self.size), offset: UInt32(page * Self.size))
            total = Int(found.total)
            if found.items.isEmpty, page > 0 { page = pages - 1; return load() }
            (entries, fault) = (found.items, nil)
        } catch { fault = DictationFlow.words(error) }
    }

    func edit(_ entry: VocabularyEntry?) {
        before = Draft(id: entry?.id, term: entry?.term ?? "", notes: entry?.notes ?? "")
        draft = before
    }

    /// Sends only what changed, so that nothing else goes lost.
    func save() {
        guard let draft, let before, let core else { return }
        do {
            if let id = draft.id {
                let there = try core.changeVocabulary(id: id, term: draft.term == before.term ? nil : draft.term, notes: draft.notes == before.notes ? nil : draft.notes)
                guard there else { return formFault = "This term does not exist any more." }
            } else {
                _ = try core.addVocabulary(term: draft.term, notes: draft.notes.isEmpty ? nil : draft.notes)
            }
            self.draft = nil
            load()
        } catch { formFault = DictationFlow.words(error) }
    }

    /// The app ends while the form is open: what the person typed is saved first, and then nothing here asks the core.
    func close() {
        saveDraft()
        core = nil
        (draft, toDelete) = (nil, nil)
    }
    private func saveDraft() {
        guard let draft, draft != before, !draft.term.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        save()
    }

    func delete(_ entry: VocabularyEntry) {
        guard let core else { return }
        do { _ = try core.removeVocabulary(ids: [entry.id]); load() } catch { fault = DictationFlow.words(error) }
    }
}

extension VocabularyEntry: Identifiable {}
