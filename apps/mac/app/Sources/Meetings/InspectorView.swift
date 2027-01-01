import OpenstyleDesignSystem
import SwiftUI

/// The calls of the AI models, in the place of the meeting. Each place has a way back.
struct InspectorView: View {
    let app: AppModel, page: MeetingPageModel, model: InspectorModel

    var body: some View {
        OSPage {
            VStack(alignment: .leading, spacing: OSSpace.space5) {
                VStack(alignment: .leading, spacing: OSSpace.space2) {
                    HStack { OSButton(model.path.count > 1 ? "Back" : "Back to the meeting", symbol: .chevronLeft, kind: .ghost, size: .sm) { if !model.back() { page.closeInspector() } } }
                    Text(title).osText(.documentTitle, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                    Text(page.meeting.name).osText(.body, OSColor.Neutral.mutedForeground).lineLimit(1)
                }
                if let fault = model.fault { OSNotice(fault, tone: .destructive) }
                content
            }
        }
        .id(model.visit)
    }

    private var title: String {
        switch model.place {
        case .runs: "Model calls"
        case .run: model.run?.title ?? "Run"
        case .step, .call: model.step?.title ?? "Model call"
        case let .speaker(label): "Names for \(page.name(label))"
        case .summary: "Calls for the summary"
        }
    }

    @ViewBuilder private var content: some View {
        // One place for the call of a step and for another try of it: else its open parts would close.
        if let call = model.call { CallView(app: app, model: model, page: page, call: call) } else { withoutCall }
    }

    @ViewBuilder private var withoutCall: some View {
        switch model.place {
        case .runs: runs
        case .run: if let run = model.run { self.run(run) } else { nothing }
        case .step: if let step = model.step { withoutCall(step) } else if model.run == nil { nothing }
        case .call: nothing
        case let .speaker(label): speaker(label)
        case .summary:
            if model.calls.isEmpty { nothing } else {
                OSList { ForEach(model.calls, id: \.id) { call in
                    let end = LlmWords.end(call.errorKind)
                    OSRunRow(LlmStep.part(call.step, of: "summarize") ?? "Summary", status: end.text, tone: end.tone, details: call.facts, problem: LlmWords.fault(call.errorKind)) { model.go(.call(call.id)) }
                } }
            }
        }
    }

    private var nothing: some View {
        OSEmptyState("No record", note: "An older version of Openstyle made this, or no model was asked.", symbol: .document)
    }

    // MARK: the runs

    @ViewBuilder private var runs: some View {
        if model.runs.isEmpty {
            OSEmptyState("No calls yet", note: "Enhance, Summarize and a new title ask a model. Their calls show here.", symbol: .sparkles)
        } else {
            if !model.failures.isEmpty {
                OSSection("What failed") { OSList { ForEach(model.failures) { failure in row(failure.step, in: failure.run.id, of: failure.run.title) } } }
            }
            OSSection("Runs") {
                OSList { ForEach(model.runs) { run in
                    let state = LlmWords.state(run.state)
                    OSRunRow(run.title, status: state.text, tone: state.tone, details: run.facts, problem: LlmWords.fault(run.errorKind)) { model.go(.run(run.id)) }
                } }
            }
        }
    }

    @ViewBuilder private func run(_ run: LlmRun) -> some View {
        if let fault = LlmWords.fault(run.errorKind) { OSNotice(fault, tone: .destructive) } else if run.errorKind == LlmWords.cancelled { OSNotice("The run was cancelled.", tone: .neutral) }
        if run.lost > 0 { OSNotice(run.lost == 1 ? "1 call of this run could not be saved." : "\(run.lost) calls of this run could not be saved.", tone: .warning) }
        OSFacts([("State", LlmWords.state(run.state).text), ("Started", run.facts[0]), ("Started by", run.byButton ? "You" : "Openstyle"), ("Calls", "\(run.calls)"), ("Input tokens", LlmWords.number(run.inputTokens)), ("Output tokens", LlmWords.number(run.outputTokens)), ("Reasoning tokens", LlmWords.number(run.reasoningTokens))])
        OSSection("Steps") { OSList { ForEach(run.steps, id: \.key) { row($0, in: run.id) } } }
    }

    private func row(_ step: LlmStep, in run: String, of kind: String? = nil) -> some View {
        let state = LlmWords.state(step.state)
        return OSRunRow(step.title, status: state.text, tone: state.tone, details: [kind, step.whySkipped ?? step.tries].compactMap { $0 }, problem: LlmWords.fault(step.errorKind)) { model.go(.step(run: run, key: step.key)) }
    }

    @ViewBuilder private func withoutCall(_ step: LlmStep) -> some View {
        if let why = step.whySkipped { OSNotice(why, tone: .neutral) } else if let fault = LlmWords.fault(step.errorKind) {
            OSNotice(fault, tone: .destructive)
            if let text = step.error { OSCodeBlock("The fault", text: text) }
        } else if step.errorKind == LlmWords.cancelled { OSNotice("The run was cancelled during this step.", tone: .neutral) } else { OSNotice("This step asked no model, or its call was not saved.", tone: .neutral) }
    }

    // MARK: the names

    @ViewBuilder private func speaker(_ label: String) -> some View {
        if model.calls.allSatisfy(\.links.isEmpty) { nothing } else {
            if model.calls.contains(where: { $0.links.contains(where: \.stale) }) { OSNotice("The speakers got new numbers after this run, so a name can belong to another voice now.", tone: .warning) }
            OSList {
                ForEach(model.calls.flatMap { call in call.links.map { (call, $0) } }, id: \.1.id) { call, link in
                    let verdict = LlmVerdict(link.verdict), name = verdict?.finalName ?? verdict?.proposedName ?? link.text
                    let why = LlmWords.verdict(link.applied == false ? link.reason ?? verdict?.reason : verdict?.evidenceType)
                    let quote = verdict?.quote.flatMap { $0.isEmpty ? nil : "“\($0)”" }, written = verdict?.respelledFrom.map { "The model wrote “\($0)”." }
                    OSRow(name ?? "No name", note: [why, quote, written].compactMap { $0 }.joined(separator: " ")) { EmptyView() } trailing: {
                        OSBadge(link.applied == true ? "Kept" : link.applied == false ? "Not used" : "Unknown", tone: link.applied == true ? .success : .neutral)
                        OSButton("Show call", size: .sm) { model.go(.call(call.id)) }.accessibilityLabel("Show the call for \(name ?? "No name")")
                    }
                }
            }
        }
    }
}

/// One question and its answer.
private struct CallView: View {
    let app: AppModel, model: InspectorModel, page: MeetingPageModel, call: LlmCall
    private enum Part { case overview, changed, refused, question, answer, parsed, parameters, schema }
    @State private var open: Set<Part> = [.overview, .changed, .answer]

