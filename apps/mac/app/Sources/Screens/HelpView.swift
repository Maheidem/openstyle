import OpenstyleDesignSystem
import SwiftUI

/// The shortcuts as the person has them, and the ways to get help.
struct HelpView: View {
    let app: AppModel
    private static let pages = URL(string: "https://github.com/Maheidem/openstyle")!

    var body: some View {
        VStack(alignment: .leading, spacing: OSSpace.space5) {
            OSPageHeader("Help", subtitle: "Your shortcuts, and ways to get help.")
            OSSection("Shortcuts") {
                OSList {
                    ForEach(app.hotkeys, id: \.accelerator) { hotkey in
                        row(hotkey.language.map { "Dictation in \(app.settings.name($0))" } ?? "Dictation", app.toggles ? "Press it to start, and press it again to stop." : "Hold it while you speak.", OSHotkey(accelerator: hotkey.accelerator)?.caps)
                    }
                    row("Cancel a dictation", "Press it while you dictate.", ["Esc"])
                    if let ask = app.settings.askHotkey, ask.isOn, !ask.isTaken { row("Ask from any app", "Press it to open the small window, and again to close it.", OSHotkey(accelerator: ask.accelerator)?.caps) }
                }
                HStack { OSButton("Change in Settings", size: .sm) { app.page = .settings } }
            }
            OSSection("Pages") {
                OSList { ForEach(Page.allCases.filter { $0.key != nil }, id: \.self) { page in row(page.title, nil, ["⌘", page.key ?? ""]) } }
            }
            OSSection("Get help") {
                OSList {
                    OSRow("Report an issue", note: "Something does not work, or you miss something.") { EmptyView() } trailing: { OSLink("Open on GitHub", external: true) { app.devices.open(Self.pages.appending(path: "issues/new")) }.accessibilityLabel("Report an issue on GitHub") }
                    OSRow("Contribute", note: "Openstyle is open source. The guide says how to start.") { EmptyView() } trailing: { OSLink("Open on GitHub", external: true) { app.devices.open(Self.pages.appending(path: "blob/main/CONTRIBUTING.md")) }.accessibilityLabel("Open the guide for contributors on GitHub") }
                }
            }
            Text("Openstyle \(AppDelegate.version)").osText(.monoLabel, OSColor.Neutral.mutedForeground).textSelection(.enabled)
        }
    }

    private func row(_ title: String, _ note: String?, _ keys: [String]?) -> some View {
        OSRow(title, note: note) { EmptyView() } trailing: { if let keys { OSKeys(keys).accessibilityElement(children: .ignore).accessibilityLabel(keys.joined(separator: " ")) } }
    }
}
