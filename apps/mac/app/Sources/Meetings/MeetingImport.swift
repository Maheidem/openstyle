import Foundation
import Observation
import OpenstyleDesignSystem
import SwiftUI

/// Makes a meeting of a sound or video file. The file stays as it is.
@MainActor @Observable final class MeetingImport {
    /// Those of openstyle-meetings.
    static let endings = ["wav", "mp3", "m4a", "aac", "ogg", "mp4", "webm", "mkv", "flac"]
    static let kinds = "MP3, M4A, WAV, MP4 and others, up to 1 GB"

    /// The name of the file that Openstyle reads now.
    private(set) var file: String?
    private(set) var cancelled = false
    private(set) var fault: String?
    /// The question which event of the calendar it is.
    @ObservationIgnored var ask: (EventPicker) -> Void = { _ in }
    @ObservationIgnored var onImported: (String) -> Void = { _ in }
    /// A file is taken. What is open now can be another thing at the end.
    @ObservationIgnored var onStart: () -> Void = {}
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    /// Of this import only, so a cancel works also before the core begins with it.
    @ObservationIgnored private var stop: Cancel?
    @ObservationIgnored private var work: Task<Void, Never>?

    init(_ core: OpenstyleCore) { self.core = core }

    func close() {
        core = nil
        cancel()
        work?.cancel()
        (work, stop, file, cancelled, fault) = (nil, nil, nil, false, nil)
        (ask, onImported, onStart) = ({ _ in }, { _ in }, {})
    }

    /// `folder`: where the meeting goes.
    func take(_ url: URL, in folder: String?) {
        guard core != nil, file == nil else { return }
        fault = nil
        guard Self.endings.contains(url.pathExtension.lowercased()) else { return refuse() }
        // The time of the meeting, when no event says it.
        let day = (try? url.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .now
        begin(url) { [weak self] in
            guard let core = self?.core, await core.calendarIsOpen(), let self, self.core != nil, !cancelled else { await self?.read(url, folder, nil, day); return }
            (file, stop) = (nil, nil)
            ask(EventPicker(core, at: day, title: "Which meeting is this?", note: "\(url.lastPathComponent) · \(day.formatted(.dateTime.day().month(.abbreviated).hour().minute())). The meeting gets the title, the time and the people of the event.", confirm: "Import and link", name: url.deletingPathExtension().lastPathComponent, skip: { [weak self] in self?.start(url, folder, nil, day) }) { [weak self] in self?.start(url, folder, $0, day) })
        }
    }

    func refuse() { if core != nil { fault = "Openstyle cannot import this kind of file. It takes \(Self.endings.joined(separator: ", "))." } }

    private func start(_ url: URL, _ folder: String?, _ event: MeetingEvent?, _ day: Date) {
        guard core != nil, file == nil else { return }
        begin(url) { [weak self] in await self?.read(url, folder, event, day) }
    }

    private func begin(_ url: URL, _ next: @escaping @MainActor () async -> Void) {
        (file, cancelled, stop) = (url.lastPathComponent, false, Cancel())
        onStart()
        work = Task { if !Task.isCancelled { await next() } }
    }

    private func read(_ url: URL, _ folder: String?, _ event: MeetingEvent?, _ day: Date) async {
        guard let core, let stop else { return }
        var id: String?, words: String?
        do {
            let options = MeetingOptions(folder: folder, event: event, startedAt: event == nil ? day.ms : nil)
            id = try await core.importMeeting(file: url.path, options: options, cancel: stop).id
        } catch CoreError.Cancelled {} catch { words = DictationFlow.words(error) }
        guard self.core != nil else { return } // `close` cleaned all
        (file, cancelled, self.stop, fault) = (nil, false, nil, words)
        if let id { onImported(id) }
    }

    func cancel() {
        guard file != nil else { return }
        cancelled = true
        stop?.cancel()
    }
}

/// The events of one day, to choose the one that a meeting belongs to.
@MainActor @Observable final class EventPicker {
    struct Choice: Identifiable {
        let event: MeetingEvent, matches: Bool
        /// Each time of an event that repeats has the same id.
        var id: String { "\(event.id)@\(event.start)" }
    }

