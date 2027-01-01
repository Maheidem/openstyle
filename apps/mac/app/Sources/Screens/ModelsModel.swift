import Foundation
import Observation
import OpenstyleDesignSystem

/// The models of this Mac, of the clouds and of the servers of the person, with their keys and downloads.
@MainActor @Observable final class ModelsModel {
    struct Line: Identifiable {
        let choice: ModelChoice, details: [String], state: ModelState, runsHere: Bool, notice: String?
        var id: String { choice.provider + " " + choice.id }
    }
    struct Group: Identifiable { let title: String, lines: [Line]; var id: String { title } }
    struct Server: Identifiable { let id: String, address: String, hasKey: Bool, check: ServerCheck?, fault: String? }
    struct Provider: Identifiable { let id: String, name: String, hint: String? }
    /// A form that is open.
    enum Form: Equatable { case key(provider: String), server }
    enum Removal: Equatable { case key(provider: String), server(id: String, address: String) }

    private(set) var chosen: [ModelKind: ModelChoice] = [:]
    private(set) var entries: [ModelEntry] = []
    private(set) var servers: [Server] = []
    /// The one of the search in the meetings.
    private(set) var finder: SearchModel?
    /// It loads for the first time.
    private(set) var startsFinder = false
    /// The person wants it, and its download is on its way.
    @ObservationIgnored private var wantsFinder = false
    @ObservationIgnored private var starts: Task<Void, Never>?
    private(set) var providers: [Provider] = []
    /// Minutes. `forever`: until the app ends.
    private(set) var keeps: [ModelKind: Double] = [:]
    static let forever = 11.0
    private(set) var fault: String?
    /// The Keychain does not answer.
    var keyFault: String? { cloudFault ?? servers.lazy.compactMap(\.fault).first }
    private var cloudFault: String?
    @ObservationIgnored private var lastTry = Date.distantPast
    /// In seconds. A test sets it.
    @ObservationIgnored var rest = 2.0
    /// The list of one kind is open.
    var picks: ModelKind? { didSet { search = "" } }
    var search = ""
    var form: Form? { didSet { if form != oldValue { (secret, address, formFault, checking) = ("", "", nil, false); check?.cancel() } } }
    // A field writes its own text back when it appears. That is no change.
    var secret = "" { didSet { if secret != oldValue { formFault = nil } } }
    var address = "" { didSet { if address != oldValue { formFault = nil } } }
    private(set) var formFault: String?
    private(set) var checking = false
    var toRemove: Removal?
    /// The part about memory is open.
    var showsMemory = false
    @ObservationIgnored var changed: () -> Void = {}
    @ObservationIgnored private var watch: Task<Void, Never>?
    @ObservationIgnored private(set) var check: Task<Void, Never>?
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?

    init(_ core: OpenstyleCore) { self.core = core; load() }

    /// The app ends.
    func close() {
        core = nil
        changed = {}
        watch?.cancel()
        check?.cancel()
        starts?.cancel()
        (watch, checking, startsFinder, wantsFinder) = (nil, false, false, false)
        // No form stays open over a window without its core.
        (picks, form, toRemove) = (nil, nil, nil)
    }

    /// True when it asks the servers, because a key can be read again.
    @discardableResult func load() -> Bool {
        guard let core else { return false }
        entries = (try? core.models()) ?? []
        finder = core.searchModels().first
        chosen = [:]
        for kind in [ModelKind.voice, .llm] { chosen[kind] = (try? core.defaultModel(kind: kind)) ?? nil }
        let old = Dictionary(uniqueKeysWithValues: servers.map { ($0.id, $0) })
        servers = ((try? core.servers()) ?? []).map { Server(id: $0.id, address: $0.address, hasKey: $0.hasKey, check: $0.keyFault == nil ? old[$0.id]?.check : nil, fault: $0.keyFault) }
        let answersAgain = servers.contains { $0.fault == nil && old[$0.id]?.fault != nil }
        if answersAgain { Task { await askServers() } }
        var keys: [String: String] = [:]
        do {
            keys = Dictionary(uniqueKeysWithValues: try core.apiKeys().map { ($0.provider, $0.hint) })
            cloudFault = nil
        } catch { cloudFault = DictationFlow.words(error) }
        providers = entries.filter { !$0.local }.reduce(into: []) { all, entry in
            let id = entry.choice.provider
            if !all.contains(where: { $0.id == id }) { all.append(Provider(id: id, name: entry.providerName, hint: keys[id])) }
        }
        for (kind, key, usual) in [(ModelKind.voice, "mlx_asr_keep_alive_minutes", 10.0), (.llm, "mlx_llm_keep_alive_minutes", 5)] {
            let minutes = ((try? core.setting(key: key)) ?? nil).flatMap(Double.init) ?? usual
            keeps[kind] = minutes < 0 ? Self.forever : min(minutes.rounded(), 10)
        }
        lastTry = Date() // the dialog of macOS is closed now
        if wantsFinder, finder?.state == .ready { useFinder() }
        follow()
        return answersAgain
    }

