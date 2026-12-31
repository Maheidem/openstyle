import AppKit

/// Puts a text into the app in front through the clipboard, and gives the old clipboard back: each type that has data. A promised file has none.
@MainActor final class TextOutput {
    private let board: NSPasteboard, press: () async throws -> Void, wait: Duration
    private var restore: Task<Void, Never>?

    /// `wait`: the other app reads the clipboard some time after the keys.
    init(_ board: NSPasteboard, wait: Duration = .milliseconds(300), press: @escaping () async throws -> Void) {
        (self.board, self.wait, self.press) = (board, wait, press)
    }

    func copy(_ text: String) {
        board.clearContents()
        board.setString(text, forType: .string)
    }

    /// Returns after the keys. A cancel before the keys leaves the clipboard and the other app as they are. When they fail, the clipboard keeps the text: it is the only copy that the person can use.
    func paste(_ text: String) async throws {
        await restore?.value
        try Task.checkCancellation() // from here to the keys, nothing can come between
        let old = (board.pasteboardItems ?? []).map { item in
            let copy = NSPasteboardItem()
            for type in item.types { item.data(forType: type).map { _ = copy.setData($0, forType: type) } }
            return copy
        }
        copy(text + " ") // the next dictation must not run into this one
        let change = board.changeCount
        try await press()
        restore = Task {
            try? await Task.sleep(for: wait)
            // Something new is on the clipboard: it stays.
            guard board.changeCount == change else { return }
            board.clearContents()
            if !old.isEmpty { board.writeObjects(old) }
        }
    }

    /// Before the app ends.
    func settle() async { await restore?.value }
}
