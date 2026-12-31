import OpenstyleDesignSystem
import SwiftUI

struct VocabularyView: View {
    @Bindable var model: VocabularyModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Vocabulary", subtitle: "Names, brands and phrases that Openstyle must write correctly.")
            if let fault = model.fault { OSNotice(fault, tone: .destructive) }
            if model.total == 0, model.search.isEmpty {
                OSEmptyState("No terms yet", note: "Add names, brands, or phrases you say often, like “Nguyen” or “account number”.", symbol: .vocabulary) {
                    OSButton("Add your first term", symbol: .add, kind: .primary) { model.edit(nil) }
                }
            } else {
                HStack(spacing: OSSpace.space2) {
                    OSSearchField("Search vocabulary", text: $model.search, clearLabel: "Clear search")
                    OSButton("Add term", symbol: .add, kind: .primary) { model.edit(nil) }
                }
                if model.entries.isEmpty {
                    OSEmptyState("No term matches", note: "Nothing matches “\(model.search)”.", symbol: .search) { OSButton("Clear search") { model.search = "" } }
                } else {
                    OSList {
                        ForEach(model.entries) { entry in
                            OSRow(entry.term, note: entry.notes, style: .term) { EmptyView() } trailing: {
                                OSRowActions {
                                    OSIconButton("Edit \(entry.term)", symbol: .edit) { model.edit(entry) }
                                    OSIconButton("Delete \(entry.term)", symbol: .trash) { model.toDelete = entry }
                                }
                            }
                        }
                    }
                }
                if model.total > 0 { Pager(total: model.total == 1 ? "1 term" : "\(model.total) terms", page: model.page, pages: model.pages) { model.turn($0) } }
            }
        }
    }
}

struct VocabularyForm: View {
    let model: VocabularyModel
    @FocusState private var termFocused: Bool

    var body: some View {
        let isNew = model.draft?.id == nil
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            Text(isNew ? "New term" : "Edit term").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            field("Term", \.term, prompt: "A name, a word or a phrase", state: model.formFault.map(OSFieldState.error) ?? .normal)
                .focused($termFocused)
            field("Notes, optional", \.notes, prompt: "For you, for example “client”")
            HStack(spacing: OSSpace.space2) {
                Spacer(minLength: 0)
                OSButton("Cancel") { model.draft = nil }.keyboardShortcut(.cancelAction)
                OSButton(isNew ? "Add term" : "Save", kind: .primary) { model.save() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.draft?.term.trimmingCharacters(in: .whitespaces).isEmpty ?? true)
            }
        }
        .onAppear { termFocused = true }
    }

    private func field(_ label: String, _ path: WritableKeyPath<VocabularyModel.Draft, String>, prompt: String, state: OSFieldState = .normal) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space1) {
            Text(label).osText(.label, OSColor.Neutral.mutedForeground).accessibilityHidden(true)
            OSTextField(label, text: Binding { model.draft?[keyPath: path] ?? "" } set: { model.draft?[keyPath: path] = $0 }, prompt: prompt, state: state)
        }
    }
}
