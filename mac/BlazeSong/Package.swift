// swift-tools-version:5.10
// BlazeSong — how a song looks, shared by the app and its Quick Look extension for music (task #303): a
// tracker module's rows and its channels' levels, and the outline of a waveform. No FFI and no model: it's
// told what to show, so it builds and `swift test`s alone (the BlazeSeek pattern).
import PackageDescription

let package = Package(
    name: "BlazeSong",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "BlazeSong", targets: ["BlazeSong"])
    ],
    targets: [
        .target(name: "BlazeSong"),
        .testTarget(name: "BlazeSongTests", dependencies: ["BlazeSong"]),
    ]
)
