//! **OpenSCAD designs** (`.scad`, task #171). A design is a program, not a mesh, so the user's
//! own OpenSCAD builds it: run headless, the source goes in on stdin and the mesh comes back on
//! stdout as OFF (OpenSCAD's 3MF comes out truncated through a pipe), which `pb-mesh` reads.
//! From there it is an ordinary model: a still at the display fit, and the live 3D view.
//!
//! - **Its folder.** OpenSCAD runs in the design's folder, so `include <…>`, `use <…>` and
//!   `import()` find the files beside it. The app passes the item's path as its name for this
//!   (`pb_app_core::engine::decode_name`); an archive entry has no folder, and its includes
//!   fail as OpenSCAD reports them.
//! - **Nothing on disk.** No temp files in either direction, and OpenSCAD's command line
//!   writes no settings or recent-files list (checked against 2026.10.11 on 2026-12-02).
//!   Renders are kept in RAM ([`forget_renders`] drops them), so the still, the live view and
//!   Export share one run.
//! - **One at a time,** for at most [`TIMEOUT`]: OpenSCAD's Manifold backend already uses every
//!   core, and a runaway design is killed rather than left holding a decode worker.
//! - **Only when installed.** Without OpenSCAD, `.scad` isn't a supported extension, so a
//!   folder's designs stay out of the deck rather than showing as errors. OpenSCAD is GPL; it
//!   is a separate program we run, never link or ship.

use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use pb_mesh::{Limits, Model, Units};

use crate::{DecodeError, DecodeRequest, DecodedImage};

/// The longest a design may take to build. The owner's largest builds in 1.4 s; a design past
/// this is runaway or far beyond what a viewer should wait for.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// The most OFF text a build may return (about 10M triangles, the model limit).
const MAX_OUTPUT: usize = 1 << 30;

/// Renders kept: enough for a design, its neighbours in the deck, and the live view's reuse.
const KEEP: usize = 8;
/// ... within this many bytes of OFF text.
const KEEP_BYTES: usize = 256 << 20;

/// The codec name the Info panel shows.
pub(crate) const CODEC: &str = "OpenSCAD";

/// The OpenSCAD to run, found once per process: `PB_OPENSCAD` if it names a file, else the
/// usual install places for the platform, else `PATH`.
pub fn openscad() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            if let Some(p) = std::env::var_os("PB_OPENSCAD").map(PathBuf::from) {
                return p.is_file().then_some(p);
            }
            candidates().into_iter().find(|p| p.is_file())
        })
        .as_deref()
}

/// Whether `.scad` designs can be shown: OpenSCAD is installed.
pub fn available() -> bool {
    openscad().is_some()
}

/// Where OpenSCAD lives, most likely first.
fn candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    {
        // The app bundle, under its plain name or a versioned one ("OpenSCAD-2021.01.app").
        for apps in [
            Some(PathBuf::from("/Applications")),
            home.map(|h| h.join("Applications")),
        ]
        .into_iter()
        .flatten()
        {
            out.push(apps.join("OpenSCAD.app/Contents/MacOS/OpenSCAD"));
            if let Ok(dir) = std::fs::read_dir(&apps) {
                let mut named: Vec<PathBuf> = dir
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("OpenSCAD") && n.ends_with(".app"))
                    })
                    .map(|p| p.join("Contents/MacOS/OpenSCAD"))
                    .collect();
                named.sort();
                out.extend(named.into_iter().rev()); // newest version first
            }
        }
        out.push("/opt/homebrew/bin/openscad".into());
        out.push("/usr/local/bin/openscad".into());
    }
    #[cfg(windows)]
    {
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var).map(PathBuf::from) {
                out.push(dir.join("OpenSCAD").join("openscad.exe"));
                out.push(dir.join("OpenSCAD (Nightly)").join("openscad.exe"));
            }
        }
        if let Some(dir) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            out.push(dir.join("Programs").join("OpenSCAD").join("openscad.exe"));
        }
        let _ = home;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        out.push("/var/lib/flatpak/exports/bin/org.openscad.OpenSCAD".into());
        if let Some(h) = home {
            out.push(h.join(".local/share/flatpak/exports/bin/org.openscad.OpenSCAD"));
        }
        out.push("/snap/bin/openscad".into());
    }
    let exe = if cfg!(windows) {
        "openscad.exe"
    } else {
        "openscad"
    };
    if let Some(path) = std::env::var_os("PATH") {
        out.extend(std::env::split_paths(&path).map(|d| d.join(exe)));
    }
    out
}

