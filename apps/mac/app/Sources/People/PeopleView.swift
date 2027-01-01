import OpenstyleDesignSystem
import SwiftUI

/// The persons at the left, and one of them or what waits for an answer at the right. In a narrow window there is one column, as in the meetings.
struct PeopleView: View {
    let app: AppModel
    let model: PeopleModel
    private static let column: CGFloat = 300

    var body: some View {
        GeometryReader { box in
            if box.size.width >= MeetingsView.narrow {
                HStack(spacing: 0) {
                    PersonList(model: model).frame(width: Self.column)
                    Rectangle().fill(OSColor.Neutral.border).frame(width: OSSize.hairline)
                    side(back: false)
                }
            } else if model.open == .nothing {
                PersonList(model: model)
            } else {
                side(back: true)
            }
        }
        .task { await model.watch() }
        .onDisappear { model.saveNotes(); model.quiet() }
    }

    private func side(back: Bool) -> some View {
        OSPage {
            VStack(alignment: .leading, spacing: OSSpace.space5) {
                if back { HStack { OSButton("All people", symbol: .chevronLeft, kind: .ghost, size: .sm) { model.show(.nothing) } } }
                if let news = model.news { OSNotice(news, tone: .neutral) }
                switch model.open {
                case .nothing:
                    if model.people?.persons.isEmpty == false { OSEmptyState("Nobody is open", note: "Choose a person in the list.", symbol: .people) } else if model.people != nil { OSEmptyState("Nobody yet", note: "Give a speaker of a meeting a name. Then Openstyle learns the voice, and knows it in other meetings.", symbol: .people) }
                case .check: CheckPage(app: app, model: model)
                case .person: if let detail = model.detail { PersonPage(app: app, model: model, detail: detail) }
                }
            }
        }
        .id(model.open)
    }
}

/// The left column. Its scroll bar stays while a modal is open, as in the meetings.
private struct PersonList: View {
    @Environment(\.isEnabled) private var enabled
    @Bindable var model: PeopleModel

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: OSSpace.space4) {
                HStack(spacing: OSSpace.space2) {
                    Text("People").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    OSMenuButton("Actions for all people") {
                        OSMenuItem("Find known voices", symbol: .search) { model.findKnown() }
                        OSMenuItem(model.writesByItself ? "Stop automatic profiles" : "Write profiles automatically", symbol: .sparkles) { model.setWritesByItself(!model.writesByItself) }
                        if let count = model.people?.persons.count, count > 0 { OSMenuItem("Forget all voices", symbol: .trash, role: .destructive) { model.toRemove = .all(count) } }
                    }
                }
                Text("Openstyle knows these voices. They never leave this Mac.").osText(.caption, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true)
                if let fault = model.fault(at: .list) { OSNotice(fault, tone: .destructive) }
                look
                if model.toCheck > 0 || model.open == .check {
                    OSSegments("Show", selection: Binding { model.open == .check } set: { model.show($0 ? .check : .nothing) }, options: [(false, "People"), (true, "To check (\(model.toCheck))")]).fixedSize()
                }
                if let all = model.people?.persons, !all.isEmpty {
                    OSSearchField("Search people", text: $model.search, clearLabel: "Clear search")
                    let shown = model.persons
                    if shown.isEmpty { OSEmptyState("Nobody matches", note: "Nothing matches “\(model.search)”.", symbol: .search) }
                    LazyVStack(alignment: .leading, spacing: OSSpace.space05) {
                        ForEach(shown, id: \.id) { person in
                            OSPersonRow(person.shown, selected: model.open == .person(person.id)) { model.show(.person(person.id)) } marks: {
                                if person.isOwner { OSBadge("You") }
                                OSVoiceStrengthMark(person.strength.shown, label: person.strength.words)
                            }
                        }
                    }
                }
            }
            .padding(OSSpace.space4)
            .padding(.top, OSSpace.space4)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .disabled(!enabled)
        }
        .environment(\.isEnabled, true)
        .background { OSPaneBackground(.window) }
    }

    /// The look for voices in older meetings.
    @ViewBuilder private var look: some View {
        if let scan = model.scan, scan.runs {
            OSJobCard(scan.title.map { "Looks at \($0)" } ?? "Looks for voices", progress: scan.total == 0 ? nil : Double(scan.done) / Double(scan.total), cancel: "Cancel") { model.cancelScan() }
        } else if model.looks {
            OSNotice("Looks for known voices…", tone: .neutral)
        } else {
            if let scan = model.scan, scan.ended == .failed { OSNotice("The look for voices did not work.", tone: .destructive) }
            if let count = model.people?.notLookedAt, count > 0 {
                OSNotice(count == 1 ? "Openstyle did not look for voices in 1 meeting yet." : "Openstyle did not look for voices in \(count) meetings yet.", tone: .neutral) { OSButton("Look now", size: .xs) { model.startScan() } }
            } else if let scan = model.scan, scan.ended == .done {
                OSNotice("Voices in \(Meeting.count(Int(scan.heard))). \(scan.found.named) have a name now, and \(scan.found.asked) wait for your answer.", tone: .neutral)
            }
        }
    }
}

