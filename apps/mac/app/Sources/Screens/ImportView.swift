import OpenstyleDesignSystem
import SwiftUI

/// One sound or video file to text.
struct ImportView: View {
    let app: AppModel, model: ImportModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Import", subtitle: "Turn a sound or video file into text. The file stays as it is.")
            switch model.state {
            case .empty: empty
            case let .chosen(file): chosen(file)
            case let .works(file): OSJobCard("Transcribing \(file.name)", cancel: "Cancel") { model.cancel() }
            case let .cancelling(file): OSJobCard("Cancelling \(file.name)", cancel: "Cancel", canCancel: false) {}
            case let .done(file, text, saved, notes): done(file, text, saved, notes)
            case let .silent(file):
                about(file)
                OSNotice("No speech found in this file.", tone: .neutral) { OSButton("Import another file", size: .xs) { model.clear() } }
            case let .failed(file, why):
                about(file)
                OSNotice(why, tone: .destructive) { OSButton("Try again", size: .xs) { model.begin() } }
                HStack { OSButton("Choose another", size: .sm) { choose() } }
            }
        }
    }

    @ViewBuilder private var empty: some View {
        if app.hasVoiceModel {
            OSDropZone("Drop a file here", note: MeetingImport.kinds, extensions: MeetingImport.endings, problem: model.problem, onDrop: { $0.first.map(model.take) }, onRefuse: { model.refuse() }) {
                OSButton("Choose a file…", kind: .primary) { choose() }
            }
        } else { noModel }
        HStack(spacing: OSSpace.space3) {
            Text("For a meeting with speakers and a summary, import it in Meetings.").osText(.caption, OSColor.Neutral.mutedForeground)
            OSButton("Open Meetings", size: .xs) { app.page = .meetings }
        }
    }

    private var noModel: some View {
        OSNotice("No voice model is chosen, so Openstyle cannot read a file.", tone: .warning) { OSButton("Choose a model", size: .sm) { app.page = .models } }
    }

    private func about(_ file: ImportModel.File) -> some View {
        OSList { OSRow(file.name, note: facts(file), symbol: .importFile) }
    }

    private func facts(_ file: ImportModel.File) -> String? {
        let length = file.length.map { Duration.seconds($0).formatted(.time(pattern: $0 >= 3_600 ? .hourMinuteSecond : .minuteSecond)) }
        let all = [length, file.size.map { $0.formatted(.byteCount(style: .file)) }].compactMap { $0 }
        return all.isEmpty ? nil : all.joined(separator: " · ")
    }

    @ViewBuilder private func chosen(_ file: ImportModel.File) -> some View {
        about(file)
        if app.hasVoiceModel {
            VStack(alignment: .leading, spacing: OSSpace.space1) {
                ForEach(app.soundGoesTo, id: \.self) { Text($0).osText(.caption, OSColor.Neutral.mutedForeground).fixedSize(horizontal: false, vertical: true) }
                if file.isLong { Text("This can take some minutes.").osText(.caption, OSColor.Neutral.mutedForeground) }
            }
        } else { noModel }
        HStack(spacing: OSSpace.space2) {
            OSButton("Transcribe", kind: .primary) { model.begin() }.disabled(!app.hasVoiceModel)
            OSButton("Choose another") { choose() }
        }
    }

    @ViewBuilder private func done(_ file: ImportModel.File, _ text: String, _ saved: Bool, _ notes: [String]) -> some View {
        about(file)
        ForEach(notes, id: \.self) { OSNotice($0, tone: .warning) }
        VStack(alignment: .leading, spacing: OSSpace.space3) {
            HStack {
                Text("Text").osText(.label, OSColor.Neutral.foreground).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                OSCopyButton("Copy text", done: "Copied") { app.output.copy(text) }
            }
            Text(text).osText(.body, OSColor.Neutral.foreground).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }
        .osCard()
        Text(saved ? "It is also in Dictations." : "This text is not saved. Copy it before you leave.").osText(.caption, OSColor.Neutral.mutedForeground)
        HStack { OSButton("Import another file") { model.clear() } }
    }

    private func choose() {
        Task { if let file = await app.devices.chooseFile("Choose a sound or video file.", MeetingImport.endings) { model.take(file) } }
    }
}

extension AppModel {
    /// Where the sound of a file goes, and then its text, in words.
    var soundGoesTo: [String] {
        guard let voice = models.chosen[.voice] else { return [] }
        let to = models.place(of: voice)
        var all = [to.map { "\(voice.name) hears it. The sound goes to \($0)." } ?? "\(voice.name) hears it on this Mac."]
        if tone.on, let llm = models.chosen[.llm], let to = models.place(of: llm) { all.append("\(llm.name) cleans the text. The text goes to \(to).") }
        return all
    }
}

extension ModelsModel {
    /// Who gets what this model reads. `nil`: it stays on this Mac.
    func place(of choice: ModelChoice) -> String? {
        if choice.provider.hasPrefix("local-") { return nil }
        if choice.provider == "server" { return "your server" + (servers.first { choice.id.hasPrefix("server/\($0.id)/") }.map { " \(Self.host($0.address))" } ?? "") }
        return name(choice.provider)
    }
}
