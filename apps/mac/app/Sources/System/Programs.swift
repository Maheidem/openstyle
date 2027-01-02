import Foundation

extension Programs {
    /// The app that people have. All others are for the work on it: they keep their models in their data folder, so that they never change those of the person.
    private nonisolated static var isReal: Bool { Bundle.main.bundleIdentifier == "com.openstyle.app" }

    /// The folder of the Electron app, and then of this one. Only the real app has it, so that no other build opens the data of a person by mistake.
    nonisolated static var usualFolder: URL? { isReal ? URL.applicationSupportDirectory.appending(path: "Openstyle") : nil }

    /// The programs in this app. One that is not there is left out, so that its function says so and nothing else stops.
    nonisolated static func inTheApp(_ data: URL) -> Programs {
        let helpers = Bundle.main.bundleURL.appending(path: "Contents/Helpers"), inside = Bundle.main.resourceURL
        func there(_ url: URL?) -> String? { url.flatMap { FileManager.default.fileExists(atPath: $0.path) ? $0.path : nil } }
        func helper(_ name: String) -> String? { there(helpers.appending(path: name)) }
        // The folder of the Electron app and of Freestyle before it. Its name stays, or gigabytes come again.
        let own = ProcessInfo.processInfo.environment["OPENSTYLE_MODEL_CACHE_DIR"].flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0) }
        let cache = own ?? (isReal ? FileManager.default.homeDirectoryForCurrentUser.appending(path: ".cache/freestyle") : data.appending(path: "models"))
        return Programs(
            mlxRelease: there(inside?.appending(path: "mlx-worker/mlx-worker.json")), mlxCache: cache.appending(path: "mlx-asr").path,
            whisperServer: helper("whisper-server"), whisperModels: cache.appending(path: "whisper-models").path,
            coremlWorker: helper("coreml-asr"), coremlModels: cache.appending(path: "coreml-asr").path,
            hfHome: isReal ? nil : cache.appending(path: "huggingface").path,
            helpers: helpers.path, voiceModels: helper("fluidaudio-diarize") == nil ? nil : there(inside?.appending(path: "models")), ffmpeg: helper("ffmpeg"), takesOver: isReal && data.standardizedFileURL == usualFolder?.standardizedFileURL, agents: agents(data)
        )
    }

    /// A build for the work on the app has another name there, so that it never takes the place of the real one. It also has no usual data folder.
    private nonisolated static func agents(_ data: URL) -> AgentProgram? {
        guard let program = Bundle.main.resourceURL?.appending(path: "mcp/openstyle-mcp"), FileManager.default.isExecutableFile(atPath: program.path) else { return nil }
        return AgentProgram(name: isReal ? "openstyle" : "openstyle-native-dev", program: program.path, args: isReal ? [] : ["--user-data", data.path])
    }
}
