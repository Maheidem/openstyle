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
                    PersonList(model: model, alone: false).frame(width: Self.column)
                    Rectangle().fill(OSColor.Neutral.border).frame(width: OSSize.hairline)
                    side(back: false)
                }
            } else if model.open == .nothing {
                PersonList(model: model, alone: true)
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
                if back, let fault = model.readFault { OSNotice(fault, tone: .destructive) }
                switch model.open {
                case .nothing:
                    if model.people?.persons.isEmpty == false { OSEmptyState("Nobody is open", note: "Choose a person in the list.", symbol: .people) } else if model.people != nil { Nobody() }
                case .check: CheckPage(app: app, model: model)
                case .person: if let detail = model.detail { PersonPage(app: app, model: model, detail: detail) }
                }
            }
        }
        .id(model.open)
    }
}

private struct Nobody: View {
    var body: some View { OSEmptyState("Nobody yet", note: "Give a speaker of a meeting a name. Then Openstyle learns the voice, and knows it in other meetings.", symbol: .people) }
}

/// What the app says about something that the person did: below its row, or at the top of its part when there is no row (any more).
private struct Said: View {
    let model: PeopleModel, part: PeopleModel.Spot.Part
    var key: String?, besides: [String] = []

    var body: some View {
        if let answer = model.answer, answer.spot.part == part, key == nil ? answer.spot.key.map({ !besides.contains($0) }) ?? true : key == answer.spot.key {
            // In the list, the notice keeps away from its lines.
            let notice = OSNotice(answer.words, tone: answer.isFault ? .destructive : .neutral)
            if key == nil { notice } else { notice.padding(OSSpace.space3) }
        }
    }
}

/// The left column. Its scroll bar stays while a modal is open, as in the meetings.
private struct PersonList: View {
    @Environment(\.isEnabled) private var enabled
    @Bindable var model: PeopleModel
    /// There is no other column.
    let alone: Bool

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
                Text("What Openstyle learns about a voice stays on this Mac.").osText(.caption, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true)
                if let fault = model.readFault { OSNotice(fault, tone: .destructive) }
                Said(model: model, part: .list)
                look
                if model.toCheck > 0 || model.open == .check {
                    OSSegments("Show", selection: Binding { model.open == .check } set: { model.show($0 ? .check : .nothing) }, options: [(false, "People"), (true, "To check (\(model.toCheck))")]).fixedSize()
                }
                if alone, model.people?.persons.isEmpty == true { Nobody() }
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
                OSNotice("Openstyle heard voices in \(Meeting.count(Int(scan.heard))). \(Person.found(scan.found) ?? "It knows none of those without a name.")", tone: .neutral)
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
        if let all = model.people {
            // The last row of a part takes its part away.
            if all.questions.isEmpty { Said(model: model, part: .questions) }
            if all.unknown.isEmpty { Said(model: model, part: .unknown) }
            if all.pairs.isEmpty { Said(model: model, part: .pairs) }
            if model.toCheck == 0 { OSEmptyState("Nothing to check", note: "When Openstyle is not sure about a voice, it asks you here.", symbol: .check) }
            if !all.questions.isEmpty {
                OSSection("Is this right?") {
                    Said(model: model, part: .questions, besides: all.questions.map(\.place.key))
                    OSList { ForEach(all.questions, id: \.place.key) { q in VStack(alignment: .leading, spacing: 0) { question(q); Said(model: model, part: .questions, key: q.place.key) } } }
                }
            }
            if !all.unknown.isEmpty {
                OSSection("Who is this?") {
                    Said(model: model, part: .unknown, besides: all.unknown.map(\.key))
                    OSList { ForEach(all.unknown, id: \.key) { u in VStack(alignment: .leading, spacing: 0) { unknown(u); Said(model: model, part: .unknown, key: u.key) } } }
                }
            }
            if !all.pairs.isEmpty { Pairs(title: "Is this one person?", model: model, pairs: all.pairs, part: .pairs) }
        }
    }

    private func question(_ q: VoiceQuestion) -> some View {
        let spot = PeopleModel.Spot(.questions, q.place.key)
        return OSRow("\(q.name)?", note: [q.place.name, q.place.startedAt.map(Meeting.day), q.likeness.map(Person.alike)].compactMap { $0 }.joined(separator: " · ")) { EmptyView() } trailing: {
            PlayButton(model: model, key: q.place.key, name: "this voice", there: q.place.hasSound) { model.play(q.place, spot) }
            OSButton("Yes", size: .sm) { model.confirm(q.place, q.name, spot) }.accessibilityLabel("Yes, this is \(q.name)")
            OSMenuButton("More answers for \(q.name)") {
                OSMenuItem("Another person…", symbol: .edit) { model.naming = .init(places: [q.place], from: q.name, spot: spot) }
                OSMenuItem("Not \(q.name)", symbol: .close) { model.refuse(question: q) }
                OSMenuItem("This is no voice", symbol: .soundOff) { model.noise([q.place], spot) }
                OSMenuItem("Open the meeting", symbol: .meetings) { app.show(meeting: q.place.meeting) }
            }
        }
    }

    private func unknown(_ u: UnknownVoice) -> some View {
        let place = u.places.first { $0.hasSound } ?? u.places[0], spot = PeopleModel.Spot(.unknown, u.key)
        return OSRow("A voice in \(Meeting.count(u.places.count))", note: [Person.time(u.speechMs), u.folders.isEmpty ? u.places[0].name : u.folders.joined(separator: ", ")].joined(separator: " · ")) { EmptyView() } trailing: {
            PlayButton(model: model, key: place.key, name: "this voice", there: place.hasSound) { model.play(place, spot) }
            OSButton("Name…", size: .sm) { model.naming = .init(places: u.places, spot: spot) }.accessibilityLabel("Name the voice in \(Meeting.count(u.places.count))")
            OSMenuButton("More for this voice") {
                OSMenuItem("This is no voice", symbol: .soundOff) { model.noise(u.places, spot) }
                OSMenuItem("Open the newest meeting", symbol: .meetings) { app.show(meeting: u.places[0].meeting) }
            }
        }
    }
}

