import AppKit
import OpenstyleDesignSystem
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

/// Plays nothing. The test moves the place.
@MainActor final class FalsePlayer: SoundPlayer {
    var onChange: (Double, Bool) -> Void = { _, _ in }
    private(set) var files: [URL] = [], calls: [String] = [], closed = false
    var length: Double? = 7_420
    private var now = 0.0, plays = false

    func open(_ files: [URL]) async -> Double? { self.files = files; return length }
    func play(rate: Double) { calls.append("play \(rate)"); plays = true; onChange(now, true) }
    func pause() { calls.append("pause"); plays = false; onChange(now, false) }
    func seek(to seconds: Double) { calls.append("seek \(seconds)"); now = seconds; onChange(now, plays) }
    func close() { closed = true; plays = false; onChange = { _, _ in } }
    func move(to seconds: Double) { now = seconds; onChange(now, plays) }
}

@MainActor final class FalseSamples: SamplePlayer {
    private(set) var played: [Int] = [], ended: (() -> Void)?
    var works = true
    func play(_ wav: Data, ended: @escaping () -> Void) -> Bool { played.append(wav.count); self.ended = ended; return works }
    func stop() { ended = nil }
}

/// A Mac that does what the test says. Nothing here opens a microphone, presses a key, uses the clipboard of the person or shows a question of macOS.
@MainActor final class FalseMac {
    var microphoneAllowed: Bool? = true, accessibilityAllowed = true, pasteFails = false, app: String? = "Notes"
    /// How often the app took the microphone.
    var takes = 0
    /// How often the app began to listen to a hotkey.
    var listens = 0
    var players: [FalsePlayer] = []
    let samples = FalseSamples()
    var tone = Tone(), hotkeys: [String: HotkeyListener] = [:], escape: (() -> Void)?
    /// What the app did, in its order.
    var done: [String] = []
    let board = NSPasteboard(name: NSPasteboard.Name("openstyle-test-\(UUID().uuidString)"))

    var devices: Devices {
        Devices(
            microphone: { self.takes += 1; self.tone = Tone(); self.tone.error = self.microphoneError; return self.tone },
            player: { let new = FalsePlayer(); self.players.append(new); return new },
            samples: { self.samples },
            microphoneAllowed: { self.microphoneAllowed },
            askForMicrophone: { self.done.append("ask"); self.microphoneAllowed = true; return true },
            accessibilityAllowed: { self.accessibilityAllowed },
            openSettings: { self.done.append("settings \($0)") },
            listen: { key, listener in self.listens += 1; self.hotkeys[key] = listener; return { self.hotkeys[key] = nil } },
            escape: { action in self.escape = action; return { self.escape = nil } },
            paste: {
                if self.pasteFails { throw CoreError.Setup(text: "no permission") }
                try? await Task.sleep(for: self.pasteTakes)
                self.done.append("paste " + (self.board.string(forType: .string) ?? ""))
            },
            board: board,
            holdSound: { self.done.append("hold \($0)") },
            releaseSound: { try? await Task.sleep(for: self.releaseTakes); self.done.append("release") },
            cue: { self.done.append("cue \($0)") },
            appInFront: { self.app },
            openApps: { self.apps },
            open: { self.done.append("open \($0.lastPathComponent)") },
            chooseFile: { _, _ in self.done.append("choose"); return self.file }
        )
    }
    var microphoneError: Error?
    /// What the person chooses in the panel of macOS.
    var file: URL?
    var apps = [OpenApp(name: "Finder", url: URL(fileURLWithPath: "/System/Library/CoreServices/Finder.app")), OpenApp(name: "Linear", url: nil)]
    /// How long the helpers for the paste and for the end of a hold need.
    var pasteTakes = Duration.zero, releaseTakes = Duration.zero
}

/// One app with its own data folder, false server, false Mac and secrets.
@MainActor final class Screen {
    let fake: Fake, dir: URL, secrets = MemorySecrets(), app = AppDelegate(), mac = FalseMac()

