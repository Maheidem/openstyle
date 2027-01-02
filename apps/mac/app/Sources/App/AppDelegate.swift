import AppKit
import OpenstyleDesignSystem
import SwiftUI

/// Makes the app and its windows. The state is in AppModel.
@MainActor final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private(set) var core: OpenstyleCore!
    private(set) var model: AppModel!
    private(set) var window: NSWindow?
    private(set) var pill: PillPanel!
    private(set) var tray: Tray!
    private(set) var bubble: AskBubble!
    private(set) var watch: Timer?
    /// Of the last window, for the next one.
    private var frame: NSRect?

    static var testing: Bool { ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil }
    static var version: String { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "" }

    nonisolated static func value(_ key: String, in arguments: [String] = CommandLine.arguments) -> String? {
        guard let i = arguments.firstIndex(of: key), arguments.indices.contains(i + 1) else { return nil }
        return arguments[i + 1]
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        if Self.testing { return } // each test calls begin with its own folder
        guard let folder = Self.value("--data").map({ URL(fileURLWithPath: $0) }) ?? Programs.usualFolder else {
            return stop("Give a data folder: Openstyle --data <folder>. There is no default folder in this build.")
        }
        do { try begin(folder, KeychainSecrets(folder), .mac(), .inTheApp(folder)) } catch { return stop(error.localizedDescription) }
        NSApp.mainMenu = Menus.make(self)
        tray.addToMenuBar()
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.model?.meeting.woke() } }
        watchPermissions()
    }

    /// macOS does not tell when the person gives a permission.
    func watchPermissions() {
        watch = Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in MainActor.assumeIsolated {
            if let model = self?.model, !model.ready { model.refresh() }
        } }
    }

    func applicationDidBecomeActive(_ notification: Notification) { model?.comeBack(); model?.meeting.look() }

    /// The app lives in the menu bar.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool { openWindow(); return false }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard model != nil else { return .terminateNow }
        Task { await end(); sender.reply(toApplicationShouldTerminate: true) }
        return .terminateLater
    }

    /// A field gives its text to the model when it loses the focus. Then the model saves, and all processes stop: a local model holds gigabytes, and the Whisper server does not see that the app is gone.
    func end() async {
        watch?.invalidate()
        watch = nil
        window?.makeFirstResponder(nil)
        await model.stop()
        let core = core!
        await Task.detached { core.stop() }.value
    }

    /// The signed copy of sqlite-vec in this app.
    nonisolated static var vec0: String { Bundle.main.privateFrameworksURL!.appending(path: "vec0.dylib").path }

    // The tests give their own programs, or none.
    func begin(_ dir: URL, _ secrets: SecretStore, _ devices: Devices, _ programs: Programs = Programs()) throws {
        core = try OpenstyleCore(dataDir: dir.path, vec0: Self.vec0, programs: programs, secrets: secrets)
        model = AppModel(core, devices)
        model.showTheme()
        window = nil // it would show the old model
        model.openWindow = { [weak self] in self?.openWindow() }
        model.hasWindow = { [weak self] in self?.window != nil }
        pill = PillPanel(model.flow, model.meeting)
        bubble = AskBubble(model)
        tray = Tray(model) { NSApp.terminate(nil) }
        openWindow()
    }

    func openWindow() {
        if window == nil {
            let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1_080, height: 720), styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
            w.title = "Openstyle"
            w.titleVisibility = .hidden
            w.titlebarAppearsTransparent = true
            w.isMovableByWindowBackground = true
            w.isReleasedWhenClosed = false
            w.isOpaque = false // for the blur of OSPaneBackground
            w.backgroundColor = .clear
            w.contentMinSize = NSSize(width: 760, height: 480)
            w.contentView = NSHostingView(rootView: MainView(app: model))
            w.center()
            if let frame { w.setFrame(frame, display: false) }
            w.delegate = self
            window = w
        }
        NSApp.activate()
        window?.makeKeyAndOrderFront(nil)
    }

    /// The views go too, so that nothing in them works on without a window, for example the recorder of a shortcut. All state is in AppModel.
    func windowWillClose(_ notification: Notification) {
        guard let closed = notification.object as? NSWindow, closed === window else { return }
        closed.makeFirstResponder(nil) // a field gives its text to the model
        model.meetings.page?.quiet() // without the window, nobody could stop it
        frame = closed.frame
        closed.contentView = NSView()
        window = nil
    }

    @objc func go(_ item: NSMenuItem) { Page(rawValue: item.tag).map(model.open) }

    private func stop(_ text: String) {
        FileHandle.standardError.write(Data((text + "\n").utf8))
        exit(2)
    }
}
