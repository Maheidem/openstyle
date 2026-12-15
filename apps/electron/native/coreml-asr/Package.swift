// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "coreml-asr",
    platforms: [.macOS(.v15)],
    dependencies: [
        .package(url: "https://github.com/FluidInference/FluidAudio.git", from: "0.18.7")
    ],
    targets: [
        .target(
            name: "WhisperNotesRuntime",
            path: "Sources/WhisperNotesRuntime",
            exclude: ["LICENSE", "NOTICE", "notices"],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .executableTarget(
            name: "coreml-asr",
            dependencies: [
                "WhisperNotesRuntime",
                .product(name: "FluidAudio", package: "FluidAudio"),
            ],
            path: "Sources/coreml-asr"
        )
    ]
)