private struct Pairs: View {
    let title: String, model: PeopleModel, pairs: [PersonPair], part: PeopleModel.Spot.Part

    var body: some View {
        OSSection(title) {
            Said(model: model, part: part, besides: pairs.map(\.key))
            OSList { ForEach(pairs, id: \.key) { pair in VStack(alignment: .leading, spacing: 0) { PairRow(model: model, pair: pair, spot: .init(part, pair.key)); Said(model: model, part: part, key: pair.key) } } }
        }
    }
}

/// Two persons who sound alike.
private struct PairRow: View {
    let model: PeopleModel, pair: PersonPair, spot: PeopleModel.Spot

    var body: some View {
        OSRow("\(pair.firstName) and \(pair.secondName)", note: [Person.alike(pair.likeness), pair.isSame ? "Probably one person" : nil].compactMap { $0 }.joined(separator: " · ")) { EmptyView() } trailing: {
            OSButton("Merge…", size: .sm) { if let first = model.person(pair.first) { model.merging = .init(first: first, second: model.person(pair.second), spot: spot) } }.accessibilityLabel("Merge \(pair.firstName) and \(pair.secondName)")
            OSButton("Not the same", kind: .ghost, size: .sm) { model.areDifferent(pair, spot) }.accessibilityLabel("\(pair.firstName) and \(pair.secondName) are not the same")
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
                    OSMenuItem("Ask about \(person.name)", symbol: .ask) { app.ask(about: .all, draft: "What did we discuss with \(person.name) lately, and which tasks are open?") }
                    OSMenuItem("Rename", symbol: .edit) { model.renames = true }
                    OSMenuItem(person.isOwner ? "This is not me" : "This is me", symbol: .check) { model.setOwner(person, !person.isOwner) }
                    if (model.people?.persons.count ?? 0) > 1 { OSMenuItem("Merge with another person…", symbol: .people) { model.merging = .init(first: person) } }
                    OSMenuItem("Forget this voice", symbol: .trash, role: .destructive) { model.toRemove = .person(person) }
                }
            }
        }
        Said(model: model, part: .person)
        OSFlow {
            OSStat(Person.time(person.speechMs), label: "Speech learned", note: person.strength.words)
            if let share = detail.averageShare { OSStat("\(share)%", label: "Of the speech", note: "On average") }
            if let first = detail.firstSeenAt { OSStat(Meeting.day(first), label: "First meeting") }
        }
        if let profile = model.profile { ProfileView(app: app, model: model, person: person, profile: profile) }
        OSSection("Other names") {
            Text("For example an email address, as a calendar shows this person.").osText(.caption, OSColor.Neutral.mutedForeground)
            HStack(spacing: 0) {
                if person.aliases.isEmpty { OSButton("Add a name", size: .xs) { model.editsAliases = true } } else { OSTagLine("Other names", tags: person.aliases, edit: "Change the other names", all: { "Show \($0) more names" }) { model.editsAliases = true } }
            }
            .osPopover(isPresented: $model.editsAliases) { AliasEditor(model: model, person: person) }
        }
        if detail.similar.isEmpty { Said(model: model, part: .similar) } else { Pairs(title: "Sounds like", model: model, pairs: detail.similar, part: .similar) }
        if !detail.folders.isEmpty {
            OSSection("Folders") { Text(detail.folders.map { "\($0.name) (\($0.meetings))" }.joined(separator: ", ")).osText(.body, OSColor.Neutral.foreground).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }
        }
        OSSection("Meetings") {
            Said(model: model, part: .meetings, besides: detail.meetings.map(\.place.key))
            if detail.meetings.isEmpty { Text("No voice has this name any more.").osText(.body, OSColor.Neutral.mutedForeground) } else { OSList { ForEach(detail.meetings, id: \.place.key) { m in VStack(alignment: .leading, spacing: 0) { meeting(m); Said(model: model, part: .meetings, key: m.place.key) } } } }
        }
    }

    private func meeting(_ m: PersonMeeting) -> some View {
        let spot = PeopleModel.Spot(.meetings, m.place.key)
        return OSRow(m.place.name, note: [m.place.startedAt.map(Meeting.day), m.share.map { "\($0)% of the speech" }, m.place.folder].compactMap { $0 }.joined(separator: " · ")) {
            if m.state != .confirmed { OSBadge([m.state == .found ? "Found" : "Not sure", m.likeness.map(Person.alike)].compactMap { $0 }.joined(separator: " · "), tone: m.state == .found ? .neutral : .warning) }
        } trailing: {
            PlayButton(model: model, key: m.place.key, name: "the voice in \(m.place.name)", there: m.place.hasSound) { model.play(m.place, spot) }
            if m.state != .confirmed { OSButton("Yes", size: .sm) { model.confirm(m.place, person.name, spot) }.accessibilityLabel("Yes, this is \(person.name) in \(m.place.name)") }
            OSMenuButton("Actions for \(m.place.name)") {
                OSMenuItem("Open the meeting", symbol: .meetings) { app.show(meeting: m.place.meeting) }
                OSMenuItem("Another person…", symbol: .edit) { model.naming = .init(places: [m.place], from: person.name, spot: spot) }
                OSMenuItem("Not \(person.name)", symbol: .close) { model.refuse(m.place, spot) }
                OSMenuItem("This is no voice", symbol: .soundOff) { model.noise([m.place], spot) }
            }
        }
    }
}

