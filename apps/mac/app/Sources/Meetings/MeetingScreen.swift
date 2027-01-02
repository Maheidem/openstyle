import OpenstyleDesignSystem
import SwiftUI

/// One meeting. The head goes away with the text, the bar with the tabs stays at the top, and the player stays at the bottom.
struct MeetingScreen: View {
    @Environment(\.isEnabled) private var enabled
    let app: AppModel
    let list: MeetingsModel, flow: MeetingFlow
    @Bindable var page: MeetingPageModel
    /// In a small window there is no list next to it.
    let back: Bool
    /// The name in the transcript that has the open editor, in the coordinates of the table.
    @State private var name: CGRect?

    var body: some View {
        if let inspector = page.inspector { InspectorView(app: app, page: page, model: inspector) } else { meeting }
    }

    private var meeting: some View {
        VStack(spacing: 0) {
            Group { if page.tab == .transcript, !page.lines.isEmpty { transcript } else { text.id(page.tab) } } // each tab starts at its top
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            if page.opens || page.length != nil { PlayerBar(page: page) }
        }
        .background { OSPaneBackground(.window) }
    }

    private var transcript: some View {
        TranscriptTable(turns: page.turns, plays: page.length != nil, target: page.found, anchor: page.editingAt, onName: { page.editName(of: $0) }, onTime: { page.play($0) }, onAnchor: { place in
            // The row went out of sight, and the editor goes with it.
            if place == nil, page.editingAt != nil { page.stopEditing() }
            name = place
        }, head: { head.padding(.top, OSSpace.space8).padding(.horizontal, OSSpace.space5) }, bar: { pinned })
            .onChange(of: page.editingAt) { if page.editingAt == nil { name = nil } }
            .overlay(alignment: .topLeading) {
                // One anchor for all names, and not one in each row.
                Color.clear.frame(width: name?.width ?? 0, height: name?.height ?? 0)
                    .osPopover(isPresented: Binding { name != nil && page.editingAt != nil } set: { if !$0 { page.stopEditing() } }) { if let label = page.editing { SpeakerEditor(page: page, label: label).id(label).padding(OSSpace.space2).frame(width: 300) } }
                    .offset(x: name?.minX ?? 0, y: name?.minY ?? 0)
                    .allowsHitTesting(false)
            }
    }

