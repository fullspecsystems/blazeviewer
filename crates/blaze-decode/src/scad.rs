//! **OpenSCAD designs** (`.scad`, task #171). A design is a program, not a mesh, so the user's
//! own OpenSCAD builds it: run headless, the source goes in on stdin and the mesh comes back on
//! stdout as OFF (OpenSCAD's 3MF comes out truncated through a pipe), which `blaze-mesh` reads.
//! From there it is an ordinary model: a still at the display fit, and the live 3D view.
//!
//! - **Its folder.** OpenSCAD runs in the design's folder, so `include <…>`, `use <…>` and
//!   `import()` find the files beside it. The app passes the item's path as its name for this
//!   (`blaze_app_core::engine::decode_name`); an archive entry has no folder, and its includes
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
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use blaze_mesh::{Limits, Model, Units};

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

/// The design's path when `name` is an absolute path to a file on disk (the app passes one for
/// such a file), else none: an archive entry, or a bare name.
fn design_path(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    (p.is_absolute() && p.parent().is_some_and(Path::is_dir)).then(|| p.to_path_buf())
}

/// The folder a design is built in (see [`design_path`]).
#[cfg(test)]
fn folder_of(name: &str) -> Option<PathBuf> {
    design_path(name).and_then(|p| p.parent().map(Path::to_path_buf))
}

/// What a render is of: the source's bytes and, for a design on disk, its path (whose folder
/// its includes resolve in).
#[derive(Clone, PartialEq, Eq)]
struct Key {
    hash: u64,
    len: usize,
    path: Option<PathBuf>,
}

impl Key {
    fn new(bytes: &[u8], path: Option<PathBuf>) -> Key {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        Key {
            hash: h.finish(),
            len: bytes.len(),
            path,
        }
    }

    fn folder(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }
}

/// A file as a build found it: its modified time and length, or `None` when it wasn't there
/// (an include not written yet, or one OpenSCAD finds in a library folder instead).
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
}

/// The files an OpenSCAD build read (task #171), stamped as they were when it began: the design
/// and, followed recursively, what it includes, uses and imports. What to watch to know when the
/// build is out of date.
#[derive(Debug, Clone, PartialEq)]
pub struct ScadDeps {
    design: PathBuf,
    files: Vec<(PathBuf, Stamp)>,
}

impl ScadDeps {
    fn now(design: &Path, source: &[u8]) -> ScadDeps {
        let files = dependencies(design, &String::from_utf8_lossy(source));
        ScadDeps {
            design: design.to_path_buf(),
            files: files.into_iter().map(|f| (f.clone(), stamp(&f))).collect(),
        }
    }

    /// The files that differ now from when the build began. Stats each one, so it may block
    /// on a slow or sleeping disk: call it off the event loop.
    pub fn changed(&self) -> Vec<PathBuf> {
        self.files
            .iter()
            .filter(|(f, was)| stamp(f) != *was)
            .map(|(f, _)| f.clone())
            .collect()
    }

    /// Every file watched, the design first.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|(f, _)| f.as_path())
    }

    fn reads_any(&self, changed: &[PathBuf]) -> bool {
        self.files.iter().any(|(f, _)| changed.contains(f))
    }
}

/// The most files a design's watch list follows.
const MAX_DEPS: usize = 64;

/// What a design on disk reads: itself, then what it includes, uses and imports, recursively,
/// each resolved beside the file that names it (OpenSCAD's first place to look). Library folders
/// aren't followed: they rarely change under a design, and a path not found beside its file is
/// still listed, so writing it later counts as a change.
fn dependencies(design: &Path, source: &str) -> Vec<PathBuf> {
    let mut out = vec![tidy(design)];
    let mut queue = vec![(tidy(design), source.to_string(), 0)];
    while let Some((file, src, depth)) = queue.pop() {
        let dir = file.parent().unwrap_or(Path::new("")).to_path_buf();
        for r in outline::references(&src) {
            let p = tidy(&dir.join(&r));
            if out.len() >= MAX_DEPS || out.contains(&p) {
                continue;
            }
            out.push(p.clone());
            let scad = p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("scad"));
            if scad && depth < 8 {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    queue.push((p, text, depth + 1));
                }
            }
        }
    }
    out
}