    /// `programs`: false helpers, for example the recorder of a meeting.
    init(_ programs: Programs = Programs()) throws {
        fake = try Fake()
        dir = FileManager.default.temporaryDirectory.appending(path: "os-\(UUID().uuidString.prefix(8))") // short: the path of a socket has at most 103 bytes
        try app.begin(dir, secrets, mac.devices, programs)
        app.model.finishSetup() // SetupTests looks at the first run
    }

    func close() {
        app.model.flow.cancel()
        app.window?.orderOut(nil)
        app.tray.panel.close()
        mac.board.releaseGlobally()
        fake.stop()
        try? FileManager.default.removeItem(at: dir)
    }
}

extension Screen {
    var model: AppModel { app.model }
    var flow: DictationFlow { app.model.flow }

    func use(_ kind: ModelKind, _ name: String) throws {
        let server = try app.core.addServer(address: fake.url.absoluteString, key: nil)
        try app.core.setDefaultModel(kind: kind, model: ModelChoice(provider: "server", id: "server/\(server)/\(name)", name: name))
        model.refresh()
    }

    /// Changes the database next to the app.
    func sql(_ text: String) throws {
        let p = Process(), input = Pipe(), faults = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        p.standardError = faults
        p.arguments = [dir.appending(path: "openstyle-native.sqlite").path]
        p.standardInput = input
        try p.run()
        input.fileHandleForWriting.write(Data((".timeout 2000\nPRAGMA trusted_schema = ON;\n" + text + ";").utf8))
        try input.fileHandleForWriting.close()
        let fault = String(decoding: faults.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        p.waitUntilExit()
        XCTAssertEqual(p.terminationStatus, 0, fault)
    }

    /// Waits until the app is in a state. The test fails after the limit.
    func until(_ what: String, _ limit: Duration = .seconds(10), file: StaticString = #filePath, line: UInt = #line, _ ready: () -> Bool) async {
        let start = ContinuousClock.now
        while !ready() {
            guard start.duration(to: .now) < limit else { return XCTFail("not \(what)", file: file, line: line) }
            try? await Task.sleep(for: .milliseconds(5))
        }
    }

    /// Waits until Rust has read the settings of the dictation. Before that, a change also counts for it.
    func atWork() async { await until("at work") { self.app.core.dictationStatus().phase != .idle } }

    /// Holds the hotkey, speaks, and lets it go.
    func dictate(_ hotkey: String = "Control+Alt", seconds: Double = 1) async {
        let count = mac.takes
        mac.hotkeys[hotkey]?.down()
        await until("open") { self.mac.takes == count + 1 && self.mac.tone.receive != nil && self.flow.phase == .listening }
        mac.tone.play(seconds: seconds, rate: 48_000, levels: [0.4])
        try? await Task.sleep(for: .milliseconds(300)) // a shorter hold is no dictation
        mac.hotkeys[hotkey]?.up()
        await until("up") { self.flow.phase != .listening }
    }
}

extension Screen {
    /// A WAV file with one second of silence.
    func sound(_ id: String, _ files: [String] = ["mic.wav", "system.wav"]) throws -> String {
        let folder = dir.appending(path: "meetings/\(id)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        func bytes<T: FixedWidthInteger>(_ n: T) -> Data { withUnsafeBytes(of: n.littleEndian) { Data($0) } }
        let size: UInt32 = 32_000
        var wav = Data("RIFF".utf8) + bytes(size + 36) + Data("WAVEfmt ".utf8) + bytes(UInt32(16)) + bytes(UInt16(1)) + bytes(UInt16(1))
        wav += bytes(UInt32(16_000)) + bytes(UInt32(32_000)) + bytes(UInt16(2)) + bytes(UInt16(16)) + Data("data".utf8) + bytes(size) + Data(count: Int(size))
        for file in files { try wav.write(to: folder.appending(path: file)) }
        return folder.path
    }
}

/// What VoiceOver finds in a view. The tests press the controls through it, so a control without a name fails.
@MainActor struct Voice {
    /// The elements of SwiftUI have the methods, but they do not declare the protocol.
    let element: AnyObject
    var role: NSAccessibility.Role? { element.accessibilityRole?() ?? nil }
    var label: String { [text("accessibilityLabel"), text("accessibilityTitle")].first { !$0.isEmpty } ?? "" }
    var value: String { text("accessibilityValue") }
    /// SwiftUI sometimes gives an attributed text.
    private func text(_ name: String) -> String {
        guard element.responds(to: Selector((name))) else { return "" }
        let found = element.perform(Selector((name)))?.takeUnretainedValue()
        return (found as? NSAttributedString)?.string ?? found as? String ?? ""
    }
    var enabled: Bool { element.isAccessibilityEnabled?() ?? true }
    var isControl: Bool { role.map(Self.controls.contains) == true }
    var expanded: Bool { (element.value(forKey: "accessibilityValue") as? NSNumber)?.boolValue ?? false }
    func increment() -> Bool { element.accessibilityPerformIncrement?() ?? false }
    func decrement() -> Bool { element.accessibilityPerformDecrement?() ?? false }
    func press() -> Bool { element.accessibilityPerformPress?() ?? false }
    /// On the screen.
    var frame: NSRect { element.accessibilityFrame?() ?? .zero }