    /// The summary, or why there is no transcript.
    private var text: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: OSSpace.space5, pinnedViews: .sectionHeaders) {
                head.padding(.top, OSSpace.space8).padding(.horizontal, OSSpace.space5)
                Section {
                    VStack(alignment: .leading, spacing: OSSpace.space5) {
                        if page.tab == .transcript { noTranscript } else { SummaryView(page: page) }
                    }
                    .padding(.horizontal, OSSpace.space5)
                    .padding(.bottom, OSSpace.space8)
                } header: { pinned }
            }
            .disabled(!enabled)
        }
        // As in OSPage: without its bar, the text would jump when a modal opens.
        .environment(\.isEnabled, true)
    }

    // MARK: the head

    private var job: MeetingJob? { list.jobs[page.id] }
    /// Something works on it, or it is still recorded.
    private var busy: Bool { job != nil || page.id == flow.id || [.recording, .transcribing].contains(page.meeting.state) }

    private var head: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            if back {
                HStack { OSButton("All meetings", symbol: .chevronLeft, kind: .ghost, size: .sm) { list.back() } }
                ImportNews(model: list)
            }
            OSMeetingHeader(page.meeting.name, details: page.meeting.facts) {
                if let folder = list.folder(page.meeting.folder) { HStack(spacing: OSSpace.space1) { OSFolderDot(folder.shown); Text(list.path(folder.id) ?? folder.name).osText(.label, OSColor.Neutral.foreground).lineLimit(1) } }
                MeetingBadge(model: list, flow: flow, meeting: page.meeting)
                EventButton(app: app, page: page)
            } actions: {
                if let next { OSButton(next.title, symbol: next.symbol, kind: .primary, size: .sm, action: next.action).disabled(busy || next.needsModel && !page.hasModel) }
                OSMenuButton("Actions for this meeting") { items }
            }
            OSTagLine("Tags", tags: page.notes?.tags ?? [], edit: "Add a tag", all: { "Show \($0) more tags" }) { page.openTags() }
                .osPopover(isPresented: $page.editsTags) { tags }
            if let job, job.kind != .delete { OSJobCard(job.line, progress: job.cancelled || job.total == 0 ? nil : Double(job.done) / Double(job.total), waits: job.waits && !job.cancelled, cancel: "Cancel", canCancel: !job.cancelled) { page.cancel() } }
            notices
        }
    }

    private var tags: some View {
        OSTagEditor(tags: page.notes?.tags ?? [], text: $page.tagText, suggestions: page.tagSuggestions, texts: .init(add: "Add a tag", suggestions: "Existing tags") { "Remove the tag \($0)" }, state: page.tagFault.map(OSFieldState.error) ?? .normal, onAdd: { page.add(tag: $0) }, onRemove: { page.remove(tag: $0) })
    }

    @ViewBuilder private var notices: some View {
        if let fault = page.fault { OSNotice(fault, tone: .destructive) }
        if let news = page.news { OSNotice(news, tone: .neutral) }
        if page.meeting.state == .interrupted { OSNotice("The app closed while it recorded. The sound up to then is saved.", tone: .warning) }
        if let error = page.meeting.error, !busy {
            if page.meeting.wasCancelled { OSNotice("The transcription was cancelled. The parts that were done are still here.", tone: .neutral) } else { OSNotice(page.meeting.failedParts.map { $0 == 1 ? "1 part could not be transcribed." : "\($0) parts could not be transcribed." } ?? error, tone: .destructive) }
        }
        if let run = page.notes?.run, !busy { RunNotice(page: page, run: run) }
        if let names = page.transcript?.lostNames, !names.isEmpty, !busy {
            OSNotice("The new transcript could not keep these names: \(names.formatted()).", tone: .neutral) { OSButton("Speakers", size: .xs) { page.form = .speakers } }
        }
        if !page.hasModel, page.hasTranscript, !page.lines.isEmpty { OSNotice("Enhance and Summarize need an AI model.", tone: .neutral) { OSButton("Choose a model", size: .xs) { app.page = .models } } }
    }

    private struct Step {
        let title: String, symbol: OSSymbol
        var needsModel = false
        let action: () -> Void
    }

    private var retry: Step { Step(title: page.transcript?.failed == 1 ? "Retry 1 failed part" : "Retry \(page.transcript?.failed ?? 0) failed parts", symbol: .refresh) { page.retry() } }
    private var transcribe: Step { Step(title: page.hasTranscript ? "Transcribe again" : "Transcribe", symbol: .mic) { page.askToTranscribe() } }
    private var enhance: Step { Step(title: page.hasCorrections ? "Enhance again" : "Enhance", symbol: .sparkles, needsModel: true) { page.enhance() } }
    private var summarize: Step { Step(title: page.notes?.summary == nil ? "Summarize" : "Summarize again", symbol: .document, needsModel: true) { page.summarize() } }

    /// The next step of this meeting. A finished one has none.
    private var next: Step? {
        if page.meeting.state == .recording || page.id == flow.id { return nil }
        if (page.transcript?.failed ?? 0) > 0 { return retry }
        if !page.hasTranscript { return page.meeting.hasAudio ? transcribe : nil }
        if page.lines.isEmpty { return nil } // nobody spoke
        if !page.meeting.enhanced { return enhance }
        return page.notes?.summary == nil ? summarize : nil
    }

    @ViewBuilder private var items: some View {
        if page.meeting.hasAudio, next?.title != transcribe.title { item(transcribe) }
        if page.hasTranscript, !page.lines.isEmpty {
            if next?.title != enhance.title { item(enhance) }
            if next?.title != summarize.title { item(summarize) }
            if page.meeting.hasAudio { OSMenuItem("Find speakers", symbol: .people) { page.askToFindSpeakers() }.disabled(busy) }
            OSMenuItem("Speakers", symbol: .people) { page.form = .speakers }
            OSMenuItem("Write a new title", symbol: .edit) { page.newTitle() }.disabled(busy || !page.hasModel || page.notes?.summary == nil)
        }
        Divider()
        OSMenuItem("Context for the AI", symbol: .document) { page.form = .context }
        OSMenuItem("Language", symbol: .language) { page.form = .language }
        if page.advanced { OSMenuItem("Model calls", symbol: .inspect) { page.inspect(.runs) } }
        MeetingItems(app: app, model: list, flow: flow, meeting: page.meeting)
    }
    private func item(_ step: Step) -> some View { OSMenuItem(step.title, symbol: step.symbol, action: step.action).disabled(busy || step.needsModel && !page.hasModel) }

    // MARK: the bar

    /// It covers the text that goes below it, so it has the pane of the page and a line.
    private var pinned: some View {
        VStack(spacing: 0) {
            bar.padding(.horizontal, OSSpace.space5).padding(.vertical, OSSpace.space2)
            Rectangle().fill(OSColor.Neutral.border).frame(height: OSSize.hairline)
        }
        .background {
            // The blur shows the desktop and hides the text below. Where it does not draw, the solid color hides it.
            Rectangle().fill(OSColor.Neutral.background)
            OSPaneBackground(.window)
        }
    }

    private var bar: some View {
        HStack(spacing: OSSpace.space2) {
            // Here, because the head goes away when the page shows the place. With a list beside it, the button is there.
            if back, list.search.asked != nil { OSIconButton("Back to the results", symbol: .chevronLeft) { list.search.comeBack() } }
            OSSegments("View", selection: $page.tab, options: [(.transcript, "Transcript"), (.summary, "Summary")]).fixedSize()
            Spacer(minLength: 0)
            if page.tab == .transcript, page.hasCorrections { OSSegments("Text", selection: $page.corrected, options: [(false, "Raw"), (true, "Enhanced")]).fixedSize() }
            if !page.wholeTextIsEmpty { OSCopyButton(page.tab == .transcript ? "Copy transcript" : "Copy summary", done: "Copied") { app.output.copy(page.wholeText) } }
        }
    }

    @ViewBuilder private var noTranscript: some View {
        if busy {
            OSEmptyState("No transcript yet", note: page.id == flow.id ? "It comes after the recording." : "The text shows here when it is ready.", symbol: .clock)
        } else if page.hasTranscript {
            OSEmptyState("No speech was found", note: "The sound of this meeting has no words.", symbol: .soundOff)
        } else if page.meeting.hasAudio {
            OSEmptyState("No transcript yet", note: "Transcribe the recording to read the conversation here.", symbol: .mic)
        } else {
            OSEmptyState("No transcript", note: "The sound of this meeting is deleted, so it cannot be transcribed.", symbol: .soundOff)
        }
    }
}

