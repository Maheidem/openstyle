import Foundation
import Observation
import OpenstyleDesignSystem

/// What the AI models were asked for one meeting, and what they said. Only in the advanced mode.
@MainActor @Observable final class InspectorModel {
    enum Place: Hashable { case runs, run(String), step(run: String, key: String), call(Int64), speaker(String), summary }

    /// From the first place to the one that shows.
    private(set) var path: [Place]
    /// Another one for each place that the person goes to. Another try of the same question is no new place, so its open parts and its scroll stay.
    private(set) var visit = 0
    private(set) var runs: [LlmRun] = []
    private(set) var run: LlmRun?
    private(set) var calls: [LlmCall] = []
    /// With its question and its answer.
    private(set) var call: LlmCall?
    private(set) var fault: String?
    private let meeting: String
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?

    init(_ core: OpenstyleCore, meeting: String, at place: Place) {
        (self.core, self.meeting, path) = (core, meeting, [place])
        load()
    }

    func close() { core = nil }

    var place: Place { path.last ?? .runs }
    func go(_ place: Place) { path.append(place); visit += 1; load() }
    /// Another try of the same question takes the place of this one.
    func turn(to call: Int64) { path[path.count - 1] = .call(call); load() }
    /// False at the first place.
    func back() -> Bool {
        guard path.count > 1 else { return false }
        path.removeLast()
        visit += 1
        load()
        return true
    }

    func load() {
        guard let core else { return }
        do {
            var (runs, run, calls, call): ([LlmRun], LlmRun?, [LlmCall], LlmCall?) = ([], nil, [], nil)
            func whole(_ id: Int64) throws -> LlmCall? { try core.llmCalls(meeting: meeting, which: .one(id: id), whole: true, most: 1).first }
            switch place {
            case .runs: runs = try core.llmRuns(meeting: meeting, most: 50)
            case let .run(id): run = try core.llmRun(meeting: meeting, run: id)
            case let .step(id, key):
                run = try core.llmRun(meeting: meeting, run: id)
                calls = try core.llmCalls(meeting: meeting, which: .step(run: id, key: key), whole: false, most: 100)
                call = try Self.important(calls).flatMap { try whole($0.id) }
            case let .call(id):
                call = try whole(id)
                run = try call.flatMap { try core.llmRun(meeting: meeting, run: $0.run) }
            case let .speaker(label): calls = try core.llmCalls(meeting: meeting, which: .speaker(label: label), whole: false, most: 50)
            case .summary: calls = try core.llmCalls(meeting: meeting, which: .summary, whole: false, most: 50)
            }
            (self.runs, self.run, self.calls, self.call, fault) = (runs, run, calls, call, nil)
        } catch { fault = DictationFlow.words(error) }
    }

    /// The last try of a step. When the step was split and a part of it failed, the last try of that part.
    static func important(_ calls: [LlmCall]) -> LlmCall? {
        var parts: [String] = [], last: [String: LlmCall] = [:]
        for call in calls {
            if last[call.step] == nil { parts.append(call.step) }
            last[call.step] = call
        }
        return parts.compactMap { last[$0] }.first { $0.errorKind != nil } ?? calls.last
    }

    struct Failure: Identifiable {
        let run: LlmRun, step: LlmStep
        var id: String { run.id + step.key }
    }
    /// What went wrong in the newest run of each kind.
    var failures: [Failure] {
        var seen = Set<String>()
        return runs.filter { seen.insert($0.kind).inserted }.flatMap { run in run.steps.filter { ["failed", "partial", "interrupted"].contains($0.state) }.map { Failure(run: run, step: $0) } }
    }
    /// The step of the call that shows.
    var step: LlmStep? {
        let key = if case let .step(_, key) = place { key } else { call.map { String($0.step.split(separator: "/").first ?? "") } ?? "" }
        return run?.steps.first { $0.key == key }
    }
}

extension LlmRun: Identifiable {
    var title: String { ["enhance": "Enhance", "summarize": "Summarize", "title": "Title"][kind] ?? "Other run" }
    var facts: [String] {
        let time = Date(ms: startedAt).formatted(.dateTime.day().month(.abbreviated).hour().minute())
        let took = finishedAt.map { Duration.milliseconds(max(0, $0 - startedAt)).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .narrow)) }
        return [time, calls == 1 ? "1 call" : "\(calls) calls", took].compactMap { $0 }
    }
}