    let title, note, confirm: String
    /// Without an event. `nil`: only a cancel.
    let skip: (() -> Void)?
    let choose: (MeetingEvent) -> Void
    private(set) var day: Date
    /// `nil`: the calendar is asked now.
    private(set) var events: [Choice]?
    /// The calendar could not be read. That is not a day without events.
    private(set) var fault: String?
    var chosen: String?
    private let name: String?
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private var asks: Task<Void, Never>?

    /// - name: that of a file. The events with a similar title come first.
    init(_ core: OpenstyleCore, at: Date, title: String, note: String, confirm: String, name: String? = nil, skip: (() -> Void)? = nil, choose: @escaping (MeetingEvent) -> Void) {
        (self.core, self.title, self.note, self.confirm, self.name, self.skip, self.choose) = (core, title, note, confirm, name, skip, choose)
        day = Calendar.current.startOfDay(for: at)
        look()
    }

    func move(_ days: Int) {
        day = Calendar.current.date(byAdding: .day, value: days, to: day) ?? day
        look()
    }

    func close() {
        core = nil
        asks?.cancel()
    }

    var event: MeetingEvent? { events?.first { $0.id == chosen }?.event }

    func look() {
        (events, chosen, fault) = (nil, nil, nil)
        asks?.cancel()
        let end = Calendar.current.date(byAdding: .day, value: 1, to: day) ?? day
        asks = Task { [weak self, day, name] in
            guard !Task.isCancelled, let core = self?.core else { return }
            var all: [MeetingEvent] = [], words: String?
            do { all = try await core.calendarEvents(from: day.ms, to: end.ms) } catch { words = DictationFlow.words(error) }
            guard !Task.isCancelled, let self else { return } // the person went to another day
            fault = words
            let choices = all.map { event in Choice(event: event, matches: name.map { Self.similar(event.title, $0) } ?? false) }
            events = choices.sorted { a, b in a.matches == b.matches ? a.event.start < b.event.start : a.matches }
        }
    }

