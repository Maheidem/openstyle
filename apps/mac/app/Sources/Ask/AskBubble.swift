import OpenstyleDesignSystem
import SwiftUI

/// A hotkey of a dictation can go down on the way to the one of Ask: Control and Option before K. Then the dictation waits this long for the last key.
@MainActor final class HotkeyGuard {
    static let wait = Duration.milliseconds(150)
    private var waiting: (start: () -> Void, timer: Task<Void, Never>)?

    func hold(_ start: @escaping () -> Void) {
        release()
        waiting = (start, Task { [weak self] in if (try? await Task.sleep(for: Self.wait)) != nil, !Task.isCancelled { self?.release() } })
    }

    /// It starts now: the time is over, the key is up again, or the last key cannot come any more.
    func release() {
        let start = waiting?.start
        cancel()
        start?()
    }

    /// It never starts. True: there was one.
    @discardableResult func cancel() -> Bool {
        defer { waiting?.timer.cancel(); waiting = nil }
        return waiting != nil
    }
}

/// The small window for one question, over each app. The other app stays in front, and has the keyboard again when this one closes.
@MainActor final class AskBubble {
    private(set) var panel: OSAskBubble!
    private let app: AppModel

    init(_ app: AppModel) {
        self.app = app
        panel = OSAskBubble(onVisible: { [weak app] in if !$0 { app?.bubbleClosed() } }) { AskBubbleView(app: app, model: app.quick) { app.closeBubble() } }
        app.toggleBubble = { [weak self] in self?.toggle() }
        app.closeBubble = { [weak self] in self?.panel.close() }
    }

    private func toggle() {
        if !panel.isOpen { app.beginQuick() }
        panel.toggle()
    }
}

struct AskBubbleView: View {
    let app: AppModel
    @Bindable var model: AskModel
    let close: () -> Void

    var body: some View {
        OSAskBubbleContent(scope: model.scope == .all ? "In all meetings" : "In \(model.scopeName)", close: "Close", onClose: close) {
            OSComposer(text: $model.text, limit: AskModel.limit, busy: model.isBusy, texts: .init(label: "Your question", prompt: "Ask about \(model.scopeName)", send: "Ask", stop: "Stop"), onSend: { model.send($0) }, onStop: { model.stop() })
        } answer: {
            if let question = model.messages.last(where: \.isUser) {
                OSQuestion(question.text)
                if model.isBusy { LiveAnswer(model: model, compact: true, onSource: show) } else if let answer = model.messages.last, !answer.isUser { AnswerView(model: model, message: answer, isLast: true, compact: true, onSource: show) } else { NoAnswer(model: model) }
            }
            if model.messages.isEmpty, model.size == 0 { OSNotice("Ask answers from your meetings. Record or import one first.", tone: .neutral) }
            if let fault = model.fault ?? model.readFault.map({ .init(words: $0, place: .list) }), !model.hasCard(fault) { AskFault(fault: fault) { app.open(.models) } }
        } footer: {
            if let wider = model.wider { OSButton("Ask in \(model.name(of: wider))", kind: .ghost, size: .sm) { model.widen() }.disabled(model.isBusy) }
            Spacer(minLength: 0)
            OSButton("Open in Ask", symbol: .ask, kind: .ghost, size: .sm) { app.openInAsk() }
        }
    }

    private func show(_ source: AskSource) {
        guard source.isThere else { return }
        app.open(.meetings)
        app.show(source)
    }
}
