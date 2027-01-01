import Foundation
import Observation
import OpenstyleDesignSystem
import os

/// From the hotkey to the text in the other app. The Voice Pill shows this state. It belongs to the app and not to a window, so a dictation goes on when the main window closes.
@MainActor @Observable final class DictationFlow {
    /// `nil`: no pill.
    private(set) var phase: OSVoicePillPhase? { didSet { if (phase == nil) != (oldValue == nil) { onShow(phase != nil) } } }
    private(set) var levels: [Double] = []
    private(set) var silent = false
    private(set) var seconds = 0
    private(set) var language: String?
    private(set) var status: OSVoicePillStatus?
    /// The last dictation can run again.
    private(set) var canRetry = false
    var recording: Bool { phase == .listening }

    @ObservationIgnored var onShow: (Bool) -> Void = { _ in }
    /// The history has a new row.
    @ObservationIgnored var onSaved: () -> Void = {}

    /// One recording that runs.
    private final class Take {
        let options: DictationOptions, shown: String?, began = ContinuousClock.now
        var session: DictationSession?, meter = Meter()
        /// Sound can come. The time counts from here.
        var open: ContinuousClock.Instant?
        init(_ options: DictationOptions, _ shown: String?) { (self.options, self.shown) = (options, shown) }
    }

    private struct Job {
        let id = UUID(), session: DictationSession, options: DictationOptions, shown: String?
        let work: Task<Dictation, Error>
    }

    private static let log = Logger(subsystem: Bundle.main.bundleIdentifier ?? "openstyle", category: "dictation")
    /// How long a key can stay down: after it, the key-up is lost.
    static let longest: Duration = .seconds(300)
    private let core: OpenstyleCore, devices: Devices, output: TextOutput
    @ObservationIgnored private var take: Take?
    @ObservationIgnored private var jobs: [Job] = []
    @ObservationIgnored private var failed: Job?
    /// Brings the texts to the other app. A cancelled one can still be at its end, and the next one waits for it.
    @ObservationIgnored private var delivery: Task<Void, Never>?
    @ObservationIgnored private var delivers = false
    /// The language of the hotkey that is down. The outer `nil`: no hotkey is down.
    @ObservationIgnored private var holder: String??
    @ObservationIgnored private var clock: Task<Void, Never>?
    @ObservationIgnored private var expiry: Task<Void, Never>?
    /// The changes of the sound of other apps, one after the other: a give-back never comes into the next recording.
    @ObservationIgnored private var sound: Task<Void, Never>?
    @ObservationIgnored private var holdsSound = false
    @ObservationIgnored private var workingSince = ContinuousClock.now

    init(_ core: OpenstyleCore, _ devices: Devices, _ output: TextOutput) { (self.core, self.devices, self.output) = (core, devices, output) }

    // MARK: the keys

    /// `language`: that of a language hotkey. The hotkey that starts a dictation also ends it.
    func key(down: Bool, language: String?) {
        if setting("hotkey_mode") == "toggle" {
            if down { toggle(language) }
        } else if down {
            guard holder == nil else { return }
            holder = .some(language)
            start(language)
        } else if holder == .some(language) {
            holder = nil
            finish()
        }
    }

    func toggle(_ language: String? = nil) { if take != nil { finish() } else { start(language) } }

    // MARK: the recording

