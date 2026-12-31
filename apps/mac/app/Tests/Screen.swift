import AppKit
import XCTest
@testable import Openstyle

/// A false provider server in its own process. It stops when `input` closes, also after a crash of the tests.
final class Fake {
    private let process = Process(), input = Pipe()
    let url: URL

    init() throws {
        let output = Pipe()
        process.executableURL = try XCTUnwrap(Bundle(for: Fake.self).url(forResource: "fake-providers", withExtension: nil))
        process.standardInput = input
        process.standardOutput = output
        try process.run()
        let line = String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
        url = try XCTUnwrap(URL(string: line.trimmingCharacters(in: .whitespacesAndNewlines)))
    }

    func stop() {
        try? input.fileHandleForWriting.close()
        process.waitUntilExit()
    }
}

/// One app with its own data folder, false server and secrets.
@MainActor final class Screen {
    let fake: Fake, dir: URL, secrets = MemorySecrets(), app = AppDelegate()

    init() throws {
        fake = try Fake()
        dir = FileManager.default.temporaryDirectory.appending(path: "openstyle-\(UUID().uuidString)")
        try app.begin(dir, secrets)
    }

    func close() {
        app.window?.orderOut(nil)
        fake.stop()
        try? FileManager.default.removeItem(at: dir)
    }
}
