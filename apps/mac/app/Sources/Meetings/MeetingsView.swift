import OpenstyleDesignSystem
import SwiftUI

/// The recorder and the folders at the left, and what is open at the right. In a narrow window there is one column: the list, or what is open with a way back.
struct MeetingsView: View {
    let app: AppModel
    let model: MeetingsModel, flow: MeetingFlow

    /// Below this width of the page, two columns are too narrow.
    static let narrow: CGFloat = 680
    private static let column: CGFloat = 300

    var body: some View {
        GeometryReader { box in
            if box.size.width >= Self.narrow {
                HStack(spacing: 0) {
                    list.frame(width: Self.column)
                    Rectangle().fill(OSColor.Neutral.border).frame(width: OSSize.hairline)
                    OSPage { detail(back: false) }.id(model.open)
                }
            } else if model.open == .nothing || model.naming != nil { // the field for a name is in the list
                list
            } else {
                OSPage { detail(back: true) }.id(model.open)
            }
        }
        .onAppear { model.load(); flow.look() }
    }

    private var list: some View { MeetingList(app: app, model: model, flow: flow) }

    @ViewBuilder private func detail(back: Bool) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            if back { HStack { OSButton("All meetings", symbol: .chevronLeft, kind: .ghost, size: .sm) { model.back() } } }
            switch model.open {
            case .nothing:
                if model.total == 0 {
                    OSEmptyState("No meetings yet", note: "Start a recording here or from the menu bar. Your meetings show in this list.", symbol: .meetings)
                } else {
                    OSEmptyState("No meeting is open", note: "Choose a meeting or a folder in the list.", symbol: .meetings)
                }
            case let .folder(id): if let folder = model.folder(id) { FolderPage(model: model, flow: flow, folder: folder) }
            case .meeting: if let meeting = model.meeting { MeetingDetail(model: model, flow: flow, meeting: meeting) }
            }
        }
    }
}

/// The left column. As in OSPage, its scroll bar stays while a modal is open: SwiftUI removes the bar of a disabled ScrollView, and then the list jumps.
private struct MeetingList: View {
    @Environment(\.isEnabled) private var enabled
    let app: AppModel
    let model: MeetingsModel, flow: MeetingFlow

    var body: some View {
        ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: OSSpace.space4) {
                    Text("Meetings").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                    MeetingRecorder(app: app, model: model, flow: flow)
                    if let fault = model.fault { OSNotice(fault, tone: .destructive) }
                    MeetingFolders(model: model, flow: flow)
                }
                .padding(OSSpace.space4)
                .padding(.top, OSSpace.space4)
                .frame(maxWidth: .infinity, alignment: .topLeading)
                .disabled(!enabled)
            }
            .environment(\.isEnabled, true)
            .task(id: model.namingLine) { if let line = model.namingLine { scroll.scrollTo(line, anchor: .center) } }
        }
        .background { OSPaneBackground(.window) }
    }
}

/// The card above the list: start, or the recording that runs now.
struct MeetingRecorder: View {
    let app: AppModel
    let model: MeetingsModel, flow: MeetingFlow

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            switch flow.phase {
            case .idle, .starting: ready
            case .recording, .paused: runs
            case .saving: HStack(spacing: OSSpace.space2) { OSSpinner(); Text("Saving the recording").osText(.label, OSColor.Neutral.foreground) }.accessibilityElement(children: .combine)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .osCard()
        if let fault = flow.fault {
            OSNotice(fault, tone: .destructive)
            if flow.noPermission { OSButton("Open Microphone settings", size: .sm) { app.devices.openSettings(.microphone) } }
        }
        if model.total == 0, flow.phase == .idle {
            OSNotice("Tell everyone that you record. Headphones keep the sound of the call clean.", tone: .neutral)
        }
    }

    @ViewBuilder private var ready: some View {
        OSButton("Start recording", symbol: .mic, kind: .primary, loading: flow.phase == .starting, wide: true) { flow.start(in: model.target) }
            .disabled(flow.phase == .starting)
        if model.target != nil || flow.devices != nil { goal }
    }

