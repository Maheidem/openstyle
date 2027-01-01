import OpenstyleDesignSystem
import XCTest
@testable import Openstyle

/// Models and the first run, pressed through VoiceOver, with a false provider, server and Hugging Face.
@MainActor final class ModelsTests: XCTestCase {
    private var screen: Screen!
    private var core: OpenstyleCore { screen.app.core }
    private var view: NSView { screen.app.window!.contentView! }
    private var models: ModelsModel { screen.model.models }

    /// An app whose build has the local programs, with its own model folders.
    override func setUp() async throws {
        screen = try Screen()
        let program = try XCTUnwrap(Bundle(for: Fake.self).path(forResource: "fake-providers", ofType: nil))
        screen.app.window?.close()
        let at = { (name: String) in self.screen.dir.appending(path: name).path }
        try screen.app.begin(screen.dir.appending(path: "second"), screen.secrets, screen.mac.devices, Programs(mlxWorker: program, whisperModels: at("whisper"), coremlModels: at("coreml"), falseCloud: screen.fake.url.appending(path: "v1").absoluteString, hfHome: at("hf")))
        screen.model.finishSetup()
        show(.models)
    }
    override func tearDown() async throws { screen.close() }

    private func show(_ page: Page, height: CGFloat = 1_300) { screen.model.page = page; screen.app.window?.setContentSize(NSSize(width: 1_080, height: height)); view.settle() }
    /// The person can type at once: the field has the focus and its blue ring.
    private func typesAt(_ place: String, file: StaticString = #filePath, line: UInt = #line) async {
        await screen.until("the cursor: \(place)", .seconds(3), file: file, line: line) { self.screen.app.window?.firstResponder is NSTextView }
        view.settle()
    }
    private func eachControlHasAName(_ place: String, file: StaticString = #filePath, line: UInt = #line) {
        for control in view.voices.filter(\.isControl) where control.label.isEmpty { XCTFail("\(place): \(control.role?.rawValue ?? "") without a name", file: file, line: line) }
    }
    private func line(_ id: String, _ kind: ModelKind = .voice) -> ModelsModel.Line? { models.groups(kind).flatMap(\.lines).first { $0.choice.id == id } }

    func testAModelIsDownloadedAndUsed() async throws {
        eachControlHasAName("models")
        try view.picture("models-empty")
        view.press("Choose the voice model")
        eachControlHasAName("picker")
        try view.picture("models-picker")
        view.press("Download Qwen3 Fast")
        let id = "local-mlx/qwen3-0.6b-8bit"
        await screen.until("ready") { self.line(id)?.state == .ready }
        view.settle()
        view.press("Use Qwen3 Fast")
        XCTAssertNil(models.picks, "the panel closes")
        XCTAssertEqual(try core.defaultModel(kind: .voice)?.id, id)
        XCTAssertTrue(screen.model.hasVoiceModel, "Home knows it at once")
        XCTAssertNil(models.problem(.voice))
        try view.picture("models-chosen")
    }

    func testADownloadCanBeCancelled() async throws {
        try await mode("slow")
        models.picks = .voice
        let id = "local-mlx/qwen3-0.6b-8bit"
        models.download(try XCTUnwrap(line(id)))
        await screen.until("half") { if case .downloading(let done, _, _) = self.line(id)?.state { done > 100_000 } else { false } }
        view.settle()
        try view.picture("models-downloading")
        view.press("Cancel Qwen3 Fast")
        XCTAssertEqual(line(id)?.state, .notDownloaded)
        try await mode("html")
        models.download(try XCTUnwrap(line(id)))
        await screen.until("failed") { if case .failed = self.line(id)?.state { true } else { false } }
        view.settle()
        try view.picture("models-failed")
        try await mode("ok")
    }

    private func mode(_ name: String) async throws {
        var request = URLRequest(url: screen.fake.url.appending(path: "hub/\(name)"))
        request.httpMethod = "POST"
        _ = try await URLSession.shared.data(for: request)
    }