    func start(_ language: String? = nil) {
        guard take == nil else { return }
        expiry?.cancel()
        (failed, canRetry) = (nil, false)
        guard devices.microphoneAllowed() == true else {
            return fail("Openstyle cannot hear you", "Turn on the microphone for Openstyle in System Settings.")
        }
        let context = devices.appInFront().flatMap { try? JSONEncoder().encode(["app": $0]) }
        let take = Take(DictationOptions(language: language, appContext: context.map { String(decoding: $0, as: UTF8.self) }), language?.uppercased())
        self.take = take
        (levels, silent, seconds, self.language) = ([], false, 0, take.shown)
        phase = .listening
        run()
        if setting("sound_enabled") != "false" { devices.cue(.start) }
        if let how = heldSound {
            holdsSound = true
            changeSound { await self.devices.holdSound(how) }
        }
        // The first start of a microphone takes some time. The main thread stays free.
        let (core, source) = (core, devices.microphone())
        Task {
            let opened = await Task.detached {
                Result {
                    let session = try DictationSession(core, from: source, take.options) { chunk in DispatchQueue.main.async { MainActor.assumeIsolated { [weak self] in self?.heard(chunk, take) } } }
                    try session.start()
                    return session
                }
            }.value
            switch opened {
            // The key was up before the microphone was open.
            case let .success(session) where self.take !== take: await Task.detached { session.cancel() }.value
            case let .success(session): (take.session, take.open) = (session, .now)
            case .failure where self.take !== take: break
            case let .failure(error):
                giveBackSound()
                self.take = nil
                fail("The recording did not start", (error as? AudioError) == .noMicrophone ? "No microphone is connected." : "The microphone did not open. Try again.")
            }
        }
    }

    private func heard(_ chunk: Data, _ take: Take) {
        guard self.take === take else { return }
        take.meter.take(chunk)
        (levels, silent) = (take.meter.levels, take.meter.silence > 1.6)
    }

    func finish() {
        guard let take else { return }
        (self.take, holder) = (nil, nil)
        giveBackSound(cue: true)
        guard let session = take.session, let open = take.open, open.duration(to: .now) >= .milliseconds(250) else {
            // Too short to say something. An older dictation can still be at work.
            if let session = take.session { Task.detached { session.cancel() } }
            phase = jobs.isEmpty ? .quiet : .transcribing
            return
        }
        add(session, take.options, take.shown) { try await session.finish(take.options) }
    }

    /// The person does not want it: the recording, and all that is still at work.
    func cancel() {
        guard phase != nil else { return }
        expiry?.cancel()
        if let take {
            (self.take, holder) = (nil, nil)
            giveBackSound()
            if let session = take.session { Task.detached { session.cancel() } }
        }
        delivery?.cancel()
        delivers = false
        for job in jobs { job.work.cancel(); job.session.cancel() }
        failed?.session.cancel()
        (jobs, failed, canRetry) = ([], nil, false)
        phase = .cancelled
    }

    func retry() {
        guard let job = failed else { return }
        expiry?.cancel()
        (failed, canRetry) = (nil, false)
        language = job.shown
        add(job.session, job.options, job.shown) { try await job.session.transcribe(job.options) }
    }

    /// The last motion of the pill is over.
    func ended() { if phase == .delivered || phase == .cancelled || phase == .quiet { phase = nil } }

    // MARK: the work

    private func add(_ session: DictationSession, _ options: DictationOptions, _ shown: String?, _ work: @escaping @Sendable () async throws -> Dictation) {
        jobs.append(Job(session: session, options: options, shown: shown, work: Task.detached(operation: work)))
        (phase, workingSince) = (.transcribing, .now)
        run()
        guard !delivers else { return }
        delivers = true
        let old = delivery
        delivery = Task {
            await old?.value
            await deliver()
        }
    }

    /// One after the other, in the order of the recordings, and never while the person speaks.
    private func deliver() async {
        while !Task.isCancelled, let job = jobs.first {
            let result = await job.work.result
            while take != nil, !Task.isCancelled { try? await Task.sleep(for: .milliseconds(20)) }
            if Task.isCancelled { return }
            var end = OSVoicePillPhase.quiet
            switch result {
            case let .success(done):
                if done.historyId != nil { onSaved() }
                if !done.text.isEmpty { end = await put(done.text) }
            case let .failure(error):
                if case let CoreError.Transcription(_, detail) = error { Self.log.error("transcription failed: \(detail, privacy: .private)") }
                // Its sound stays, so that the person can try again.
                (failed, end) = (job, .failed(title: "Transcription failed", message: Self.words(error)))
            }
            if Task.isCancelled { return }
            jobs.removeFirst()
            guard jobs.isEmpty, take == nil else { continue }
            delivers = false // before the phase: a retry can come at once
            if case let .failed(title, message) = end { fail(title, message) } else if failed != nil { fail("Transcription failed", "One of your dictations gave no text.") } else if phase == .transcribing { phase = end } // the card of a newer start that failed stays
        }
        if !Task.isCancelled { delivers = false }
    }