/// It alone follows the place of the sound, which changes some times in a second. The long transcript does not.
private struct PlayerBar: View {
    @Bindable var page: MeetingPageModel

    var body: some View {
        Rectangle().fill(OSColor.Neutral.border).frame(height: OSSize.hairline)
        OSAudioPlayer(playing: page.plays, loading: page.opens, position: page.position, duration: page.length ?? 0, rate: $page.rate, texts: .init(play: "Play", pause: "Pause", position: "Position", speed: "Speed"), onToggle: { page.toggleSound() }, onSeek: { page.seek(to: $0) })
            .padding(.horizontal, OSSpace.space5)
            .padding(.vertical, OSSpace.space2)
    }
}

/// How the last run of the AI ended, when something is left to do.
private struct RunNotice: View {
    let page: MeetingPageModel, run: MeetingRun

    var body: some View {
        let name = run.enhance ? "Enhance" : "Summarize"
        switch run.state {
        case .failed: notice("\(name) failed. \(run.error ?? "")", .destructive)
        case .partial: notice("\(name) finished, but not all of it worked. \(run.error ?? "")", .warning)
        case .interrupted: notice("\(name) stopped when Openstyle closed.", .neutral)
        case .cancelled: OSNotice("\(name) was cancelled. Nothing was changed.", tone: .neutral)
        case .running, .succeeded: EmptyView()
        }
    }