extension LlmStep {
    var title: String {
        let what = ["correctChunk": "Correct the transcript", "identifySpeakers": "Find the names of the speakers", "summarize": "Summarize", "suggestTags": "Choose tags", "suggestTitle": "Write a title", "save": "Save", "prepare": "Prepare"][node] ?? node
        return ([what] + [Self.part(key, of: node)].compactMap { $0 }).joined(separator: ": ")
    }
    /// "part 4" for `chunk:3`, and the name of a part of the summary. `nil`: the step has only one.
    static func part(_ key: String, of node: String) -> String? {
        let name = key.split(separator: "/").first.map(String.init) ?? key
        let words = name.split(separator: ":")
        if words.count == 2, ["chunk", "map"].contains(words[0]), let number = Int(words[1]) { return "part \(number + 1)" }
        if name.hasPrefix("reduce:") { return "put together" }
        return node == "summarize" && name != "single" && name != "summary" ? name.replacing(/([a-z])([A-Z])/) { "\($0.1) \($0.2.lowercased())" } : nil
    }
    var tries: String { attempts == 1 ? "1 try" : "\(attempts) tries" }
    /// Calls that ran, but could not be saved.
    var missing: Int64 { max(0, attempts - calls) }
    /// Not a fault.
    var whySkipped: String? {
        guard state == "skipped" else { return nil }
        return switch skipped {
        case "no_labels": "There was no speaker to name."
        case "all_confirmed": "Each speaker has a name already."
        case "stopped": "The run stopped before this step."
        case "cancelled": "The run was cancelled before this step."
        case "speakers_skipped": "The speakers were not looked at, so there was nothing to check."
        case "speakers_failed": "The speakers failed, so there was nothing to check."
        case "not_saved": "The run saved nothing, so this step did not run."
        case "meeting_gone": "The meeting was deleted during the run."
        case "empty_transcript": "The transcript has no text for this step."
        case "auto_title_off": "Write titles is off in Settings."
        case "title_kept": "The meeting has a title already."
        case "no_summary": "The meeting has no summary to read."
        default: "This step was not needed."
        }
    }
}

/// The words of the database for a person.
enum LlmWords {
    /// As the texts of the app: "1,234" and "2.5 s", on each Mac.
    static let english = Locale(identifier: "en")
    static func number(_ n: Int64) -> String { n.formatted(.number.locale(english)) }

    static func state(_ state: String) -> (text: String, tone: OSTone) {
        switch state {
        case "pending": ("Waits", .neutral)
        case "running": ("Runs", .neutral)
        case "succeeded": ("Done", .success)
        case "partial": ("Partly failed", .warning)
        case "failed": ("Failed", .destructive)
        case "skipped": ("Left out", .neutral)
        case "cancelled": ("Cancelled", .neutral)
        case "interrupted": ("Interrupted", .warning)
        default: ("Unknown", .neutral)
        }
    }

    /// How a call ended. The person cancelled it: that is no fault.
    static func end(_ kind: String?) -> (text: String, tone: OSTone) { kind == nil ? ("Done", .success) : kind == cancelled ? state(cancelled) : ("Failed", .destructive) }
    static let cancelled = "cancelled"

    static func fault(_ kind: String?) -> String? {
        switch kind {
        case nil, "skipped", cancelled: nil
        case "length": "The model reached its limit for the answer."
        case "content_filter": "The provider blocked the answer."
        case "unexpected_tool_calls": "The model tried to call a tool."
        case "abnormal_stop": "The model stopped, and nobody knows why."
        case "reasoning_leak": "The model wrote its thoughts in the place of an answer."
        case "schema": "The answer did not have the form that Openstyle asked for."
        case "provider_timeout": "The model did not answer in time."
        case "provider_rate_limited": "The provider got too many requests."
        case "provider_unavailable": "The model could not be reached."
        case "provider_auth": "The provider refused the key."
        case "provider_invalid_request": "The provider refused the request."
        case "model_mismatch": "The server answered with another model."
        case "model_unavailable": "Openstyle cannot use this model. Look at it in Models."
        case "model_missing": "The model is not on this Mac. Download it in Models."
        case "engine_not_ready": "The AI engine of this Mac was not ready."
        case "deadline_exceeded": "The run took longer than its limit."
        case "budget_exceeded": "The meeting is too long for one run."
        case "empty_input": "The meeting has no text."
        case "save_failed": "Openstyle could not save the result."
        case "internal": "Openstyle stopped the run because of a fault of its own."
        case "interrupted_before_checkpoint": "Openstyle closed before the run saved anything."
        case "graph_changed": "Openstyle was updated while the run was stopped."
        case "transcript_changed": "The transcript changed while the run was stopped."
        case "folder_changed": "The folder of the meeting changed while the run was stopped."
        default: "The cause is not known."
        }
    }

