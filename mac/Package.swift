// swift-tools-version:5.10
// The NS1 SwiftUI/AppKit host (ADR-021, macos-native-ui-plan §NS1) — a SwiftPM executable
// so the whole target is CLI/CI-drivable (scripts/build-swift-host.sh) and still opens in
// Xcode (`open mac/Package.swift`) with the full IDE + debugger. arm64-only, macOS 14+.
//
// Build order matters: the BlazeMacFfi path dependency is a *generated* package
// (crates/blaze-mac-ffi/BlazeMacFfi — the swift-bridge glue + the Rust core in an xcframework: a
// dylib by default, the staticlib under `--static-core`), produced by
// `scripts/build-swift-host.sh` steps 1–2. Run that script (or its first two steps) before the
// first `swift build`.
//
// Two executables: the app (BlazeViewerMac) and its Quick Look extension (BlazeQuickLook,
// task #172), which build-swift-host.sh assembles into Contents/PlugIns/BlazeQuickLook.appex.
// Both link the one core dylib in Contents/Frameworks.
import PackageDescription

let package = Package(
    name: "BlazeViewerMac",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(path: "../crates/blaze-mac-ffi/BlazeMacFfi"),
        // BlazeSeek: the pure, FFI-free seek-decision logic (seek-robustness plan §T1). A
        // nested SwiftPM package so `cd mac/BlazeSeek && swift test` runs the seek unit tests
        // with zero native deps — including on a hosted CI runner without the xcframework.
        .package(path: "BlazeSeek"),
        // BlazeBreadcrumb: the pure folder-breadcrumb model (task #129) — path → ancestry crumbs +
        // the boundary rule. A nested SwiftPM package so `cd mac/BlazeBreadcrumb && swift test` runs
        // its unit tests with zero native deps (the BlazeSeek pattern).
        .package(path: "BlazeBreadcrumb"),
        .package(path: "BlazePDFText"),
        // BlazeSpeech: words from sound with macOS's own engine (task #305).
        .package(path: "BlazeSpeech"),
        // BlazeQuickLookPages: the Quick Look extension's pure half (task #172) — which files it
        // takes and the HTML pages for OpenSCAD source and videos; `swift test`s alone.
        .package(path: "BlazeQuickLookPages"),
        // BlazeSong: how a song looks, shared by the app and the Quick Look extension for music (task #303).
        .package(path: "BlazeSong"),
        // Sparkle: the Mac-native auto-updater (task #65). Binary-target XCFramework — a
        // *link* dependency only; `swift build` produces a bare executable and does NOT
        // embed Sparkle.framework into the .app (no Xcode "Embed Frameworks" phase), so
        // build-swift-host.sh copies the framework into Contents/Frameworks and the rpath
        // linker flag below lets the bundle resolve it at runtime.
        .package(url: "https://github.com/sparkle-project/Sparkle", from: "2.11.0"),
    ],
    targets: [
        // Objective-C exception-catch shim (task #84 §7): AVFoundation's audio
        // engine throws NSExceptions Swift can't catch — this wraps them into
        // NSErrors so a format/device failure degrades instead of abort()ing.
        .target(name: "BlazeCatch"),
        .executableTarget(
            name: "BlazeViewerMac",
            dependencies: [
                "BlazeCatch",
                .product(name: "BlazeMacFfi", package: "BlazeMacFfi"),
                .product(name: "BlazeSeek", package: "BlazeSeek"),
                .product(name: "BlazeBreadcrumb", package: "BlazeBreadcrumb"),
                .product(name: "BlazePDFText", package: "BlazePDFText"),
                .product(name: "BlazeSpeech", package: "BlazeSpeech"),
                .product(name: "BlazeSong", package: "BlazeSong"),
                .product(name: "Sparkle", package: "Sparkle"),
            ],
            // A staticlib carries no framework references, so the frameworks the Rust
            // graph `#[link]`s (blaze-decode's Image I/O + Live Photo paths, the trash crate,
            // …) must be linked by the consumer. Mirror crates/blaze-decode/src/{imageio,
            // livephoto}.rs when these change.
            linkerSettings: [
                .linkedFramework("CoreFoundation"),
                .linkedFramework("CoreGraphics"),
                .linkedFramework("ImageIO"),
                .linkedFramework("Foundation"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("CoreMedia"),
                // On-device OCR: blaze-app-core's Apple Vision text-recognition backend
                // (image_text.rs, task #45) references VNImageRequestHandler /
                // VNRecognizeTextRequest — the class symbols live in Vision.framework.
                .linkedFramework("Vision"),
                .linkedLibrary("objc"),
                // Apple's on-device model for AI describe (OnDeviceDescriber.swift, task
                // #44.5). WEAK: FoundationModels doesn't exist before macOS 26 and we deploy
                // to 14, so a strong load command would stop the app launching there. The
                // code itself is behind `#available(macOS 27, *)`.
                .unsafeFlags(["-Xlinker", "-weak_framework", "-Xlinker", "FoundationModels"]),
                // Sparkle.framework is embedded into Contents/Frameworks by
                // build-swift-host.sh; this rpath lets the executable resolve its
                // `@rpath/Sparkle.framework/...` install name at runtime. `-rpath` is a
                // linker flag, so each token needs its own `-Xlinker` (a bare `-rpath` is
                // "unknown argument" to the Swift driver).
                .unsafeFlags(["-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks"]),
            ]
        ),
        .testTarget(name: "BlazeViewerMacTests", dependencies: ["BlazeViewerMac"]),
        // The Quick Look preview extension (task #172; plan .taskmaster/docs/quicklook-plan.md
        // §4.4). Links the core through `BlazeCore` (the Rust library alone, with blaze_preview.h in
        // its module), never the app's bridge glue. App-extension-safe APIs only, and the core
        // resolves from the container app's Frameworks: an .appex's executable sits at
        // Contents/PlugIns/X.appex/Contents/MacOS, four levels below Contents. Linked at launch,
        // never dlopened (the sandbox blocks a later load from ~/Applications).
        .executableTarget(
            name: "BlazeQuickLook",
            dependencies: [
                .product(name: "BlazeCore", package: "BlazeMacFfi"),
                .product(name: "BlazeQuickLookPages", package: "BlazeQuickLookPages"),
            ],
            swiftSettings: [.unsafeFlags(["-application-extension"])],
            linkerSettings: [
                .linkedFramework("QuickLookUI"),
                .linkedFramework("AVFoundation"),
                .unsafeFlags([
                    "-Xlinker", "-application_extension",
                    "-Xlinker", "-rpath", "-Xlinker", "@executable_path/../../../../Frameworks",
                ]),
            ]
        ),
        // The Quick Look extension for music (task #303). It has a view of its own, to play in, and an
        // extension is either that or data-based as the other one, so there are two. Built the same way.
        .executableTarget(
            name: "BlazeQuickLookMusic",
            dependencies: [
                "BlazeCatch",
                .product(name: "BlazeCore", package: "BlazeMacFfi"),
                .product(name: "BlazeSong", package: "BlazeSong"),
            ],
            swiftSettings: [.unsafeFlags(["-application-extension"])],
            linkerSettings: [
                .linkedFramework("QuickLookUI"),
                .linkedFramework("AVFoundation"),
                .unsafeFlags([
                    "-Xlinker", "-application_extension",
                    "-Xlinker", "-rpath", "-Xlinker", "@executable_path/../../../../Frameworks",
                ]),
            ]
        ),
    ]
)