/// The folder a design is built in: the parent of `name` when `name` is an absolute path to it
/// (the app passes one for a file on disk), else none.
fn folder_of(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if !p.is_absolute() {
        return None;
    }
    p.parent().filter(|d| d.is_dir()).map(Path::to_path_buf)
}

/// What a render is of: the source's bytes and the folder its includes resolve in.
#[derive(Clone, PartialEq, Eq)]
struct Key {
    hash: u64,
    len: usize,
    folder: Option<PathBuf>,
}

impl Key {
    fn new(bytes: &[u8], folder: Option<PathBuf>) -> Key {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        Key {
            hash: h.finish(),
            len: bytes.len(),
            folder,
        }
    }
}

type Built = Arc<Result<Vec<u8>, String>>;

/// Renders kept in RAM, newest last.
static KEPT: Mutex<VecDeque<(Key, Built)>> = Mutex::new(VecDeque::new());
/// Held while OpenSCAD runs: one build at a time, and a second ask for the same design waits
/// for the first instead of starting its own.
static RUNNING: Mutex<()> = Mutex::new(());

fn kept(key: &Key) -> Option<Built> {
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.iter()
        .find(|(k, _)| k == key)
        .map(|(_, b)| Arc::clone(b))
}

fn keep(key: Key, built: Built) {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|(k, _)| *k != key);
    kept.push_back((key, built));
    let size = |b: &Built| b.as_ref().as_ref().map_or(0, Vec::len);
    while kept.len() > KEEP
        || (kept.len() > 1 && kept.iter().map(|(_, b)| size(b)).sum::<usize>() > KEEP_BYTES)
    {
        kept.pop_front();
    }
}

/// Drop every kept render: they are derived from what was viewed, so they go with the other
/// RAM caches at session teardown.
pub fn forget_renders() {
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Build the design `bytes` (named `name`, a path when it is a file on disk) into OFF text,
/// or OpenSCAD's own account of why it couldn't.
fn build(name: &str, bytes: &[u8]) -> Built {
    let key = Key::new(bytes, folder_of(name));
    if let Some(b) = kept(&key) {
        return b;
    }
    let _one = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = kept(&key) {
        return b; // built while this waited
    }
    let built = Arc::new(match openscad() {
        None => Err("OpenSCAD isn't installed".to_string()),
        Some(bin) => run(bin, key.folder.as_deref(), bytes, TIMEOUT),
    });
    keep(key, Arc::clone(&built));
    built
}

/// Run OpenSCAD on `source`, in `folder`, for at most `timeout`.
fn run(
    bin: &Path,
    folder: Option<&Path>,
    source: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new(bin);
    cmd.args(["--export-format", "off", "-o", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(folder) = folder {
        cmd.current_dir(folder);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("OpenSCAD couldn't start: {e}"))?;
    // Feed and drain on threads, so a full pipe in either direction can't stall the other.
    let mut stdin = child.stdin.take().expect("piped");
    let source = source.to_vec();
    let feed = std::thread::spawn(move || {
        let _ = stdin.write_all(&source); // a design that errors early stops reading
    });
    let mut out = child.stdout.take().expect("piped");
    let drain = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let r = (&mut out).take(MAX_OUTPUT as u64 + 1).read_to_end(&mut buf);
        // Past the cap, keep draining so OpenSCAD finishes rather than stalls on a full pipe.
        let _ = std::io::copy(&mut out, &mut std::io::sink());
        r.map(|_| buf)
    });
    let mut err = child.stderr.take().expect("piped");
    let errs = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut err).take(1 << 20).read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Err(format!("OpenSCAD: {e}")),
        }
    };
    let _ = feed.join();
    let off = drain.join().ok().and_then(Result::ok).unwrap_or_default();
    let log = errs.join().unwrap_or_default();
    if status.is_none() {
        return Err(format!(
            "OpenSCAD took longer than {} seconds",
            timeout.as_secs()
        ));
    }
    if off.len() > MAX_OUTPUT {
        return Err("the design is too large to show".into());
    }
    if off.is_empty() {
        return Err(failure(&log));
    }
    Ok(off)
}

