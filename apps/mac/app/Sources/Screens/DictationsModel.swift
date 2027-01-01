import Foundation
import Observation

/// The page with all dictations. The table is `transcription_history`.
@MainActor @Observable final class DictationsModel {
    enum Period: CaseIterable {
        case all, today, week, month

        var title: String {
            switch self {
            case .all: "All time"
            case .today: "Today"
            case .week: "Last 7 days"
            case .month: "Last 30 days"
            }
        }
        func start(_ calendar: Calendar = .current, now: Date = .now) -> Date? {
            let today = calendar.startOfDay(for: now)
            return switch self {
            case .all: nil
            case .today: today
            case .week: calendar.date(byAdding: .day, value: -6, to: today)
            case .month: calendar.date(byAdding: .day, value: -29, to: today)
            }
        }
    }
    struct Day: Identifiable { let id: String, entries: [HistoryEntry] }

    static let size = 50
    var search = "" { didSet { if search != oldValue { first() } } }
    var period = Period.all { didSet { if period != oldValue { first() } } }
    private(set) var page = 0
    private(set) var total = 0
    private(set) var days: [Day] = []
    private(set) var recent: [HistoryEntry] = []
    private(set) var fault: String?
    /// The entry that the person wants to delete.
    var toDelete: HistoryEntry?
    /// The entries that show the text of the speech model.
    var original: Set<Int64> = []
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?

    var pages: Int { max(1, (total + Self.size - 1) / Self.size) }
    var filtered: Bool { !search.trimmingCharacters(in: .whitespaces).isEmpty || period != .all }

    init(_ core: OpenstyleCore) { self.core = core; load() }

    /// The app ends: from now on nothing here asks the core.
    func close() { core = nil; toDelete = nil }

    private func first() { page = 0; load() }
    func turn(_ by: Int) { page = min(max(page + by, 0), pages - 1); load() }
    func clear() { (search, period) = ("", .all) }

    func load() {
        guard let core else { return }
        do {
            let since = period.start().map(Self.utc.string)
            let found = try core.history(search: search, since: since, limit: UInt32(Self.size), offset: UInt32(page * Self.size))
            total = Int(found.total)
            // The last entry of the last page is gone.
            if found.items.isEmpty, page > 0 { page = pages - 1; return load() }
            days = Self.group(found.items)
            recent = try core.history(search: "", since: nil, limit: 4, offset: 0).items
            fault = nil
        } catch { fault = DictationFlow.words(error) }
    }

    func delete(_ entry: HistoryEntry) {
        guard let core else { return }
        do { _ = try core.removeHistory(id: entry.id); load() } catch { fault = DictationFlow.words(error) }
    }

    static func group(_ entries: [HistoryEntry], _ calendar: Calendar = .current, now: Date = .now) -> [Day] {
        var days: [(String, [HistoryEntry])] = []
        for entry in entries {
            let name = date(entry).map { day($0, calendar, now) } ?? ""
            if days.last?.0 == name { days[days.count - 1].1.append(entry) } else { days.append((name, [entry])) }
        }
        return days.map(Day.init)
    }

    private static func day(_ date: Date, _ calendar: Calendar, _ now: Date) -> String {
        if calendar.isDate(date, inSameDayAs: now) { return "Today" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(date, inSameDayAs: yesterday) { return "Yesterday" }
        let sameYear = calendar.isDate(date, equalTo: now, toGranularity: .year)
        return date.formatted(sameYear ? .dateTime.weekday(.wide).month().day() : .dateTime.year().month().day())
    }

    /// The database has UTC without a zone.
    private static let utc: DateFormatter = {
        let f = DateFormatter()
        (f.locale, f.timeZone, f.dateFormat) = (Locale(identifier: "en_US_POSIX"), TimeZone(identifier: "UTC"), "yyyy-MM-dd HH:mm:ss")
        return f
    }()
    static func date(_ entry: HistoryEntry) -> Date? { utc.date(from: entry.createdAt) }
    static func time(_ entry: HistoryEntry) -> String { date(entry)?.formatted(date: .omitted, time: .shortened) ?? "" }
    /// For a short list without days: "10:20" today, and "Yesterday, 22:20" before.
    static func moment(_ entry: HistoryEntry) -> String {
        // Not "day": Swift 6.2 would take the new constant for the function.
        let name = date(entry).map { day($0, .current, .now) } ?? ""
        return name == "Today" ? time(entry) : "\(name), \(time(entry))"
    }
    /// "server/ab12/whisper-large" is "whisper-large".
    static func model(_ entry: HistoryEntry) -> String { entry.voiceModel.split(separator: "/").last.map(String.init) ?? entry.voiceModel }
    static func length(_ entry: HistoryEntry) -> String { String(format: "%d:%02d", entry.audioMs / 60_000, entry.audioMs / 1_000 % 60) }
}

extension HistoryEntry: Identifiable {
    var text: String { cleaned ?? raw }
}
