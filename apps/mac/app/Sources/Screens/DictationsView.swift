import OpenstyleDesignSystem
import SwiftUI

struct DictationsView: View {
    let app: AppModel
    @Bindable var model: DictationsModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Dictations", subtitle: "Everything you've dictated, in one searchable place.")
            if let fault = model.fault { OSNotice(fault, tone: .destructive) }
            if model.total == 0, !model.filtered {
                OSEmptyState("Nothing recorded yet", note: "\(app.hint). \(app.toggles ? "Speak, then press it again." : "Speak, then release.") Your first dictation will appear here.", symbol: .mic)
            } else {
                HStack(spacing: OSSpace.space2) {
                    OSSearchField("Search dictations", text: $model.search, clearLabel: "Clear search")
                    OSSelect("Period", selection: $model.period, options: DictationsModel.Period.allCases.map { (value: $0, title: $0.title) }).fixedSize()
                }
                if model.days.isEmpty {
                    OSEmptyState("No dictation matches", note: "Try other words or a longer period.", symbol: .search) { OSButton("Clear filters") { model.clear() } }
                }
                LazyVStack(alignment: .leading, spacing: OSSpace.space3) {
                    ForEach(model.days) { day in
                        OSEyebrow(day.id).padding(.top, OSSpace.space2).accessibilityAddTraits(.isHeader)
                        ForEach(day.entries) { entry in card(entry) }
                    }
                }
                if model.total > 0 { Pager(total: model.total == 1 ? "1 dictation" : "\(model.total) dictations", page: model.page, pages: model.pages) { model.turn($0) } }
            }
        }
    }

    private func card(_ entry: HistoryEntry) -> some View {
        let original = model.original.contains(entry.id)
        let text = original ? entry.raw : entry.text
        return OSEntryCard(time: DictationsModel.time(entry), details: [DictationsModel.model(entry), DictationsModel.length(entry)], text: text) {
            if original { OSBadge("Original") }
            if entry.cleanupSkipped == "model_missing" { OSBadge("Cleanup skipped", tone: .warning).help("The cleanup model is not on this Mac. This text is the raw text.") }
        } actions: {
            if entry.cleaned != nil {
                OSIconButton(original ? "Show cleaned text" : "Show original text", symbol: .changes, size: .xs) {
                    if original { model.original.remove(entry.id) } else { model.original.insert(entry.id) }
                }
            }
            OSCopyButton("Copy text", done: "Copied") { app.output.copy(text) }
            OSIconButton("Delete", symbol: .trash, size: .xs) { model.toDelete = entry }
        }
    }
}
