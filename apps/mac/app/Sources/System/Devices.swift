import AppKit
import AVFoundation
import OpenstyleDesignSystem

enum Permission: String { case microphone = "Privacy_Microphone", accessibility = "Privacy_Accessibility", calendar = "Privacy_Calendars" }

struct OpenApp: Hashable { let name: String, url: URL? }

/// All that touches the Mac outside this app. The tests put their own functions here, so they never open a microphone, press a key, or show a question of macOS.
@MainActor struct Devices {
    var microphone: () -> AudioSource
    var player: @MainActor () -> SoundPlayer
    var samples: @MainActor () -> SamplePlayer
    /// `nil`: macOS has not asked the person yet.
    var microphoneAllowed: () -> Bool?
    var askForMicrophone: () async -> Bool
    /// The hotkeys and the paste need it.
    var accessibilityAllowed: () -> Bool
    var openSettings: (Permission) -> Void
    /// Gives a function that stops the hotkey.
    var listen: (String, HotkeyListener) -> () -> Void
    /// Calls back for Escape in each app, until the given function runs.
    var escape: (@escaping () -> Void) -> () -> Void
    /// Presses Command and V in the app in front.
    var paste: () async throws -> Void
    var board: NSPasteboard
    var holdSound: (HeldSound) async -> Void
    var releaseSound: () async -> Void
    var cue: (Cue) -> Void
    var appInFront: () -> String?
    /// The apps with a window, without this one.
    var openApps: () -> [OpenApp]
    /// A folder, or a page of the web.
    var open: (URL) -> Void
    /// The file that the person chose: the words above the files, and the endings. `nil` after a cancel.
    var chooseFile: (String, [String]) async -> URL?

    static func mac() -> Devices {
        let helpers = Helpers(folder: Bundle.main.bundleURL.appending(path: "Contents/Helpers").path)
        let cues = Cues()
        return Devices(
            microphone: { Microphone() },
            player: { MacPlayer() },
            samples: { MacSamplePlayer() },
            microphoneAllowed: {
                switch AVCaptureDevice.authorizationStatus(for: .audio) {
                case .authorized: true
                case .notDetermined: nil
                default: false
                }
            },
            askForMicrophone: { await AVCaptureDevice.requestAccess(for: .audio) },
            accessibilityAllowed: { AXIsProcessTrusted() },
            openSettings: { NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?\($0.rawValue)")!) },
            listen: { accelerator, listener in
                let hotkey = helpers.listen(accelerator: accelerator, listener: listener)
                return { hotkey.stop() }
            },
            escape: { action in
                let key = EscapeKey(action)
                return { key.stop() }
            },
            paste: { try await helpers.paste() },
            board: .general,
            holdSound: { await helpers.holdSound(how: $0) },
            releaseSound: { await helpers.releaseSound() },
            cue: { cues.play($0) },
            appInFront: { NSWorkspace.shared.frontmostApplication?.localizedName },
            openApps: {
                let all = NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular && $0 != .current }
                return all.compactMap { app in app.localizedName.map { OpenApp(name: $0, url: app.bundleURL) } }.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            },
            open: { NSWorkspace.shared.open($0) },
            chooseFile: { try? await OSFilePanel.open(message: $0, extensions: $1).first }
        )
    }
}

/// The calls of the hotkey helper, on the main thread and in their order.
final class HotkeyCalls: HotkeyListener {
    private let onKey: @MainActor (Bool) -> Void, onFault: @MainActor (String?) -> Void

    init(key: @escaping @MainActor (Bool) -> Void, fault: @escaping @MainActor (String?) -> Void) { (onKey, onFault) = (key, fault) }

    func down() { DispatchQueue.main.async { MainActor.assumeIsolated { self.onKey(true) } } }
    func up() { DispatchQueue.main.async { MainActor.assumeIsolated { self.onKey(false) } } }
    func fault(text: String?) { DispatchQueue.main.async { MainActor.assumeIsolated { self.onFault(text) } } }
}
