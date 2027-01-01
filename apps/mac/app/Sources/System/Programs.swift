import Foundation

extension Programs {
    /// The programs in this app. One that is not there is left out, so that its function says so and nothing else stops.
    nonisolated static var inTheApp: Programs {
        let helpers = Bundle.main.bundleURL.appending(path: "Contents/Helpers"), models = Bundle.main.resourceURL?.appending(path: "models")
        func there(_ url: URL?) -> String? { url.flatMap { FileManager.default.fileExists(atPath: $0.path) ? $0.path : nil } }
        return Programs(helpers: helpers.path, voiceModels: there(helpers.appending(path: "fluidaudio-diarize")) == nil ? nil : there(models), ffmpeg: there(helpers.appending(path: "ffmpeg")))
    }
}
