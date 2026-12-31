import AppKit
import OpenstyleDesignSystem

/// Phase 0: hosts the tests and proves the bridge to Rust. There is no product screen here
/// before the OpenstyleDesignSystem package exists (specs/native-mac-migration.md, section 3).
@MainActor final class AppDelegate: NSObject, NSApplicationDelegate {
    private(set) var core: OpenstyleCore!
    private(set) var window: NSWindow?

    static var testing: Bool { ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil }

    nonisolated static func value(_ key: String, in arguments: [String] = CommandLine.arguments) -> String? {
        guard let i = arguments.firstIndex(of: key), arguments.indices.contains(i + 1) else { return nil }
        return arguments[i + 1]
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if Self.testing { return } // each test calls begin with its own folder
        guard let dir = Self.value("--data") else {
            return stop("Give a data folder: Openstyle --data <folder>. There is no default folder in this build.")
        }
        do { try begin(URL(fileURLWithPath: dir), MemorySecrets()) } catch { stop(error.localizedDescription) }
    }

    /// A local model holds gigabytes, and the Whisper server does not see that the app is gone.
    func applicationWillTerminate(_ notification: Notification) { core?.stop() }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { !Self.testing }

    /// The signed copy of sqlite-vec in this app.
    nonisolated static var vec0: String { Bundle.main.privateFrameworksURL!.appending(path: "vec0.dylib").path }

    func begin(_ dir: URL, _ secrets: SecretStore, _ programs: Programs = Programs()) throws {
        core = try OpenstyleCore(dataDir: dir.path, vec0: Self.vec0, programs: programs, secrets: secrets)
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 320), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        w.title = "Openstyle Native Dev"
        w.isReleasedWhenClosed = false
        w.backgroundColor = OSColor.Neutral.background.nsColor
        w.center()
        w.makeKeyAndOrderFront(nil)
        window = w
    }

    private func stop(_ text: String) {
        FileHandle.standardError.write(Data((text + "\n").utf8))
        exit(2)
    }
}