/// What the app is not sure about.
private struct CheckPage: View {
    let app: AppModel
    let model: PeopleModel

    var body: some View {
        Text("To check").osText(.documentTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
        if let fault = model.fault(at: .check) { OSNotice(fault, tone: .destructive) }
        if let all = model.people {
            if model.toCheck == 0 { OSEmptyState("Nothing to check", note: "When Openstyle is not sure about a voice, it asks you here.", symbol: .check) }
            if !all.questions.isEmpty {
                OSSection("Is this right?") { OSList { ForEach(all.questions, id: \.place.key) { question($0) } } }
            }
            if !all.unknown.isEmpty {
                OSSection("Who is this?") { OSList { ForEach(all.unknown, id: \.places.first?.key) { unknown($0) } } }
            }
            if !all.pairs.isEmpty {
                OSSection("Is this one person?") { OSList { ForEach(all.pairs, id: \.key) { PairRow(model: model, pair: $0) } } }
            }
        }
    }

    private func question(_ q: VoiceQuestion) -> some View {
        OSRow("\(q.name)?", note: [q.place.name, q.place.startedAt.map(Meeting.day), q.likeness.map(Person.alike)].compactMap { $0 }.joined(separator: " · ")) { EmptyView() } trailing: {
            PlayButton(model: model, key: q.place.key, name: "this voice", there: q.place.hasSound) { model.play(q.place) }
            OSButton("Yes", size: .sm) { model.confirm(q.place, q.name) }.accessibilityLabel("Yes, this is \(q.name)")
            OSMenuButton("More answers for \(q.name)") {
                OSMenuItem("Another person…", symbol: .edit) { model.naming = .init(places: [q.place], from: q.name) }
                OSMenuItem("Not \(q.name)", symbol: .close) { model.refuse(question: q) }
                OSMenuItem("This is no voice", symbol: .soundOff) { model.noise([q.place]) }
                OSMenuItem("Open the meeting", symbol: .meetings) { app.show(meeting: q.place.meeting) }
            }
        }
    }

    private func unknown(_ u: UnknownVoice) -> some View {
        let place = u.places.first { $0.hasSound } ?? u.places[0]
        return OSRow("A voice in \(Meeting.count(u.places.count))", note: [Person.time(u.speechMs), u.folders.isEmpty ? u.places[0].name : u.folders.joined(separator: ", ")].joined(separator: " · ")) { EmptyView() } trailing: {
            PlayButton(model: model, key: place.key, name: "this voice", there: place.hasSound) { model.play(place) }
            OSButton("Name…", size: .sm) { model.naming = .init(places: u.places) }.accessibilityLabel("Name the voice in \(Meeting.count(u.places.count))")
            OSMenuButton("More for this voice") {
                OSMenuItem("This is no voice", symbol: .soundOff) { model.noise(u.places) }
                OSMenuItem("Open the newest meeting", symbol: .meetings) { app.show(meeting: u.places[0].meeting) }
            }
        }
    }
}

/// Two persons who sound alike.
private struct PairRow: View {
    let model: PeopleModel, pair: PersonPair

