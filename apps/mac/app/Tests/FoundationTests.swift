import OpenstyleDesignSystem
import Security
import XCTest
@testable import Openstyle

@MainActor final class FoundationTests: XCTestCase {
    private var screen: Screen!

    override func setUp() async throws { screen = try Screen() }
    override func tearDown() async throws { screen.close() }

    func testRustOpensItsDatabaseInTheFolderOfTheTest() throws {
        let s = try screen.app.core.foundationStatus()
        XCTAssertEqual(s.dataDir, screen.dir.path)
        XCTAssertEqual(s.journalMode, "wal")
        XCTAssertEqual(s.schemaVersion, 68)
        XCTAssertTrue(FileManager.default.fileExists(atPath: screen.dir.appending(path: "openstyle-native.sqlite").path))
    }

    func testRustLoadsTheVectorLibraryOfTheApp() throws {
        XCTAssertTrue(AppDelegate.vec0.hasSuffix("/Openstyle.app/Contents/Frameworks/vec0.dylib"))
        let s = try screen.app.core.foundationStatus()
        XCTAssertEqual(s.vecVersion, "v0.1.9")
        XCTAssertEqual(try signature(AppDelegate.vec0).team, try signature(Bundle.main.bundlePath).team)
    }

    /// Without this, the test above could pass because nothing checks the signature.
    func testMacOSRefusesAVectorLibraryWithAForeignSignature() throws {
        let hardened = try signature(Bundle.main.bundlePath).flags & 0x10000 != 0
        try XCTSkipUnless(hardened, "An ad-hoc build has no Hardened Runtime.")
        let foreign = try XCTUnwrap(Bundle(for: Self.self).path(forResource: "foreign-vec0", ofType: "dylib"))
        XCTAssertThrowsError(try OpenstyleCore(dataDir: screen.dir.path, vec0: foreign, programs: Programs(), secrets: MemorySecrets())) {
            guard case CoreError.Database = $0 else { return XCTFail("\($0)") }
        }
        // SQLite cuts the text before the cause. The system gives all of it.
        XCTAssertNil(dlopen(foreign, RTLD_NOW))
        let cause = String(cString: dlerror())
        XCTAssertTrue(cause.contains("code signature") && cause.contains("different Team IDs"), cause)
    }

    private func run(_ program: String, _ arguments: [String]) throws -> (code: Int32, text: String) {
        let p = Process(), output = Pipe()
        p.executableURL = Bundle.main.bundleURL.appending(path: "Contents/Helpers/\(program)")
        (p.arguments, p.standardOutput, p.standardError) = (arguments, output, output)
        // Without the libraries that Xcode puts into a test. An ad-hoc program would load them, and they write into its output.
        p.environment = ProcessInfo.processInfo.environment.filter { ["HOME", "PATH", "TMPDIR", "USER"].contains($0.key) }
        try p.run()
        let text = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        p.waitUntilExit()
        return (p.terminationStatus, text)
    }

    /// Each program of the meetings starts with the signature that it has in the app. Nothing here opens a device or asks a person.
    func testTheProgramsOfTheMeetings() throws {
        let app = try signature(Bundle.main.bundlePath)
        let recorder = try run("macos-meeting-capture", ["--self-test"])
        XCTAssertEqual(recorder.code, 0, recorder.text)
        // It only reads what macOS decided before.
        let calendar = try run("macos-calendar", ["status"])
        XCTAssertEqual(calendar.code, 0, calendar.text)
        XCTAssertTrue(calendar.text.contains("\"status\""), calendar.text)
        for key in ["NSMicrophoneUsageDescription", "NSAudioCaptureUsageDescription", "NSCalendarsFullAccessUsageDescription"] {
            XCTAssertFalse((Bundle.main.object(forInfoDictionaryKey: key) as? String ?? "").isEmpty, "without \(key), macOS ends the app when it asks")
        }
        var all = ["macos-meeting-capture", "macos-calendar"]
        let programs = Programs.inTheApp(URL(fileURLWithPath: "/"))
        if let ffmpeg = programs.ffmpeg {
            all.append("ffmpeg")
            XCTAssertTrue(ffmpeg.hasSuffix("Contents/Helpers/ffmpeg"))
            let version = try run("ffmpeg", ["-version"])
            XCTAssertEqual(version.code, 0)
            XCTAssertTrue(version.text.contains("--disable-gpl"), "only the LGPL parts")
        }
        if let models = programs.voiceModels {
            all.append("fluidaudio-diarize")
            XCTAssertTrue(models.hasPrefix(Bundle.main.bundlePath))
            let probe = try run("fluidaudio-diarize", ["--probe", "--models-dir", models])
            // Core ML can print a warning of its own before the answer.
            XCTAssertEqual(probe.text.split(whereSeparator: \.isNewline).last, "READY", probe.text)
            let none = try run("fluidaudio-diarize", ["--probe", "--models-dir", screen.dir.path])
            XCTAssertTrue(none.text.contains("NOT_READY"), "it looks only in this folder: \(none.text)")
        }
        if programs.whisperServer != nil {
            all += ["whisper-server", "coreml-asr"]
            let help = try run("whisper-server", ["--help"])
            XCTAssertTrue(help.text.contains("--model"), help.text)
        }
        // A build for the work on the app never uses the models or the data of the person.
        XCTAssertNil(Programs.usualFolder)
        XCTAssertFalse(programs.takesOver)
        for folder in [programs.mlxCache, programs.whisperModels, programs.coremlModels, programs.hfHome] { XCTAssertTrue(try XCTUnwrap(folder).hasPrefix("/models/")) }
        for name in all {
            let one = try signature(Bundle.main.bundleURL.appending(path: "Contents/Helpers/\(name)").path)
            XCTAssertEqual([one.team, "\(one.flags & 0x10000)"], [app.team, "\(app.flags & 0x10000)"], "\(name) is signed as the app")
        }
        try XCTSkipIf(all.count < 6, "Without the large programs: run scripts/programs.")
    }

