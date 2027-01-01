import Foundation
import Observation
import OpenstyleDesignSystem

/// The recording of a meeting, from the wish to the saved sound. The capsule, the page and the tray show this state. It belongs to the app, so the recording goes on when the window closes.
@MainActor @Observable final class MeetingFlow {
    enum Phase { case idle, starting, recording, paused, saving }

    private(set) var phase = Phase.idle
    /// Without the pauses.
    private(set) var seconds = 0
    /// How loud both sources are, from 0 to 1. Zero in a pause.
    private(set) var microphone = 0.0
    private(set) var mac = 0.0
    private(set) var id: String?
    /// The recording goes on, but something is wrong.
    private(set) var problem: String?
    /// It did not start, or it ended with a fault.
    private(set) var fault: String?
    /// The permission is missing: the person can open the settings of macOS.
    private(set) var noPermission = false
    /// A pause or a resume is at work.
    private(set) var changes = false
    /// What the next recording uses. `nil`: macOS gives no list.
    private(set) var devices: MeetingDevices?
    /// Not the devices of the last meeting. The person has to say yes.
    var question: MeetingDevices? { didSet { if question != nil { onAttention() } } }
    /// `nil`: no panel. It stays until the capsule says that its last motion is over.
    private(set) var capsule: OSMeetingPhase? { didSet { if (capsule == nil) != (oldValue == nil) { onShow(capsule != nil) } } }

    var runs: Bool { phase == .recording || phase == .paused }

    @ObservationIgnored var onShow: (Bool) -> Void = { _ in }
    /// Before the microphone opens.
    @ObservationIgnored var onStart: () -> Void = {}
    /// The list of the meetings changed: a start, or an end.
    @ObservationIgnored var onChanged: () -> Void = {}
    /// The window has to show a question, or why nothing started. The panel of the menu bar is closed then.
    @ObservationIgnored var onAttention: () -> Void = {}

    /// Both are gone after `close`, so nothing can call them any more.
    @ObservationIgnored private var core: OpenstyleCore?
    @ObservationIgnored private var recording: MeetingRecording?
    private let mic: () -> Bool?
    /// The folder of the last wish, also after the question about the devices.
    @ObservationIgnored private var folder: String?
    @ObservationIgnored private var state: RecordingState?
    /// `nil`: no clock runs.
    @ObservationIgnored private(set) var clock: Task<Void, Never>?
    @ObservationIgnored private var looks: Task<Void, Never>?
    @ObservationIgnored private var starts: Task<Void, Never>?
    private var closed: Bool { core == nil }

    init(_ core: OpenstyleCore, microphoneAllowed: @escaping () -> Bool?) { (self.core, mic) = (core, microphoneAllowed) }

    /// Before a recording: which devices it would use. The person can change them in macOS at any time.
    func look() {
        guard phase == .idle, !closed else { return }
        looks?.cancel()
        looks = Task { if let found = try? await core?.meetingDevices(microphone: nil), phase == .idle, !Task.isCancelled { devices = found } }
    }

    // MARK: the start

    func start(in folder: String?) { self.folder = folder; begin(nil) }
    /// The person said yes to the devices.
    func confirm() {
        guard let key = question?.key else { return }
        question = nil
        begin(key)
    }

    private func begin(_ confirmed: String?) {
        guard phase == .idle, !closed else { return }
        (fault, problem, noPermission) = (nil, nil, false)
        // With no answer yet, macOS asks when the recording opens the microphone.
        guard mic() != false else { return refused() }
        onStart()
        phase = .starting
        let listener = Listener { [weak self] in self?.heard($0) } ended: { [weak self] in self?.ended($0) }
        let options = MeetingOptions(folder: folder, confirmed: confirmed)
        starts = Task {
            do {
                // When the app ends in the meantime, the core ends this recording by itself.
                guard let start = try await core?.startMeeting(options: options, listener: listener), !closed else { return }
                switch start {
                case let .started(recording):
                    // A fault can end it before this line.
                    guard phase == .starting || runs else { return }
                    (self.recording, id) = (recording, recording.id())
                    if phase == .starting { phase = .recording }
                    capsule = phase == .paused ? .paused : .recording
                    run()
                    onChanged()
                case let .devicesChanged(devices):
                    (phase, question, self.devices) = (.idle, devices, devices)
                }
            } catch {
                if closed { return }
                phase = .idle
                // The person can have said no to the question of macOS just now.
                if mic() == false { return refused() }
                fault = DictationFlow.words(error)
                onAttention()
            }
        }
    }

