import XCTest
@testable import Openstyle

/// A sound file to text, as the person sees it.
@MainActor final class ImportTests: XCTestCase {
    private var screen: Screen!
    private var app: AppModel { screen.model }
    private var model: ImportModel { app.imports }
    private var view: NSView { screen.app.window!.contentView! }

    override func setUp() async throws {
        screen = try Screen()
        app.page = .importing
    }
    override func tearDown() async throws {
        await screen.app.end()
        screen.close()
    }

    private func says(_ text: String, _ there: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        view.settle()
        let all = view.voices.flatMap { [$0.label, $0.value] }.filter { !$0.isEmpty }
        XCTAssertEqual(all.contains { $0.contains(text) }, there, "“\(text)” in \(all)", file: file, line: line)
    }
    /// The normal window and the smallest one.
    private func picture(_ name: String) throws {
        let window = screen.app.window!
        for (size, more) in [(NSSize(width: 1_080, height: 720), ""), (NSSize(width: 760, height: 480), "-small")] {
            window.setContentSize(size)
            view.settle()
            try view.picture(name + more)
        }
        window.setContentSize(NSSize(width: 1_080, height: 720))
        view.settle()
    }
    /// One second of a tone.
    private func file(_ name: String, seconds: Int = 2) throws -> URL {
        var data = Data("RIFF".utf8)
        func number<T: FixedWidthInteger>(_ n: T) { withUnsafeBytes(of: n.littleEndian) { data.append(contentsOf: $0) } }
        let size = UInt32(seconds * 32_000)
        number(size + 36); data.append(Data("WAVEfmt ".utf8)); number(UInt32(16)); number(UInt16(1)); number(UInt16(1))
        number(UInt32(16_000)); number(UInt32(32_000)); number(UInt16(2)); number(UInt16(16)); data.append(Data("data".utf8)); number(size)
        data.append(Data(count: Int(size)))
        let url = screen.dir.appending(path: name)
        try data.write(to: url)
        return url
    }
    private func ended() async { await screen.until("the end") { !self.model.isBusy } }

    func testWithoutAModel() throws {
        says("No voice model is chosen")
        says("Drop a file here", false)
        try picture("import-no-model")
        view.press("Choose a model")
        XCTAssertEqual(app.page, .models)
    }

    func testFromTheFileToTheText() async throws {
        try screen.use(.voice, "speech")
        app.models.load()
        says("Drop a file here"); says("For a meeting with speakers and a summary")
        for control in view.voices where control.isControl { XCTAssertFalse(control.label.isEmpty, "a control without a name") }
        try picture("import-empty")
        model.take(URL(fileURLWithPath: "/a/picture.png"))
        says("Openstyle cannot read this kind of file.")
        try picture("import-wrong-kind")

        // The button opens the panel of macOS, and nothing starts by itself.
        let url = try file("Interview with Søren.wav")
        screen.mac.file = url
        view.press("Choose a file…")
        await screen.until("the length") { if case let .chosen(file) = self.model.state { file.length != nil } else { false } }
        says("Interview with Søren.wav"); says("0:02 · "); says("speech hears it. The sound goes to your server 127.0.0.1:")
        says("For a meeting", false); says("This can take some minutes.", false)
        XCTAssertEqual(app.dictations.total, 0)
        view.press("Transcribe")
        await ended()
        says("It is also in Dictations."); says("Import another file")
        XCTAssertEqual(app.dictations.total, 1)
        try picture("import-done")
        view.press("Copy text")
        guard case let .done(_, text, true, []) = model.state else { return XCTFail("\(model.state)") }
        XCTAssertEqual(screen.mac.board.string(forType: .string), text)
        // Another page does not lose it.
        app.page = .home
        app.page = .importing
        says("It is also in Dictations.")
        view.press("Import another file")
        says("Drop a file here")
        XCTAssertTrue(FileManager.default.fileExists(atPath: url.path))

        app.settings.set(paused: true)
        model.take(url)
        model.begin()
        await ended()
        says("This text is not saved. Copy it before you leave."); says("It is also in Dictations.", false)
        XCTAssertEqual(app.dictations.total, 1)
        try picture("import-not-saved")
    }

    func testWhereTheSoundGoes() async throws {
        let url = try file("Talk.wav")
        try app.core.setDefaultModel(kind: .voice, model: ModelChoice(provider: "local-mlx", id: "local-mlx/qwen3-0.6b-8bit", name: "Qwen3 Fast"))
        app.models.load(); app.refresh()
        model.take(url)
        await screen.until("the length") { if case let .chosen(file) = self.model.state { file.length != nil } else { false } }
        says("Qwen3 Fast hears it on this Mac."); says("goes to", false)
        try picture("import-chosen-local")
        try app.core.setDefaultModel(kind: .voice, model: ModelChoice(provider: "deepgram", id: "nova-3", name: "Nova 3"))
        try app.core.setDefaultModel(kind: .llm, model: ModelChoice(provider: "openai", id: "gpt-5-mini", name: "GPT-5 mini"))
        app.tone.set(on: true)
        app.models.load(); app.refresh()
        says("Nova 3 hears it. The sound goes to Deepgram."); says("GPT-5 mini cleans the text. The text goes to OpenAI.")
        try picture("import-chosen-online")
        app.tone.set(on: false)
        says("cleans the text", false)
    }

    func testTheWorkAndItsFaults() async throws {
        try screen.use(.voice, "silent")
        app.models.load()
        let url = try file("A talk.wav")
        model.take(url)
        model.begin()
        says("Transcribing A talk.wav")
        try picture("import-works")
        // Another page does not stop it, and no second file comes in between.
        app.page = .home
        model.take(try file("Other.wav"))
        app.page = .importing
        says("Transcribing A talk.wav")
        model.cancel()
        guard case .cancelling = model.state else { return XCTFail("\(model.state)") }
        await ended()
        says("Transcribe")
        XCTAssertEqual(app.dictations.total, 0)

        try screen.use(.voice, "broken")
        model.begin()
        await ended()
        guard case .failed = model.state else { return XCTFail("\(model.state)") }
        says("Try again"); says("Choose another")
        try picture("import-fault")
        try screen.use(.voice, "nothing")
        view.press("Try again")
        await ended()
        says("No speech found in this file.")
        try picture("import-no-speech")
        view.press("Import another file")
        says("Drop a file here")
    }

    /// The moment between the cancel and its end is short, so the picture holds it.
    func testACancelSaysSo() throws {
        try screen.use(.voice, "silent")
        app.models.load()
        model.take(try file("A talk.wav"))
        model.begin()
        model.cancel()
        let held = model.state
        guard case .cancelling = held else { return XCTFail("\(held)") }
        model.holds = true
        says("Cancelling A talk.wav"); says("Transcribing", false)
        try picture("import-cancels")
        model.holds = false
    }
}