    private func notice(_ text: String, _ tone: OSTone) -> some View {
        OSNotice(text.trimmingCharacters(in: .whitespaces), tone: tone) {
            if page.notes?.canGoOn == true { OSButton("Continue", size: .xs) { page.goOn() } }
            OSButton("Start again", size: .xs) { run.enhance ? page.enhance() : page.summarize() }
        }
    }
}

/// The summary on the page, without a card, and the older ones below it.
private struct SummaryView: View {
    let page: MeetingPageModel

    var body: some View {
        if let summary = page.notes?.summary {
            if page.meeting.partial { OSNotice("This summary is not complete: the model reached its limit. Summarize again to try it.", tone: .warning) }
            if page.notes?.oldNames == true { OSNotice("You changed names after this summary. Summarize again to use them.", tone: .neutral) }
            OSAnswerText(summary.markdown, cites: []) { _ in }
            if page.advanced { HStack { OSButton("Model calls for this summary", symbol: .inspect, kind: .ghost, size: .xs) { page.inspect(.summary) } } }
        } else {
            OSEmptyState("No summary yet", note: page.hasTranscript ? "Summarize the transcript to get notes, decisions and tasks." : "First the meeting needs a transcript.", symbol: .document)
        }
        if !page.versions.isEmpty {
            OSSection("Older summaries") {
                OSList {
                    ForEach(page.versions, id: \.id) { version in
                        OSDisclosure(version.title, note: version.details, isOpen: Binding { page.version == version.id } set: { page.version = $0 ? version.id : nil }) { OSAnswerText(version.markdown, cites: [], compact: true) { _ in } }
                    }
                }
            }
        }
    }
}

/// The name of one voice, and whether it is the same person as another one. Return saves, and Escape changes nothing.
struct SpeakerEditor: View {
    let page: MeetingPageModel, label: String
    @State private var text: String
    @FocusState private var focused: Bool

    init(page: MeetingPageModel, label: String) {
        (self.page, self.label) = (page, label)
        _text = State(initialValue: page.speakers.first { $0.label == label }?.name ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            OSTextField("Name of \(page.name(label))", text: $text, prompt: "Name", state: page.nameFault.map(OSFieldState.error) ?? .normal)
                .focused($focused)
                .onSubmit { page.save(name: text, for: label) }
            let names = page.suggestions(for: label, text == page.speakers.first { $0.label == label }?.name ? "" : text)
            if !names.isEmpty {
                VStack(alignment: .leading, spacing: OSSpace.space1) {
                    OSEyebrow("Suggestions")
                    OSFlow { ForEach(names, id: \.self) { name in OSButton(name, size: .xs) { page.save(name: name, for: label) } } }
                }
            }
            let others = page.others(than: label)
            if !others.isEmpty {
                OSSelect("The same person as", selection: Binding<String?> { page.speakers.first { $0.label == label }?.mergedInto } set: { page.merge(label, into: $0) }, options: [(nil, "Not the same as another speaker")] + others.map { (value: $0.label, title: "The same as \(page.name($0.label))") })
            }
            HStack(spacing: OSSpace.space2) {
                if page.advanced { OSIconButton("Model calls for this name", symbol: .inspect) { page.inspect(.speaker(label)) } }
                Spacer(minLength: 0)
                OSButton("Cancel", size: .sm) { page.stopEditing() }
                OSButton("Save", kind: .primary, size: .sm) { page.save(name: text, for: label) }
            }
        }
        .takesFocus($focused)
    }
}

