import OpenstyleDesignSystem
import SwiftUI

struct HomeView: View {
    let app: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space6) {
            OSPageHeader("Home", subtitle: "Dictate into any app, or pick up where you left off.")
            setup
            VStack(alignment: .leading, spacing: OSSpace.space3) {
                OSEyebrow("Dictation")
                Text("Dictate into any app").osText(.documentTitle, OSColor.Neutral.foreground)
                Text(app.toggles ? "Press your shortcut anywhere to start and stop dictating." : "Hold your shortcut in any text field, speak naturally, and release to paste.")
                    .osText(.body, OSColor.Neutral.mutedForeground)
                HStack(spacing: OSSpace.space2) {
                    OSIcon(.keyboard).foregroundStyle(OSColor.Neutral.mutedForeground)
                    Text("Shortcut").osText(.label, OSColor.Neutral.mutedForeground)
                    OSKeys(app.caps)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .osCard()
            VStack(alignment: .leading, spacing: OSSpace.space3) {
                HStack {
                    OSEyebrow("Recent dictations")
                    Spacer()
                    if !app.dictations.recent.isEmpty { OSLink("View all") { app.page = .dictations } }
                }
                if app.dictations.recent.isEmpty {
                    OSEmptyState("Nothing dictated yet", note: "Your dictations show up here as soon as you use your shortcut.", symbol: .mic)
                } else {
                    OSList {
                        ForEach(app.dictations.recent) { entry in
                            OSRow(entry.text, note: DictationsModel.moment(entry)) { EmptyView() } trailing: {
                                OSRowActions { OSCopyButton("Copy text", done: "Copied") { app.output.copy(entry.text) } }
                            }
                        }
                    }
                }
            }
        }
    }

    /// What is still missing before a dictation can work.
    @ViewBuilder private var setup: some View {
        if app.microphoneAllowed != true {
            OSNotice("Turn on your microphone. Dictation cannot hear you without it.", tone: .warning) {
                OSButton(app.microphoneAllowed == nil ? "Allow microphone" : "Open System Settings", size: .sm) { Task { await app.allowMicrophone() } }
            }
        }
        if !app.accessibilityAllowed {
            OSNotice("Turn on Accessibility. Your shortcut and the paste into other apps need it.", tone: .warning) {
                OSButton("Open Accessibility settings", size: .sm) { app.devices.openSettings(.accessibility) }
            }
        } else if app.hotkeyFault {
            OSNotice("Your shortcut does not work now. Openstyle tries again by itself.", tone: .destructive)
        }
        if !app.hasVoiceModel { OSNotice("No voice model is chosen, so a dictation gives no text.", tone: .warning) { OSButton("Choose a model", size: .sm) { app.page = .models } } }
    }
}
