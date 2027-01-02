import AVFoundation
import Foundation
import Observation
import OpenstyleDesignSystem

/// Makes a text of a sound or video file, as if the person had dictated it. The work goes on when another page shows.
@MainActor @Observable final class ImportModel {
    struct File: Equatable {
        let url: URL, size: Int64?
        /// In seconds. `nil`: nobody knows it, or not yet.
        var length: Double?
        var name: String { url.lastPathComponent }
        /// As in the Electron app.
        var isLong: Bool { (length ?? 0) >= 1_800 || (size ?? 0) >= 300_000_000 }
    }
    enum State: Equatable {
        case empty, chosen(File), works(File), cancelling(File), done(File, text: String, saved: Bool, notes: [String]), silent(File), failed(File, String)
    }

    private(set) var state = State.empty
    /// Why the last file could not be taken.
    private(set) var problem: String?
    /// A dictation is in the history.
    @ObservationIgnored var onSaved: () -> Void = {}
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private var stop: Cancel?
    /// Only a test sets it: the end of the work does not show yet.
    @ObservationIgnored var holds = false

    init(_ core: OpenstyleCore) { self.core = core }

    func close() {
        core = nil
        stop?.cancel()
        (state, problem, stop, onSaved) = (.empty, nil, nil, {})
    }

    var isBusy: Bool { switch state { case .works, .cancelling: true; default: false } }

    func refuse() { if !isBusy { (state, problem) = (.empty, "Openstyle cannot read this kind of file.") } }

    func take(_ url: URL) {
        guard core != nil, !isBusy else { return }
        guard MeetingImport.endings.contains(url.pathExtension.lowercased()) else { return refuse() }
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize
        (state, problem) = (.chosen(File(url: url, size: size.map(Int64.init))), nil)
        Task { [weak self] in
            let length = try? await AVURLAsset(url: url).load(.duration).seconds
            guard let self, case var .chosen(file) = state, file.url == url, let length, length.isFinite, length > 0 else { return }
            file.length = length
            state = .chosen(file)
        }
    }

    func begin() {
        guard let core, let file, !isBusy else { return }
        let cancel = Cancel()
        (stop, state) = (cancel, .works(file))
        Task { [weak self] in
            var next: State
            do {
                let found = try await core.dictateFile(file: file.url.path, cancel: cancel)
                next = found.text.isEmpty ? .silent(file) : .done(file, text: found.text, saved: found.historyId != nil, notes: Self.notes(found))
            } catch CoreError.Cancelled { next = .chosen(file) } catch { next = .failed(file, DictationFlow.words(error)) }
            while self?.holds == true { try? await Task.sleep(for: .milliseconds(20)) }
            guard let self, self.core != nil else { return }
            (stop, state) = (nil, next)
            if case .done(_, _, true, _) = next { onSaved() }
        }
    }

    func cancel() {
        guard case let .works(file) = state else { return }
        state = .cancelling(file)
        stop?.cancel()
    }

    /// Another file.
    func clear() { if !isBusy { (state, problem) = (.empty, nil) } }

    private var file: File? {
        switch state {
        case .empty: nil
        case let .chosen(file), let .works(file), let .cancelling(file), let .silent(file), let .failed(file, _), let .done(file, _, _, _): file
        }
    }

    /// What the cleanup could not do.
    private static func notes(_ found: Dictation) -> [String] {
        found.cleanupFault != nil || found.cleanupModelMissing ? ["The cleanup did not work, so this is the text of the voice model."] : []
    }
}
