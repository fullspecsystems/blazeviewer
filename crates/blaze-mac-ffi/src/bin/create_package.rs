//! Package the **built** `blaze-mac-ffi` staticlib + the swift-bridge glue from `generated/`
//! into a local Swift package at `crates/blaze-mac-ffi/BlazeMacFfi/` (git-ignored build artifact)
//! — an `RustXcframework.xcframework` binary target + the generated `.swift` sources — which
//! the `mac/` SwiftPM app target consumes as a path dependency (NS1 item 1).
//!
//! A `[[bin]]` rather than a build.rs step because it needs the *already-built* `.a`.
//! Normally driven by `scripts/build-swift-host.sh`; by hand:
//!
//! ```sh
//! cargo build -p blaze-mac-ffi --release --target aarch64-apple-darwin
//! cargo run -p blaze-mac-ffi --features package --bin create-package            # release
//! cargo run -p blaze-mac-ffi --features package --bin create-package -- --debug # debug .a
//! cargo run -p blaze-mac-ffi --features package --bin create-package -- --lib <staged core>
//! ```
//!
//! `--lib` packages a given library instead: `build-swift-host.sh` stages the core as a
//! **dylib** (task #172, the shared core the app and the Quick Look extension both load) or,
//! under `--static-core`, the `.a`, each in its own directory so the link can't pick a stale
//! one. Either way the package also gets `blaze_preview.h` in its module and a `BlazeCore` product (the
//! Rust library alone, for the extension, which needs none of the app's bridge glue).

#[cfg(target_os = "macos")]
fn main() {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use swift_bridge_build::{create_package, ApplePlatform, CreatePackageConfig};

    let args: Vec<String> = std::env::args().collect();
    let profile = if args.iter().any(|a| a == "--debug") {
        "debug"
    } else {
        "release"
    };
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // arm64-only (ADR-021): the one platform slice in the xcframework.
    let lib = match args.iter().position(|a| a == "--lib") {
        Some(i) => PathBuf::from(args.get(i + 1).expect("--lib needs a path")),
        None => manifest.join(format!(
            "../../target/aarch64-apple-darwin/{profile}/libblaze_mac_ffi.a"
        )),
    };
    assert!(
        matches!(
            lib.extension().and_then(|e| e.to_str()),
            Some("a" | "dylib")
        ),
        "{} is neither a static library nor a dylib",
        lib.display()
    );
    assert!(
        lib.exists(),
        "{} not found — build it first:\n  cargo build -p blaze-mac-ffi {}--target aarch64-apple-darwin",
        lib.display(),
        if profile == "release" { "--release " } else { "" },
    );

    let out_dir = manifest.join("BlazeMacFfi");
    create_package(CreatePackageConfig {
        bridge_dir: manifest.join("generated"),
        paths: HashMap::from([(ApplePlatform::MacOS, lib)]),
        out_dir: out_dir.clone(),
        package_name: "BlazeMacFfi".to_string(),
    });

    // swift-bridge's generated runtime glue predates Swift 5.10's `@retroactive`: it
    // declares conformances (RustStr: Identifiable/Equatable) on types the compiler sees
    // as imported from the RustXcframework module, which warns on every build. Both sides
    // of the "conformance" are swift-bridge's own code, so the warning is moot — annotate
    // it away in the copy we just wrote. A plain string replace: if upstream's text ever
    // changes this becomes a harmless no-op (and the warning returns as the signal).
    let core_swift = out_dir.join("Sources/BlazeMacFfi/SwiftBridgeCore.swift");
    if let Ok(src) = std::fs::read_to_string(&core_swift) {
        let patched = src
            .replace(
                "extension RustStr: Identifiable {",
                "extension RustStr: @retroactive Identifiable {",
            )
            .replace(
                "extension RustStr: Equatable {",
                "extension RustStr: @retroactive Equatable {",
            );
        if patched != src {
            let _ = std::fs::write(&core_swift, patched);
        }
    }

    // The Quick Look extension's C ABI (src/preview.rs) rides in the same module, so the
    // extension can `import RustXcframework` and call `blaze_preview_*` with nothing else.
    let headers = out_dir.join("RustXcframework.xcframework/macos-arm64/Headers");
    std::fs::copy(
        manifest.join("include/blaze_preview.h"),
        headers.join("blaze_preview.h"),
    )
    .expect("copy blaze_preview.h into the xcframework");
    let modulemap = headers.join("module.modulemap");
    let map = std::fs::read_to_string(&modulemap).expect("read the xcframework's modulemap");
    if !map.contains("blaze_preview.h") {
        let patched = map.replacen(
            "    export *",
            "    header \"blaze_preview.h\"\n    export *",
            1,
        );
        assert!(patched != map, "unexpected modulemap layout:\n{map}");
        std::fs::write(&modulemap, patched).expect("write the modulemap");
    }
    // A second product with the Rust library alone: the extension links the core through it
    // without the app's swift-bridge glue.
    let package = out_dir.join("Package.swift");
    let src = std::fs::read_to_string(&package).expect("read the generated Package.swift");
    if !src.contains("\"BlazeCore\"") {
        let anchor = "\t\t\ttargets: [\"BlazeMacFfi\"]),";
        assert!(
            src.contains(anchor),
            "unexpected Package.swift layout:\n{src}"
        );
        let patched = src.replacen(
            anchor,
            &format!(
                "{anchor}\n\t\t.library(\n\t\t\tname: \"BlazeCore\",\n\t\t\ttargets: [\"RustXcframework\"]),"
            ),
            1,
        );
        std::fs::write(&package, patched).expect("write Package.swift");
    }

    println!("Swift package written to {}", out_dir.display());
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("create-package is macOS-only (it packages the Swift host's FFI bridge).");
    std::process::exit(1);
}