    /// Where the recording goes, and what it hears.
    private var goal: some View {
        VStack(alignment: .leading, spacing: OSSpace.space1) {
            if let folder = model.folder(model.target) {
                HStack(spacing: OSSpace.space1) {
                    OSFolderDot(folder.shown).frame(width: OSSize.iconLg)
                    Text("Goes into \(model.path(folder.id) ?? folder.name)").osText(.caption, OSColor.Neutral.mutedForeground).lineLimit(1)
                }
            }
            if let devices = flow.devices {
                device(.mic, devices.microphone ?? "No microphone", "Microphone")
                device(.soundOn, devices.speaker ?? "No speaker", "Sound of the Mac")
            }
        }
    }

    private func device(_ symbol: OSSymbol, _ name: String, _ kind: String) -> some View {
        HStack(spacing: OSSpace.space1) {
            OSIcon(symbol, size: OSSize.iconSm).foregroundStyle(OSColor.Neutral.mutedForeground).frame(width: OSSize.iconLg)
            Text(name).osText(.caption, OSColor.Neutral.mutedForeground).lineLimit(1)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(kind): \(name)")
    }

    @ViewBuilder private var runs: some View {
        let paused = flow.phase == .paused
        HStack(spacing: OSSpace.space3) {
            OSEqualizer(paused: paused)
            OSTimer(seconds: flow.seconds)
            Spacer(minLength: 0)
            if paused { OSBadge("Paused", tone: .warning) } else { OSLiveBadge("Recording") }
        }
        if paused {
            Text("The microphone is off. Nothing is recorded.").osText(.caption, OSColor.Neutral.mutedForeground)
        } else {
            OSLevelMeter("Microphone", symbol: .mic, level: flow.microphone)
            OSLevelMeter("Mac", symbol: .soundOn, level: flow.mac)
        }
        if let problem = flow.problem { OSNotice(problem, tone: .warning) }
        HStack(spacing: OSSpace.space2) {
            if paused {
                OSButton("Resume", symbol: .play, size: .sm) { flow.resume() }.disabled(flow.changes)
                OSButton("Stop", symbol: .stop, size: .sm) { flow.stop() }
            } else {
                OSButton("Pause", symbol: .pause, size: .sm) { flow.pause() }.disabled(flow.changes)
                OSStopButton("Stop") { flow.stop() }
            }
        }
    }
}

/// The folders with their meetings. A meeting goes to another folder with the mouse or with its menu.
struct MeetingFolders: View {
    let model: MeetingsModel, flow: MeetingFlow
    /// The folder under the meeting that the person drags. The outer `nil`: none.
    @State private var over: String??

    var body: some View {
        OSFolderTree("Folders", addLabel: "New folder", onAdd: { model.add(in: nil) }) {
            LazyVStack(alignment: .leading, spacing: OSSpace.space05) {
                ForEach(model.lines) { line in row(line) }
            }
        }
    }

    @ViewBuilder private func row(_ line: MeetingsModel.Line) -> some View {
        switch line.what {
        case let .folder(folder): folderRow(folder, line.level)
        case .noFolder:
            let open = Binding { model.expanded.contains(nil) } set: { _ in model.toggle(nil) }
            OSFolderRow("No folder", color: nil, symbol: .inbox, count: model.groups[nil]?.total ?? model.loose, selected: false, target: over == .some(nil), isOpen: open, texts: .init(open: "Open No folder", close: "Close No folder", more: "")) { model.toggle(nil) }
                .modifier(Drop(folder: nil, over: $over, model: model))
        case let .meeting(meeting): meetingRow(meeting, line.level)
        case let .name(label, text):
            OSNameField(label, name: text, save: "Save", cancel: "Cancel", state: model.nameFault.map { .error($0) } ?? .normal, onSave: { model.save(name: $0) }, onCancel: { model.naming = nil })
                .modifier(Indent(level: line.level))
        case let .empty(text):
            Text(text).osText(.caption, OSColor.Neutral.mutedForeground).padding(.horizontal, OSSpace.space3).padding(.vertical, OSSpace.space1).modifier(Indent(level: line.level))
        case let .more(folder): HStack { OSButton("Show more", kind: .ghost, size: .xs) { model.more(folder) } }.modifier(Indent(level: line.level))
        }
    }