    static func all(_ root: AnyObject) -> [Voice] {
        if root is NSScroller { return [] } // its buttons are of macOS
        // SwiftUI makes its elements only for an app that VoiceOver looks at.
        // The rows and cells of a table of AppKit give what is in them only through the older interface, which VoiceOver uses.
        let old = NSSelectorFromString("accessibilityAttributeValue:")
        let kind = String(describing: type(of: root)), isOld = (kind.contains("TableRow") || kind.contains("TableViewCell")) && root.responds(to: old)
        let children = (isOld ? root.perform(old, with: NSAccessibility.Attribute.children.rawValue)?.takeUnretainedValue() as? [Any] : root.accessibilityChildren?() ?? nil) ?? []
        return [Voice(element: root)] + children.flatMap { all($0 as AnyObject) }
    }
    static let controls: Set<NSAccessibility.Role> = [.button, .textField, .checkBox, .popUpButton, .menuButton, .link, .slider, .radioButton]
    static func turn(on: Bool) { NSApp.accessibilitySetValue(on, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")) }
}

extension NSView {
    @MainActor func settle() { layoutSubtreeIfNeeded(); RunLoop.main.run(until: Date(timeIntervalSinceNow: 0.15)); layoutSubtreeIfNeeded() }
    @MainActor var voices: [Voice] { Voice.turn(on: true); settle(); return Voice.all(self) }

    @MainActor func press(_ label: String, file: StaticString = #filePath, line: UInt = #line) {
        guard let found = voices.first(where: { $0.label == label && $0.isControl && $0.enabled }) else {
            return XCTFail("no control “\(label)” in \(voices.filter(\.isControl).map(\.label))", file: file, line: line)
        }
        XCTAssertTrue(found.press(), label, file: file, line: line)
        settle()
    }

    /// A picture in light and in dark, for the review of the design keeper: OPENSTYLE_EVIDENCE=<folder> scripts/screens
    @MainActor func picture(_ name: String) throws {
        guard let folder = ProcessInfo.processInfo.environment["OPENSTYLE_EVIDENCE"] else { return }
        for (look, mode) in [(NSAppearance.Name.aqua, "light"), (.darkAqua, "dark")] {
            window?.appearance = NSAppearance(named: look)
            settle()
            let image = try XCTUnwrap(bitmapImageRepForCachingDisplay(in: bounds))
            cacheDisplay(in: bounds, to: image)
            try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
            try XCTUnwrap(image.representation(using: .png, properties: [:])).write(to: URL(fileURLWithPath: folder).appending(path: "\(name)-\(mode).png"))
        }
        window?.appearance = nil
    }
}