    func testAKeyIsCheckedBeforeItIsSaved() async throws {
        view.press("Add key for Deepgram")
        models.secret = "bad"
        view.settle()
        view.press("Save")
        await screen.until("refused") { self.models.formFault != nil }
        XCTAssertNil(try screen.secrets.get(name: "api_key.deepgram"))
        view.settle()
        try view.picture("models-key-refused")
        models.secret = "good-key-1234"
        XCTAssertNil(models.formFault, "a new text has no error yet")
        models.saveForm()
        await screen.until("saved") { self.models.form == nil }
        XCTAssertEqual(try screen.secrets.get(name: "api_key.deepgram"), "good-key-1234")
        XCTAssertEqual(line("deepgram/nova-3")?.state, .ready)
        XCTAssertEqual(line("local-mlx/cohere-transcribe-2.0-nano-8bit")?.details.first, "MLX", "two engines have this model")
        XCTAssertNotEqual(line("local-mlx/qwen3-0.6b-8bit")?.details.first, "MLX")
        XCTAssertEqual(models.providers.first { $0.id == "deepgram" }?.hint, "…1234")
        view.settle()
        try view.picture("models-key-saved")
        models.use(try XCTUnwrap(line("deepgram/nova-3")), .voice)
        view.settle()
        view.press("Remove key for Deepgram")
        view.press("Remove")
        XCTAssertEqual(models.problem(.voice), "It needs an API key.")
    }

    func testTheFormsStartInTheirField() async throws {
        Voice.turn(on: false)
        for (form, name) in [(ModelsModel.Form.key(provider: "deepgram"), "key"), (.server, "server")] {
            models.form = form
            await typesAt(name)
            try view.picture("models-focus-\(name)")
            models.form = nil
            await screen.until("the form is away") { !(self.screen.app.window?.firstResponder is NSTextView) }
        }
        models.picks = .voice
        await typesAt("search")
        try view.picture("models-focus-search")
        models.picks = nil
        await screen.until("the list is away") { !(self.screen.app.window?.firstResponder is NSTextView) }
        // On the page of the first run, the same list takes no cursor.
        screen.model.setup = .model
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertFalse(screen.app.window?.firstResponder is NSTextView)
    }

    /// The smallest window: the title, the search and the button stay visible, and the rows scroll.
    func testThePickerInASmallWindow() throws {
        screen.app.window?.setContentSize(NSSize(width: 760, height: 480))
        models.picks = .voice
        view.settle()
        try view.picture("models-picker-small")
        for name in ["Search models", "Close"] {
            let control = try XCTUnwrap(view.voices.first { $0.label == name && $0.isControl })
            let frame = try XCTUnwrap(screen.app.window).convertFromScreen(control.element.accessibilityFrame?() ?? .zero)
            XCTAssertTrue(view.bounds.contains(frame), "\(name) at \(frame)")
        }
        models.picks = nil
        screen.model.setup = .model
        view.settle()
        try view.picture("setup-4-model-small")
    }

    /// The Keychain refuses: the person must know, or the key is gone after the next start.
    func testAKeyThatCannotBeSaved() async throws {
        screen.secrets.broken = true
        models.form = .key(provider: "deepgram")
        models.secret = "good"
        models.saveForm()
        await screen.until("told") { self.models.formFault != nil }
        XCTAssertEqual(models.formFault, "The Keychain did not save the key.")
        models.secret = "good" // as the field does when it appears
        XCTAssertNotNil(models.formFault, "the same text is no change")
        XCTAssertNotNil(models.form)
        models.form = nil
        models.load()
        view.settle()
        XCTAssertNotNil(models.keyFault, "the page says why no key is there")
        XCTAssertNotNil(line("local-mlx/qwen3-0.6b-8bit"), "the local models stay")
        try view.picture("models-keychain-fault")
        screen.secrets.broken = false
        models.load()
        XCTAssertNil(models.keyFault)
    }