    /// Why an answer counts or not.
    static func verdict(_ code: String?) -> String {
        switch code {
        case "self_introduction": "The speaker said their own name."
        case "addressed_as": "Another speaker called this speaker by that name."
        case "role_detail": "A line of the transcript supports this role."
        case "unknown_label": "There is no speaker with this number."
        case "unknown_segment": "The model did not see the line that it quotes."
        case "no_quote": "The model gave no quote."
        case "quote_too_long": "The quote is too long."
        case "quote_not_in_segment": "The quote is not in that line."
        case "empty_name": "There is no name."
        case "label_echo": "It only repeats the number of the speaker."
        case "name_not_in_quote": "The name is not in the quote."
        case "not_self_introduction": "The speaker said the name, but not as their own."
        case "other_speaker_intro": "Another speaker said this name as their own."
        case "conflict_lost": "Another name has better evidence."
        case "duplicate_same_name": "Another answer has the same name."
        case "unknown_id": "The line is not in this part."
        case "duplicate_id": "The model gave this line two times."
        case "empty_text": "The new text is empty."
        case "unchanged": "The text is the same."
        case "format_only": "Only the format is different."
        case "deletes_words": "The new text takes words away."
        case "too_different": "The new text is too different."
        case "meaning_flip": "The new text says something else."
        case "inflection_only": "Only the form of a word is different."
        case "lowercases_name": "The new text takes the capital letters of a name away."
        default: "No reason is saved."
        }
    }
}

/// The parts of a verdict that the page shows.
struct LlmVerdict: Decodable {
    let proposedName, finalName, quote, reason, evidenceType, respelledFrom: String?
    let winnerCallId: Int64?

    init?(_ json: String?) {
        guard let json, let found = try? JSONDecoder().decode(Self.self, from: Data(json.utf8)) else { return nil }
        self = found
    }
}

/// JSON as names and values, for example `chat_template_kwargs.enable_thinking`.
struct LlmParameters {
    private(set) var sent: [(name: String, value: String)] = [], dropped: [(name: String, value: String)] = []

    init?(_ json: String?) {
        guard let all = json.flatMap({ try? JSONSerialization.jsonObject(with: Data($0.utf8)) }) as? [String: Any] else { return nil }
        for part in ["topLevel", "extraBody"] { sent += Self.flat(all[part] as? [String: Any] ?? [:], "") }
        for one in all["dropped"] as? [[String: Any]] ?? [] {
            dropped.append((one["name"] as? String ?? "", [one["value"].map(Self.text), Self.why(one["reason"] as? String)].compactMap { $0 }.joined(separator: " · ")))
        }
    }

    private static func why(_ reason: String?) -> String {
        switch reason {
        case "sdk_unsupported": "This provider does not take it"
        case "no_reasoning_control": "This model has no switch for it"
        case "denylist": "Openstyle sets it itself"
        case "not_in_safe_subset": "It is not known for this provider"
        default: "No reason is saved"
        }
    }

    private static func flat(_ all: [String: Any], _ before: String) -> [(name: String, value: String)] {
        all.sorted { $0.key < $1.key }.flatMap { key, value in
            if let inside = value as? [String: Any], !inside.isEmpty { return flat(inside, before + key + ".") }
            return [(before + key, text(value))]
        }
    }
    private static func text(_ value: Any) -> String {
        if let text = value as? String { return text }
        // JSONSerialization writes 0.2 as 0.20000000000000001.
        if let number = value as? NSNumber { return CFGetTypeID(number) == CFBooleanGetTypeID() ? String(number.boolValue) : number.stringValue }
        return (try? JSONSerialization.data(withJSONObject: value, options: [.fragmentsAllowed, .sortedKeys])).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
}

extension String {
    /// With a line for each field. A text that is no JSON stays as it is.
    var prettyJSON: String {
        guard let value = try? JSONSerialization.jsonObject(with: Data(utf8), options: .fragmentsAllowed), let data = try? JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted, .fragmentsAllowed, .withoutEscapingSlashes]) else { return self }
        return String(decoding: data, as: UTF8.self)
    }
}
