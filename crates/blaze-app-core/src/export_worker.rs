//! The export **write worker** (export-plan.md § 3.3 / § 3.4, rung 0c).
//!
//! One low-priority thread, FIFO: read the source bytes → `blaze_decode` export decode →
//! `blaze_encode::prepare` → the chosen codec (`dyn Encoder`: PNG or JPEG) → a safe write. Jobs survive navigation — the user asked for
//! this file — and never touch the decode pool, so display decodes always find a worker.
//! Results go back over a channel the core drains on its (low-rate) export wake.
//!
//! Safe writes (§ 3.4, reviews C2/F7/F26):
//! - the encoded file is written to a **unique, visible** temp sibling
//!   (`<stem>.blaze-export-<hex>.tmp`, created `create_new`) and `fsync`ed;
//! - then committed **no-clobber** when the target didn't exist (a hard link — atomic on
//!   APFS/NTFS/ext4 — or, where links aren't supported (exFAT, many SMB shares), a
//!   `create_new` placeholder we then rename over), or **replacing** when the save dialog
//!   already confirmed an overwrite;
//! - if the temp can't be created (a TCC-gated folder whose grant covers only the chosen
//!   file), the file is written directly — non-atomically — and removed on failure;
//! - the source file itself is never overwritten (file identity, not path text).
//!
//! Nothing ever scans for or deletes stray temps: that would be a passive write.

use crate::file_stamp::FileStamp;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use blaze_encode::ExportNote;
use blaze_source::ItemSource;

/// One file to write.
pub struct ExportJob {
    pub id: u64,
    pub source: Arc<dyn ItemSource>,
    pub item: usize,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub rotation_cw: u8,
    /// A captured frame to export instead of re-decoding the file (task #81).
    pub frame: Option<crate::frame_capture::FrameSource>,
    /// The size to draw a file that has none of its own: the size on screen.
    pub drawn_at: Option<(u32, u32)>,
    /// Format, quality, size and Strip, frozen at command time (rung 2).
    pub settings: crate::export_panel::ExportSettings,
    /// The file the preview already encoded with these settings (rung 3): written as is.
    pub encoded: Option<crate::export::PreEncoded>,
    pub dest: PathBuf,
    /// The file the save dialog approved replacing, as it was then. `None` when there was none,
    /// or when an extension had to be appended: never replace then.
    pub replaces: Option<FileStamp>,
    pub queued_at: Instant,
}

/// Per-stage wall time, reported when `PB_PERF` is on (review C21: dialog time excluded —
/// the clock starts when the job is queued, i.e. at dialog confirm).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ExportTimings {
    pub queue: Duration,
    pub read: Duration,
    pub decode: Duration,
    pub prepare: Duration,
    pub encode: Duration,
    pub write: Duration,
}

/// A finished job.
#[derive(Debug)]
pub struct ExportDone {
    pub id: u64,
    pub dest: PathBuf,
    pub result: Result<ExportOutcome, String>,
    pub timings: ExportTimings,
}

/// A successful export.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportOutcome {
    pub notes: Vec<ExportNote>,
    pub bytes: u64,
}

/// Handle to the worker thread.
pub struct ExportWorker {
    jobs: Sender<ExportJob>,
    done: Receiver<ExportDone>,
}