    var body: some View {
        OSRow("\(pair.firstName) and \(pair.secondName)", note: [Person.alike(pair.likeness), pair.isSame ? "Probably one person" : nil].compactMap { $0 }.joined(separator: " · ")) { EmptyView() } trailing: {
            OSButton("Merge…", size: .sm) { if let first = model.person(pair.first) { model.merging = .init(first: first, second: model.person(pair.second)) } }.accessibilityLabel("Merge \(pair.firstName) and \(pair.secondName)")
            OSButton("Not the same", kind: .ghost, size: .sm) { model.areDifferent(pair) }.accessibilityLabel("\(pair.firstName) and \(pair.secondName) are not the same")
        }
    }
}

struct PlayButton: View {
    let model: PeopleModel, key: String, name: String, there: Bool
    let action: () -> Void

    var body: some View {
        let sounds = model.sounds == key
        OSIconButton(sounds ? "Stop \(name)" : "Play \(name)", symbol: sounds ? .stop : .play, action: action).disabled(!there)
    }
}

/// One person: the numbers, what a model wrote, the own notes, the other names, and the meetings.
private struct PersonPage: View {
    let app: AppModel
    @Bindable var model: PeopleModel
    let detail: PersonDetail
    private var person: Person { detail.person }

    var body: some View {
        if model.renames {
            OSNameField("Name of \(person.name)", name: person.name, save: "Save", cancel: "Cancel", state: model.nameFault.map(OSFieldState.error) ?? .normal) { model.rename(person.id, $0) } onCancel: { model.renames = false }
        } else {
            OSPersonHeader(OSPerson(id: person.id, name: person.name, details: [Meeting.count(Int(model.person(person.id)?.meetings ?? person.meetings)), person.lastSeenAt.map { "last \(Meeting.day($0))" }].compactMap { $0 })) {
                if person.isOwner { OSBadge("You") }
                OSVoiceStrengthMark(person.strength.shown, label: person.strength.words)
            } actions: {
                OSButton(model.sounds == person.id ? "Stop" : "Listen", symbol: model.sounds == person.id ? .stop : .play, size: .sm) { model.play(person: person.id) }.disabled(!person.hasSound)
                OSMenuButton("Actions for \(person.name)") {
                    OSMenuItem("Rename", symbol: .edit) { model.renames = true }
                    OSMenuItem(person.isOwner ? "This is not me" : "This is me", symbol: .check) { model.setOwner(person, !person.isOwner) }
                    if (model.people?.persons.count ?? 0) > 1 { OSMenuItem("Merge with another person…", symbol: .people) { model.merging = .init(first: person) } }
                    OSMenuItem("Forget this voice", symbol: .trash, role: .destructive) { model.toRemove = .person(person) }
                }
            }
        }
        if let fault = model.fault(at: .person) { OSNotice(fault, tone: .destructive) }
        OSFlow {
            OSStat(Person.time(person.speechMs), label: "Speech learned", note: person.strength.words)
            if let share = detail.averageShare { OSStat("\(share)%", label: "Of the speech", note: "On average") }
            if let first = detail.firstSeenAt { OSStat(Meeting.day(first), label: "First meeting") }
        }
        if let profile = model.profile { ProfileView(app: app, model: model, person: person, profile: profile) }
        OSSection("Other names") {
            Text("For example an email address, as a calendar shows this person.").osText(.caption, OSColor.Neutral.mutedForeground)
            OSTagLine("Other names", tags: person.aliases, edit: person.aliases.isEmpty ? "Add a name" : "Change the other names", all: { "Show \($0) more names" }) { model.editsAliases = true }
                .osPopover(isPresented: $model.editsAliases) {
                    OSTagEditor(tags: person.aliases, text: $model.alias, suggestions: [], texts: .init(add: "Add a name", suggestions: "") { "Remove the name \($0)" }, onAdd: { model.setAliases(person, person.aliases + [$0]) }, onRemove: { name in model.setAliases(person, person.aliases.filter { $0 != name }) })
                }
        }
        if !detail.similar.isEmpty { OSSection("Sounds like") { OSList { ForEach(detail.similar, id: \.key) { PairRow(model: model, pair: $0) } } } }
        if !detail.folders.isEmpty {
            OSSection("Folders") { Text(detail.folders.map { "\($0.name) (\($0.meetings))" }.joined(separator: ", ")).osText(.body, OSColor.Neutral.foreground).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }
        }
        OSSection("Meetings") {
            if detail.meetings.isEmpty { Text("No voice has this name any more.").osText(.body, OSColor.Neutral.mutedForeground) } else { OSList { ForEach(detail.meetings, id: \.place.key) { meeting($0) } } }
        }
    }