    /// The key of a server cannot be read: the page says it, and does not wait for an answer that never comes.
    func testTheKeychainFailsForAServer() async throws {
        _ = try screen.app.core.addServer(address: screen.fake.url.absoluteString, key: "k")
        models.load()
        await models.askServers()
        let good = models.status(models.servers[0])?.text
        XCTAssertTrue(good?.contains("model") == true, good ?? "")
        // First while it asks, then already in the list.
        screen.secrets.broken = true
        await models.askServers()
        for place in ["asks", "list"] {
            if place == "list" { models.load(); view.settle() }
            XCTAssertNil(models.status(models.servers[0]), place)
            XCTAssertEqual(models.keyFault, "The Keychain does not answer.", place)
            XCTAssertFalse(view.voices.contains { $0.label.contains("Asking") }, place)
        }
        try view.picture("models-keychain-fault-server")
        // It answers again. The person comes back to the app, and the open page is right by itself.
        let back = { self.screen.app.applicationDidBecomeActive(Notification(name: NSApplication.didBecomeActiveNotification)) }
        screen.secrets.broken = false
        back()
        XCTAssertNotNil(models.keyFault, "that was the end of the dialog of macOS: no second dialog")
        models.rest = 0
        back()
        XCTAssertNil(models.keyFault)
        await screen.until("asked again") { self.models.servers.first.flatMap { self.models.status($0)?.text } == good }
        let asked = screen.secrets.asked.count
        back()
        XCTAssertEqual(screen.secrets.asked.count, asked, "without an error it does not touch the Keychain")
        // The person leaves the page and opens it again: directly after a try it reads no key and asks no server.
        func requests() async throws -> Int {
            let (data, _) = try await URLSession.shared.data(from: screen.fake.url.appending(path: "seen"))
            return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [Any]).count
        }
        let start = try await requests()
        await models.askServers()
        let round = try await requests() - start
        XCTAssertGreaterThan(round, 0)
        screen.secrets.broken = true
        models.load()
        models.rest = 60
        let (reads, before) = (screen.secrets.asked.count, try await requests())
        for page in [Page.home, .models] { screen.model.page = page; view.settle() }
        await models.open()
        XCTAssertEqual(screen.secrets.asked.count, reads)
        let after = try await requests()
        XCTAssertEqual(after, before)
        // Later it tries again, and asks one time.
        models.rest = 0
        screen.model.page = .home
        view.settle()
        screen.secrets.broken = false
        screen.model.page = .models
        view.settle()
        await screen.until("opened again") { self.models.keyFault == nil && self.models.servers.first.flatMap { self.models.status($0)?.text } == good }
        try? await Task.sleep(for: .milliseconds(300))
        let end = try await requests()
        XCTAssertEqual(end - after, round, "one round")
    }

    /// A cloud key cannot be read, and the server has no key: its row does not wait forever.
    func testAServerWithoutAKeyWhileACloudKeyFails() async throws {
        _ = try screen.app.core.addServer(address: screen.fake.url.absoluteString, key: nil)
        screen.secrets.brokenFor = "api_key."
        models.load()
        XCTAssertNotNil(models.keyFault)
        await models.open()
        XCTAssertTrue(models.status(models.servers[0])?.text.contains("model") == true, "\(String(describing: models.status(models.servers[0])))")
    }

    /// The person closes the form while the provider still thinks.
    func testAClosedFormSavesNothing() async throws {
        models.form = .key(provider: "deepgram")
        models.secret = "good"
        models.saveForm()
        let check = models.check
        models.form = nil
        await check?.value
        XCTAssertNil(try screen.secrets.get(name: "api_key.deepgram"))
        XCTAssertFalse(models.checking)
    }

    func testAServer() async throws {
        view.press("Add server")
        for (address, words) in [("http://127.0.0.1:9", "Nothing answers"), (screen.fake.url.absoluteString + "/web", "no list of models")] {
            models.address = address
            models.saveForm()
            await screen.until("told") { self.models.formFault != nil }
            XCTAssertTrue(models.formFault?.contains(words) == true, models.formFault ?? "")
        }
        view.settle()
        try view.picture("models-server-fault")
        XCTAssertTrue(models.servers.isEmpty)
        models.address = screen.fake.url.absoluteString + "/omlx"
        models.saveForm()
        await screen.until("there") { self.models.servers.first?.check != nil }
        XCTAssertEqual(models.servers.first.map { models.status($0)?.text }, "3 models")
        view.settle()
        try view.picture("models-server")
        let voice = models.groups(.voice).flatMap(\.lines).filter { $0.choice.provider == "server" }.map(\.choice.name)
        let text = models.groups(.llm).flatMap(\.lines).filter { $0.choice.provider == "server" }.map(\.choice.name)
        XCTAssertEqual([voice, text], [["qwen3-asr"], ["team/chat"]])
        models.search = "asr qwen server"
        XCTAssertEqual(models.groups(.voice).flatMap(\.lines).map(\.choice.name), ["qwen3-asr"])
        models.search = ""
        models.remove(.server(id: models.servers[0].id, address: ""))
        XCTAssertTrue(models.servers.isEmpty)
    }

    /// Asked by the design keeper: the steps of the slider, and what VoiceOver says of a disclosure.
    func testTheMemoryOfTheModels() throws {
        let row = { self.view.voices.first { $0.label.hasPrefix("Memory") && $0.role != .staticText } }
        let closed = try XCTUnwrap(row())
        XCTAssertFalse(closed.expanded)
        XCTAssertTrue(closed.press())
        view.settle()
        XCTAssertTrue(try XCTUnwrap(row()).expanded, "VoiceOver says that it is open")
        try view.picture("models-memory")
        let slider = { try XCTUnwrap(self.view.voices.first { $0.role == .slider && $0.label == "Voice model" }) }
        XCTAssertEqual(models.keeps[.voice], 10)
        XCTAssertTrue(try slider().increment(), "up")
        view.settle()
        XCTAssertEqual(models.keepText(.voice), "Until you quit")
        XCTAssertEqual(try core.setting(key: "mlx_asr_keep_alive_minutes"), "-1")
        XCTAssertEqual(try core.setting(key: "whisper_keep_alive_minutes"), "10")
        for _ in 0 ..< 2 { XCTAssertTrue(try slider().decrement(), "down"); view.settle() }
        XCTAssertEqual(models.keepText(.voice), "9 minutes")
        // Real arrow keys need the focus, and a hidden test window does not move it. A person must try them.
    }

    func testTheFirstRun() async throws {
        screen.mac.microphoneAllowed = nil
        screen.mac.accessibilityAllowed = false
        screen.model.refresh()
        screen.model.setup = .welcome
        screen.app.window?.setContentSize(NSSize(width: 1_080, height: 820))
        view.settle()
        eachControlHasAName("welcome")
        try view.picture("setup-1-welcome")
        view.press("Start")
        screen.model.settings.choose("pt")
        view.settle()
        try view.picture("setup-2-language")
        view.press("Continue")
        try view.picture("setup-3-permissions")
        screen.mac.microphoneAllowed = false
        screen.model.refresh()
        view.settle()
        try view.picture("setup-3-microphone-denied")
        screen.mac.microphoneAllowed = nil
        screen.model.refresh()
        view.settle()
        view.press("Allow microphone")
        await screen.until("allowed") { self.screen.model.microphoneAllowed == true }
        view.settle()
        view.press("Open Accessibility settings")
        XCTAssertEqual(screen.mac.done.suffix(2), ["ask", "settings accessibility"])
        screen.mac.accessibilityAllowed = true
        screen.model.refresh()
        view.settle()
        view.press("Continue")
        try view.picture("setup-4-model")
        eachControlHasAName("model")
        view.press("Continue")
        try view.picture("setup-5-almost")
        screen.secrets.set2("api_key.deepgram", "k")
        models.load()
        models.use(try XCTUnwrap(line("deepgram/nova-3")), .voice)
        view.settle()
        try view.picture("setup-5-ready")
        view.press("Open Openstyle")
        XCTAssertNil(screen.model.setup)
        XCTAssertEqual(AppModel(core, screen.mac.devices).setup, nil, "it comes one time")
        show(.settings, height: 1_500)
        view.press("Show again")
        XCTAssertEqual(screen.model.setup, .welcome)
    }

    private final class Counting: OpenstyleCore {
        var calls = 0, answer: CheckedContinuation<String?, Never>?
        init() { super.init(noHandle: NoHandle()) }
        required init(unsafeFromHandle handle: UInt64) { fatalError("only in this test") }
        override func models() throws -> [ModelEntry] { calls += 1; return [] }
        override func searchModels() -> [SearchModel] { calls += 1; return [SearchModel(id: "s", name: "S", sizeBytes: 1, chosen: false, state: .ready)] }
        override func useSearchModel(id: String?) async throws { calls += 1 }
        override func downloadModel(provider: String, id: String) throws { calls += 1 }
        override func cancelDownload(provider: String, id: String) -> Bool { calls += 1; return true }
        override func defaultModel(kind: ModelKind) throws -> ModelChoice? { calls += 1; return nil }
        override func setDefaultModel(kind: ModelKind, model: ModelChoice) throws { calls += 1 }
        override func servers() throws -> [OwnServer] { calls += 1; return [OwnServer(id: "1", address: "http://127.0.0.1:1", hasKey: false, keyFault: nil)] }
        override func apiKeys() throws -> [ApiKey] { calls += 1; return [] }
        override func setting(key: String) throws -> String? { calls += 1; return nil }
        override func setSetting(key: String, value: String?) throws { calls += 1 }
        override func serverModels(id: String) async throws -> ServerCheck { calls += 1; return ServerCheck(answer: .omlx, models: []) }
        override func checkApiKey(provider: String, key: String) async -> String? { calls += 1; return await withCheckedContinuation { answer = $0 } }
        override func setApiKey(provider: String, key: String?) throws { calls += 1 }
        override func checkServer(address: String, key: String?) async -> ServerCheck { calls += 1; return ServerCheck(answer: .omlx, models: []) }
        override func addServer(address: String, key: String?) throws -> String { calls += 1; return "1" }
    }

    /// A key that the provider checks while the app ends is not saved, and nothing asks the core any more.
    func testNoCallToTheCoreAfterTheEnd() async throws {
        let core = Counting(), models = ModelsModel(core)
        var changes = 0
        models.changed = { changes += 1 }
        models.form = .key(provider: "groq")
        models.secret = "a-key"
        models.saveForm()
        await screen.until("asked") { core.answer != nil }
        (models.picks, models.toRemove) = (.voice, .key(provider: "groq"))
        models.close()
        XCTAssertTrue(models.picks == nil && models.form == nil && models.toRemove == nil, "no form stays open")
        XCTAssertFalse(models.checking)
        (core.calls, changes) = (0, 0)
        core.answer?.resume(returning: nil)
        try await Task.sleep(for: .milliseconds(50))
        models.load()
        models.askKeychainAgain()
        await models.askServers()
        await models.open()
        models.keep(.voice, 5)
        for step in [models.useFinder, models.stopFinder, models.downloadFinder, models.cancelFinder] { step() }
        try await Task.sleep(for: .milliseconds(50))
        models.remove(.key(provider: "groq"))
        models.saveForm()
        XCTAssertEqual([core.calls, changes], [0, 0])
    }

    /// The app ends in the same moment, before the work of the form began.
    func testAFormThatIsSavedAtTheEnd() async throws {
        for form in [ModelsModel.Form.key(provider: "groq"), .server] {
            let core = Counting(), models = ModelsModel(core)
            models.form = form
            (models.secret, models.address) = ("a-key", "http://127.0.0.1:1")
            models.saveForm()
            models.useFinder()
            models.close()
            core.calls = 0
            try await Task.sleep(for: .milliseconds(50))
            XCTAssertEqual(core.calls, 0, "\(form)")
            XCTAssertNil(core.answer)
        }
    }

    /// The clock that looks for a permission ends with the app.
    func testTheClockOfThePermissionsEnds() async throws {
        screen.app.watchPermissions()
        let clock = try XCTUnwrap(screen.app.watch)
        XCTAssertTrue(clock.isValid)
        await screen.app.end()
        XCTAssertFalse(clock.isValid)
        XCTAssertNil(screen.app.watch)
        screen.mac.accessibilityAllowed.toggle()
        let before = screen.model.accessibilityAllowed
        screen.model.comeBack()
        XCTAssertEqual(screen.model.accessibilityAllowed, before, "nothing is read after the end")
    }
}

private extension MemorySecrets { func set2(_ name: String, _ value: String) { try? set(name: name, value: value) }
}
