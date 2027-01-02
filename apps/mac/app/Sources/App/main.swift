import AppKit
import OpenstyleDesignSystem

// `Openstyle --check --data <folder>`: proves that a signed build can use its database and its fonts, without a window. scripts/build runs it.
if CommandLine.arguments.contains("--check"), let dir = AppDelegate.value("--data") {
    do {
        let status = try OpenstyleCore(dataDir: URL(fileURLWithPath: dir).path, vec0: AppDelegate.vec0, programs: Programs(), secrets: MemorySecrets()).foundationStatus()
        guard OSFonts.register() else { throw CocoaError(.fileNoSuchFile) }
        let programs = Programs.inTheApp(URL(fileURLWithPath: dir))
        print("SQLite \(status.sqliteVersion), schema \(status.schemaVersion), sqlite-vec \(status.vecVersion), design system \(openstyleDesignSystemVersion)")
        print("voices \(programs.voiceModels == nil ? "missing" : "there"), ffmpeg \(programs.ffmpeg == nil ? "missing" : "there")")
        exit(0)
    } catch {
        FileHandle.standardError.write(Data("\(error)\n".utf8))
        exit(1)
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(AppDelegate.testing ? .accessory : .regular) // a test must not come to the front
    withExtendedLifetime(delegate) { app.run() }
}