    private func folderRow(_ folder: MeetingFolder, _ level: Int) -> some View {
        let open = Binding { model.expanded.contains(folder.id) } set: { _ in model.toggle(folder.id) }
        return OSFolderRow(folder.name, color: folder.shown, count: Int(folder.meetings), level: level, selected: model.open == .folder(folder.id), target: over == .some(folder.id), isOpen: open, texts: .init(open: "Open \(folder.name)", close: "Close \(folder.name)", more: "Actions for \(folder.name)")) { model.show(folder: folder.id) } items: {
            FolderItems(model: model, folder: folder)
        }
        .modifier(Drop(folder: folder.id, over: $over, model: model))
    }

    private func meetingRow(_ meeting: Meeting, _ level: Int) -> some View {
        OSMeetingRow(meeting.name, details: meeting.facts, level: level, selected: model.open == .meeting(meeting.id)) { model.show(meeting: meeting.id) } badges: {
            MeetingBadge(model: model, flow: flow, meeting: meeting)
        }
        .draggable(MeetingsModel.drag + meeting.id)
        .contextMenu { MeetingItems(model: model, flow: flow, meeting: meeting) }
    }
}

/// The place of a row that is no folder and no meeting: those two have their own level.
private struct Indent: ViewModifier {
    let level: Int

    func body(content: Content) -> some View {
        switch level {
        case 0: content
        case 1: content.padding(.leading, OSSpace.space4)
        default: content.padding(.leading, OSSpace.space8)
        }
    }
}

/// A meeting comes into a folder with the mouse.
private struct Drop: ViewModifier {
    let folder: String?
    @Binding var over: String??
    let model: MeetingsModel

    func body(content: Content) -> some View {
        content.dropDestination(for: String.self) { texts, _ in model.drop(texts, on: folder) } isTargeted: { on in
            if on { over = .some(folder) } else if over == .some(folder) { over = nil }
        }
    }
}

/// What a meeting is now: a job that runs, or its state. Coral only while the microphone is open.
struct MeetingBadge: View {
    let model: MeetingsModel, flow: MeetingFlow, meeting: Meeting

    var body: some View {
        if model.deletes.contains(meeting.id) {
            OSJobBadge("Deleting")
        } else if meeting.id == flow.id {
            switch flow.phase {
            case .recording: OSLiveBadge("Recording")
            case .paused: OSBadge("Paused", tone: .warning)
            default: OSJobBadge("Saving")
            }
        } else if let job = model.jobs[meeting.id] {
            OSJobBadge(job.words, progress: job.cancelled || job.total == 0 ? nil : Double(job.done) / Double(job.total), waits: job.waits && !job.cancelled)
        } else {
            switch meeting.state {
            case .recording: OSJobBadge("Saving")
            case .interrupted: OSBadge("Interrupted", tone: .warning)
            case .recorded: OSBadge("Recorded")
            case .transcribing: OSJobBadge("Transcribing")
            case .transcribed: if meeting.enhanced { OSBadge("Enhanced", tone: .success) } else { OSBadge("Transcribed") }
            case .summarized: OSBadge("Summarized", tone: .success)
            case .failed: OSBadge("Failed", tone: .destructive)
            }
        }
    }
}

struct FolderItems: View {
    let model: MeetingsModel, folder: MeetingFolder

    var body: some View {
        OSMenuItem("Rename", symbol: .edit) { model.naming = .rename(folder.id) }
        OSMenuItem("Edit description", symbol: .document) { model.describes = folder }
        if model.folder(folder.parent) == nil { OSMenuItem("New folder in it", symbol: .folderAdd) { model.add(in: folder.id) } }
        if !model.places(for: folder).isEmpty { OSMenuItem("Move to…", symbol: .folder) { model.moves = .folder(folder) } }
        Divider()
        // Only an empty folder can go, so that no meeting goes with it.
        if folder.meetings + folder.folders == 0 {
            OSMenuItem("Delete", symbol: .trash, role: .destructive) { model.folderToDelete = folder }
        } else {
            OSMenuItem("Delete: first move what is in it", symbol: .trash) {}.disabled(true)
        }
    }
}

struct MeetingItems: View {
    let model: MeetingsModel, flow: MeetingFlow, meeting: Meeting

