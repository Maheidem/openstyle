import XCTest
@testable import Openstyle

@MainActor final class FoundationTests: XCTestCase {
    private var screen: Screen!

    override func setUp() async throws { screen = try Screen() }
    override func tearDown() async throws { screen.close() }

    func testSwiftCallsRust() {
        XCTAssertEqual(screen.app.core.ping(), "pong")
    }

    func testRustOpensItsDatabaseInTheFolderOfTheTest() async throws {
        let s = try await screen.app.core.foundationStatus()
        XCTAssertEqual(s.dataDir, screen.dir.path)
        XCTAssertEqual(s.journalMode, "wal")
        XCTAssertTrue(s.fts5)
        XCTAssertTrue(FileManager.default.fileExists(atPath: screen.dir.appending(path: "openstyle-native.sqlite").path))
    }

    func testRustAsksSwiftForSecrets() {
        XCTAssertFalse(screen.app.core.hasSecret(name: "groq"))
        screen.secrets.set(name: "groq", value: "test")
        XCTAssertTrue(screen.app.core.hasSecret(name: "groq"))
    }

    func testAnErrorOfRustArrivesInSwift() {
        XCTAssertThrowsError(try OpenstyleCore(dataDir: "relative", secrets: MemorySecrets())) {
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