impl ExportWorker {
    /// Spawn the worker (once, on the first export).
    pub fn new() -> ExportWorker {
        let (jobs, job_rx) = std::sync::mpsc::channel::<ExportJob>();
        let (done_tx, done) = std::sync::mpsc::channel::<ExportDone>();
        std::thread::Builder::new()
            .name("blaze-export".into())
            .spawn(move || {
                lower_thread_priority();
                for job in job_rx {
                    let done = run_job(job);
                    if done_tx.send(done).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn the export worker");
        ExportWorker { jobs, done }
    }

    /// A worker that writes nothing, and the jobs it's handed.
    #[cfg(test)]
    pub(crate) fn idle() -> (ExportWorker, Receiver<ExportJob>) {
        let (jobs, queued) = std::sync::mpsc::channel();
        let (_, done) = std::sync::mpsc::channel();
        (ExportWorker { jobs, done }, queued)
    }

    /// Queue a job. `false` if the worker is gone.
    pub fn submit(&self, job: ExportJob) -> bool {
        self.jobs.send(job).is_ok()
    }

    /// Finished jobs since the last drain.
    pub fn drain(&self) -> Vec<ExportDone> {
        self.done.try_iter().collect()
    }
}

impl Default for ExportWorker {
    fn default() -> Self {
        Self::new()
    }
}

/// Run on low OS priority so an export never competes with browsing (review F8).
///
/// Not in tests: Windows' background mode gives such a thread next to nothing while every core is busy, as when the
/// suite runs beside CI or other tests, and an export waited for in a test then never came (task #354: 0.5 s quiet,
/// over a minute under load). What the tests check is what the work produces, not its priority.
pub(crate) fn lower_thread_priority() {
    if cfg!(test) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        const QOS_CLASS_UTILITY: u32 = 0x11;
        // SAFETY: plain libSystem call on the current thread; failure just leaves the default.
        unsafe {
            pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
        }
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
        };
        // SAFETY: the pseudo-handle for the current thread is always valid.
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        extern "C" {
            fn nice(inc: i32) -> i32;
        }
        // SAFETY: on Linux (NPTL) nice values are per-thread; this lowers only this one.
        unsafe {
            nice(10);
        }
    }
}

/// Decode → prepare → encode → write one job. Never panics (the codec stages are wrapped).
pub fn run_job(job: ExportJob) -> ExportDone {
    let mut t = ExportTimings {
        queue: job.queued_at.elapsed(),
        ..ExportTimings::default()
    };
    let id = job.id;
    let dest = job.dest.clone();
    let result = run_stages(&job, &mut t);
    ExportDone {
        id,
        dest,
        result,
        timings: t,
    }
}

fn run_stages(job: &ExportJob, t: &mut ExportTimings) -> Result<ExportOutcome, String> {
    // The preview already made this exact file (rung 3, F10): write its bytes.
    if let Some(pre) = &job.encoded {
        let s = Instant::now();
        commit_file(
            &job.dest,
            &pre.bytes,
            job.source_path.as_deref(),
            job.replaces,
        )
        .map_err(|e| e.to_string())?;
        t.write = s.elapsed();
        return Ok(ExportOutcome {
            notes: pre.notes.clone(),
            bytes: pre.bytes.len() as u64,
        });
    }
    let src = match &job.frame {
        // A captured frame (task #81): decode exactly that frame (read + decode in one).
        Some(frame) => {
            let s = Instant::now();
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let img = crate::frame_capture::capture(job.source.as_ref(), job.item, frame, &cancel)
                .map_err(|e| format!("couldn't read that frame ({e})"))?;
            t.decode = s.elapsed();
            // A frame carries no file metadata of its own.
            (
                blaze_decode::export_source_from_decoded(img),
                blaze_encode::SourceMetadata::default(),
            )
        }
        None => {
            let s = Instant::now();
            let bytes = file_bytes(job.source.as_ref(), job.item)
                .map_err(|e| format!("couldn't read the image ({e})"))?;
            t.read = s.elapsed();

            let s = Instant::now();
            let src = blaze_decode::decode_named_bytes_for_export_at(
                &crate::engine::export_decode_name(job.source.as_ref(), job.item, &job.name),
                &bytes,
                job.drawn_at,
            )
            .map_err(|e| match e {
                blaze_decode::ExportDecodeError::Refused(why) => why.to_string(),
                blaze_decode::ExportDecodeError::Decode(e) => {
                    format!("couldn't decode the image ({e})")
                }
            })?;
            // What the file carries that the export may copy (allowlisted in `prepare`).
            let meta = blaze_decode::read_export_metadata(&bytes);
            drop(bytes);
            t.decode = s.elapsed();
            (src, meta)
        }
    };
    let (src, meta) = src;

    let s = Instant::now();
    // The codec decides what `prepare` reduces to: JPEG flattens alpha onto white and
    // narrows to 8-bit; PNG keeps everything. A codec this build lacks says so here.
    let encoder = job
        .settings
        .export_format()
        .encoder()
        .map_err(|e| e.to_string())?;
    let spec = blaze_encode::PrepareSpec {
        caps: encoder.caps(),
        resize: job.settings.size.resize(),
        metadata: job.settings.keep.choice(job.settings.strip_metadata),
        ..blaze_encode::PrepareSpec::full(job.rotation_cw, job.settings.strip_metadata)
    };
    let image = blaze_encode::catch_panics(|| {
        blaze_encode::prepare_with_metadata(src, &meta, &spec)
            .map_err(|e| blaze_encode::EncodeError::Codec(e.to_string()))
    })
    .map_err(|e| e.to_string())?;
    t.prepare = s.elapsed();

    let s = Instant::now();
    let label = job.settings.format.label();
    let bytes = blaze_encode::catch_panics(|| encoder.encode(&image))
        .map_err(|e| format!("couldn't encode the {label} ({e})"))?;
    t.encode = s.elapsed();

    let s = Instant::now();
    commit_file(&job.dest, &bytes, job.source_path.as_deref(), job.replaces)
        .map_err(|e| e.to_string())?;
    t.write = s.elapsed();

    Ok(ExportOutcome {
        notes: image.notes,
        bytes: bytes.len() as u64,
    })
}

/// Why a write failed — `Display` is the user-facing reason.
#[derive(Debug)]
pub enum WriteError {
    SameAsSource,
    /// A file is already at a destination the dialog didn't approve replacing.
    Exists,
    Collision,
    NoFolder,
    PhotoLibrary,
    Io(std::io::Error),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::SameAsSource => {
                write!(f, "that's the original file. Choose a different name")
            }
            WriteError::Exists => write!(f, "a file with that name already exists"),
            WriteError::Collision => write!(f, "a file with that name appeared. Try again"),
            WriteError::NoFolder => write!(f, "the destination folder doesn't exist"),
            WriteError::PhotoLibrary => write!(f, "{}", crate::delete::IN_PHOTO_LIBRARY),
            WriteError::Io(e) => write!(f, "couldn't write the file ({e})"),
        }
    }
}

