import Foundation
import Observation
import OpenstyleDesignSystem

/// How much the cleanup changes, and the tone for each kind of app. Each change is stored at once, but not an own prompt: that has a button.
@MainActor @Observable final class ToneModel {
    enum Tab: String, CaseIterable {
        case cleanup, personal, work, email, overall

        var title: String { [.cleanup: "Cleanup", .personal: "Personal", .work: "Work", .email: "Email", .overall: "Everything else"][self]! }
        /// Where the tone is stored. The cleanup has a strength and no tone.
        var key: String { self == .cleanup ? "cleanup_intensity" : "cleanup_\(rawValue)_tone" }
        var target: ToneTarget? { [.personal: .personal, .work: .work, .email: .email][self] }
    }

    struct Choice: Identifiable { let id: String, title: String, note: String, sample: String }

    var tab = Tab.cleanup
    private(set) var on = false
    private(set) var hasModel = false
    private(set) var modelName: String?
    private(set) var chosen: [Tab: String] = [:]
    private(set) var rules: [ToneRule] = []
    private(set) var fault: String?
    var prompt = ""
    private var savedPrompt = ""
    /// The form with the open apps.
    var addsApp = false { didSet { if addsApp { apps = devices.openApps() } } }
    private(set) var apps: [OpenApp] = []
    /// It is gone after `close`, so nothing can call it any more.
    @ObservationIgnored private var core: OpenstyleCore?
    private let devices: Devices
    static let longestPrompt = 20_000

    init(_ core: OpenstyleCore, _ devices: Devices) {
        (self.core, self.devices) = (core, devices)
        load()
        (prompt, savedPrompt) = (text("cleanup_custom_prompt") ?? "", text("cleanup_custom_prompt") ?? "")
    }

    private func text(_ key: String) -> String? { (try? core?.setting(key: key)) ?? nil }

    /// The app ends: an own prompt is saved first, and then nothing here asks the core.
    func close() {
        savePrompt()
        core = nil
        addsApp = false
    }

    func load() {
        guard let core else { return }
        on = text("llm_cleanup") == "true"
        modelName = ((try? core.defaultModel(kind: .llm)) ?? nil)?.name
        hasModel = modelName != nil
        for one in Tab.allCases {
            let stored = text(one.key)
            chosen[one] = one.choices.contains { $0.id == stored } ? stored : one == .cleanup ? "medium" : "off"
        }
        rules = (try? core.toneRules()) ?? []
    }

    private func change(_ work: (OpenstyleCore) throws -> Void) {
        guard let core else { return }
        do { try work(core); fault = nil } catch { fault = DictationFlow.words(error) }
        load()
    }

    func set(on: Bool) { change { try $0.setSetting(key: "llm_cleanup", value: String(on)) } }

    func choose(_ id: String) {
        // An own prompt starts as the one of the last strength.
        if tab == .cleanup, id == "custom", prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            prompt = core?.presetPrompt(intensity: chosen[.cleanup] ?? "medium") ?? ""
        }
        change { try $0.setSetting(key: tab.key, value: id) }
    }

    // MARK: the own prompt

    var promptChanged: Bool { prompt != savedPrompt }
    var promptFault: String? { prompt.utf16.count > Self.longestPrompt ? "Too long: \(prompt.utf16.count) of \(Self.longestPrompt) characters" : nil }

    func savePrompt() {
        guard promptChanged, promptFault == nil else { return }
        change { try $0.setSetting(key: "cleanup_custom_prompt", value: prompt) }
        if fault == nil { savedPrompt = prompt }
    }

    // MARK: the apps of a tone

    var ownRules: [ToneRule] { rules.filter { $0.target == tab.target } }

    /// An app has one tone, so a new rule replaces the old one.
    func add(_ app: OpenApp) {
        guard let target = tab.target else { return }
        let rule = ToneRule(pattern: app.name.lowercased(), label: app.name, isSite: false, target: target)
        change { try $0.setToneRules(rules: rules.filter { $0.isSite || $0.pattern != rule.pattern } + [rule]) }
    }

    func remove(_ rule: ToneRule) { change { try $0.setToneRules(rules: rules.filter { $0 != rule }) } }

    /// The tone that a rule already gives to this app.
    func tone(of app: OpenApp) -> Tab? {
        let rule = rules.last { !$0.isSite && $0.pattern == app.name.lowercased() }
        return rule.flatMap { rule in Tab.allCases.first { $0.target == rule.target } }
    }

    func url(of rule: ToneRule) -> URL? { rule.isSite ? nil : devices.openApps().first { $0.name.lowercased() == rule.pattern }?.url }
}

