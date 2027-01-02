import OpenstyleDesignSystem
import SwiftUI

/// The main window: the sidebar and one page. The questions and forms are here, so that they cover all of it.
struct MainView: View {
    let app: AppModel

    var body: some View {
        Group { if app.setup != nil { SetupView(app: app) } else { pages } }
        .ignoresSafeArea()
        .osDialog("Delete this dictation?", isPresented: shown(app.dictations, \.toDelete), message: "The text leaves this Mac. You cannot get it back.", confirm: "Delete", cancel: "Cancel", destructive: true) { [entry = app.dictations.toDelete] in
            if let entry { app.dictations.delete(entry) }
        }
        .osDialog("Delete this term?", isPresented: shown(app.vocabulary, \.toDelete), message: "“\(app.vocabulary.toDelete?.term ?? "")” leaves your vocabulary.", confirm: "Delete", cancel: "Cancel", destructive: true) { [entry = app.vocabulary.toDelete] in
            if let entry { app.vocabulary.delete(entry) }
        }
        .osDialog("Delete all dictations?", isPresented: Binding { app.settings.asksToClear } set: { app.settings.asksToClear = $0 }, message: "Each saved text leaves this Mac. You cannot get it back.", confirm: "Delete all", cancel: "Cancel", destructive: true) { app.settings.clearHistory() }
        .osDialog("Delete dictations older than \(days(app.settings.shorter?.days ?? 0))?", isPresented: shown(app.settings, \.shorter), message: leaves(app.settings.shorter?.count ?? 0), confirm: "Delete", cancel: "Cancel", destructive: true) { [days = app.settings.shorter?.days] in
            if let days { app.settings.shorten(to: days) }
        }
        .osDialog(removal.title, isPresented: shown(app.models, \.toRemove), message: removal.message, confirm: "Remove", cancel: "Cancel", destructive: true) { [what = app.models.toRemove] in
            if let what { app.models.remove(what) }
        }
        .osDialog("Delete this meeting?", isPresented: shown(app.meetings, \.toDelete), message: "“\(app.meetings.toDelete?.name ?? "")”: its sound, transcript, summary and the conversations about it leave this Mac. You cannot get them back.", confirm: "Delete", cancel: "Cancel", destructive: true) { [meeting = app.meetings.toDelete] in
            if let meeting { app.meetings.delete(meeting) }
        }
        .osDialog("Delete this folder?", isPresented: shown(app.meetings, \.folderToDelete), message: "“\(app.meetings.folderToDelete?.name ?? "")” is empty. No meeting is deleted.\(app.meetings.folderHasTalks ? " The conversations about this folder are deleted, and you cannot get them back." : "")", confirm: "Delete", cancel: "Cancel", destructive: true) { [folder = app.meetings.folderToDelete] in
            if let folder { app.meetings.delete(folder) }
        }
        .osDialog(app.meetings.wish.map { "\($0.work.title): \(Meeting.count($0.count))?" } ?? "", isPresented: shown(app.meetings, \.wish), message: app.meetings.wish.map { wish in wish.work.changes(chosen: { if case .meetings = wish.of { true } else { false } }()) } ?? "", confirm: "Start", cancel: "Cancel") { [wish = app.meetings.wish] in
            if let wish { app.meetings.startBatch(wish) }
        }
        .modifier(MeetingForms(page: app.meetings.page))
        .osModal(isPresented: shown(app.meeting, \.question)) { if let devices = app.meeting.question { DevicesForm(flow: app.meeting, devices: devices) } }
        .osModal(isPresented: shown(app.meetings, \.picker)) { if let picker = app.meetings.picker { EventForm(model: picker) { app.meetings.picker = nil }.id(ObjectIdentifier(picker)) } }
        .osDialog("Delete the sound after \(app.settings.shorterSound ?? 0) days?", isPresented: shown(app.settings, \.shorterSound), message: "The sound of older meetings leaves this Mac at the next start of Openstyle or after the next recording. You cannot get it back. The transcripts and the summaries stay.", confirm: "Delete after \(app.settings.shorterSound ?? 0) days", cancel: "Cancel", destructive: true) { [days = app.settings.shorterSound] in
            if let days { app.settings.store(sound: days) }
        }
        .osModal(isPresented: shown(app.meetings, \.moves)) { if let what = app.meetings.moves { MoveForm(model: app.meetings, what: what) } }
        .osModal(isPresented: shown(app.meetings, \.describes)) { if let folder = app.meetings.describes { DescriptionForm(model: app.meetings, folder: folder) } }
        .osModal(isPresented: shown(app.people, \.naming)) { if let naming = app.people.naming { NamingForm(model: app.people, naming: naming) } }
        .osModal(isPresented: shown(app.people, \.merging)) { if let merging = app.people.merging { MergePersonsForm(model: app.people, merging: merging) } }
        .osDialog("Delete this conversation?", isPresented: shown(app.ask, \.toDelete), message: "“\(app.ask.toDelete?.name ?? "")”: its questions and answers leave this Mac. You cannot get them back.", confirm: "Delete", cancel: "Cancel", destructive: true) { [thread = app.ask.toDelete] in
            if let thread { app.ask.delete(thread) }
        }
        .osDialog("Let Ask make changes in \(app.ask.toAllow?.folder ?? "") without asking?", isPresented: shown(app.ask, \.toAllow), message: "Ask can then rename and move meetings, change tags and speakers, and mark tasks as done, in this folder and the folders in it. You can stop this in Settings.", confirm: "Always allow", cancel: "Cancel") { [proposal = app.ask.toAllow] in
            if let proposal { app.ask.apply(proposal, always: true) }
        }
        .osDialog(forgets.title, isPresented: shown(app.people, \.toRemove), message: forgets.message, confirm: "Forget", cancel: "Cancel", destructive: true) { [what = app.people.toRemove] in
            if let what { app.people.remove(what) }
        }
        .osModal(isPresented: shown(app.models, \.picks), size: .wide) { if let kind = app.models.picks { ModelPicker(model: app.models, kind: kind) } }
        .osModal(isPresented: shown(app.models, \.form)) { if let form = app.models.form { ModelForm(model: app.models, form: form) } }
        .osModal(isPresented: Binding { app.agents.shows } set: { app.agents.shows = $0 }, size: .wide) { AgentsForm(app: app, model: app.agents) }
        .osModal(isPresented: shown(app.vocabulary, \.draft)) { VocabularyForm(model: app.vocabulary) }
        .osModal(isPresented: Binding { app.tone.addsApp } set: { app.tone.addsApp = $0 }) { ToneAppsForm(model: app.tone) }
    }