    private func meeting(_ m: PersonMeeting) -> some View {
        OSRow(m.place.name, note: [m.place.startedAt.map(Meeting.day), m.share.map { "\($0)% of the speech" }, m.place.folder].compactMap { $0 }.joined(separator: " · ")) {
            if m.state != .confirmed { OSBadge([m.state == .found ? "Found" : "Not sure", m.likeness.map(Person.alike)].compactMap { $0 }.joined(separator: " · "), tone: m.state == .found ? .neutral : .warning) }
        } trailing: {
            PlayButton(model: model, key: m.place.key, name: "the voice in \(m.place.name)", there: m.place.hasSound) { model.play(m.place) }
            if m.state != .confirmed { OSButton("Yes", size: .sm) { model.confirm(m.place, person.name) }.accessibilityLabel("Yes, this is \(person.name) in \(m.place.name)") }
            OSMenuButton("Actions for \(m.place.name)") {
                OSMenuItem("Open the meeting", symbol: .meetings) { app.show(meeting: m.place.meeting) }
                OSMenuItem("Another person…", symbol: .edit) { model.naming = .init(places: [m.place], from: person.name) }
                OSMenuItem("Not \(person.name)", symbol: .close) { model.refuse(m.place) }
                OSMenuItem("This is no voice", symbol: .soundOff) { model.noise([m.place]) }
            }
        }
    }
}

/// What a model wrote about the person, and the own notes.
private struct ProfileView: View {
    let app: AppModel
    @Bindable var model: PeopleModel
    let person: Person, profile: PersonProfile

    var body: some View {
        OSSection("Profile") {
            if model.needsModel { OSNotice("This needs an AI model.", tone: .neutral) { OSButton("Choose a model", size: .xs) { model.choosesModel(); app.page = .models } } }
            if let fault = model.fault(at: .profile) { OSNotice(fault, tone: .destructive) }
            if model.writes {
                OSJobCard("An AI model reads the meetings", progress: nil, cancel: "Cancel") { model.cancelWriting() }
            } else if let at = profile.writtenAt {
                OSStanding(profile.role.isEmpty ? ["The meetings do not say who \(person.name) is."] : [profile.role], note: "Written on \(Meeting.day(at)).\(profile.isOld ? " Something changed after that." : "")")
            } else {
                OSList { OSRow("Nothing is written yet", note: profile.canWrite ? "An AI model can write it from the meetings. It reads texts, and never the voice." : "No meeting has this person yet.") }
            }
        } actions: {
            if !model.writes, profile.canWrite { OSButton(profile.writtenAt == nil ? "Write" : "Write again", symbol: .sparkles, size: .xs) { model.write() } }
        }
        if profile.writtenAt != nil {
            items("\(person.name) has to do", profile.theirs, .theirs)
            items("You have to do for \(person.name)", profile.yours, .yours)
            items("Knows about", profile.expertise, .expertise)
            items("How \(person.name) works", profile.style, .style)
        }
        OSSection("Your notes") {
            OSTextArea("Your notes about \(person.name)", text: $model.notes, prompt: "No AI model reads or changes them").frame(height: 88)
        } actions: {
            if model.notesChanged { OSButton("Save", size: .xs) { model.saveNotes() }.accessibilityLabel("Save your notes") }
        }
    }

