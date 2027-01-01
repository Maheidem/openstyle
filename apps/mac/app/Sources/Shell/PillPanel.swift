import AppKit
import OpenstyleDesignSystem
import SwiftUI

/// The window of the Voice Pill and of the Meeting Capsule: transparent, over all apps, and it never takes the keyboard. It stays until both say that their last motion is over.
@MainActor final class PillPanel {
    private final class Panel: NSPanel { override var canBecomeKey: Bool { false } }
    /// The first click does its action, also when another app is in front.
    private final class PillHost: NSHostingView<PillView> { override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true } }

    /// Room for the failure card. Clicks go through the empty part.
    private static let size = NSSize(width: 360, height: 200)
    private(set) var panel: NSPanel?
    private let flow: DictationFlow, meeting: MeetingFlow

    init(_ flow: DictationFlow, _ meeting: MeetingFlow) {
        (self.flow, self.meeting) = (flow, meeting)
        flow.onShow = { [weak self] in self?.changed($0) }
        meeting.onShow = { [weak self] in self?.changed($0) }
    }

    /// A dictation can come and go while a meeting is recorded.
    private func changed(_ on: Bool) {
        if on { show() } else if flow.phase == nil, meeting.capsule == nil { hide() }
    }

    /// In the middle of the lower edge of the screen with the pointer.
    static func frame(_ screens: [(all: NSRect, free: NSRect)], pointer: NSPoint) -> NSRect {
        let free = (screens.first { NSMouseInRect(pointer, $0.all, false) } ?? screens.first)?.free ?? .zero
        return NSRect(x: free.midX - size.width / 2, y: free.minY, width: size.width, height: size.height)
    }

    private func show() {
        let place = Self.frame(NSScreen.screens.map { ($0.frame, $0.visibleFrame) }, pointer: NSEvent.mouseLocation)
        if let panel { return panel.setFrame(place, display: true) }
        let panel = Panel(contentRect: place, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        panel.isOpaque = false
        panel.hasShadow = false
        panel.backgroundColor = .clear
        panel.hidesOnDeactivate = false
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.contentView = PillHost(rootView: PillView(flow: flow, meeting: meeting))
        self.panel = panel
        panel.orderFrontRegardless()
    }

    private func hide() {
        panel?.orderOut(nil)
        panel?.contentView = nil
        panel = nil
    }
}

struct PillView: View {
    let flow: DictationFlow, meeting: MeetingFlow

    static let texts = OSVoicePill.Texts(listening: "Listening", silent: "No audio from your microphone", transcribing: "Transcribing", delivered: "Dictation delivered", cancel: "Cancel dictation", dismiss: "Dismiss", retry: "Retry")
    static let meeting = OSMeetingCapsule.Texts(recording: "Recording a meeting", paused: "The meeting is paused", stopping: "Saving the meeting", pause: "Pause", resume: "Resume", stop: "Stop the meeting")

    var body: some View {
        VStack(spacing: OSSpace.space2) {
            Spacer(minLength: 0)
            if let phase = meeting.capsule {
                OSMeetingCapsule(phase: phase, seconds: meeting.seconds, problem: meeting.problem, texts: Self.meeting, onPause: { meeting.pause() }, onResume: { meeting.resume() }, onStop: { meeting.stop() }, onEnd: { meeting.hidden() })
            }
            if let phase = flow.phase {
                OSVoicePill(phase: phase, levels: flow.levels, silent: flow.silent, seconds: flow.seconds, language: flow.language, status: flow.status, texts: Self.texts, onCancel: { flow.cancel() }, onRetry: flow.canRetry ? { flow.retry() } : nil, onEnd: { flow.ended() })
            }
        }
        .padding(.bottom, OSSpace.space2)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
