import Foundation

extension Programs {
    /// The programs in this app. One that is not there is left out, so that its function says so and nothing else stops.
    nonisolated static func inTheApp(_ data: URL) -> Programs {
        let helpers = Bundle.main.bundleURL.appending(path: "Contents/Helpers"), models = Bundle.main.resourceURL?.appending(path: "models")
        func there(_ url: URL?) -> String? { url.flatMap { FileManager.default.fileExists(atPath: $0.path) ? $0.path : nil } }
        return Programs(helpers: helpers.path, voiceModels: there(helpers.appending(path: "fluidaudio-diarize")) == nil ? nil : there(models), ffmpeg: there(helpers.appending(path: "ffmpeg")), agents: agents(data))
    }

    /// A build for the work on the app has another name there, so that it never takes the place of the real one. It also has no usual data folder.
    private nonisolated static func agents(_ data: URL) -> AgentProgram? {
        guard let program = Bundle.main.resourceURL?.appending(path: "mcp/openstyle-mcp"), FileManager.default.isExecutableFile(atPath: program.path) else { return nil }
        let real = Bundle.main.bundleIdentifier == "com.openstyle.app"
        return AgentProgram(name: real ? "openstyle" : "openstyle-native-dev", program: program.path, args: real ? [] : ["--user-data", data.path])
    }
}