/// Whether `a` and `b` are the same file on disk — by device + inode on Unix (catches hard
/// links and differently-spelled paths, review F26), by canonical path elsewhere.
pub fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => x
                .to_string_lossy()
                .eq_ignore_ascii_case(&y.to_string_lossy()),
            _ => false,
        }
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A unique, visible temp name beside `dest` (no leading dot — a crash leftover stays
/// visible and recognizable, review F7). Only the start of a long name goes into it: a name
/// that just fits on the disk leaves no room for more.
pub(crate) fn temp_path(dest: &Path, purpose: &str) -> PathBuf {
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| purpose.into());
    let mut stem = stem;
    while stem.len() > 100 {
        stem.pop();
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tag = nanos ^ ((std::process::id() as u64) << 32) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    dest.with_file_name(format!("{stem}.blaze-{purpose}-{tag:016x}.tmp"))
}

/// Write `data` to `dest` safely (see the module docs). `source` is the exported item's own
/// file — never overwritten. A file at `dest` is replaced only if it is still the one `replaces`
/// says was approved.
pub fn commit_file(
    dest: &Path,
    data: &[u8],
    source: Option<&Path>,
    replaces: Option<FileStamp>,
) -> Result<(), WriteError> {
    if source.is_some_and(|s| same_file(s, dest)) {
        return Err(WriteError::SameAsSource);
    }
    if crate::delete::in_a_photo_library(dest) {
        return Err(WriteError::PhotoLibrary);
    }
    // `Ok(true)` to replace the file that's there, `Ok(false)` when nothing is.
    let replace = || match FileStamp::of(dest) {
        now @ Some(_) if now == replaces => Ok(true),
        None if !dest.exists() => Ok(false),
        _ => Err(WriteError::Exists),
    };
    replace()?;
    let dir = dest
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !dir.is_dir() {
        return Err(WriteError::NoFolder);
    }
    let temp = temp_path(dest, "export");
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp);
    let mut file = match file {
        Ok(f) => f,
        // No room for a temp here, but the folder may allow this one new file. A file that's
        // already there isn't written over in place: a full disk would leave neither version.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && !replace()? => {
            return write_direct(dest, data);
        }
        Err(e) => return Err(WriteError::Io(e)),
    };
    let written = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(WriteError::Io(e));
    }
    let committed = replace().and_then(|replace| match replace {
        true => std::fs::rename(&temp, dest).map_err(WriteError::Io),
        false => commit_no_clobber(&temp, dest),
    });
    if committed.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    committed
}