    private var pages: some View {
        HStack(spacing: 0) {
            OSSidebar {
                HStack(spacing: OSSpace.space2) {
                    OSMark()
                    Text("Openstyle").osText(.title, OSColor.Neutral.foreground)
                }
                .accessibilityElement(children: .combine)
                .padding(.top, OSSpace.space8)
                .padding(.bottom, OSSpace.space5)
                ForEach(Page.allCases.filter { !$0.isLast }, id: \.self) { item($0) }
                Spacer(minLength: 0)
                ForEach(Page.allCases.filter(\.isLast), id: \.self) { item($0) }
            }
            if app.page == .meetings { MeetingsView(app: app, model: app.meetings, flow: app.meeting) } else if app.page == .people { PeopleView(app: app, model: app.people) } else if app.page == .ask { AskView(app: app, model: app.ask) } else { OSPage {
                switch app.page {
                case .home: HomeView(app: app)
                case .dictations: DictationsView(app: app, model: app.dictations)
                case .meetings, .people, .ask: EmptyView()
                case .vocabulary: VocabularyView(model: app.vocabulary)
                case .tone: ToneView(model: app.tone)
                case .models: ModelsView(model: app.models)
                case .settings: SettingsView(app: app, model: app.settings)
                case .importing: ImportView(app: app, model: app.imports)
                case .help: HelpView(app: app)
                }
            }
            .id(app.page) } // each page starts at its top
        }
    }