/// The other names of a person, in a popover. A name that the app refuses stays in the field, with the reason.
struct AliasEditor: View {
    @Bindable var model: PeopleModel
    let person: Person

    var body: some View {
        OSTagEditor(tags: person.aliases, text: $model.alias, suggestions: [], texts: .init(add: "Add a name", suggestions: "") { "Remove the name \($0)" }, state: model.fault(at: .aliases).map(OSFieldState.error) ?? .normal, onAdd: { model.setAliases(person, person.aliases + [$0]) }, onRemove: { name in model.setAliases(person, person.aliases.filter { $0 != name }) })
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
            Said(model: model, part: .profile)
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
            items("\(person.name) has to do", .theirs)
            items("You have to do for \(person.name)", .yours)
            items("Knows about", .expertise)
            items("How \(person.name) works", .style)
        }
        OSSection("Your notes") {
            Text("No AI model reads or changes them.").osText(.caption, OSColor.Neutral.mutedForeground)
            Said(model: model, part: .notes)
            OSTextArea("Your notes about \(person.name)", text: $model.notes).frame(height: 88)
        } actions: {
            if model.notesChanged { OSButton("Save", size: .xs) { model.saveNotes() }.accessibilityLabel("Save your notes") }
        }
    }

    @ViewBuilder private func items(_ title: String, _ section: ProfileSection) -> some View {
        let rows = model.rows(section)
        if !rows.isEmpty {
            OSSection(title) {
                Said(model: model, part: .items(section), besides: rows.compactMap { $0?.id ?? model.hidden?.id })
                OSList { ForEach(rows, id: \.rowKey) { item in VStack(alignment: .leading, spacing: 0) { row(item, section) } } }
            }
        }
    }

    @ViewBuilder private func row(_ item: ProfileItem?, _ section: ProfileSection) -> some View {
        if let item, model.editing?.id == item.id {
            OSNameField("Text", name: item.text, save: "Save", cancel: "Cancel", state: model.fault(at: .items(section), item.id).map(OSFieldState.error) ?? .normal) { model.save($0, section) } onCancel: { model.edit(nil) }.padding(OSSpace.space2)
        } else if let item {
            OSItemRow(item.text, sources: item.meetings.map(\.source), onOpen: { app.show(meeting: $0.id) }) { ProfileItemActions(item: item, onEdit: { model.edit(item) }, onHide: { model.hide(item, section) }) }
            Said(model: model, part: .items(section), key: item.id)
        } else {
            // Where the person looks: in the place of the row that went away.
            OSRow("This does not show any more.") { EmptyView() } trailing: { OSButton("Undo", size: .xs) { model.bringBack() } }
            Said(model: model, part: .items(section), key: model.hidden?.id)
        }
    }
}