extension ToneModel.Tab {
    var heading: String { [.cleanup: "How much to correct", .personal: "Messages to friends", .work: "Messages at work", .email: "Emails", .overall: "All other apps"][self]! }

    var note: String {
        [
            .cleanup: "What Openstyle changes before your words land.",
            .personal: "For Messages, WhatsApp, Telegram and Discord.",
            .work: "For Slack, Teams and other work chats.",
            .email: "For Mail, Outlook, Proton and other mail apps.",
            .overall: "For each app that is not a chat and not a mail app.",
        ][self]!
    }

    /// What the person says in the example.
    var raw: String {
        [
            .cleanup: "hey uh can you send the latest version i think the footer link is still wrong",
            .personal: "hey um i'm running like 10 minutes late i'll be there soon",
            .work: "reviewed the doc um a couple changes are still needed uh tighten the intro and update the footer links",
            .email: "hi sam um just confirming we're still on for thursday at 2 uh i'll send the revised plan tomorrow morning thanks",
            .overall: "just pushed the fix uh should be good to test now",
        ][self]!
    }

    var choices: [ToneModel.Choice] {
        func c(_ id: String, _ title: String, _ note: String, _ sample: String) -> ToneModel.Choice { .init(id: id, title: title, note: note, sample: sample) }
        switch self {
        case .cleanup: return [
                c("low", "Low", "Capitals and numbers, without a model.", "Hey can you send the latest version I think the footer link is still wrong."),
                c("medium", "Medium", "Grammar and phrasing.", "Hey, can you send the latest version? I think the footer link is still wrong."),
                c("high", "High", "Rewritten, so that it reads well.", "Can you send the latest version? I think the footer link is still wrong."),
                c("custom", "Custom", "Your own instructions.", ""),
            ]
        case .personal: return [
                c("polished", "Polished", "Capitals and full punctuation.", "Hey, I'm running about 10 minutes late. I'll be there soon."),
                c("casual", "Casual", "Light punctuation.", "Hey I'm running about 10 min late, I'll be there soon"),
                c("very_casual", "Very casual", "Lowercase and short.", "running like 10 min late be there soon"),
                c("off", "Off", "No tone, only clean text.", "Hey, I'm running about 10 minutes late. I'll be there soon."),
            ]
        case .work: return [
                c("direct", "Direct", "Short and to the point.", "Reviewed the doc. A couple changes are still needed: tighten the intro and update the footer links."),
                c("friendly", "Enthusiastic", "Upbeat and warm.", "I reviewed the doc and it's looking really close! A couple changes are still needed, mostly the intro and footer links."),
                c("formal", "Formal", "Complete sentences.", "I reviewed the document. A few revisions are still required, particularly in the introduction and footer links."),
                c("off", "Off", "No tone, only clean text.", "I reviewed the doc. A couple changes are still needed: tighten the intro and update the footer links."),
            ]
        case .email: return [
                c("casual", "Casual", "Short, like a talk.", "Hi Sam,\n\nJust confirming we're still on for Thursday at 2. I'll send the revised plan tomorrow morning.\n\nThanks,"),
                c("warm", "Warm", "Smooth and tactful.", "Hi Sam,\n\nJust confirming that we're still set for Thursday at 2. I'll send over the revised plan tomorrow morning.\n\nThanks,"),
                c("formal", "Formal", "Formal, with a structure.", "Hi Sam,\n\nI'm writing to confirm our meeting on Thursday at 2:00 PM. I will send the revised plan tomorrow morning.\n\nThank you,"),
                c("off", "Off", "No form of an email, only clean text.", "Hi Sam, just confirming we're still on for Thursday at 2. I'll send the revised plan tomorrow morning. Thanks."),
            ]
        case .overall: return [
                c("casual", "Casual", "Relaxed and light.", "just pushed the fix, should be good to test now"),
                c("neutral", "Neutral", "Clean and balanced.", "Just pushed the fix. Should be good to test now."),
                c("professional", "Professional", "Polished and calm.", "I've pushed the fix; it should be ready to test now."),
                c("off", "Off", "No tone, only clean text.", "Just pushed the fix. Should be good to test now."),
            ]
        }
    }
}
