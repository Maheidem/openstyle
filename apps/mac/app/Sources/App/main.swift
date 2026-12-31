import AppKit
import OpenstyleDesignSystem

// `Openstyle --check --data <folder>`: proves that a signed build can use its database and its fonts, without a window. scripts/build runs it.
if CommandLine.arguments.contains("--check"), let dir = AppDelegate.value("--data") {
    Task.detached {
        do {
            let status = try await OpenstyleCore(dataDir: URL(fileURLWithPath: dir).path, vec0: AppDelegate.vec0, secrets: MemorySecrets()).foundationStatus()
            guard OSFonts.register() else { throw CocoaError(.fileNoSuchFile) }
            print("SQLite \(status.sqliteVersion), sqlite-vec \(status.vecVersion), design system \(openstyleDesignSystemVersion)")
            exit(0)
        } catch {
            FileHandle.standardError.write(Data("\(error)\n".utf8))
            exit(1)
        }
    }
    dispatchMain()
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(AppDelegate.testing ? .accessory : .regular) // a test must not come to the front
    withExtendedLifetime(delegate) { app.run() }
}
