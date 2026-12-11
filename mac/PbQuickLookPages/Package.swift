// swift-tools-version:5.10
// PbQuickLookPages — the pure half of Blaze Viewer's Quick Look extension (task #172): which
// files it takes and how (`PreviewKind`), and the HTML pages it answers with for OpenSCAD source
// and for videos. No FFI, no Quick Look, no file access: every input is a value, so it builds and
// `swift test`s in isolation (the PbSeek pattern), and the extension target stays a thin shell.
import PackageDescription

let package = Package(
    name: "PbQuickLookPages",
    platforms: [.macOS(.v14)],
    products: [
        .library(name: "PbQuickLookPages", targets: ["PbQuickLookPages"])
    ],
    targets: [
        .target(name: "PbQuickLookPages"),
        .testTarget(name: "PbQuickLookPagesTests", dependencies: ["PbQuickLookPages"]),
    ]
)