/// Commit without ever replacing an existing file.
///
/// Windows renames without replacing, so the file never has two names. With a hard link and then the temporary name taken
/// away, a read-only file kept both, as Windows deletes no read-only file: `name.blaze-sort-….tmp` stayed beside the photo
/// for good (Armin, 2026-12-31).
#[cfg(windows)]
pub(crate) fn commit_no_clobber(temp: &Path, dest: &Path) -> Result<(), WriteError> {
    crate::rename::rename_no_replace(temp, dest).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => WriteError::Collision,
        _ => WriteError::Io(e),
    })
}

/// Elsewhere a hard link (atomic), else a `create_new` placeholder we rename over (filesystems without links).
#[cfg(not(windows))]
pub(crate) fn commit_no_clobber(temp: &Path, dest: &Path) -> Result<(), WriteError> {
    match std::fs::hard_link(temp, dest) {
        Ok(()) => {
            // The file has arrived. If its drive goes right now, this name goes with the next command (Armin, 2026-12-30).
            crate::copying::take_away(temp);
            return Ok(());
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(WriteError::Collision)
        }
        Err(_) => {} // links unsupported here — fall through to the placeholder
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
    {
        Ok(placeholder) => drop(placeholder),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(WriteError::Collision)
        }
        Err(e) => return Err(WriteError::Io(e)),
    }
    std::fs::rename(temp, dest).map_err(|e| {
        let _ = std::fs::remove_file(dest); // our own empty placeholder
        WriteError::Io(e)
    })
}

/// No temp allowed beside the target: write the new file directly (not atomic), removing it if
/// the write fails.
fn write_direct(dest: &Path, data: &[u8]) -> Result<(), WriteError> {
    let mut opts = std::fs::OpenOptions::new();
    let opened = opts.write(true).create_new(true).open(dest);
    let mut f = opened.map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => WriteError::Collision,
        _ => WriteError::Io(e),
    })?;
    let r = f.write_all(data).and_then(|_| f.sync_all());
    drop(f);
    r.map_err(|e| {
        let _ = std::fs::remove_file(dest);
        WriteError::Io(e)
    })
}