/// What to tell the user when OpenSCAD made nothing, from its log: its first error, with the
/// `<stdin>` it was fed renamed; else that the design makes no shapes; else its last word.
fn failure(log: &str) -> String {
    const MAX: usize = 300;
    let clip = |s: &str| -> String {
        let s = s.trim();
        match s.char_indices().nth(MAX) {
            Some((i, _)) => format!("{}...", &s[..i]),
            None => s.to_string(),
        }
    };
    if let Some(line) = log.lines().find(|l| l.trim_start().starts_with("ERROR:")) {
        let msg = line.trim_start().trim_start_matches("ERROR:").trim();
        let msg = match msg.rsplit_once(" in file <stdin>, line ") {
            Some((what, n)) => format!("{what} (line {n})"),
            None => msg.to_string(),
        };
        return clip(&format!("OpenSCAD: {msg}"));
    }
    if log.contains("top level object is empty") {
        return "this design makes no shapes (it may be a library for other files)".into();
    }
    match log.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
        Some(last) => clip(&format!("OpenSCAD made no shapes: {last}")),
        None => "OpenSCAD made no shapes".into(),
    }
}

/// The design as a model: built by OpenSCAD (or a kept build), read as OFF, in millimetres
/// (OpenSCAD's unit for printing, which its own 3MF export declares).
pub(crate) fn load(name: &str, bytes: &[u8], limits: &Limits) -> Result<Model, DecodeError> {
    let built = build(name, bytes);
    let off = built
        .as_ref()
        .as_ref()
        .map_err(|why| DecodeError::Corrupt(why.clone()))?;
    let mut model =
        pb_mesh::parse_off(off, limits).map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    model.facts.units = Units::Millimetre;
    Ok(model)
}