    /// Looks at the downloads as long as there is one.
    private func follow() {
        guard watch == nil, (entries.map(\.state) + [finder?.state].compactMap { $0 }).contains(where: { if case .downloading = $0 { true } else { false } }) else { return }
        watch = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(400))
            guard let self, !Task.isCancelled else { return }
            watch = nil
            load()
        }
    }

    /// After an error of the Keychain only, and without a timer: each try can open the dialog of macOS. The end of that dialog also brings the app to the front, so a try directly after the last one does not count.
    /// True when it also asks the servers.
    @discardableResult func askKeychainAgain() -> Bool { keyFault != nil && -lastTry.timeIntervalSinceNow >= rest && load() }

    /// The page is there.
    func open() async { if !askKeychainAgain() { await askServers() } }

    /// Asks each server for its models, but not one whose key cannot be read: `load` finds out when it can.
    func askServers() async {
        for server in servers where server.fault == nil {
            guard let core else { return }
            var answer: ServerCheck?, fault: String?
            do { answer = try await core.serverModels(id: server.id) } catch { fault = DictationFlow.words(error) }
            guard self.core != nil, let i = servers.firstIndex(where: { $0.id == server.id }) else { continue }
            servers[i] = Server(id: server.id, address: server.address, hasKey: servers[i].hasKey, check: answer, fault: fault)
        }
    }

    private func change(_ work: (OpenstyleCore) throws -> Void) {
        guard let core else { return }
        do { try work(core); fault = nil } catch { fault = DictationFlow.words(error) }
        load()
        changed()
    }

    // MARK: the lists

    func groups(_ kind: ModelKind) -> [Group] {
        let words = search.lowercased().split(separator: " ")
        func fits(_ line: Line) -> Bool {
            let text = ([line.choice.name, line.choice.id] + line.details).joined(separator: " ").lowercased()
            return words.allSatisfy { text.contains($0) }
        }
        let ofKind = entries.filter { $0.kind == kind }
        // Two engines can have a model of the same name.
        let own = ofKind.map { entry in Self.line(entry, twin: ofKind.contains { $0.local && $0.choice.name == entry.choice.name && $0.choice != entry.choice }) }
        let local = own.filter { line in entries.contains { $0.local && $0.choice == line.choice } }
        var all = [Group(title: "On this Mac", lines: local)]
        for server in servers {
            let wanted: Set<ServerModelKind> = kind == .voice ? [.speech, .unknown] : [.llm, .unknown]
            let models = server.check?.models.filter { wanted.contains($0.kind) } ?? []
            all.append(Group(title: Self.host(server.address), lines: models.map { model in
                Line(choice: ModelChoice(provider: "server", id: "server/\(server.id)/\(model.id)", name: model.id), details: ["Your server"] + (model.kind == .unknown ? ["Kind not known"] : []), state: .ready, runsHere: true, notice: nil)
            }))
        }
        for provider in providers { all.append(Group(title: provider.name, lines: own.filter { $0.choice.provider == provider.id })) }
        return all.map { Group(title: $0.title, lines: $0.lines.filter(fits)) }.filter { !$0.lines.isEmpty }
    }

    private static func line(_ entry: ModelEntry, twin: Bool) -> Line {
        var details = entry.local ? (twin ? [entry.choice.provider == "local-coreml" ? "CoreML" : "MLX"] : []) : [entry.providerName]
        if let size = entry.sizeBytes { details.append(Int64(size).formatted(.byteCount(style: .file).locale(Locale(identifier: "en")))) }
        if let ram = entry.ram { details.append("\(ram) memory") }
        if let speed = entry.speed { details.append(speed.capitalizedSentence) }
        if entry.recommended { details.append("Recommended") }
        return Line(choice: entry.choice, details: details, state: entry.state, runsHere: entry.runsHere, notice: entry.notice)
    }

    static func host(_ address: String) -> String {
        guard let url = URL(string: address), let host = url.host() else { return address }
        return url.port.map { "\(host):\($0)" } ?? host
    }

    func isChosen(_ line: Line, _ kind: ModelKind) -> Bool { chosen[kind].map { $0.provider == line.choice.provider && $0.id == line.choice.id } ?? false }

    /// Why the chosen model cannot answer now.
    func problem(_ kind: ModelKind) -> String? {
        guard let choice = chosen[kind] else { return nil }
        if choice.provider == "server" { return servers.contains { choice.id.hasPrefix("server/\($0.id)/") } ? nil : "Its server is not in the list any more." }
        guard let entry = entries.first(where: { $0.choice.provider == choice.provider && $0.choice.id == choice.id }) else { return nil }
        if !entry.runsHere { return "This build cannot run it." }
        switch entry.state {
        case .needsKey: return "It needs an API key."
        case .notDownloaded, .failed: return "It is not on this Mac."
        case .downloading: return "It is still on its way."
        case .ready: return nil
        }
    }

    // MARK: what the person does

    func use(_ line: Line, _ kind: ModelKind) {
        change { try $0.setDefaultModel(kind: kind, model: line.choice) }
        if fault == nil { picks = nil }
    }
    func download(_ line: Line) { change { try $0.downloadModel(provider: line.choice.provider, id: line.choice.id) } }
    /// Ends the download, or closes its error.
    func cancel(_ line: Line) { change { _ = $0.cancelDownload(provider: line.choice.provider, id: line.choice.id) } }

    /// One click: after the download it is used at once.
    func downloadFinder() {
        guard let finder else { return }
        wantsFinder = true
        change { try $0.downloadModel(provider: "local-mlx-embed", id: finder.id) }
    }
    func cancelFinder() {
        guard let finder else { return }
        wantsFinder = false
        change { _ = $0.cancelDownload(provider: "local-mlx-embed", id: finder.id) }
    }
    func useFinder() { setFinder(finder?.id) }
    func stopFinder() { setFinder(nil) }
    private func setFinder(_ id: String?) {
        guard core != nil, !startsFinder else { return }
        (startsFinder, wantsFinder) = (true, false)
        starts = Task { [weak self] in
            // The app can end before this starts.
            guard !Task.isCancelled, let core = self?.core else { return }
            var words: String?
            do { try await core.useSearchModel(id: id) } catch { words = DictationFlow.words(error) }
            guard !Task.isCancelled, let self, self.core != nil else { return }
            startsFinder = false
            load()
            fault = words
            changed()
        }
    }

    func keep(_ kind: ModelKind, _ minutes: Double) {
        let text = minutes >= Self.forever ? "-1" : String(Int(minutes))
        change { core in
            try core.setSetting(key: kind == .voice ? "mlx_asr_keep_alive_minutes" : "mlx_llm_keep_alive_minutes", value: text)
            // Whisper has no "always".
            if kind == .voice { try core.setSetting(key: "whisper_keep_alive_minutes", value: String(Int(min(minutes, 10)))) }
        }
    }
    func keepText(_ kind: ModelKind) -> String {
        switch keeps[kind] ?? 0 {
        case 0: "Stops at once"
        case Self.forever: "Until you quit"
        case 1: "1 minute"
        case let minutes: "\(Int(minutes)) minutes"
        }
    }

    func name(_ provider: String) -> String { providers.first { $0.id == provider }?.name ?? provider }

    /// Asks the provider or the server first. `anyway`: the person saves a key that nobody could check.
    func saveForm(anyway: Bool = false) {
        guard let form, !checking, core != nil else { return }
        checking = true
        check = Task {
            // The form or the app can close before this starts, and while an answer is on its way.
            guard !Task.isCancelled, let core else { return }
            let (secret, address) = (secret, address)
            var problem: String?
            switch form {
            case .key(let provider):
                if !anyway { problem = await core.checkApiKey(provider: provider, key: secret) }
                if problem == nil, !Task.isCancelled { problem = Self.words { try core.setApiKey(provider: provider, key: secret) } }
            case .server:
                let answer = await core.checkServer(address: address, key: secret).answer
                problem = Self.words(answer)
                if problem == nil, !Task.isCancelled { problem = Self.words { _ = try core.addServer(address: address, key: secret) } }
            }
            // The person closed the form: nothing was saved, and the next form is not ours.
            guard !Task.isCancelled else { return }
            checking = false
            guard problem == nil else { return formFault = problem }
            self.form = nil
            load()
            changed()
            await askServers()
        }
    }

    private static func words(_ work: () throws -> Void) -> String? {
        do { try work(); return nil } catch { return DictationFlow.words(error) }
    }

    private static func words(_ answer: ServerAnswer) -> String? {
        switch answer {
        case .omlx, .openAiCompatible: nil
        case .unreachable: "Nothing answers at this address. Check it, and check that the server runs."
        case .unauthorized: "The server did not accept the API key."
        case .notAServer: "This address has no list of models. Openstyle needs an OpenAI-compatible server."
        }
    }

    /// `nil`: nobody asked it, because its key cannot be read. The notice of the page says why.
    func status(_ server: Server) -> (text: String, tone: OSTone)? {
        if server.fault != nil { return nil }
        guard let check = server.check else { return ("Asking…", .neutral) }
        switch check.answer {
        case .omlx, .openAiCompatible: return (check.models.count == 1 ? "1 model" : "\(check.models.count) models", .success)
        case .unreachable: return ("Does not answer", .destructive)
        case .unauthorized: return ("Wrong API key", .destructive)
        case .notAServer: return ("No model list", .destructive)
        }
    }

    func remove(_ what: Removal) {
        change { core in
            switch what {
            case .key(let provider): try core.setApiKey(provider: provider, key: nil)
            case .server(let id, _): _ = try core.removeServer(id: id)
            }
        }
    }
}

private extension String {
    /// "Very Fast" is "Very fast".
    var capitalizedSentence: String { prefix(1).uppercased() + dropFirst().lowercased() }
}
