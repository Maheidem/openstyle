import OpenstyleDesignSystem
import SwiftUI

/// The main window: the sidebar and one page. The questions and forms are here, so that they cover all of it.
struct MainView: View {
    let app: AppModel

    var body: some View {
        HStack(spacing: 0) {
            OSSidebar {
                HStack(spacing: OSSpace.space2) {
                    OSMark()
                    Text("Openstyle").osText(.title, OSColor.Neutral.foreground)
                }
                .accessibilityElement(children: .combine)
                .padding(.top, OSSpace.space8)
                .padding(.bottom, OSSpace.space5)
                ForEach(Page.allCases, id: \.self) { page in
                    OSNavItem(page.title, symbol: page.symbol, selected: app.page == page, shortcut: "⌘\(page.rawValue + 1)") { app.page = page }
                }
            }
            OSPage {
                switch app.page {
                case .home: HomeView(app: app)
                case .dictations: DictationsView(app: app, model: app.dictations)
                case .vocabulary: VocabularyView(model: app.vocabulary)
                case .tone: ToneView(model: app.tone)
                case .settings: SettingsView(app: app, model: app.settings)
                }
            }
            .id(app.page) // each page starts at its top
        }
        .ignoresSafeArea()
        .osDialog("Delete this dictation?", isPresented: shown(app.dictations, \.toDelete), message: "The text leaves this Mac. You cannot get it back.", confirm: "Delete", cancel: "Cancel", destructive: true) { [entry = app.dictations.toDelete] in
            if let entry { app.dictations.delete(entry) }
        }
        .osDialog("Delete this term?", isPresented: shown(app.vocabulary, \.toDelete), message: "“\(app.vocabulary.toDelete?.term ?? "")” leaves your vocabulary.", confirm: "Delete", cancel: "Cancel", destructive: true) { [entry = app.vocabulary.toDelete] in
            if let entry { app.vocabulary.delete(entry) }
        }
        .osDialog("Delete all dictations?", isPresented: Binding { app.settings.asksToClear } set: { app.settings.asksToClear = $0 }, message: "Each saved text leaves this Mac. You cannot get it back.", confirm: "Delete all", cancel: "Cancel", destructive: true) { app.settings.clearHistory() }
        .osModal(isPresented: shown(app.vocabulary, \.draft)) { VocabularyForm(model: app.vocabulary) }
        .osModal(isPresented: Binding { app.tone.addsApp } set: { app.tone.addsApp = $0 }) { ToneAppsForm(model: app.tone) }
    }

    private func shown<Model: AnyObject, T>(_ model: Model, _ path: ReferenceWritableKeyPath<Model, T?>) -> Binding<Bool> {
        Binding { model[keyPath: path] != nil } set: { if !$0 { model[keyPath: path] = nil } }
    }
}

/// The pages of a long list.
struct Pager: View {
    let total: String, page: Int, pages: Int
    let turn: (Int) -> Void

    var body: some View {
        HStack(spacing: OSSpace.space1) {
            Text(total).osText(.monoLabel, OSColor.Neutral.mutedForeground)
            Spacer(minLength: 0)
            if pages > 1 {
                OSIconButton("Previous page", symbol: .chevronLeft) { turn(-1) }.disabled(page == 0)
                Text("\(page + 1) / \(pages)").osText(.monoLabel, OSColor.Neutral.mutedForeground)
                OSIconButton("Next page", symbol: .chevronRight) { turn(1) }.disabled(page + 1 >= pages)
            }
        }
    }
}