    @ViewBuilder private func items(_ title: String, _ all: [ProfileItem], _ section: ProfileSection) -> some View {
        if !all.isEmpty {
            OSSection(title) {
                OSList {
                    ForEach(all, id: \.id) { item in
                        if model.editing?.id == item.id {
                            OSNameField("Text", name: item.text, save: "Save", cancel: "Cancel") { model.save($0, section) } onCancel: { model.edit(nil) }.padding(OSSpace.space2)
                        } else {
                            OSItemRow(item.text, sources: item.meetings.map(\.source), onOpen: { app.show(meeting: $0.id) }) {
                                OSIconButton("Change “\(item.text)”", symbol: .edit, size: .xs) { model.edit(item) }
                                OSIconButton("Do not show “\(item.text)”", symbol: .close, size: .xs) { model.hide(item, section) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Who some voices are.
struct NamingForm: View {
    let model: PeopleModel, naming: PeopleModel.Naming
    @State private var text = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text(naming.places.count == 1 ? "Who is this in \(naming.places[0].name)?" : "Who is this in \(Meeting.count(naming.places.count))?").osText(.sectionTitle, OSColor.Neutral.foreground).lineLimit(2).accessibilityAddTraits(.isHeader)
            OSTextField("Name", text: $text, prompt: "Name", state: model.fault(at: .form).map(OSFieldState.error) ?? .normal).focused($focused).onSubmit(save)
            let names = model.names(text)
            if !names.isEmpty {
                VStack(alignment: .leading, spacing: OSSpace.space1) {
                    OSEyebrow("People")
                    OSFlow { ForEach(names, id: \.self) { name in OSButton(name, size: .xs) { model.save(name: name) } } }
                }
            }
            HStack(spacing: OSSpace.space2) {
                let place = naming.places.first { $0.hasSound }
                OSButton(model.sounds == nil ? "Listen" : "Stop", symbol: model.sounds == nil ? .play : .stop, kind: .ghost) { if let place { model.play(place) } }.disabled(place == nil)
                Spacer(minLength: 0)
                OSButton("Cancel") { model.naming = nil }.keyboardShortcut(.cancelAction)
                OSButton("Save", kind: .primary, action: save).disabled(text.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .takesFocus($focused)
        .onDisappear { model.quiet() }
    }

    private func save() { model.save(name: text) }
}

/// Makes one person from two. Without the second one, the person chooses first.
struct MergePersonsForm: View {
    @Bindable var model: PeopleModel
    let merging: PeopleModel.Merging

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            if let fault = model.fault(at: .form) { OSNotice(fault, tone: .destructive) }
            if let second = merging.second {
                OSMergeForm(merging.first.shown, second.shown, keep: Binding { model.merging?.keep } set: { model.merging?.keep = $0 }, texts: .init(title: "Are they one person?", note: "All meetings and other names go to the name that you keep. You cannot undo this.", merge: "Merge", cancel: "Cancel"), onMerge: { model.merge(from: $1.id, into: $0.id) }, onCancel: { model.merging = nil }) { person in
                    PlayButton(model: model, key: person.id, name: "the voice of \(person.name)", there: model.person(person.id)?.hasSound == true) { model.play(person: person.id) }
                }
            } else {
                Text("Who is the same person as \(merging.first.name)?").osText(.sectionTitle, OSColor.Neutral.foreground).lineLimit(2).accessibilityAddTraits(.isHeader)
                OSChoiceList(search: "Search people", clear: "Clear search", empty: "Nobody matches", options: (model.people?.persons ?? []).filter { $0.id != merging.first.id }.map { (value: $0.id, title: $0.name) }, selected: [], wide: true) { id in model.merging?.second = model.person(id) }
                HStack { Spacer(minLength: 0); OSButton("Cancel") { model.merging = nil }.keyboardShortcut(.cancelAction) }
            }
        }
        .onDisappear { model.quiet() }
    }
}

extension Person {
    var shown: OSPerson { OSPerson(id: id, name: name, details: [Meeting.count(Int(meetings)), Self.time(speechMs)]) }
    /// "3h 20m", "12m" or "40s".
    static func time(_ ms: Int64) -> String {
        let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60)
        return hours > 0 ? "\(hours)h \(minutes)m" : minutes > 0 ? "\(minutes)m" : "\(ms / 1_000)s"
    }
    static func alike(_ likeness: Double) -> String { "\(Int((likeness * 100).rounded()))% alike" }
}

extension PersonPair { var key: String { "\(first) \(second)" } }

extension VoiceStrength {
    var shown: OSVoiceStrength { switch self { case .weak: .weak; case .good: .good; case .strong: .strong } }
    var words: String { switch self { case .weak: "Knows the voice a little"; case .good: "Knows the voice well"; case .strong: "Knows the voice very well" } }
}