    private var changed: [LlmLink] { call.links.filter { $0.target == "segment" && $0.applied == true } }
    private var refused: [LlmLink] { call.links.filter { $0.target == "segment" && $0.applied == false } }
    private func line(_ link: LlmLink) -> TranscriptLine? { page.lines.first { $0.id == link.targetId } }

    var body: some View {
        if let fault = LlmWords.fault(call.errorKind) { OSNotice([fault, call.error].compactMap { $0 }.joined(separator: " "), tone: .destructive) } else if call.errorKind == LlmWords.cancelled { OSNotice("The run was cancelled during this call.", tone: .neutral) }
        if let asked = call.requested, let served = call.served, asked != served { OSNotice("Another model answered: \(served).", tone: .warning) }
        if let missing = model.step?.missing, missing > 0 { OSNotice(missing == 1 ? "1 call of this step was not saved." : "\(missing) calls of this step were not saved.", tone: .warning) }
        if let text = call.text {
            if text.attempts.count > 1 {
                OSSection("Tries") { OSList { ForEach(text.attempts, id: \.id) { attempt in
                    let end = LlmWords.end(attempt.errorKind)
                    OSRunRow("Try \(attempt.attempt)", status: end.text, tone: end.tone, details: [attempt.finish, attempt.latencyMs.map(LlmCall.time)].compactMap { $0 }, problem: LlmWords.fault(attempt.errorKind), selected: attempt.id == call.id) { model.turn(to: attempt.id) }
                } } }
            }
            OSList {
                part(.overview, "Overview") { OSFacts(overview) }
                if !changed.isEmpty { part(.changed, changed.count == 1 ? "It changed 1 text" : "It changed \(changed.count) texts") { lines(changed) { ($0.text ?? "", line($0).map { "Before: \($0.text)" }) } } }
                if !refused.isEmpty { part(.refused, "Not used", refused.count == 1 ? "1 text" : "\(refused.count) texts") { lines(refused) { (line($0)?.text ?? "A line that is not there", LlmWords.verdict($0.reason)) } } }
                part(.question, "Question") {
                    VStack(alignment: .leading, spacing: OSSpace.space3) {
                        ForEach(text.messages.indices, id: \.self) { i in
                            let role = ["system": "System", "user": "User", "assistant": "Assistant"][text.messages[i].role] ?? text.messages[i].role
                            code(role, "Copy the question, \(role)", text.messages[i].content)
                        }
                    }
                }
                part(.answer, "Answer") { if let raw = text.raw { code("As the model wrote it", "Copy the answer", raw) } else { Text("There is no answer.").osText(.body, OSColor.Neutral.mutedForeground) } }
                if let parsed = text.parsed?.prettyJSON { part(.parsed, "What Openstyle read") { code("JSON", "Copy what Openstyle read", parsed) } }
                part(.parameters, "Parameters") {
                    if let all = LlmParameters(text.params) {
                        VStack(alignment: .leading, spacing: OSSpace.space3) {
                            OSFacts(all.sent)
                            if !all.dropped.isEmpty {
                                Text("Not sent").osText(.caption, OSColor.Neutral.mutedForeground)
                                OSFacts(all.dropped)
                            }
                        }
                    } else { Text("They are not saved.").osText(.body, OSColor.Neutral.mutedForeground) }
                }
                if let schema = text.schema?.prettyJSON { part(.schema, "Form of the answer", "\(text.schemaName), version \(text.schemaVersion)") { code("JSON", "Copy the form of the answer", schema) } }
            }
        }
    }