    /// Equal without signs and capitals, or one is in the other. A very short name would be in each title.
    static func similar(_ title: String, _ file: String) -> Bool {
        func plain(_ text: String) -> String { text.lowercased().split { !$0.isLetter && !$0.isNumber }.joined(separator: " ") }
        // A browser adds "(1)" to a second copy.
        let (a, b) = (plain(title), plain(file.replacing(/\s*\(\d+\)\s*$/, with: "")))
        guard !a.isEmpty, !b.isEmpty else { return false }
        let (short, long) = a.count <= b.count ? (a, b) : (b, a)
        return a == b || short.count >= 3 && long.contains(short)
    }
}

extension OpenstyleCore {
    var usesCalendar: Bool { ((try? setting(key: "calendar_enabled")) ?? nil) == "true" }
    /// The person turned it on, and macOS allows it. It never asks.
    func calendarIsOpen() async -> Bool {
        guard usesCalendar else { return false }
        return await calendarAccess(question: false) == .allowed
    }
}

extension Date {
    var ms: Int64 { Int64((timeIntervalSince1970 * 1_000).rounded()) }
    init(ms: Int64) { self.init(timeIntervalSince1970: Double(ms) / 1_000) }
}

extension MeetingEvent {
    var name: String { title.isEmpty ? "Event without a title" : title }
    var time: String { (Date(ms: start) ..< Date(ms: max(start, end))).formatted(.interval.hour().minute()) }
    var people: String? { guests.isEmpty ? nil : guests.count == 1 ? "1 person" : "\(guests.count) people" }
    /// Only a page of the web: the address comes from the calendar, where others can write. HTTPS in capitals is the same (RFC 3986).
    var link: URL? {
        guard let url, let link = URL(string: url, encodingInvalidCharacters: false), ["https", "http"].contains(link.scheme?.lowercased()), link.host()?.isEmpty == false else { return nil }
        return link
    }
}

/// Which event of the calendar a meeting is. One day at a time.
struct EventForm: View {
    @Bindable var model: EventPicker
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space4) {
            VStack(alignment: .leading, spacing: OSSpace.space1) {
                Text(model.title).osText(.sectionTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                Text(model.note).osText(.body, OSColor.Neutral.mutedForeground).lineLimit(4)
            }
            HStack(spacing: OSSpace.space2) {
                OSIconButton("Previous day", symbol: .chevronLeft) { model.move(-1) }
                Spacer(minLength: 0)
                Text(model.day.formatted(.dateTime.weekday().day().month().year())).osText(.label, OSColor.Neutral.foreground)
                Spacer(minLength: 0)
                OSIconButton("Next day", symbol: .chevronRight) { model.move(1) }
            }
            if let events = model.events {
                if let fault = model.fault {
                    OSNotice(fault, tone: .warning) { OSButton("Try again", size: .xs) { model.look() } }
                } else if events.isEmpty {
                    Text("No events on this day.").osText(.body, OSColor.Neutral.mutedForeground).frame(maxWidth: .infinity)
                } else {
                    OSModalScroll {
                        VStack(alignment: .leading, spacing: OSSpace.space05) {
                            ForEach(events) { choice in
                                OSMeetingRow(choice.event.name, details: [choice.event.time, choice.event.people].compactMap { $0 }, selected: model.chosen == choice.id) { model.chosen = choice.id } badges: {
                                    if choice.matches { OSBadge("Matches the file name") }
                                }
                            }
                        }
                    }
                }
            } else { OSSpinner().frame(maxWidth: .infinity) }
            HStack(spacing: OSSpace.space2) {
                Spacer(minLength: 0)
                OSButton("Cancel", action: close).keyboardShortcut(.cancelAction)
                if let skip = model.skip { OSButton("Without an event") { close(); skip() } }
                OSButton(model.confirm, kind: .primary) { if let event = model.event { close(); model.choose(event) } }.disabled(model.event == nil)
            }
        }
        .onDisappear { model.close() }
    }
}

/// The event of a meeting in the head of its page, or the way to link one.
struct EventButton: View {
    let app: AppModel, page: MeetingPageModel
    @State private var shows = false

    var body: some View {
        if let event = page.meeting.event {
            OSButton([event.time, event.people].compactMap { $0 }.joined(separator: " · "), symbol: .calendar, size: .xs) { shows = true }
                .accessibilityLabel("Calendar event: \(event.name)")
                .help(event.name)
                .osPopover(isPresented: $shows) { details(event).padding(OSSpace.space2).frame(width: 300, alignment: .leading) }
        } else if page.usesCalendar {
            OSButton("Link calendar event", symbol: .calendarAdd, kind: .ghost, size: .xs) { app.meetings.pickEvent(for: page) }
        }
    }

    private func details(_ event: MeetingEvent) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space2) {
            Text(event.name).osText(.label, OSColor.Neutral.foreground).lineLimit(3)
            Text("\(Date(ms: event.start).formatted(.dateTime.weekday().day().month())), \(event.time)").osText(.monoLabel, OSColor.Neutral.mutedForeground)
            if !event.guests.isEmpty {
                let names = event.guests.map { $0.name.isEmpty ? $0.email : $0.name }, most = 8
                Text(names.prefix(most).joined(separator: ", ") + (names.count > most ? " and \(names.count - most) more" : "")).osText(.caption, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true)
            }
            if let link = event.link { OSLink("Open the video call", external: true) { shows = false; app.devices.open(link) } }
            HStack(spacing: OSSpace.space2) {
                if page.usesCalendar { OSButton("Change", size: .xs) { shows = false; app.meetings.pickEvent(for: page) } }
                OSButton("Unlink", kind: .ghost, size: .xs) { shows = false; page.set(event: nil) }
            }
        }
    }
}