    private func put(_ text: String) async -> OSVoicePillPhase {
        if setting("output_mode") == "clipboard" {
            output.copy(text)
            return .delivered
        }
        do {
            try await output.paste(text)
            return .delivered
        } catch is CancellationError {
            return .cancelled
        } catch {
            return .failed(title: "The text is on the clipboard", message: "Openstyle could not paste it. Press ⌘V.")
        }
    }

    static func words(_ error: Error) -> String {
        switch error {
        case let CoreError.Setup(text), let CoreError.Transcription(text, _), let CoreError.Database(text), let CoreError.Invalid(text), let CoreError.Conflict(text), let CoreError.Helper(text), let CoreError.DataDir(text): text
        default: "Something went wrong. Try again."
        }
    }

    private func fail(_ title: String, _ message: String) {
        expiry?.cancel() // of an older card
        canRetry = failed != nil
        phase = .failed(title: title, message: message)
        expiry = Task {
            guard (try? await Task.sleep(for: .seconds(9))) != nil, case .failed = phase else { return }
            (failed, canRetry) = (nil, false)
            phase = .cancelled
        }
    }

    // MARK: what the pill shows

    /// While the pill records or works, looks at the clock and at the core.
    private func run() {
        guard clock == nil else { return }
        clock = Task {
            while phase == .listening || phase == .transcribing {
                if let take {
                    seconds = take.open.map { Int($0.duration(to: .now).components.seconds) } ?? 0
                    if holder != nil, take.began.duration(to: .now) > Self.longest { finish() }
                }
                let now = shownStatus()
                if status != now { status = now }
                try? await Task.sleep(for: .milliseconds(100))
            }
            (clock, status) = (nil, nil)
        }
    }

    /// The wait for a local model has a name when it is long.
    private func shownStatus() -> OSVoicePillStatus? {
        if phase == .transcribing, workingSince.duration(to: .now) > .seconds(3), core.dictationStatus().loading { return .working("Warming up local model…") }
        return jobs.count > 1 ? .waiting(jobs.count, "\(jobs.count) dictations are at work") : nil
    }

    // MARK: settings

    private func setting(_ key: String) -> String? { (try? core.setting(key: key)) ?? nil }

    /// The new setting first, then the two old ones.
    private var heldSound: HeldSound? {
        switch setting("audio_playback_mode") {
        case "duck": .duck
        case "pause": .pause
        case nil where setting("pause_playback_while_recording") == "true": .pause
        case nil where setting("audio_ducking_enabled") == "true": .duck
        default: nil
        }
    }

    private func changeSound(_ change: @escaping @MainActor () async -> Void) {
        let old = sound
        sound = Task {
            await old?.value
            await change()
        }
    }

    /// The tone comes after the volume, or nobody hears it.
    private func giveBackSound(cue: Bool = false) {
        let (held, plays) = (holdsSound, cue && setting("sound_enabled") != "false")
        holdsSound = false
        guard held else { return plays ? devices.cue(.stop) : () }
        changeSound { [devices] in
            await devices.releaseSound()
            if plays { devices.cue(.stop) }
        }
    }

    /// Before the app ends: cancels, and returns when nothing of it can touch another app any more.
    func stop() async {
        cancel()
        await delivery?.value
        await sound?.value
    }
}
