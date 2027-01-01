import AppKit
import Observation
import OpenstyleDesignSystem

/// The icon of the menu bar and its panel. The panel never has the keyboard, so Escape comes from the hotkey service of macOS while it is open.
@MainActor final class Tray: NSObject {
    private let app: AppModel, quit: () -> Void
    private var item: NSStatusItem?, stopEscape: (() -> Void)?
    private(set) lazy var panel: OSTrayPanel = OSTrayPanel(onVisible: { [weak self] in self?.visible($0) }) { [weak self] in
        if let self { TrayView(app: app, close: { [weak self] in self?.panel.close() }, quit: quit) }
    }

    init(_ app: AppModel, quit: @escaping () -> Void) { (self.app, self.quit) = (app, quit) }

    /// Not in the tests: a person works on the same Mac.
    func addToMenuBar() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.target = self
        item.button?.action = #selector(toggle)
        self.item = item
        if let button = item.button { show(on: button) }
    }

    /// The icon says when something is recorded. The picture has no words, so the button gets them. It follows the state of the app by itself.
    func show(on button: NSStatusBarButton) {
        let (dictates, meets) = withObservationTracking { (app.flow.recording, app.meeting.phase == .recording) } onChange: { [weak self, weak button] in
            DispatchQueue.main.async { MainActor.assumeIsolated { if let self, let button { self.show(on: button) } } }
        }
        let words = dictates ? "Openstyle, dictating" : meets ? "Openstyle, recording a meeting" : "Openstyle"
        button.image = OSMark.menuBarImage(dictates || meets ? .recording : .idle)
        button.toolTip = words
        button.setAccessibilityLabel(words)
    }

    @objc func toggle(_ button: NSStatusBarButton) { panel.toggle(from: button) }

    private func visible(_ shown: Bool) {
        stopEscape?()
        stopEscape = shown ? app.devices.escape { [weak self] in self?.panel.close() } : nil
        if shown { app.refresh(); app.dictations.load() }
    }
}
