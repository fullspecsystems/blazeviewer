//! Compiles libopenmpt, with the small decoders it brings for compressed samples, into this crate.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "openmpt")]
    openmpt();
}

#[cfg(feature = "openmpt")]
fn openmpt() {
    use std::path::Path;
    println!("cargo:rerun-if-env-changed=LIBOPENMPT_SRC");
    let root = std::env::var("LIBOPENMPT_SRC").unwrap_or_else(|_| {
        let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        format!("{here}/../../third_party/libopenmpt")
    });
    let root = Path::new(&root);
    println!("cargo:rerun-if-changed={}", root.join(".version").display());
    assert!(
        root.join("libopenmpt/libopenmpt.h").is_file(),
        "libopenmpt isn't in {}. Run scripts/fetch-libopenmpt.sh first.",
        root.display()
    );
    // What the Makefile's LIBOPENMPT_CXX_SOURCES names.
    let folders = [
        "src/openmpt/all",
        "src/openmpt/base",
        "src/openmpt/logging",
        "src/openmpt/random",
        "common",
        "src/openmpt/fileformat_base",
        "src/openmpt/soundbase",
        "src/openmpt/soundfile_data",
        "soundlib",
        "soundlib/plugins",
        "soundlib/plugins/dmo",
        "sounddsp",
        "libopenmpt",
    ];
    let mut sources = Vec::new();
    for folder in folders {
        let files = std::fs::read_dir(root.join(folder)).into_iter().flatten();
        let files = files.flatten().map(|f| f.path());
        sources.extend(files.filter(|p| p.extension().is_some_and(|e| e == "cpp")));
    }
    sources.sort();

    let common = |build: &mut cc::Build| {
        // Small rather than fast: a module takes a hundredth of a core either way.
        build.warnings(false).opt_level_str("s").debug(false);
        build.define("MPT_WITH_MINIZ", None);
        build.define("MPT_WITH_MINIMP3", None);
        build.define("MPT_WITH_STBVORBIS", None);
        build.define("STB_VORBIS_NO_PULLDATA_API", None);
        build.define("STB_VORBIS_NO_STDIO", None);
        build.define("LIBOPENMPT_BUILD", None);
        build.flag_if_supported("-ffunction-sections");
        build.flag_if_supported("-fdata-sections");
        build.flag_if_supported("-fvisibility=hidden");
        build.flag_if_supported("-w");
    };
    let mut cpp = cc::Build::new();
    common(&mut cpp);
    cpp.cpp(true).std("c++20");
    for include in ["", "src", "common", "include"] {
        cpp.include(root.join(include));
    }
    // cc adds no /EH of its own, and `warnings(false)` hides what MSVC says about it. libopenmpt throws
    // when it refuses a file, and without the flag what it had made by then is never freed. /EHs
    // rather than /EHsc, as in blaze-jpegli.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        cpp.flag("/EHs").flag("/Zc:preprocessor");
    }
    cpp.files(&sources).compile("blaze_openmpt");

    let mut c = cc::Build::new();
    common(&mut c);
    c.include(root.join("include"));
    c.file(root.join("include/miniz/miniz.c"));
    c.file(root.join("include/minimp3/minimp3.c"));
    c.file(root.join("include/stb_vorbis/stb_vorbis.c"));
    c.compile("blaze_openmpt_c");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        println!("cargo:rustc-link-lib=rpcrt4");
    }
}