/// What a person can do with an item of a profile.
struct ProfileItemActions: View {
    let item: ProfileItem
    let onEdit: () -> Void, onHide: () -> Void

    var body: some View {
        OSIconButton("Change “\(item.text)”", symbol: .edit, size: .xs, action: onEdit)
        OSIconButton("Do not show “\(item.text)”", symbol: .close, size: .xs, action: onHide)
    }
}

private extension ProfileItem? {
    var rowKey: String { self?.id ?? "away" }
}

extension UnknownVoice { var key: String { places.first?.key ?? "" } }

/// Who some voices are.
struct NamingForm: View {
    let model: PeopleModel, naming: PeopleModel.Naming
    @State private var text = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text(naming.places.count == 1 ? "Who is this in \(naming.places[0].name)?" : "Who is this in \(Meeting.count(naming.places.count))?").osText(.sectionTitle, OSColor.Neutral.foreground).lineLimit(2).accessibilityAddTraits(.isHeader)
            OSTextField("Name", text: $text, prompt: "Name", state: model.fault(at: .form).map(OSFieldState.error) ?? .normal).focused($focused).onSubmit(save)
            if let fault = model.fault(at: .sound) { OSNotice(fault, tone: .destructive) }
            let names = model.names(text)
            if !names.isEmpty {
                VStack(alignment: .leading, spacing: OSSpace.space1) {
                    OSEyebrow("People")
                    OSFlow { ForEach(names, id: \.self) { name in OSButton(name, size: .xs) { model.save(name: name) } } }
                }
            }
            HStack(spacing: OSSpace.space2) {
                let place = naming.places.first { $0.hasSound }
                OSButton(model.sounds == nil ? "Listen" : "Stop", symbol: model.sounds == nil ? .play : .stop, kind: .ghost) { if let place { model.play(place, .init(.sound)) } }.disabled(place == nil)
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
                OSMergeForm(merging.first.shown, second.shown, keep: Binding { model.merging?.keep } set: { model.merging?.keep = $0 }, texts: .init(title: "Are they one person?", note: "All meetings, other names and your notes go to the name that you keep. The profile of the other one goes away. You cannot undo this.", merge: "Merge", cancel: "Cancel"), onMerge: { model.merge(from: $1.id, into: $0.id) }, onCancel: { model.merging = nil }) { person in
                    PlayButton(model: model, key: person.id, name: "the voice of \(person.name)", there: model.person(person.id)?.hasSound == true) { model.play(person: person.id, .init(.form)) }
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
    /// `nil`: the look found nobody.
    static func found(_ all: VoicesFound) -> String? {
        let named = all.named == 1 ? "1 voice has a name now" : "\(all.named) voices have a name now", asked = all.asked == 1 ? "1 waits for your answer" : "\(all.asked) wait for your answer"
        return all.named + all.asked == 0 ? nil : all.asked == 0 ? "\(named)." : all.named == 0 ? "\(all.asked == 1 ? "1 voice waits" : "\(all.asked) voices wait") for your answer." : "\(named), and \(asked)."
    }
    static func alike(_ likeness: Double) -> String { "\(Int((likeness * 100).rounded()))% alike" }
}

extension PersonPair { var key: String { "\(first) \(second)" } }

extension VoiceStrength {
    var shown: OSVoiceStrength { switch self { case .weak: .weak; case .good: .good; case .strong: .strong } }
    var words: String { switch self { case .weak: "Knows the voice a little"; case .good: "Knows the voice well"; case .strong: "Knows the voice very well" } }
}