/// `a/./b/../c` as `a/c`, without touching the disk, so one file has one name in a watch list.
fn tidy(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// What a build came to.
enum Outcome {
    /// OFF text for each part: the design's, or for a library that draws nothing at its top
    /// level, one per module previewed (`preview` names them).
    Shapes {
        parts: Vec<Vec<u8>>,
        preview: Vec<String>,
    },
    /// A valid file with nothing to draw, and a note for the user on why.
    Nothing(String),
    /// OpenSCAD couldn't build it, in its own words.
    Failed(String),
}

type Built = Arc<Outcome>;

/// A kept build, with what it read for a design on disk.
struct Kept {
    key: Key,
    built: Built,
    deps: Option<ScadDeps>,
}

/// Renders kept in RAM, least recently used first.
static KEPT: Mutex<VecDeque<Kept>> = Mutex::new(VecDeque::new());
/// What OpenSCAD is building, and since when.
static RUNNING: Mutex<Vec<(Key, Instant)>> = Mutex::new(Vec::new());
static DONE: Condvar = Condvar::new();

/// How long a design waits for another one. It's longer than any reasonable design takes. One on a share that has
/// stopped answering never ends, and nothing can end it.
const PATIENCE: Duration = Duration::from_secs(10);

/// Held while OpenSCAD runs: one build at a time, and a second ask for the same design waits
/// for the first instead of starting its own.
struct Turn(Key);

impl Turn {
    fn wait(key: &Key, patience: Duration) -> Turn {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let same = running.iter().any(|(k, _)| k == key);
            let left = (running.iter()).map(|(_, began)| patience.saturating_sub(began.elapsed()));
            let left = left.max().unwrap_or_default();
            if !same && left.is_zero() {
                running.push((key.clone(), Instant::now()));
                return Turn(key.clone());
            }
            let left = if left.is_zero() { patience } else { left };
            let woken = DONE.wait_timeout(running, left);
            running = woken.unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        running.retain(|(k, _)| *k != self.0);
        DONE.notify_all();
    }
}

/// A kept build of `key`, marked most recently used.
fn kept(key: &Key) -> Option<Built> {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    let at = kept.iter().position(|k| k.key == *key)?;
    let hit = kept.remove(at)?;
    let built = Arc::clone(&hit.built);
    kept.push_back(hit);
    Some(built)
}

fn keep(key: Key, built: Built, deps: Option<ScadDeps>) {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|k| k.key != key);
    kept.push_back(Kept { key, built, deps });
    let size = |b: &Built| match b.as_ref() {
        Outcome::Shapes { parts, .. } => parts.iter().map(Vec::len).sum(),
        _ => 0,
    };
    while kept.len() > KEEP
        || (kept.len() > 1 && kept.iter().map(|k| size(&k.built)).sum::<usize>() > KEEP_BYTES)
    {
        kept.pop_front();
    }
}

/// What the newest kept build of the design at `path` (a design on disk, named as the app
/// decodes it) read, stamped as it began; `None` before it is built.
pub fn deps_of(path: &str) -> Option<ScadDeps> {
    let design = tidy(Path::new(path));
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.iter()
        .rev()
        .filter_map(|k| k.deps.as_ref())
        .find(|d| d.design == design)
        .cloned()
}

/// Drop every kept build that read any of `changed`, so the next decode of each rebuilds.
pub fn forget_builds_reading(changed: &[PathBuf]) {
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|k| !k.deps.as_ref().is_some_and(|d| d.reads_any(changed)));
}