    private func item(_ page: Page) -> some View {
        OSNavItem(page.title, symbol: page.symbol, selected: app.page == page, shortcut: page.key.map { "⌘\($0)" }) { app.page = page }
    }

    private var forgets: (title: String, message: String) {
        let after = "The names in the meetings stay. You cannot get the voice, the profile and your notes back."
        return switch app.people.toRemove {
        case let .person(person): ("Forget the voice of \(person.name)?", after)
        case let .all(count): (count == 1 ? "Forget the voice of 1 person?" : "Forget the voices of \(count) people?", after)
        case nil: ("", "")
        }
    }
    private func leaves(_ count: Int) -> String {
        count == 1 ? "1 dictation leaves this Mac now. You cannot get it back." : "\(count) dictations leave this Mac now. You cannot get them back."
    }
    private func days(_ count: Int) -> String { count == 1 ? "1 day" : "\(count) days" }

    private var removal: (title: String, message: String) {
        switch app.models.toRemove {
        case .key(let provider): ("Remove the API key?", "The models of \(app.models.name(provider)) do not work without it.")
        case .server(_, let address): ("Remove this server?", "\(ModelsModel.host(address)) and its models leave the list. The server itself does not change.")
        case nil: ("", "")
        }
    }

    private func shown<Model: AnyObject, T>(_ model: Model, _ path: ReferenceWritableKeyPath<Model, T?>) -> Binding<Bool> {
        Binding { model[keyPath: path] != nil } set: { if !$0 { model[keyPath: path] = nil } }
    }
}

/// The questions and forms of the open meeting.
private struct MeetingForms: ViewModifier {
    let page: MeetingPageModel?

    private func asks(_ what: MeetingPageModel.Question) -> Binding<Bool> { Binding { page?.question == what } set: { if !$0, page?.question == what { page?.question = nil } } }
    private func shows(_ what: MeetingPageModel.Form) -> Binding<Bool> { Binding { page?.form == what } set: { if !$0, page?.form == what { page?.form = nil; page?.stopEditing() } } }
    private var names: String { page?.confirmedNames.formatted() ?? "" }

    func body(content: Content) -> some View {
        content
            .osDialog("Transcribe this meeting again?", isPresented: asks(.transcribe), message: "The new transcript replaces this one. The summary stays until there is a new one." + (names.isEmpty ? "" : " A name stays when its voice is clearly the same: \(names)."), confirm: "Transcribe again", cancel: "Cancel") { [page] in page?.transcribe() }
            .osDialog("Find the speakers again?", isPresented: asks(.speakers), message: names.isEmpty ? "The speakers get new numbers." : "The speakers get new numbers, so these names go away: \(names).", confirm: "Find speakers", cancel: "Cancel") { [page] in page?.findSpeakers() }
            .osModal(isPresented: shows(.speakers)) { if let page { SpeakersForm(page: page) } }
            .osModal(isPresented: shows(.context)) { if let page { ContextForm(page: page) } }
            .osModal(isPresented: shows(.language)) { if let page { LanguageForm(page: page) } }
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

extension View {
    /// The field of a form has the cursor when the form comes. After the window changed between one and two columns, SwiftUI sometimes forgets the first wish, so it asks again.
    func takesFocus(_ focus: FocusState<Bool>.Binding, if wanted: Bool = true) -> some View {
        onAppear { if wanted { focus.wrappedValue = true } }
            .task {
                for _ in 0 ..< 5 {
                    guard wanted, (try? await Task.sleep(for: .milliseconds(80))) != nil, !focus.wrappedValue else { return }
                    focus.wrappedValue = true
                }
            }
    }
}
