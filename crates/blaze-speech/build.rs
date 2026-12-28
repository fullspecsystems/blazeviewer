//! With the `ggml` feature: build the engine's own DLL, `blaze-speech.dll`, from `csrc/speech_shim.c`
//! against the pinned whisper.cpp headers and import libraries (task #305), and put it beside what cargo
//! builds with whisper.cpp's DLLs. Nothing here links into the app: it loads the DLL at run time and asks
//! it for its functions (`bs_interface`), so the engine can be replaced without a new Blaze.
//! `scripts/publish-speech-engine.ps1` signs and uploads this same file with the rest of the engine.
//!
//! Where it looks: `BLAZE_WHISPER_ROOT`, else `~/build-deps/whisper-<version>-<arch>`, the folder
//! `scripts/setup-whisper.ps1` installs into.

use std::path::{Path, PathBuf};

const VERSION: &str = "1.9.6";

/// Silero's voice detector, which the engine finds beside itself (`blaze_speech::VAD`). In whisper.cpp's `bin`, where
/// `scripts/setup-whisper.ps1` puts it.
const VAD: &str = "ggml-silero-v6.2.0.bin";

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
    let shim = build_shim(&include, &lib);
    println!("cargo:rustc-cfg=speech_ggml");
    copy_dlls(&root.join("bin"));
    copy_dlls_from(&[shim]);
}

/// The engine's own name for its shim: `blaze-speech.dll`, `libblaze-speech.so`, `libblaze-speech.dylib`.
fn shim_name() -> String {
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => "blaze-speech.dll".into(),
        Ok("macos") => "libblaze-speech.dylib".into(),
        _ => "libblaze-speech.so".into(),
    }
}

/// Compile and link the shim as a shared library into OUT_DIR, with the compiler `cc` would use.
/// `/Brepro` (MSVC) leaves out the time and paths, so the same source builds the same bytes.
fn build_shim(include: &Path, lib: &Path) -> PathBuf {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let dll = out.join(shim_name());
    // The compiler and its environment from `cc`, but only these flags: its defaults (`-Z7` and others
    // that follow the cargo profile) would make the engine's bytes depend on how cargo was asked.
    let compiler = cc::Build::new().get_compiler();
    let mut cmd = std::process::Command::new(compiler.path());
    cmd.envs(compiler.get_envs());
    let src = Path::new("csrc").join("speech_shim.c");
    if compiler.is_like_msvc() {
        cmd.args(["/nologo", "/LD", "/MD", "/O2", "/W3", "/Brepro"])
            .arg(format!("/I{}", include.display()))
            .arg(&src)
            .arg(format!("/Fe{}", dll.display()))
            .arg(format!("/Fo{}\\", out.display()))
            .args(["/link", "/Brepro", "/INCREMENTAL:NO"])
            .arg(format!("/LIBPATH:{}", lib.display()))
            .args(["whisper.lib", "parakeet.lib", "ggml.lib", "ggml-base.lib"]);
    } else {
        cmd.args(["-shared", "-fPIC", "-O2", "-fvisibility=hidden"])
            .arg(format!("-I{}", include.display()))
            .arg(&src)
            .arg("-o")
            .arg(&dll)
            .arg(format!("-L{}", lib.display()))
            .args(["-lwhisper", "-lparakeet", "-lggml", "-lggml-base"]);
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
            cmd.arg("-Wl,-install_name,@rpath/libblaze-speech.dylib");
        } else {
            cmd.arg("-Wl,-rpath,$ORIGIN");
        }
    }
    let status = cmd
        .current_dir(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .status()
        .expect("couldn't run the C compiler for the speech shim");
    assert!(status.success(), "building {} failed", dll.display());
    dll
}

/// Put whisper.cpp's DLLs beside what cargo builds: the app in `target/<profile>/`, tests in its
/// `deps/`. Windows finds a DLL beside the program first, and ggml looks for its backends
/// (`ggml-cpu-*.dll`, later `ggml-vulkan.dll`) there too, loading them when the engine starts. The voice detector,
/// too, where the engine looks for it.
fn copy_dlls(bin: &Path) {
    println!("cargo:rerun-if-changed={}", bin.display());
    let Ok(entries) = std::fs::read_dir(bin) else {
        return;
    };
    let name = shim_name();
    let suffix = name.rsplit('.').next().unwrap_or_default();
    let libs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()) == Some(suffix)
                || p.file_name().is_some_and(|n| n == VAD)
        })
        .collect();
    copy_dlls_from(&libs);
}

fn copy_dlls_from(libs: &[PathBuf]) {
    let Ok(out) = std::env::var("OUT_DIR") else {
        return;
    };
    // OUT_DIR is target/<profile>/build/<pkg>-<hash>/out.
    let Some(profile) = Path::new(&out).ancestors().nth(3) else {
        return;
    };
    for src in libs {
        let (Some(name), Ok(bytes)) = (src.file_name(), std::fs::read(src)) else {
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
}
