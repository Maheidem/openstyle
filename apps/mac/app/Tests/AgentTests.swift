import XCTest
@testable import Openstyle

/// Another AI app changes something, and the open app shows it.
@MainActor final class AgentTests: XCTestCase {
    private var screen: Screen!
    private var app: AppModel { screen.model }

    override func setUp() async throws { screen = try Screen() }
    override func tearDown() async throws {
        await screen.app.end()
        screen.close()
    }

    /// As the program `openstyle-mcp` asks: one connection, one question, one answer.
    private nonisolated static func ask(_ path: String, _ tool: String, _ args: [String: Any]) throws -> String {
        let asked = try JSONSerialization.data(withJSONObject: ["agent": "test/1", "tool": tool, "args": args])
        let handle = socket(AF_UNIX, SOCK_STREAM, 0)
        defer { close(handle) }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path.utf8.prefix(103)) }
        let there = withUnsafePointer(to: &address) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(handle, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
        guard there == 0 else { throw POSIXError(.ECONNREFUSED) }
        let file = FileHandle(fileDescriptor: handle, closeOnDealloc: false)
        try file.write(contentsOf: asked)
        shutdown(handle, SHUT_WR)
        return String(decoding: try file.readToEnd() ?? Data(), as: UTF8.self)
    }
    private func call(_ tool: String, _ args: [String: any Sendable]) async throws -> String {
        let path = screen.dir.appending(path: "agents.sock").path
        return try await Task.detached { try Self.ask(path, tool, args) }.value
    }

    func testTheAppShowsWhatAnAgentChanged() async throws {
        XCTAssertNil(app.agentsFault)
        app.page = .vocabulary
        app.vocabulary.edit(nil)
        app.vocabulary.draft?.term = "My own"
        app.settings.owner = "Not saved yet"
        for term in ["Openstyle", "Turnstyle"] {
            let answer = try await call("add_vocabulary", ["entries": [["term": term]]])
            XCTAssertTrue(answer.contains("Done"), answer)
        }
        await screen.until("the new terms") { self.app.vocabulary.entries.count == 2 }
        XCTAssertEqual(app.vocabulary.draft?.term, "My own")
        XCTAssertEqual(app.settings.owner, "Not saved yet")

        // A new shortcut works at once.
        _ = try await call("set_setting", ["key": "hotkey", "value": "Command+Shift+J"])
        await screen.until("the shortcut") { self.screen.mac.hotkeys["Command+Shift+J"] != nil }
        XCTAssertEqual(screen.mac.hotkeys.count, 1)
        _ = try await call("create_folder", ["name": "Work"])
        await screen.until("the folder") { self.app.meetings.folders.map(\.name) == ["Work"] }

        await app.stop()
        let core = screen.app.core!
        await Task.detached { core.stop() }.value
        do { _ = try await call("list_folders", [:]); XCTFail("the door is open") } catch {}
    }
}