    private func part(_ part: Part, _ title: String, _ note: String? = nil, @ViewBuilder content: () -> some View) -> some View {
        OSDisclosure(title, note: note, isOpen: Binding { open.contains(part) } set: { if $0 { open.insert(part) } else { open.remove(part) } }, content: content)
    }
    private func lines(_ links: [LlmLink], _ words: @escaping (LlmLink) -> (String, String?)) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            ForEach(links, id: \.id) { link in
                VStack(alignment: .leading, spacing: OSSpace.space05) {
                    Text(words(link).0).osText(.body, OSColor.Neutral.foreground)
                    if let note = words(link).1 { Text(note).osText(.caption, OSColor.Neutral.mutedForeground) }
                }
                .textSelection(.enabled)
                .accessibilityElement(children: .combine)
            }
        }
    }
    private func code(_ caption: String, _ label: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: OSSpace.space1) {
            HStack { Text(caption).osText(.caption, OSColor.Neutral.mutedForeground); Spacer(minLength: 0); OSCopyButton(label, done: "Copied") { app.output.copy(text) } }
            OSCodeBlock(caption, text: text)
        }
    }

    private var overview: [(name: String, value: String)] {
        let finish = call.finishRaw.map { raw in call.finish == nil || call.finish == raw ? raw : "\(call.finish!) (\(raw))" } ?? call.finish
        let number = { (n: Int64?) in n.map(LlmWords.number) ?? "–" }
        return [
            ("Provider", call.provider ?? "–"), ("Model", call.requested ?? "–"), ("Model that answered", call.served ?? "–"), ("End", finish ?? "–"),
            ("Input tokens", number(call.inputTokens)), ("Output tokens", number(call.outputTokens)), ("Reasoning tokens", number(call.reasoningTokens)), ("Cached tokens", number(call.cachedTokens)),
            ("Waited", call.queuedMs.map(LlmCall.time) ?? "–"), ("Worked", call.latencyMs.map(LlmCall.time) ?? "–"),
        ]
    }
}

extension LlmCall {
    static func time(_ ms: Int64) -> String { ms < 1_000 ? "\(ms) ms" : (Double(ms) / 1_000).formatted(.number.precision(.fractionLength(1)).locale(LlmWords.english)) + " s" }
    var facts: [String] { [attempt > 1 ? "try \(attempt)" : nil, latencyMs.map(Self.time), outputTokens.map { "\(LlmWords.number($0)) tokens" }].compactMap { $0 } }
}