    var body: some View {
        OSMenuItem("Rename", symbol: .edit) { model.naming = .meeting(meeting.id) }
        if !model.folders.isEmpty { OSMenuItem("Move to…", symbol: .folder) { model.moves = .meeting(meeting) } }
        Divider()
        OSMenuItem("Delete", symbol: .trash, role: .destructive) { model.toDelete = meeting }
            .disabled(meeting.id == flow.id || model.deletes.contains(meeting.id))
    }
}

/// What a folder holds.
struct FolderPage: View {
    let model: MeetingsModel, flow: MeetingFlow, folder: MeetingFolder

    var body: some View {
        OSMeetingHeader(folder.name, details: [Meeting.count(Int(folder.meetings))] + (folder.meetings == 0 ? [] : [Meeting.length(folder.durationMs)])) {
            if let parent = model.folder(folder.parent) { HStack(spacing: OSSpace.space1) { OSFolderDot(parent.shown); Text(parent.name).osText(.label, OSColor.Neutral.foreground).lineLimit(1) } }
        } actions: {
            OSMenuButton("Actions for this folder") { FolderItems(model: model, folder: folder) }
        }
        HStack(alignment: .top, spacing: OSSpace.space2) {
            Text(folder.description ?? "No description.").osText(.body, folder.description == nil ? OSColor.Neutral.mutedForeground : OSColor.Neutral.foreground).fixedSize(horizontal: false, vertical: true)
            OSIconButton("Edit description", symbol: .edit, size: .xs) { model.describes = folder }
        }
        OSFolderColorPicker("Color", selection: Binding { folder.shown } set: { if $0 != folder.shown { model.color(folder, $0) } }, none: "No color") { $0.name }
        if folder.meetings == 0 {
            OSEmptyState("This folder is empty", note: "Start a recording while it is open, or drag a meeting onto it.", symbol: .folder)
        } else {
            ForEach(groups, id: \.folder.id) { group in
                VStack(alignment: .leading, spacing: OSSpace.space2) {
                    OSEyebrow(group.folder.id == folder.id ? "Meetings" : group.folder.name).accessibilityAddTraits(.isHeader)
                    LazyVStack(alignment: .leading, spacing: OSSpace.space05) {
                        ForEach(group.meetings) { meeting in
                            OSMeetingRow(meeting.name, details: meeting.facts, selected: false) { model.show(meeting: meeting.id) } badges: { MeetingBadge(model: model, flow: flow, meeting: meeting) }
                                .contextMenu { MeetingItems(model: model, flow: flow, meeting: meeting) }
                        }
                    }
                }
            }
            if let all = model.groups[folder.id], all.total > all.items.count {
                HStack { OSButton("Show more", size: .sm) { model.more(folder.id) }; Text("\(all.items.count) of \(all.total)").osText(.monoLabel, OSColor.Neutral.mutedForeground) }
            }
        }
    }

    /// Its own meetings first, then those of each folder in it.
    private var groups: [(folder: MeetingFolder, meetings: [Meeting])] {
        let all = model.groups[folder.id]?.items ?? []
        return ([folder] + model.inside(folder.id)).map { one in (one, all.filter { $0.folder == one.id }) }.filter { !$0.1.isEmpty }
    }
}

/// The head of one meeting.
struct MeetingDetail: View {
    let model: MeetingsModel, flow: MeetingFlow, meeting: Meeting

    var body: some View {
        OSMeetingHeader(meeting.name, details: meeting.facts) {
            if let folder = model.folder(meeting.folder) { HStack(spacing: OSSpace.space1) { OSFolderDot(folder.shown); Text(model.path(folder.id) ?? folder.name).osText(.label, OSColor.Neutral.foreground).lineLimit(1) } }
            MeetingBadge(model: model, flow: flow, meeting: meeting)
        } actions: {
            OSMenuButton("Actions for this meeting") { MeetingItems(model: model, flow: flow, meeting: meeting) }
        }
        if meeting.state == .interrupted { OSNotice("The app closed while it recorded. The sound up to then is saved.", tone: .warning) }
        if let error = meeting.error, meeting.state != .recording { OSNotice(error, tone: .destructive) }
    }
}

/// The devices are not those of the last meeting.
struct DevicesForm: View {
    let flow: MeetingFlow, devices: MeetingDevices

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text("Record with these devices?").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            Text("They are not the same as in your last meeting.").osText(.body, OSColor.Neutral.mutedForeground)
            OSList {
                row("Microphone", .mic, devices.microphone, devices.lastMicrophone)
                row("Sound of the Mac", .soundOn, devices.speaker, devices.lastSpeaker)
            }
            if let skipped = devices.skipped {
                Text("macOS chose the microphone of \(skipped). Openstyle does not use it, because it makes the sound of the call worse.").osText(.caption, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: OSSpace.space2) {
                Spacer(minLength: 0)
                OSButton("Cancel") { flow.question = nil }.keyboardShortcut(.cancelAction)
                OSButton("Record", symbol: .mic, kind: .primary) { flow.confirm() }.keyboardShortcut(.defaultAction)
            }
            .padding(.top, OSSpace.space2)
        }
    }

