// swift-tools-version:5.9
// Task #172 Phase 0 spike: a placeholder Quick Look preview extension (and the minimal app that
// carries it), built from SwiftPM executables and assembled into bundles by build.sh, the way
// build-swift-host.sh assembles Blaze Viewer.app. Not shipped. See .taskmaster/docs/quicklook-plan.md.
import PackageDescription

let package = Package(
    name: "QLSpike",
    platforms: [.macOS(.v14)],
    targets: [
        // The container app: does nothing; it exists so LaunchServices registers the extension
        // and imports the same UTIs Blaze Viewer does.
        .executableTarget(name: "QLSpikeHost"),
        // The extension's executable. Entry is Foundation's NSExtensionMain, called from
        // main.swift (a trampoline), so SwiftPM's usual `_main` link step is left alone.
        .executableTarget(
            name: "QLSpikePreview",
            swiftSettings: [.unsafeFlags(["-application-extension"])],
            linkerSettings: [
                .linkedFramework("QuickLookUI"),
                .unsafeFlags(["-Xlinker", "-application_extension"]),
            ]
        ),
    ]
)