/// A design as a still at the display fit, like any model.
pub(crate) fn decode(name: &str, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    let model = load(name, req.bytes, &Limits::default())?;
    if model.is_empty() {
        return Err(DecodeError::Corrupt(
            "this design makes no shapes".to_string(),
        ));
    }
    crate::model::render_still(model, CODEC, req.fit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_named_bytes, FitBox};

    #[test]
    fn openscads_errors_read_as_plain_reasons() {
        let log = "WARNING: x\nERROR: Assertion '(a <= b)' failed: \"too high\" in file <stdin>, line 798\nTRACE: called by 'assert'\n";
        assert_eq!(
            failure(log),
            "OpenSCAD: Assertion '(a <= b)' failed: \"too high\" (line 798)"
        );
        let log = "ERROR: Parser error: syntax error in file kettle-mount.scad, line 12\n";
        assert_eq!(
            failure(log),
            "OpenSCAD: Parser error: syntax error in file kettle-mount.scad, line 12"
        );
        assert_eq!(
            failure("ECHO: 1\nCurrent top level object is empty.\n"),
            "this design makes no shapes (it may be a library for other files)"
        );
        assert_eq!(failure(""), "OpenSCAD made no shapes");
        assert_eq!(
            failure("\nsegfault\n\n"),
            "OpenSCAD made no shapes: segfault"
        );
        let long = format!("ERROR: {}", "x".repeat(1000));
        assert!(failure(&long).chars().count() < 320);
    }

    #[test]
    fn only_an_absolute_path_gives_a_folder() {
        let here = std::env::temp_dir().join("part.scad");
        assert_eq!(
            folder_of(&here.to_string_lossy()).as_deref(),
            Some(std::env::temp_dir().as_path())
        );
        assert_eq!(folder_of("part.scad"), None);
        assert_eq!(folder_of("models/part.scad"), None, "an archive entry");
        assert_eq!(folder_of("/no/such/folder/part.scad"), None);
    }

    #[test]
    fn renders_are_kept_newest_last_within_the_budget() {
        forget_renders();
        let key = |n: u8| Key::new(&[n], None);
        for n in 0..(KEEP as u8 + 2) {
            keep(key(n), Arc::new(Ok(vec![n])));
        }
        assert!(
            kept(&key(0)).is_none() && kept(&key(1)).is_none(),
            "the oldest go"
        );
        assert!(kept(&key(KEEP as u8 + 1)).is_some());
        // The same design kept again moves to the back, not twice.
        keep(key(2), Arc::new(Ok(vec![9])));
        assert_eq!(kept(&key(2)).unwrap().as_ref().as_ref().unwrap(), &vec![9]);
        assert_eq!(KEPT.lock().unwrap().len(), KEEP);
        forget_renders();
        assert!(kept(&key(2)).is_none());
    }

    /// A folder of designs (`PB_SCAD_CORPUS`, searched recursively) built and drawn at
    /// 1600 x 1200 under their paths, with timings; `PB_SCAD_OUT` names a folder for the PNGs.
    #[test]
    #[ignore = "needs PB_SCAD_CORPUS and OpenSCAD"]
    fn the_corpus_builds() {
        let Ok(dir) = std::env::var("PB_SCAD_CORPUS") else {
            return;
        };
        let out = std::env::var("PB_SCAD_OUT").ok();
        let mut files = Vec::new();
        let mut stack = vec![PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("scad"))
                {
                    files.push(p);
                }
            }
        }
        files.sort();
        let fit = FitBox {
            max_width: 1600,
            max_height: 1200,
        };
        for p in &files {
            let bytes = std::fs::read(p).unwrap();
            let name = p.file_name().unwrap().to_string_lossy();
            let t = Instant::now();
            let r = decode_named_bytes(&p.to_string_lossy(), &bytes, Some(fit), false);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            match r {
                Ok(img) => {
                    println!("ok   {ms:8.1} ms  {}x{}  {name}", img.width, img.height);
                    if let Some(out) = &out {
                        let f = std::fs::File::create(format!("{out}/{name}.png")).unwrap();
                        let mut enc = png::Encoder::new(f, img.width, img.height);
                        enc.set_color(png::ColorType::Rgba);
                        enc.set_depth(png::BitDepth::Eight);
                        enc.write_header()
                            .unwrap()
                            .write_image_data(&img.pixels)
                            .unwrap();
                    }
                }
                Err(e) => println!("FAIL {ms:8.1} ms  {name}: {e}"),
            }
        }
    }

    /// The real thing, where OpenSCAD is installed (skipped elsewhere, as on CI).
    #[test]
    fn a_design_builds_through_openscad_with_its_colours_and_includes() {
        let Some(bin) = openscad() else {
            eprintln!("OpenSCAD not installed: skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("pb-scad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("parts.scad"),
            "module peg() cylinder(h = 8, r = 2, $fn = 24);\n",
        )
        .unwrap();
        let src = "use <parts.scad>\ncolor(\"red\") cube(10);\ntranslate([15, 0, 0]) peg();\n";
        let name = dir.join("design.scad");
        let fit = FitBox {
            max_width: 320,
            max_height: 240,
        };
        let img = decode_named_bytes(&name.to_string_lossy(), src.as_bytes(), Some(fit), false)
            .expect("builds");
        assert_eq!(img.codec, CODEC);
        assert!(img.width <= 320 && img.height <= 240);
        let reddish = img
            .pixels
            .chunks_exact(4)
            .filter(|p| p[3] > 0 && p[0] as i32 > p[1] as i32 + 60)
            .count();
        assert!(reddish > 500, "the red cube is drawn ({reddish} px)");
        // The included peg came through: the model is wider than the cube.
        let model = load(&name.to_string_lossy(), src.as_bytes(), &Limits::default()).unwrap();
        let size = model.bounds().unwrap().size();
        assert!((size[0] - 17.0).abs() < 0.01, "cube + gap + peg: {size:?}");
        assert!(model.triangle_colors.is_some());
        // Without its folder, the include isn't found and only the cube is built.
        let alone = load("design.scad", src.as_bytes(), &Limits::default()).unwrap();
        assert!((alone.bounds().unwrap().size()[0] - 10.0).abs() < 0.01);

        // OpenSCAD's own errors come back as the reason.
        let e = decode_named_bytes("bad.scad", b"assert(false, \"nope\");", Some(fit), false)
            .unwrap_err();
        assert!(e.to_string().contains("nope"), "{e}");
        let e =
            decode_named_bytes("lib.scad", b"module m() cube(1);", Some(fit), false).unwrap_err();
        assert!(e.to_string().contains("makes no shapes"), "{e}");

        // A runaway design is stopped.
        let t = Instant::now();
        let e = run(
            bin,
            None,
            // Ten billion empty steps: minutes of work in a flat ~30 MB.
            b"echo(len([for (i = [0:1e5]) for (j = [0:1e5]) if (i < 0) i]));",
            Duration::from_millis(500),
        )
        .unwrap_err();
        assert!(e.contains("longer than"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