/// All speakers of a meeting, and the editor of one.
struct SpeakersForm: View {
    let page: MeetingPageModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            if let label = page.editing {
                Text(page.name(label)).osText(.sectionTitle, OSColor.Neutral.foreground).lineLimit(1).accessibilityAddTraits(.isHeader)
                if let quote = page.speakers.first(where: { $0.label == label })?.quote { Text("“\(quote)”").osText(.body, OSColor.Neutral.mutedForeground).lineLimit(3) }
                SpeakerEditor(page: page, label: label).id(label)
            } else {
                Text("Speakers").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                if page.speakers.isEmpty {
                    OSEmptyState("No other speaker", note: "Openstyle found no voice in the sound of the Mac.", symbol: .people)
                } else {
                    OSModalScroll { OSList { ForEach(page.speakers, id: \.label) { row($0) } } }
                }
                HStack { Spacer(minLength: 0); OSButton("Close") { page.form = nil }.keyboardShortcut(.cancelAction) }
            }
        }
    }

    private func row(_ speaker: MeetingSpeaker) -> some View {
        let same = speaker.mergedInto.map { "The same as \(page.name($0))" }
        let parts = speaker.texts == 1 ? "1 part" : "\(speaker.texts) parts"
        return OSRow(speaker.name ?? "Them \(speaker.label)", note: [same ?? parts, speaker.quote.map { "“\($0)”" }].compactMap { $0 }.joined(separator: " · ")) { EmptyView() } trailing: {
            OSButton("Edit", size: .sm) { page.edit(speaker.label) }.accessibilityLabel("Edit \(speaker.name ?? "Them \(speaker.label)")")
        }
    }
}

struct ContextForm: View {
    let page: MeetingPageModel
    @State private var text: String
    @FocusState private var focused: Bool

    init(page: MeetingPageModel) {
        self.page = page
        _text = State(initialValue: page.meeting.context ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text("Context for the AI").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            Text("Names, words and what the meeting is about. Enhance and Summarize read it the next time.").osText(.body, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true)
            OSTextArea("Context", text: $text, prompt: "For example: weekly call with the client Maré Alta").focused($focused).frame(height: 120)
            HStack(spacing: OSSpace.space2) {
                Spacer(minLength: 0)
                OSButton("Cancel") { page.form = nil }.keyboardShortcut(.cancelAction)
                OSButton("Save", kind: .primary) { page.form = nil; page.set(context: text.trimmingCharacters(in: .whitespacesAndNewlines)) }
            }
        }
        .takesFocus($focused)
    }
}

struct LanguageForm: View {
    let page: MeetingPageModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            Text("Language of this meeting").osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
            Text("For the next transcription.").osText(.body, OSColor.Neutral.mutedForeground)
            OSChoiceList(search: "Search languages", clear: "Clear search", empty: "No language has this name.", options: [(value: String?.none, title: "Find it automatically")] + page.languages.map { (value: $0.code, title: $0.name) }, selected: [page.transcript?.language], wide: true) { page.form = nil; page.set(language: $0) }
            HStack { Spacer(minLength: 0); OSButton("Cancel") { page.form = nil }.keyboardShortcut(.cancelAction) }
        }
    }
}

extension MeetingJob {
    /// For the card: what it does now, and how far it is.
    var line: String {
        if cancelled || waits { return waits && !cancelled ? "Waits until the AI model is free" : words }
        let now: String? = switch step {
        case .preparing: "Preparing"
        case .correcting: "Correcting the transcript"
        case .speakers: "Finding the names of the speakers"
        case .summarizing: "Summarizing"
        case .saving: "Saving"
        case .tags: "Choosing tags"
        case .title: "Writing a title"
        case nil: nil
        }
        return (now ?? words) + (total > 0 ? " · \(done) of \(total)" : "")
    }
}

extension Meeting {
    /// `CANCELLED` of openstyle-core.
    var wasCancelled: Bool { error == "Cancelled by user" }
    /// Both apps write "2 chunks failed" into the row.
    var failedParts: Int? { error.flatMap { $0.hasSuffix(" chunks failed") ? Int($0.prefix { $0.isNumber }) : nil } }
}

extension SummaryVersion {
    private static func day(_ ms: Int64) -> String { Date(timeIntervalSince1970: Double(ms) / 1_000).formatted(.dateTime.day().month(.abbreviated).year().hour().minute()) }
    var title: String { createdAt.map(Self.day) ?? "Older summary" }
    var details: String { [model?.split(separator: "/").last.map(String.init), partial ? "not complete" : nil, "replaced \(Self.day(replacedAt))"].compactMap { $0 }.joined(separator: " · ") }
}
