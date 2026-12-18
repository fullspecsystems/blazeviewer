// swift-tools-version:5.10
// BlazeQuickLookPages — the pure half of Blaze Viewer's Quick Look extension (task #172): which
// files it takes and how (`PreviewKind`), and the HTML pages it answers with for OpenSCAD source
// and for videos. No FFI, no Quick Look, no file access: every input is a value, so it builds and
// `swift test`s in isolation (the BlazeSeek pattern), and the extension target stays a thin shell.
import PackageDescription

let package = Package(
    name: "BlazeQuickLookPages",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "BlazeQuickLookPages", targets: ["BlazeQuickLookPages"])
    ],
    targets: [
        .target(name: "BlazeQuickLookPages"),
        .testTarget(name: "BlazeQuickLookPagesTests", dependencies: ["BlazeQuickLookPages"]),
    ]
)