    private func refused() {
        (fault, noPermission) = ("Openstyle cannot hear you. Turn on the microphone for Openstyle in System Settings.", true)
        onAttention()
    }

    // MARK: while it runs

    private func heard(_ state: RecordingState) {
        guard phase != .idle, phase != .saving, !closed else { return }
        self.state = state
        let paused = state.pausedAt != nil
        (microphone, mac) = paused ? (0, 0) : (state.microphoneLost ? 0 : state.microphone, state.speaker)
        if state.microphoneLost { problem = "The microphone went away. The sound of the Mac is still recorded." } else if phase == .recording { problem = nil }
        if phase != .starting { show(paused) }
        tick()
    }

    private func show(_ paused: Bool) {
        phase = paused ? .paused : .recording
        capsule = paused ? .paused : .recording
    }

    private func tick() {
        guard let state else { return }
        let now = state.pausedAt ?? Int64(Date.now.timeIntervalSince1970 * 1_000)
        seconds = max(0, Int((now - state.startedAt) / 1_000))
    }

    private func run() {
        clock?.cancel()
        if closed { return clock = nil }
        clock = Task { [weak self] in
            while !Task.isCancelled {
                self?.tick()
                try? await Task.sleep(for: .milliseconds(250))
            }
        }
    }

    func pause() { change("The recording did not pause. Try again.") { try await $0.pause() } }
    func resume() { change("The microphone did not start again. Check it, then resume. You can also stop: the sound so far is saved.") { try await $0.resume() } }

    private func change(_ words: String, _ work: @escaping (MeetingRecording) async throws -> Void) {
        guard runs, !changes, recording != nil else { return }
        changes = true
        Task {
            defer { changes = false }
            guard let recording else { return }
            do { try await work(recording); if runs, !closed { problem = nil } } catch { if runs, !closed { problem = words } }
        }
    }

    /// The Mac slept.
    func woke() { recording?.woke() }

    // MARK: the end

    func stop() {
        guard runs, recording != nil else { return }
        (phase, capsule, microphone, mac) = (.saving, .stopping, 0, 0)
        rest()
        Task { _ = try? await recording?.stop() } // `ended` tells the rest
    }

    private func rest() { clock?.cancel(); clock = nil }

    /// The app ends. The core saves the recording, and nothing here asks any more. No `ended` has to come: this is the last state.
    func close() {
        (core, recording) = (nil, nil)
        looks?.cancel()
        starts?.cancel()
        reset()
        (question, capsule) = (nil, nil)
    }

    private func reset() {
        rest()
        (phase, recording, state, id, problem) = (.idle, nil, nil, nil, nil)
        (seconds, microphone, mac, changes) = (0, 0, 0, false)
    }

    private func ended(_ meeting: Meeting) {
        guard !closed else { return }
        let shown = capsule != nil
        reset()
        if let error = meeting.error { fault = error }
        if shown { capsule = .ended }
        onChanged()
        look()
    }

    /// The last motion of the capsule is over.
    func hidden() { if capsule == .ended { capsule = nil } }
}

/// The calls of Rust, on the main thread and in their order.
private final class Listener: MeetingListener {
    private let onChange: @MainActor (RecordingState) -> Void, onEnd: @MainActor (Meeting) -> Void

    init(changed: @escaping @MainActor (RecordingState) -> Void, ended: @escaping @MainActor (Meeting) -> Void) { (onChange, onEnd) = (changed, ended) }

    func changed(state: RecordingState) { DispatchQueue.main.async { MainActor.assumeIsolated { self.onChange(state) } } }
    func ended(meeting: Meeting) { DispatchQueue.main.async { MainActor.assumeIsolated { self.onEnd(meeting) } } }
}
