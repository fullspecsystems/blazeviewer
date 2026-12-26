//! With the `ggml` feature: compile the C shim against the pinned whisper.cpp headers and link its
//! import libraries (task #305). The DLLs go beside the app (`scripts/build-windows.ps1` copies them).
//!
//! Where it looks: `BLAZE_WHISPER_ROOT`, else `~/build-deps/whisper-<version>-<arch>`, the folder
//! `scripts/setup-whisper.ps1` installs into.

use std::path::PathBuf;

const VERSION: &str = "1.9.6";

fn main() {
    println!("cargo:rerun-if-changed=csrc/speech_shim.c");
    println!("cargo:rerun-if-env-changed=BLAZE_WHISPER_ROOT");
    println!("cargo:rustc-check-cfg=cfg(speech_ggml)");
    if std::env::var_os("CARGO_FEATURE_GGML").is_none() {
        return;
    }
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        _ => "x64",
    };
    let root = std::env::var_os("BLAZE_WHISPER_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
            Some(
                PathBuf::from(home)
                    .join("build-deps")
                    .join(format!("whisper-{VERSION}-{arch}")),
            )
        })
        .expect("no home folder to find whisper.cpp in; set BLAZE_WHISPER_ROOT");
    let include = root.join("include");
    let lib = root.join("lib");
    if !include.join("parakeet.h").exists() {
        panic!(
            "feature `ggml` is on but whisper.cpp {VERSION} wasn't found in {}.\n\
             Run `pwsh scripts/setup-whisper.ps1`, or set BLAZE_WHISPER_ROOT.",
            root.display()
        );
    }
    cc::Build::new()
        .file("csrc/speech_shim.c")
        .include(&include)
        .warnings(true)
        .compile("blaze_speech_shim");
    println!("cargo:rustc-link-search=native={}", lib.display());
    for name in ["whisper", "parakeet", "ggml", "ggml-base"] {
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    println!("cargo:rustc-cfg=speech_ggml");
    copy_dlls(&root.join("bin"));
}

/// Put whisper.cpp's DLLs beside what cargo builds: the app in `target/<profile>/`, tests in its
/// `deps/`. Windows finds a DLL beside the program first, and ggml looks for its backends
/// (`ggml-cpu-*.dll`, later `ggml-vulkan.dll`) there too, loading them when the engine starts.
fn copy_dlls(bin: &std::path::Path) {
    let Ok(out) = std::env::var("OUT_DIR") else {
        return;
    };
    // OUT_DIR is target/<profile>/build/<pkg>-<hash>/out.
    let Some(profile) = std::path::Path::new(&out).ancestors().nth(3) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(bin) else {
        return;
    };
    for src in entries.flatten().map(|e| e.path()) {
        if src.extension().and_then(|e| e.to_str()) != Some("dll") {
            continue;
        }
        let (Some(name), Ok(bytes)) = (src.file_name(), std::fs::read(&src)) else {
            continue;
        };
        for dir in [profile.to_path_buf(), profile.join("deps")] {
            let dst = dir.join(name);
            if !dir.is_dir() || std::fs::read(&dst).ok().as_ref() == Some(&bytes) {
                continue;
            }
            if let Err(err) = std::fs::write(&dst, &bytes) {
                println!(
                    "cargo:warning=Could not refresh {} ({err}). Close running viewers and tests, then rebuild.",
                    dst.display()
                );
                println!("cargo:rerun-if-changed={out}/retry-dll-copy");
            }
        }
    }
    println!("cargo:rerun-if-changed={}", bin.display());
}