/// Drop every kept render: they are derived from what was viewed, so they go with the other
/// RAM caches at session teardown.
pub fn forget_renders() {
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// Build the design `bytes` (named `name`, a path when it is a file on disk).
fn build(name: &str, bytes: &[u8]) -> Built {
    let key = Key::new(bytes, design_path(name));
    if let Some(b) = kept(&key) {
        return b;
    }
    let _turn = Turn::wait(&key, PATIENCE);
    if let Some(b) = kept(&key) {
        return b; // built while this waited
    }
    // Stamped before OpenSCAD reads anything, so a save during the build counts as a change.
    let deps = key.path.as_deref().map(|p| ScadDeps::now(p, bytes));
    let built = Arc::new(match openscad() {
        None => Outcome::Failed("OpenSCAD isn't installed".to_string()),
        Some(bin) => build_with(bin, key.folder(), bytes),
    });
    keep(key, Arc::clone(&built), deps);
    built
}

fn build_with(bin: &Path, folder: Option<&Path>, source: &[u8]) -> Outcome {
    match run(bin, folder, source, TIMEOUT) {
        Ok(off) => Outcome::Shapes {
            parts: vec![off],
            preview: Vec::new(),
        },
        Err(Failure::Error(why)) => Outcome::Failed(why),
        Err(Failure::Empty) => preview(bin, folder, source),
    }
}

/// The most modules a library's preview builds.
const MAX_PREVIEW: usize = 8;

/// A file that draws nothing at its top level, usually a library of parts for other designs:
/// its modules that run on their own (no required arguments, not a wrapper of `children()`,
/// not a piece of another module), each built alone, as the file's own "uncomment to preview"
/// line would. A note on why there's nothing when none does.
fn preview(bin: &Path, folder: Option<&Path>, source: &[u8]) -> Outcome {
    let modules = outline::modules(&String::from_utf8_lossy(source));
    let started = Instant::now();
    let (mut parts, mut shown) = (Vec::new(), Vec::new());
    for m in modules.iter().filter(|m| m.runs_alone()).take(MAX_PREVIEW) {
        let left = TIMEOUT.saturating_sub(started.elapsed());
        if left.is_zero() {
            break;
        }
        let mut src = source.to_vec();
        src.extend_from_slice(format!("\n{}();\n", m.name).as_bytes());
        if let Ok(off) = run(bin, folder, &src, left) {
            parts.push(off);
            shown.push(format!("{}()", m.name));
        }
    }
    if parts.is_empty() {
        return Outcome::Nothing(nothing_note(&modules));
    }
    Outcome::Shapes {
        parts,
        preview: shown,
    }
}

/// Why a file has nothing to show, in a line short enough for the card.
fn nothing_note(modules: &[outline::Module]) -> String {
    if modules.is_empty() {
        return "It draws nothing by itself. Other designs may use its values.".into();
    }
    match modules.iter().find(|m| m.needs_args) {
        Some(m) => format!(
            "Its modules need arguments, such as {}(), so nothing is drawn.",
            m.name
        ),
        None => "It draws nothing by itself, and its modules draw nothing alone.".into(),
    }
}

/// Why OpenSCAD made nothing.
#[derive(Debug, PartialEq)]
enum Failure {
    /// It ran cleanly, but the file's top level makes no shapes.
    Empty,
    /// It stopped, or couldn't run: the reason, for the user.
    Error(String),
}

/// Run OpenSCAD on `source`, in `folder`, for at most `timeout`.
fn run(
    bin: &Path,
    folder: Option<&Path>,
    source: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, Failure> {
    let mut cmd = Command::new(bin);
    cmd.args(["--export-format", "off", "-o", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A design without a folder, such as an archive's, finds nothing beside itself, and not what happens to be where
    // Blaze was started either.
    if let Some(folder) = folder.or_else(|| bin.parent().filter(|p| p.is_dir())) {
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
        .map_err(|e| Failure::Error(format!("OpenSCAD couldn't start: {e}")))?;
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
            Err(e) => return Err(Failure::Error(format!("OpenSCAD: {e}"))),
        }
    };
    let _ = feed.join();
    let off = drain.join().ok().and_then(Result::ok).unwrap_or_default();
    let log = errs.join().unwrap_or_default();
    if status.is_none() {
        return Err(Failure::Error(format!(
            "OpenSCAD took longer than {} seconds",
            timeout.as_secs()
        )));
    }
    if off.len() > MAX_OUTPUT {
        return Err(Failure::Error("The design is too large to show".into()));
    }
    if off.is_empty() {
        return Err(failure(&log));
    }
    Ok(off)
}

/// Why OpenSCAD made nothing, from its log: its first error, with the `<stdin>` it was fed
/// renamed; else a clean empty top level; else its last word.
fn failure(log: &str) -> Failure {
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
        return Failure::Error(clip(&format!("OpenSCAD: {msg}")));
    }
    if log.contains("top level object is empty") {
        return Failure::Empty;
    }
    Failure::Error(
        match log.lines().rev().map(str::trim).find(|l| !l.is_empty()) {
            Some(last) => clip(&format!("OpenSCAD made no shapes: {last}")),
            None => "OpenSCAD made no shapes".into(),
        },
    )
}

/// Marks a model that previews a library's modules rather than drawing the file's top level
/// (a `ModelFacts::metadata` key; the value names the modules).
const PREVIEW_KEY: &str = "OpenSCAD preview";

/// The design as a model: built by OpenSCAD (or a kept build), read as OFF, in millimetres
/// (OpenSCAD's unit for printing, which its own 3MF export declares). A library's previewed
/// modules are laid out side by side.
pub(crate) fn load(name: &str, bytes: &[u8], limits: &Limits) -> Result<Model, DecodeError> {
    let built = build(name, bytes);
    let (parts, preview) = match built.as_ref() {
        Outcome::Shapes { parts, preview } => (parts, preview),
        Outcome::Nothing(note) => return Err(DecodeError::NothingToShow(note.clone())),
        Outcome::Failed(why) => return Err(DecodeError::Corrupt(why.clone())),
    };
    let models = parts
        .iter()
        .map(|off| blaze_mesh::parse_off(off, limits))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    let mut model = blaze_mesh::side_by_side(models);
    if model.triangles.len() > limits.max_triangles {
        return Err(DecodeError::Corrupt(format!(
            "model too large: more than {} triangles",
            limits.max_triangles
        )));
    }
    model.facts.units = Units::Millimetre;
    if !preview.is_empty() {
        model
            .facts
            .metadata
            .push((PREVIEW_KEY.into(), preview.join(", ")));
    }
    Ok(model)
}

/// The codec the Info panel names for a model [`load`]ed from a design.
pub(crate) fn codec(model: &Model) -> &'static str {
    if model.facts.metadata.iter().any(|(k, _)| k == PREVIEW_KEY) {
        "OpenSCAD (module preview)"
    } else {
        CODEC
    }
}

/// A design as a still at the display fit, like any model.
pub(crate) fn decode(name: &str, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    let model = load(name, req.bytes, &Limits::default())?;
    if model.is_empty() {
        return Err(DecodeError::NothingToShow(
            "It draws nothing by itself.".to_string(),
        ));
    }
    let codec = codec(&model);
    crate::model::render_still(model, codec, req.fit, req.bytes.len())
}

/// Just enough of the OpenSCAD language to list a file's own top-level modules, for the
/// preview: comments, strings and `include <…>` paths skipped, then each `module name(…)`
/// at the top level read for its parameters and the extent of its body.
mod outline {
    /// A module defined at the file's top level.
    #[derive(Debug, PartialEq)]
    pub(super) struct Module {
        pub name: String,
        /// A parameter has no default.
        pub needs_args: bool,
        /// It wraps `children()`, so alone it draws nothing.
        pub takes_children: bool,
        /// Another of the file's modules uses it: a piece, not a part.
        pub called: bool,
    }

    impl Module {
        pub fn runs_alone(&self) -> bool {
            !self.needs_args && !self.takes_children && !self.called
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    enum Tok {
        Ident(String),
        Punct(char),
        /// A string literal's text, escapes left as written.
        Str(String),
        /// The path of an `include <…>` or `use <…>`.
        Path(String),
        Other,
    }

    fn lex(src: &str) -> Vec<Tok> {
        let b = src.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            let c = b[i];
            if c.is_ascii_whitespace() {
                i += 1;
            } else if c == b'/' && b.get(i + 1) == Some(&b'/') {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            } else if c == b'"' {
                i += 1;
                let start = i;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                let text = src.get(start..i.min(b.len())).unwrap_or("");
                out.push(Tok::Str(text.to_string()));
                i += 1;
            } else if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$')
                {
                    i += 1;
                }
                let word = &src[start..i];
                // `include <path>` / `use <path>`: the path is no code.
                if word == "include" || word == "use" {
                    let mut j = i;
                    while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                        j += 1;
                    }
                    if b.get(j) == Some(&b'<') {
                        let start = j + 1;
                        while j < b.len() && b[j] != b'>' && b[j] != b'\n' {
                            j += 1;
                        }
                        if let Some(path) = src.get(start..j) {
                            out.push(Tok::Path(path.trim().to_string()));
                        }
                        i = j + 1;
                        continue;
                    }
                }
                out.push(Tok::Ident(word.to_string()));
            } else if c.is_ascii_digit() || c == b'.' {
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.') {
                    i += 1;
                }
                out.push(Tok::Other);
            } else if c >= 0x80 {
                i += src[i..].chars().next().map_or(1, char::len_utf8);
                out.push(Tok::Other);
            } else {
                out.push(Tok::Punct(c as char));
                i += 1;
            }
        }
        out
    }

    /// The index of the bracket closing the one at `open`, if it is closed.
    fn closing(t: &[Tok], open: usize) -> Option<usize> {
        let (o, c) = match t[open] {
            Tok::Punct('(') => ('(', ')'),
            Tok::Punct('[') => ('[', ']'),
            _ => ('{', '}'),
        };
        let mut depth = 0;
        for (k, tok) in t.iter().enumerate().skip(open) {
            if *tok == Tok::Punct(o) {
                depth += 1;
            } else if *tok == Tok::Punct(c) {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
        }
        None
    }

    fn is_else(t: Option<&Tok>) -> bool {
        matches!(t, Some(Tok::Ident(w)) if w == "else")
    }

    /// Just past the statement starting at `i`: a `{ block }`, or everything to its `;`, with
    /// any `else` branch.
    fn statement_end(t: &[Tok], mut i: usize) -> usize {
        let mut depth = 0i32;
        while i < t.len() {
            match t[i] {
                Tok::Punct('(' | '[') => depth += 1,
                Tok::Punct(')' | ']') => depth -= 1,
                Tok::Punct('{') if depth <= 0 => {
                    let Some(close) = closing(t, i) else {
                        return t.len();
                    };
                    i = close + 1;
                    if is_else(t.get(i)) {
                        i += 1;
                        continue;
                    }
                    return i;
                }
                Tok::Punct(';') if depth <= 0 => {
                    i += 1;
                    if is_else(t.get(i)) {
                        i += 1;
                        continue;
                    }
                    return i;
                }
                _ => {}
            }
            i += 1;
        }
        t.len()
    }

    /// Whether a parameter list (between its parentheses) has one with no default.
    fn needs_args(params: &[Tok]) -> bool {
        let mut depth = 0;
        let (mut any, mut defaulted) = (false, false);
        for tok in params {
            match tok {
                Tok::Punct('(' | '[' | '{') => depth += 1,
                Tok::Punct(')' | ']' | '}') => depth -= 1,
                Tok::Punct(',') if depth == 0 => {
                    if any && !defaulted {
                        return true;
                    }
                    (any, defaulted) = (false, false);
                    continue;
                }
                Tok::Punct('=') if depth == 0 => defaulted = true,
                _ => {}
            }
            any = true;
        }
        any && !defaulted
    }

    /// The files `src` reads, as written: its `include <…>` and `use <…>` paths, and the file
    /// of each `import(…)` and `surface(…)` given as a literal string.
    pub(super) fn references(src: &str) -> Vec<String> {
        let t = lex(src);
        let mut out = Vec::new();
        for (k, tok) in t.iter().enumerate() {
            match tok {
                Tok::Path(p) => out.push(p.clone()),
                Tok::Ident(w)
                    if (w == "import" || w == "surface")
                        && t.get(k + 1) == Some(&Tok::Punct('(')) =>
                {
                    // The first string in its argument list: the file, positional or `file =`.
                    let close = closing(&t, k + 1).unwrap_or(t.len());
                    if let Some(Tok::Str(f)) =
                        t[k + 1..close].iter().find(|x| matches!(x, Tok::Str(_)))
                    {
                        out.push(f.clone());
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub(super) fn modules(src: &str) -> Vec<Module> {
        let t = lex(src);
        let mut defs: Vec<(Module, std::ops::Range<usize>)> = Vec::new();
        let (mut depth, mut i) = (0i32, 0);
        while i < t.len() {
            match &t[i] {
                Tok::Punct('{') => depth += 1,
                Tok::Punct('}') => depth -= 1,
                Tok::Ident(w) if w == "module" && depth == 0 => {
                    if let (Some(Tok::Ident(name)), Some(Tok::Punct('('))) =
                        (t.get(i + 1), t.get(i + 2))
                    {
                        let Some(close) = closing(&t, i + 2) else {
                            break; // unbalanced to the end: nothing more to read
                        };
                        let end = statement_end(&t, close + 1);
                        let body = close + 1..end;
                        let takes_children = t[body.clone()].iter().any(
                            |x| matches!(x, Tok::Ident(w) if w == "children" || w == "$children"),
                        );
                        defs.push((
                            Module {
                                name: name.clone(),
                                needs_args: needs_args(&t[i + 3..close]),
                                takes_children,
                                called: false,
                            },
                            body,
                        ));
                        i = end;
                        continue;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        let calls = |body: &std::ops::Range<usize>, name: &str| {
            t[body.clone()]
                .windows(2)
                .any(|w| matches!(&w[0], Tok::Ident(n) if n == name) && w[1] == Tok::Punct('('))
        };
        let called: Vec<bool> = defs
            .iter()
            .enumerate()
            .map(|(k, (m, _))| {
                defs.iter()
                    .enumerate()
                    .any(|(j, (_, body))| j != k && calls(body, &m.name))
            })
            .collect();
        defs.into_iter()
            .zip(called)
            .map(|((mut m, _), c)| {
                m.called = c;
                m
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn alone(src: &str) -> Vec<String> {
            modules(src)
                .into_iter()
                .filter(Module::runs_alone)
                .map(|m| m.name)
                .collect()
        }

        #[test]
        fn a_parts_library_previews_its_top_module() {
            // The shape of the owner's Hue Bloom proxy: pieces, the part they make, and a
            // transform helper, with the preview call commented out.
            let src = r##"
                include <lib/a b.scad>
                $fn = 96;
                module stalk_solid(extra = 0) { rotate_extrude() polygon([[0, 4]]); }
                module above_foot_plane(size = 400, offset = 0) translate([0, 0, -1]) cube(size);
                module bloom_stalk() { intersection() { stalk_solid(); above_foot_plane(); } }
                module bloom_head() { sphere(1); }
                module bloom_face() { cylinder(d = 2, h = 0.4); }
                module bloom(lit = true) {
                    color("#f4f2ee") { bloom_head(); bloom_stalk(); }
                    color(lit ? "#ffe9a8" : "#e8e6e0") bloom_face();
                }
                module align_z(v) { rotate([0, acos(v[2] / norm(v)), 0]) children(); }
                // bloom();  // uncomment to preview the proxy alone
            "##;
            assert_eq!(alone(src), ["bloom"]);
            let ms = modules(src);
            let align = ms.iter().find(|m| m.name == "align_z").unwrap();
            assert!(align.needs_args && align.takes_children);
        }

        #[test]
        fn single_statement_bodies_and_else_branches_are_read_whole() {
            let src = "module k(turn = 0) rotate(turn) { a(); b(); }\n\
                       module a() if (true) cube(1); else c();\n\
                       module b() difference() { cube(2); sphere(1); }\n\
                       module c() sphere(2);\n\
                       x = 1;";
            // `c` is used in a's else branch; k uses a and b.
            assert_eq!(alone(src), ["k"]);
        }

        #[test]
        fn comments_and_strings_hide_what_looks_like_code() {
            let src = "/* module ghost() { } */\nmodule real() { echo(\"module fake() {\"); \
                       cube(1); }\n// module gone() cube(1);\nmodule other(s = \"}\") cube(1);";
            let names: Vec<String> = modules(src).into_iter().map(|m| m.name).collect();
            assert_eq!(names, ["real", "other"]);
        }

        #[test]
        fn a_module_calling_itself_is_still_a_part() {
            let src =
                "module tree(n = 3) { cube(1); if (n > 0) translate([0, 0, 1]) tree(n - 1); }";
            assert_eq!(alone(src), ["tree"]);
        }

        #[test]
        fn modules_nested_in_blocks_and_parameter_files_list_nothing() {
            assert!(modules("if (true) { module hidden() cube(1); }").is_empty());
            assert!(modules("kb_edge = [61, 139]; echo(PARAMS = [[\"a\", 1]]);").is_empty());
            assert!(modules("").is_empty());
            // Unbalanced junk never panics.
            for src in [
                "module",
                "module m(",
                "module m() {",
                "module m(a = [1, ) }",
                "}}}{{",
            ] {
                let _ = modules(src);
            }
        }

        #[test]
        fn the_files_a_design_reads_are_listed() {
            let src = "include <../kettle-mount.scad>\nuse <parts/board parts.scad> // x\n\
                       // include <commented.scad>\nimport(\"plate.stl\");\n\
                       translate([1, 0, 0]) import(file = \"logo.svg\", center = true);\n\
                       surface(file = \"height.dat\");\nlabel = \"not a file\";\n\
                       import(name);\n";
            assert_eq!(
                references(src),
                [
                    "../kettle-mount.scad",
                    "parts/board parts.scad",
                    "plate.stl",
                    "logo.svg",
                    "height.dat"
                ]
            );
        }

        #[test]
        fn junk_never_panics() {
            use proptest::prelude::*;
            let mut runner =
                proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(500));
            let piece = prop_oneof![
                Just("module ".to_string()),
                Just("import(".to_string()),
                Just("m".to_string()),
                Just("children()".to_string()),
                Just(" else ".to_string()),
                Just("include <".to_string()),
                "[(){}\\[\\];=,\"/*<>\n a-z0-9é]{0,6}",
            ];
            runner
                .run(&proptest::collection::vec(piece, 0..30), |parts| {
                    let _ = modules(&parts.concat());
                    let _ = references(&parts.concat());
                    Ok(())
                })
                .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_named_bytes, FitBox};

    /// The kept builds are one store for the process: tests that fill, clear or count it take
    /// turns.
    fn store() -> std::sync::MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Task #322: a design on a share that had stopped answering held up all others for good.
    #[test]
    fn a_design_that_never_ends_doesnt_hold_up_the_others() {
        let _store = store();
        let key = |name: &str| Key::new(name.as_bytes(), None);
        let ms = Duration::from_millis;
        let began = Instant::now();
        let stuck = Turn::wait(&key("stuck"), ms(300));
        // One after the other, as long as it's in time.
        let next = std::thread::spawn(move || {
            drop(Turn::wait(&key("next"), ms(300)));
            began.elapsed()
        });
        assert!(next.join().unwrap() >= ms(300));
        // It's still at it, but nobody waits for it any more, except for itself.
        drop(Turn::wait(&key("another"), ms(300)));
        let (tell, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _turn = Turn::wait(&key("stuck"), ms(300));
            let _ = tell.send(());
        });
        assert!(heard.recv_timeout(ms(400)).is_err(), "the same one waits");
        drop(stuck);
        assert!(heard.recv_timeout(Duration::from_secs(10)).is_ok());
    }

    #[test]
    fn openscads_errors_read_as_plain_reasons() {
        let err = |s: &str| Failure::Error(s.to_string());
        let log = "WARNING: x\nERROR: Assertion '(a <= b)' failed: \"too high\" in file <stdin>, line 798\nTRACE: called by 'assert'\n";
        assert_eq!(
            failure(log),
            err("OpenSCAD: Assertion '(a <= b)' failed: \"too high\" (line 798)")
        );
        let log = "ERROR: Parser error: syntax error in file kettle-mount.scad, line 12\n";
        assert_eq!(
            failure(log),
            err("OpenSCAD: Parser error: syntax error in file kettle-mount.scad, line 12")
        );
        assert_eq!(
            failure("ECHO: 1\nCurrent top level object is empty.\n"),
            Failure::Empty
        );
        assert_eq!(failure(""), err("OpenSCAD made no shapes"));
        assert_eq!(
            failure("\nsegfault\n\n"),
            err("OpenSCAD made no shapes: segfault")
        );
        let long = format!("ERROR: {}", "x".repeat(1000));
        let Failure::Error(msg) = failure(&long) else {
            panic!("an error")
        };
        assert!(msg.chars().count() < 320);
    }

    #[test]
    fn the_note_for_nothing_says_why_briefly() {
        assert!(nothing_note(&[]).starts_with("It draws nothing by itself."));
        let ms = outline::modules("module align_z(v) children(); module m() children();");
        assert_eq!(
            nothing_note(&ms),
            "Its modules need arguments, such as align_z(), so nothing is drawn."
        );
        for note in [nothing_note(&[]), nothing_note(&ms)] {
            assert!(note.len() <= 90, "fits the card's two lines: {note}");
        }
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
    fn a_watch_list_follows_includes_and_notices_changes() {
        let _turn = store();
        let dir = std::env::temp_dir().join(format!("blaze-scad-deps-{}", std::process::id()));
        let sub = dir.join("parts");
        std::fs::create_dir_all(&sub).unwrap();
        let design = dir.join("design.scad");
        std::fs::write(&design, "include <parts/a.scad>\nimport(\"plate.stl\");").unwrap();
        // a.scad uses b.scad beside itself, and b uses a again (a cycle).
        std::fs::write(sub.join("a.scad"), "use <b.scad>\nmodule a() cube(1);").unwrap();
        std::fs::write(sub.join("b.scad"), "include <a.scad>\nmodule b() cube(2);").unwrap();
        let source = std::fs::read(&design).unwrap();
        let deps = ScadDeps::now(&design, &source);
        let files: Vec<&Path> = deps.files().collect();
        assert_eq!(
            files,
            [
                design.as_path(),
                &sub.join("a.scad"),
                &dir.join("plate.stl"),
                &sub.join("b.scad")
            ]
        );
        assert!(deps.changed().is_empty());

        // An include edited, and a missing import written: both are changes.
        std::fs::write(sub.join("b.scad"), "module b() cube(3);  ").unwrap();
        std::fs::write(dir.join("plate.stl"), "solid x\nendsolid x\n").unwrap();
        let mut changed = deps.changed();
        changed.sort();
        assert_eq!(changed, [dir.join("parts/b.scad"), dir.join("plate.stl")]);

        // Kept builds that read a changed file are dropped; others stay.
        forget_renders();
        let key = |n: u8| Key::new(&[n], Some(design.clone()));
        keep(
            key(1),
            Arc::new(Outcome::Nothing(String::new())),
            Some(deps.clone()),
        );
        keep(key(2), Arc::new(Outcome::Nothing(String::new())), None);
        assert_eq!(deps_of(&design.to_string_lossy()), Some(deps.clone()));
        forget_builds_reading(&changed);
        assert!(kept(&key(1)).is_none() && kept(&key(2)).is_some());
        assert_eq!(deps_of(&design.to_string_lossy()), None);
        forget_renders();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paths_are_tidied_without_the_disk() {
        assert_eq!(tidy(Path::new("/a/./b/../c.scad")), Path::new("/a/c.scad"));
        assert_eq!(tidy(Path::new("/a/b/../../c")), Path::new("/c"));
        assert_eq!(tidy(Path::new("../x")), Path::new("../x"));
    }

    #[test]
    fn renders_are_kept_newest_last_within_the_budget() {
        let _turn = store();
        forget_renders();
        let key = |n: u8| Key::new(&[n], None);
        let shapes = |n: u8| {
            Arc::new(Outcome::Shapes {
                parts: vec![vec![n]],
                preview: Vec::new(),
            })
        };
        for n in 0..(KEEP as u8 + 2) {
            keep(key(n), shapes(n), None);
        }
        assert!(
            kept(&key(0)).is_none() && kept(&key(1)).is_none(),
            "the oldest go"
        );
        assert!(kept(&key(KEEP as u8 + 1)).is_some());
        // The same design kept again moves to the back, not twice.
        keep(key(2), shapes(9), None);
        assert!(
            matches!(kept(&key(2)).unwrap().as_ref(), Outcome::Shapes { parts, .. } if parts[0] == [9])
        );
        assert_eq!(KEPT.lock().unwrap().len(), KEEP);
        forget_renders();
        assert!(kept(&key(2)).is_none());
    }

    /// A folder of designs (`PB_SCAD_CORPUS`, searched recursively) built and drawn at
    /// 1600 x 1200 under their paths, with timings; `PB_SCAD_OUT` names a folder for the PNGs.
    #[test]
    #[ignore = "needs PB_SCAD_CORPUS and OpenSCAD"]
    fn the_corpus_builds() {
        let _turn = store();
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
        let _turn = store();
        let Some(bin) = openscad() else {
            eprintln!("OpenSCAD not installed: skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("blaze-scad-{}", std::process::id()));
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
        assert!(matches!(e, DecodeError::Corrupt(_)), "a real error");

        // A library that draws nothing at its top level previews its parts, side by side;
        // pieces of a part, and modules needing arguments, are left out.
        let lib =
            b"module piece() cube(1);\nmodule part() { piece(); translate([2, 0, 0]) piece(); }\n\
                    module other() color(\"red\") sphere(2);\nmodule needs(n) cube(n);\n";
        let img = decode_named_bytes("lib.scad", lib, Some(fit), false).expect("previews");
        assert_eq!(img.codec, "OpenSCAD (module preview)");
        let model = load("lib.scad", lib, &Limits::default()).unwrap();
        assert_eq!(model.facts.objects, 2, "part() and other()");
        assert!(model
            .facts
            .metadata
            .iter()
            .any(|(_, v)| v == "part(), other()"));

        // A file with nothing to preview is information, not an error.
        let e = decode_named_bytes("params.scad", b"width = 3; echo(width);", Some(fit), false)
            .unwrap_err();
        assert!(
            matches!(&e, DecodeError::NothingToShow(n) if n.starts_with("It draws nothing")),
            "{e}"
        );
        let e = decode_named_bytes(
            "helpers.scad",
            b"module align(v) children();",
            Some(fit),
            false,
        )
        .unwrap_err();
        assert!(
            matches!(&e, DecodeError::NothingToShow(n) if n.contains("align()")),
            "{e}"
        );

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
        assert!(
            matches!(&e, Failure::Error(m) if m.contains("longer than")),
            "{e:?}"
        );
        assert!(t.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
