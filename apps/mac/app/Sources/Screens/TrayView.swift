import OpenstyleDesignSystem
import SwiftUI

/// The content of the panel of the menu bar.
struct TrayView: View {
    let app: AppModel
    let close: () -> Void, quit: () -> Void

    var body: some View {
        let flow = app.flow
        HStack(spacing: OSSpace.space2) {
            OSMark(size: 36)
            VStack(alignment: .leading, spacing: 0) {
                Text("Openstyle").osText(.title, OSColor.Neutral.foreground)
                Text(app.hint).osText(.caption, OSColor.Neutral.mutedForeground)
            }
            Spacer(minLength: 0)
            if flow.recording { OSLiveBadge("Dictating") } else if app.meeting.phase == .recording { OSLiveBadge("Recording") } else if app.meeting.phase == .paused { OSBadge("Paused", tone: .warning) } else { OSBadge(app.ready ? "Ready" : "Set up", tone: app.ready ? .neutral : .warning) }
        }
        if flow.recording {
            HStack(spacing: OSSpace.space3) {
                OSEqualizer()
                OSTimer(seconds: flow.seconds)
                Spacer(minLength: 0)
                OSStopButton("Stop") { flow.finish() }
            }
        } else if app.ready {
            // The panel goes away, so that the text goes to the app in front.
            OSButton("Start dictation", symbol: .mic, kind: .primary, size: .lg, wide: true) { close(); flow.start() }
        } else {
            OSButton("Finish setup", kind: .primary, size: .lg, wide: true) { close(); app.open(.home) }
        }
        meeting
        HStack {
            OSEyebrow("Recent dictations")
            Spacer(minLength: 0)
            if !app.dictations.recent.isEmpty { OSLink("View all") { close(); app.open(.dictations) } }
        }
        if app.dictations.recent.isEmpty {
            Text("Your dictations show here.").osText(.body, OSColor.Neutral.mutedForeground)
        } else {
            OSList {
                ForEach(app.dictations.recent.prefix(3)) { entry in
                    OSRow(entry.text, note: DictationsModel.moment(entry)) { EmptyView() } trailing: { OSCopyButton("Copy dictation", done: "Copied") { app.output.copy(entry.text) } }
                }
            }
        }
        HStack(spacing: OSSpace.space1) {
            Text("Openstyle \(AppDelegate.version)").osText(.caption, OSColor.Neutral.mutedForeground)
            Spacer(minLength: 0)
            OSIconButton("Open Openstyle", symbol: .appWindow) { close(); app.open(app.page) }
            OSIconButton("Quit Openstyle", symbol: .quit) { quit() }
        }
    }

    @ViewBuilder private var meeting: some View {
        let flow = app.meeting
        switch flow.phase {
        case .idle, .starting:
            OSButton("Record a meeting", symbol: .meetings, size: .lg, loading: flow.phase == .starting, wide: true) { close(); flow.start(in: nil) }.disabled(flow.phase == .starting)
            if let fault = flow.fault { OSNotice(fault, tone: .destructive) }
        case .recording, .paused:
            HStack(spacing: OSSpace.space3) {
                OSEqualizer(paused: flow.phase == .paused)
                OSTimer(seconds: flow.seconds)
                Spacer(minLength: 0)
                if flow.phase == .paused {
                    OSIconButton("Resume the meeting", symbol: .play) { flow.resume() }.disabled(flow.changes)
                    OSButton("Stop meeting", symbol: .stop, size: .sm) { flow.stop() }
                } else {
                    OSIconButton("Pause the meeting", symbol: .pause) { flow.pause() }.disabled(flow.changes)
                    OSStopButton("Stop meeting") { flow.stop() }
                }
            }
            if let problem = flow.problem { OSNotice(problem, tone: .warning) }
        case .saving: HStack(spacing: OSSpace.space2) { OSSpinner(); Text("Saving the meeting").osText(.label, OSColor.Neutral.foreground) }
        }
    }
}
