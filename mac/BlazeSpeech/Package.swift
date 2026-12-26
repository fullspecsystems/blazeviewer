// swift-tools-version:6.0
// BlazeSpeech — words from sound with macOS's own engine (task #305). No FFI and no model: samples in, words
// with their times out, so it builds and `swift test`s alone (the BlazeSeek pattern).
import PackageDescription

let package = Package(
    name: "BlazeSpeech",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "BlazeSpeech", targets: ["BlazeSpeech"])
    ],
    targets: [
        .target(name: "BlazeSpeech"),
        .testTarget(name: "BlazeSpeechTests", dependencies: ["BlazeSpeech"]),
    ]
)
