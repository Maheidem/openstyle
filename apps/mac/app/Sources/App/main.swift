import AppKit

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(AppDelegate.testing ? .accessory : .regular) // a test must not come to the front
    withExtendedLifetime(delegate) { app.run() }
}
