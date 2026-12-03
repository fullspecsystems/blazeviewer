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
    let size = |b: &Built| match b.as_ref() {
        Outcome::Shapes { parts, .. } => parts.iter().map(Vec::len).sum(),
        _ => 0,
    };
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

/// Build the design `bytes` (named `name`, a path when it is a file on disk).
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
        None => Outcome::Failed("OpenSCAD isn't installed".to_string()),
        Some(bin) => build_with(bin, key.folder.as_deref(), bytes),
    });
    keep(key, Arc::clone(&built));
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
        .map(|off| pb_mesh::parse_off(off, limits))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    let mut model = pb_mesh::side_by_side(models);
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
    crate::model::render_still(model, codec, req.fit)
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
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
                out.push(Tok::Other);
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
                        while j < b.len() && b[j] != b'>' && b[j] != b'\n' {
                            j += 1;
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
        fn junk_never_panics() {
            use proptest::prelude::*;
            let mut runner =
                proptest::test_runner::TestRunner::new(ProptestConfig::with_cases(500));
            let piece = prop_oneof![
                Just("module ".to_string()),
                Just("m".to_string()),
                Just("children()".to_string()),
                Just(" else ".to_string()),
                Just("include <".to_string()),
                "[(){}\\[\\];=,\"/*<>\n a-z0-9é]{0,6}",
            ];
            runner
                .run(&proptest::collection::vec(piece, 0..30), |parts| {
                    let _ = modules(&parts.concat());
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
    fn renders_are_kept_newest_last_within_the_budget() {
        forget_renders();
        let key = |n: u8| Key::new(&[n], None);
        let shapes = |n: u8| {
            Arc::new(Outcome::Shapes {
                parts: vec![vec![n]],
                preview: Vec::new(),
            })
        };
        for n in 0..(KEEP as u8 + 2) {
            keep(key(n), shapes(n));
        }
        assert!(
            kept(&key(0)).is_none() && kept(&key(1)).is_none(),
            "the oldest go"
        );
        assert!(kept(&key(KEEP as u8 + 1)).is_some());
        // The same design kept again moves to the back, not twice.
        keep(key(2), shapes(9));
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