    private func signature(_ path: String) throws -> (team: String?, flags: UInt32) {
        var code: SecStaticCode?, info: CFDictionary?
        XCTAssertEqual(SecStaticCodeCreateWithPath(URL(fileURLWithPath: path) as CFURL, [], &code), errSecSuccess)
        XCTAssertEqual(SecCodeCopySigningInformation(try XCTUnwrap(code), SecCSFlags(rawValue: kSecCSSigningInformation), &info), errSecSuccess)
        let all = info as? [CFString: Any]
        return (all?[kSecCodeInfoTeamIdentifier] as? String, (all?[kSecCodeInfoFlags] as? NSNumber)?.uint32Value ?? 0)
    }

    func testTheDesignSystemAndItsFontsAreInTheApp() throws {
        XCTAssertEqual(openstyleDesignSystemVersion, "1.5.9")
        let fonts = Bundle.main.url(forResource: "OpenstyleDesignSystem_OpenstyleDesignSystem", withExtension: "bundle")
        XCTAssertNotNil(fonts, "the package looks for its fonts in the app")
        XCTAssertTrue(OSFonts.register())
        for (style, family) in [(OSTextStyle.pageTitle, "Space Grotesk"), (.body, "Urbanist"), (.liveTimer, "JetBrains Mono")] {
            // macOS gives another font, and no error, when one is missing.
            XCTAssertEqual(style.nsFont.familyName, family)
            let file = try XCTUnwrap(CTFontCopyAttribute(style.nsFont, kCTFontURLAttribute) as? URL)
            XCTAssertTrue(file.path.hasPrefix(Bundle.main.bundlePath), "from the app and not from the Mac: \(file.path)")
        }
    }

    func testTheColorsOfTheDesignSystemFollowLightAndDark() {
        for (name, hex) in [(NSAppearance.Name.aqua, [0xF6, 0xF7, 0xF9]), (.darkAqua, [0x17, 0x18, 0x1B])] {
            NSAppearance(named: name)!.performAsCurrentDrawingAppearance {
                let c = OSColor.Neutral.background.nsColor.usingColorSpace(.sRGB)!
                XCTAssertEqual([c.redComponent, c.greenComponent, c.blueComponent].map { Int(($0 * 255).rounded()) }, hex)
            }
        }
    }

    /// A cloud needs a key. Rust asks for it, and never stores it.
    func testRustAsksSwiftForSecrets() async throws {
        let core = screen.app.core!, wav = Data("RIFF....WAVE".utf8) + Data(count: 3_232)
        try core.setDefaultModel(kind: .voice, model: ModelChoice(provider: "groq", id: "groq/x", name: "X"))
        do { _ = try await core.dictate(wav: wav, options: DictationOptions(), cancel: Cancel(), live: nil); XCTFail("no key") } catch CoreError.Setup(let text) { XCTAssertTrue(text.contains("API key"), text) }
        XCTAssertTrue(screen.secrets.asked.contains("api_key.groq"))
    }

    func testAnErrorOfRustArrivesInSwift() {
        XCTAssertThrowsError(try OpenstyleCore(dataDir: "relative", vec0: AppDelegate.vec0, programs: Programs(), secrets: MemorySecrets())) {
            guard case CoreError.DataDir = $0 else { return XCTFail("\($0)") }
        }
    }

    func testTheFalseServerAnswers() async throws {
        let (body, response) = try await URLSession.shared.data(from: screen.fake.url.appending(path: "health"))
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        XCTAssertEqual(String(decoding: body, as: UTF8.self), "ok")
    }

    func testRunsInsideTheDevelopmentAppAndStaysQuiet() {
        XCTAssertEqual(Bundle.main.bundleIdentifier, "com.openstyle.app.native-dev")
        XCTAssertEqual(Bundle.main.object(forInfoDictionaryKey: "LSUIElement") as? Bool, true, "macOS must not bring the app to the front")
        XCTAssertTrue(AppDelegate.testing)
        XCTAssertFalse(NSApp.isActive)
        XCTAssertEqual(screen.app.window?.alphaValue, 0, "nobody sees the window of a test")
    }
}