    private func row(_ kind: String, _ symbol: OSSymbol, _ now: String?, _ last: String?) -> some View {
        OSRow(now ?? "None", note: now == last ? kind : "\(kind) · last meeting: \(last ?? "none")", symbol: symbol)
    }
}

struct MoveForm: View {
    let model: MeetingsModel, what: MeetingsModel.Moves

    private var name: String {
        switch what {
        case let .folder(folder): folder.name
        case let .meeting(meeting): meeting.name
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text("Move “\(name)” to").osText(.sectionTitle, OSColor.Neutral.foreground).lineLimit(2).accessibilityAddTraits(.isHeader)
            OSChoiceList(search: "Search folders", clear: "Clear search", empty: "No folder has this name.", options: model.destinations, selected: [], wide: true) { model.move(to: $0) }
            HStack { Spacer(minLength: 0); OSButton("Cancel") { model.moves = nil }.keyboardShortcut(.cancelAction) }
        }
    }
}

struct DescriptionForm: View {
    let model: MeetingsModel, folder: MeetingFolder
    @State private var text: String
    @FocusState private var focused: Bool

    init(model: MeetingsModel, folder: MeetingFolder) {
        (self.model, self.folder) = (model, folder)
        _text = State(initialValue: folder.description ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text("Description of \(folder.name)").osText(.sectionTitle, OSColor.Neutral.foreground).lineLimit(2).accessibilityAddTraits(.isHeader)
            OSTextArea("Description", text: $text, prompt: "What these meetings are about").focused($focused).frame(height: 120)
            HStack(spacing: OSSpace.space2) {
                Spacer(minLength: 0)
                OSButton("Cancel") { model.describes = nil }.keyboardShortcut(.cancelAction)
                OSButton("Save", kind: .primary) { model.describes = nil; model.describe(folder, text) }
            }
        }
        .onAppear { focused = true }
    }
}

extension OSFolderColor {
    var name: String {
        switch self {
        case .slate: "Slate"
        case .sage: "Sage"
        case .ochre: "Ochre"
        case .plum: "Plum"
        case .sand: "Sand"
        }
    }
}

extension MeetingJob {
    var words: String {
        if cancelled { return "Cancelling" }
        if waits { return "Queued" }
        if findsSpeakers { return "Finding speakers" }
        return switch kind {
        case .transcribe: "Transcribing"
        case .retry: "Trying again"
        case .speakers: "Finding speakers"
        case .enhance: "Enhancing"
        case .summarize: "Summarizing"
        case .title: "Writing a title"
        case .delete: "Deleting"
        }
    }
}

extension Meeting {
    var name: String { title.flatMap { $0.isEmpty ? nil : $0 } ?? "Untitled meeting" }
    /// "21 Dec at 10:00" and "42:10". The year shows only when the day alone could be another one, so that the duration has its place.
    var facts: [String] {
        let day = startedAt.map { Date(timeIntervalSince1970: Double($0) / 1_000) }
        let recent = day.map { abs($0.timeIntervalSinceNow) < 300 * 86_400 } ?? true
        let style = Date.FormatStyle.dateTime.month(.abbreviated).day()
        return [day?.formatted(recent ? style.hour().minute() : style.year()), durationMs.map(Self.length)].compactMap { $0 }
    }
    static func length(_ ms: Int64) -> String {
        let (hours, minutes, seconds) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1_000 % 60)
        return hours > 0 ? String(format: "%d:%02d:%02d", hours, minutes, seconds) : String(format: "%d:%02d", minutes, seconds)
    }
    static func count(_ n: Int) -> String { n == 1 ? "1 meeting" : "\(n) meetings" }
}