/// What's exported, as it is in its file. A piece of scene art is never more than 16 MB, while a film can have one of its endings.
pub(crate) fn file_bytes(
    source: &dyn blaze_source::ItemSource,
    item: usize,
) -> std::io::Result<Vec<u8>> {
    if let Some(page) = source.path(item).and_then(crate::book::photo::of) {
        return Ok(page.bytes.as_ref().clone());
    }
    match crate::scene_art::is_art_name(source.name(item)) {
        true => crate::scene_art::bytes(source, item),
        false => source.bytes(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("blaze-export-write-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entries(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_new_file_is_written_and_no_temp_is_left() {
        let d = tmpdir("new");
        let dest = d.join("out.png");
        commit_file(&dest, b"hello", None, None).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");
        assert_eq!(entries(&d), vec!["out.png"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_confirmed_overwrite_replaces_the_file() {
        let d = tmpdir("replace");
        let dest = d.join("out.png");
        std::fs::write(&dest, b"old").unwrap();
        commit_file(&dest, b"new", None, FileStamp::of(&dest)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert_eq!(entries(&d), vec!["out.png"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A path the dialog didn't approve (an extension was appended) never replaces a file.
    #[test]
    fn an_unapproved_path_never_replaces_a_file() {
        let d = tmpdir("unapproved");
        let dest = d.join("scan.tiff.tif");
        std::fs::write(&dest, b"someone else's").unwrap();
        assert!(matches!(
            commit_file(&dest, b"export", None, None),
            Err(WriteError::Exists)
        ));
        assert_eq!(std::fs::read(&dest).unwrap(), b"someone else's");
        assert_eq!(entries(&d), vec!["scan.tiff.tif"], "no temp left");
        let fresh = d.join("new.tif");
        commit_file(&fresh, b"export", None, None).unwrap();
        assert_eq!(std::fs::read(&fresh).unwrap(), b"export");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Not over a photo in there, and no new one either: Photos wouldn't know about it (task #256).
    #[test]
    fn nothing_is_written_into_a_photo_library() {
        let d = tmpdir("library");
        let folder = d.join("Photos Library.photoslibrary/originals/3");
        std::fs::create_dir_all(&folder).unwrap();
        let photo = folder.join("a.jpg");
        std::fs::write(&photo, b"photo").unwrap();
        for dest in [&photo, &folder.join("new.jpg")] {
            let said = commit_file(dest, b"export", None, FileStamp::of(dest)).unwrap_err();
            assert_eq!(said.to_string(), crate::delete::IN_PHOTO_LIBRARY);
        }
        assert_eq!(std::fs::read(&photo).unwrap(), b"photo");
        assert_eq!(entries(&folder), ["a.jpg"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_source_file_is_never_overwritten_even_via_a_hard_link() {
        let d = tmpdir("source");
        let src = d.join("photo.png");
        std::fs::write(&src, b"original").unwrap();
        assert!(matches!(
            commit_file(&src, b"x", Some(&src), FileStamp::of(&src)),
            Err(WriteError::SameAsSource)
        ));
        #[cfg(unix)]
        {
            let alias = d.join("alias.png");
            std::fs::hard_link(&src, &alias).unwrap();
            assert!(matches!(
                commit_file(&alias, b"x", Some(&src), FileStamp::of(&src)),
                Err(WriteError::SameAsSource)
            ));
        }
        assert_eq!(std::fs::read(&src).unwrap(), b"original");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_clobber_commit_refuses_a_file_that_appeared() {
        let d = tmpdir("clobber");
        let temp = d.join("t.tmp");
        let dest = d.join("out.png");
        std::fs::write(&temp, b"new").unwrap();
        std::fs::write(&dest, b"someone else's").unwrap();
        assert!(matches!(
            commit_no_clobber(&temp, &dest),
            Err(WriteError::Collision)
        ));
        assert_eq!(std::fs::read(&dest).unwrap(), b"someone else's");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Where a temp can't be made, a file that's already there isn't written over in place: a
    /// full disk would leave neither version.
    #[cfg(unix)]
    #[test]
    fn a_file_is_never_rewritten_in_place() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmpdir("locked-folder");
        let dest = d.join("out.png");
        std::fs::write(&dest, b"old").unwrap();
        let lock = |mode| {
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        lock(0o555);
        let locked = std::fs::write(d.join("probe"), b"").is_err();
        if locked {
            let r = commit_file(&dest, b"new", None, FileStamp::of(&dest));
            assert!(matches!(r, Err(WriteError::Io(_))));
        } else {
            eprintln!("running as root: skipped");
        }
        lock(0o755);
        assert_eq!(std::fs::read(&dest).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_missing_folder_is_reported() {
        let d = tmpdir("nofolder");
        assert!(matches!(
            commit_file(&d.join("nope/out.png"), b"x", None, None),
            Err(WriteError::NoFolder)
        ));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn temp_names_are_unique_and_visible() {
        for long in ["a".repeat(251), "写".repeat(83)] {
            let temp = temp_path(Path::new(&format!("/o/{long}.jpg")), "rotate");
            let name = temp.file_name().unwrap().to_str().unwrap();
            assert!(name.len() <= 140, "{name}");
        }
        let a = temp_path(Path::new("/o/beach.png"), "export");
        let b = temp_path(Path::new("/o/beach.png"), "export");
        assert_ne!(a, b);
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("beach.blaze-export-") && name.ends_with(".tmp"),
            "{name}"
        );
        assert!(!name.starts_with('.'));
    }
}
