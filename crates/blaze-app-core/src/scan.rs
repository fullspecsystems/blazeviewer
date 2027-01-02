//! Playlist resolution + the streaming-scan message type (NS0 5.6 Step 2). The compute that
//! turns a folder walk / archive into a [`Resolved`] playlist snapshot the core installs via
//! `rebuild_playlist` / `extend_playlist`. Shell-neutral (`blaze-core::open` + `blaze-source` + std),
//! so the macOS host reuses it; the winit shell keeps only the thread + progress-dialog plumbing.
//!
//! Step 2a lands the `Resolved` currency, its pure builders, and the `ScanUpdate` stream message.
//! The folder-walk resolvers + `ScanProgress` (Step 2b) and the archive resolvers (Step 2c)
//! follow — they relocate here too, keeping only the `std::thread::spawn` + `mpsc` in the shell.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use blaze_core::open::{self, Source};
use blaze_decode::is_supported_extension;
use blaze_source::{
    archive_kind, seven_z_projected_bytes, ArchiveKind, FsSource, ItemSource, RarSource,
    SevenZSource, TarSource, ZipSource,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::media::{Media, Types};
use crate::settings::AsFits;
use crate::text_file::{self, beside::Here};
use crate::video::LibraryItemKind;
use crate::walk::{Entry, Walk};

/// A resolved playlist: the concrete [`ItemSource`] plus the framing the app needs (display
/// root, the scan root for `Ctrl+R`, recursive flag, start index). `Clone` is a cheap `Arc`
/// bump (the source is shared); `Debug` is manual since `dyn ItemSource` isn't `Debug` — both
/// let it ride on `CoreEvent::ScanBatch` (NS0 5.6 Step 3).
#[derive(Clone)]
pub struct Resolved {
    pub source: Arc<dyn ItemSource>,
    pub root: PathBuf,
    pub scan_root: Option<PathBuf>,
    pub recursive: bool,
    pub start: usize,
}

impl std::fmt::Debug for Resolved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolved")
            .field("len", &self.source.len())
            .field("root", &self.root)
            .field("scan_root", &self.scan_root)
            .field("recursive", &self.recursive)
            .field("start", &self.start)
            .finish()
    }
}

impl Resolved {
    /// The "nothing to show" fallback — an empty filesystem source. Callers treat
    /// `source.is_empty()` uniformly (empty folder, or an archive that failed / needs a
    /// password), so an open failure never blanks a currently-shown photo.
    pub fn empty() -> Self {
        Resolved {
            source: Arc::new(FsSource::new(Vec::new())),
            root: PathBuf::from("."),
            scan_root: None,
            recursive: false,
            start: 0,
        }
    }
}

/// Build a playlist snapshot from the paths gathered so far. Runs on the **scan worker thread**
/// so constructing the `FsSource` (which rebuilds the display-name list, O(N)) never touches the
/// event loop — the UI just swaps the resulting `Arc`. `start` is resolved against this snapshot;
/// it's only used by the bootstrap (first) batch (later batches keep the app's own cursor via
/// `extend_playlist`).
pub fn build_resolved(
    paths: Vec<PathBuf>,
    cursor: &open::Cursor,
    root: PathBuf,
    scan_root: Option<PathBuf>,
    recursive: bool,
) -> Resolved {
    let source = Arc::new(FsSource::new(paths.clone()));
    build_folder(&paths, source, cursor, root, scan_root, recursive)
}

fn build_folder(
    paths: &[PathBuf],
    source: Arc<dyn ItemSource>,
    cursor: &open::Cursor,
    root: PathBuf,
    scan_root: Option<PathBuf>,
    recursive: bool,
) -> Resolved {
    let start = open::resolve_cursor(paths, cursor);
    Resolved {
        source,
        root,
        scan_root,
        recursive,
        start,
    }
}

/// A [`Resolved`] for an archive `source`: the archive path is the display root, and entry names
/// are already archive-relative (so the info panel uses them).
pub fn archive_resolved(path: &Path, source: Arc<dyn ItemSource>) -> Resolved {
    let source = without_asides(without_songs_graphics(source));
    Resolved {
        root: path.to_path_buf(),
        source,
        scan_root: None,
        recursive: false,
        start: 0,
    }
}

/// In an archive as in a folder: karaoke graphics are listed only when there's no song that they belong to. By the rule that finds them for the song.
fn without_songs_graphics(source: Arc<dyn ItemSource>) -> Arc<dyn ItemSource> {
    use crate::karaoke::{graphics_of, is_graphics, is_song};
    let names: Vec<String> = (0..source.len()).map(|i| source.name(i).into()).collect();
    if !names.iter().any(|n| is_graphics(n)) {
        return source;
    }
    let folder = |n: &str| n.rsplit_once('/').map_or(String::new(), |(f, _)| f.into());
    let mut folders: std::collections::HashMap<String, Vec<String>> = Default::default();
    for name in names.iter().filter(|n| is_graphics(n) || is_song(n)) {
        folders.entry(folder(name)).or_default().push(name.clone());
    }
    let mut belong = std::collections::HashSet::new();
    for beside in folders.values() {
        let songs = beside.iter().filter(|n| is_song(n));
        belong.extend(songs.filter_map(|song| graphics_of(song, beside)));
    }
    let belongs = |i: usize| belong.contains(names[i].as_str());
    Arc::new(blaze_source::ScopedSource::without(source, belongs))
}

/// The texts in an archive, too, show as they do in a folder: none that's only about a picture beside it, and no code among photos.
///
/// They're of two kinds, which come back differently when somebody asks for one: a photo's notes are the photo's, and data among photos is only left
/// aside for now (`ScopedSource::without_both`).
fn without_asides(source: Arc<dyn ItemSource>) -> Arc<dyn ItemSource> {
    let aside = asides(source.as_ref());
    if aside.is_empty() {
        return source;
    }
    let (belongs, for_now) = (
        |i: usize| aside.get(&i) == Some(&Here::Sidecar),
        |i: usize| aside.get(&i).is_some_and(|here| *here != Here::Sidecar),
    );
    Arc::new(blaze_source::ScopedSource::without_both(
        source, belongs, for_now,
    ))
}

/// The texts in an archive that don't show, and what each is where it is. By their names alone: nothing is read.
fn asides(source: &dyn ItemSource) -> std::collections::HashMap<usize, Here> {
    use text_file::beside::{in_their_folders, shows};
    let folder = |name: &'_ str| {
        name.rsplit_once('/')
            .map_or(String::new(), |(f, _)| f.into())
    };
    let here = (0..source.len()).map(|i| (i, source.name(i)));
    let here = in_their_folders(here.map(|(i, name)| (i, folder(name), name)));
    let aside = |i: usize| {
        let kind = text_file::kind_of(crate::browse::file_name(source.name(i)));
        let here = here.get(&i).copied().unwrap_or_default();
        kind.is_some_and(|k| !shows(k, here, true, AsFits::Automatic))
    };
    let aside = here.iter().filter(|(i, _)| aside(**i));
    aside.map(|(i, here)| (*i, *here)).collect()
}

/// Whether something that shows in this ZIP is locked. A photo's notes don't show, and nobody is asked for a password on their account:
/// the photo is there without one.
fn shown_is_locked(zip: &ZipSource) -> bool {
    let aside = asides(zip);
    (0..zip.len()).any(|i| zip.item_is_encrypted(i) && !aside.contains_key(&i))
}

/// A message from the streaming scan worker (`stream_scan`). The walk runs off the event loop and
/// **streams** the playlist in: each `Batch` carries a growing [`Resolved`] snapshot (the
/// cumulative `FsSource` so far, built off-thread so the UI swap is O(1)); `Done` ends the walk.
/// The app bootstraps the playlist on the first non-empty batch (showing a photo almost
/// immediately) and extends it in place on the rest — so browsing starts before the whole tree is
/// scanned.
pub enum ScanUpdate {
    Batch(Resolved),
    Done,
    /// Terminal like Done, with a more useful message than "No images".
    DiscWarning(&'static str),
    DiscFallback {
        reason: &'static str,
        clips: PathBuf,
    },
}

// ── Directory-scan resolvers + progress (NS0 5.6 Step 2b, migrated off the shell) ──

/// How often the streaming scan worker publishes a growing playlist snapshot. Time-bounded
/// (not per-count) so the number of snapshots — and thus the per-snapshot O(N) `FsSource`
/// rebuild — stays small (≈ scan_duration / this) regardless of folder size.
///
/// Tests publish at every chance, so that they see every state a slow disk could show.
const SCAN_BATCH_INTERVAL: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 150 });

/// Whether a path's extension is a supported image format (the decoder's single
/// source of truth — see `blaze_decode::is_supported_extension`).
pub fn is_supported_image(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(is_supported_extension)
        .unwrap_or(false)
}

/// The **archive** entry predicate: a supported image extension, a recognized
/// video container, or a song. Archived videos and songs are indexed like loose ones (they play
/// from RAM through the `VideoInput::Bytes` and `AudioInput::memory` seams — no longer path-only);
/// recognition ≠ playability, same as the filesystem scanner's rule.
pub fn is_supported_archive_entry(ext: &str) -> bool {
    is_supported_extension(ext)
        || crate::scene_art::is_picture_ending(ext)
        || crate::video::VideoContainer::from_extension(ext).is_some()
        || crate::audio::container(ext).is_some()
        || text_file::kind_of(&format!("a.{ext}")).is_some()
}

/// Whether a path is a library item the **filesystem scanner** lists: a supported image
/// or a recognized video container (task #79 phase 1 — the predicate split's scanner
/// half; see [`crate::video::classify_library_file`]).
pub fn is_supported_library_file(p: &Path) -> bool {
    crate::video::classify_library_file(p).is_some()
}

/// What a folder shows besides its photos and videos: View ▸ Show Archives (task #104) and
/// Show Audio Files (#179).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// The kinds of files. Code and data are in `code`.
    pub kinds: Types,
    /// Automatic: where the folder is mostly text (`text_file::beside`).
    pub code: AsFits,
    /// Every file, also those that Blaze can't show. **Only Browse lists them** ([`crate::browse_folder::read`]); the viewer never has one.
    pub others: bool,
}

impl Shown {
    /// All that Blaze can show.
    pub const ALL: Shown = Shown {
        kinds: Types::ALL,
        code: AsFits::Always,
        others: false,
    };

    pub fn has(self, media: Media) -> bool {
        self.kinds.has(media)
    }

    fn with_audio(self) -> Shown {
        self.with(Media::Audio)
    }

    fn with(self, media: Media) -> Shown {
        match media {
            Media::Code => Shown {
                code: AsFits::Always,
                ..self
            },
            _ => Shown {
                kinds: self.kinds.with(media, true),
                ..self
            },
        }
    }

    /// Whoever opens a song wants to hear it, and the ones beside it. It's the same with every kind that's off.
    fn opened_at(self, cursor: &open::Cursor) -> Shown {
        match cursor {
            open::Cursor::At(p) => media_of(p).map_or(self, |m| self.with(m)),
            open::Cursor::First => self,
        }
    }

    fn admits(self, p: &Path, kind: LibraryItemKind, here: Here) -> bool {
        let of = |kind| Media::of_name(&p.file_name().unwrap_or_default().to_string_lossy(), kind);
        match kind {
            LibraryItemKind::Text(text) => {
                text_file::beside::shows(text, here, self.has(Media::Document), self.code)
            }
            // A video file that identification found holds only sound is a song (audio plan §4).
            LibraryItemKind::Video(c) => match crate::video::identified_audio_at(p, c) {
                None => self.has(Media::Video),
                Some(_) => self.has(Media::Audio),
            },
            kind => self.has(of(kind)),
        }
    }
}

#[cfg(test)]
pub(crate) const NO_ARCHIVES: Shown = Shown {
    kinds: Types::ALL.with(Media::Archive, false),
    ..Shown::ALL
};

/// What a person calls this file, if Blaze can show it.
fn media_of(p: &Path) -> Option<Media> {
    let name = p.file_name()?.to_string_lossy();
    crate::video::classify_library_file(p).map(|kind| Media::of_name(&name, kind))
}

pub(crate) fn is_audio(p: &Path) -> bool {
    matches!(
        crate::video::classify_library_file(p),
        Some(crate::video::LibraryItemKind::Audio(_))
    )
}

/// A song that only the switch for songs has left out. Nothing else comes in that way: a hidden text was left out a moment ago, and stays out.
fn is_shown_song(p: &Path) -> bool {
    let none = Shown {
        kinds: Types::ALL.with(Media::Audio, false),
        ..Shown::ALL
    };
    lets_in(p, Shown::ALL) && !admits_library_file(p, none)
}

/// [`admits_library_file`] for whoever lists a folder: what a `.bin` is, only a look into it can say, and here's where that's done. On a worker.
pub(crate) fn lets_in(p: &Path, shown: Shown) -> bool {
    crate::karaoke::look_into_bin(p);
    crate::scene_art::look_into_adf(p);
    admits_library_file(p, shown)
}

/// The same for one that was found in its folder, where a text file's neighbours count.
pub(crate) fn lets_in_here(entry: &Entry, shown: Shown) -> bool {
    crate::karaoke::look_into_bin(entry.path());
    crate::scene_art::look_into_adf(entry.path());
    lets_in_as_known(entry, shown)
}

/// [`lets_in_here`] by what's known of the file already, without a look into it: for whoever only counts what's in a folder that nobody has
/// opened. A `.bin` that nobody has looked into is no file of Blaze's until somebody opens its folder.
pub(crate) fn lets_in_as_known(entry: &Entry, shown: Shown) -> bool {
    // `.zshrc` and the like are hidden everywhere else, too. Whoever opens one sees it.
    if entry.is_hidden() && entry.here() != Here::Else {
        return false;
    }
    admits_here(entry.path(), shown, entry.here())
}

/// What a person calls a file that was found in its folder. What Blaze can't show is another file, and so is a text that's only about a picture.
pub(crate) fn media_here(entry: &Entry) -> Media {
    match media_of(entry.path()) {
        Some(media) if entry.here() != Here::Sidecar => media,
        _ => Media::Other,
    }
}

/// The scanner's admission test: images and videos always pass, an archive "door" or a song only
/// when it's [`Shown`]. This is the one gate the
/// deck builders + the folder-skip probe consult, so hiding them is uniform — the
/// playlist, `⌘←/→` folder navigation, and the tree all agree. With [`Shown::ALL`] it's
/// exactly [`is_supported_library_file`].
///
/// macOS writes a `._IMG_1.CR3` beside `IMG_1.CR3` on cards and shares that can't hold its extra
/// data. It has the photo's extension but no photo in it.
pub fn admits_library_file(p: &Path, shown: Shown) -> bool {
    admits_here(p, shown, Here::default())
}

fn admits_here(p: &Path, shown: Shown, here: Here) -> bool {
    let name = p.file_name().unwrap_or_default().as_encoded_bytes();
    if name.starts_with(b"._") {
        return false;
    }
    crate::video::classify_library_file(p).is_some_and(|kind| shown.admits(p, kind, here))
}

/// Hide Live-Photo companions from a gathered path list: a `.mov`/`.qt` whose
/// (directory, stem) matches an image in the list is the motion half of a Live Photo
/// (`IMG_1234.HEIC` + `IMG_1234.MOV`) — it plays via the still's `P`, so listing it
/// separately would show every Live Photo twice. Order-preserving; matching is
/// per-directory (recursive scans never pair across folders). `exempt` is never hidden —
/// the file the user explicitly opened must appear even if it is a companion.
///
/// Documented false positive (plan rev2, kept for v1): an unrelated `IMG_1234.mov`
/// beside an `IMG_1234.jpg` is hidden too. Content-identifier validation is the future
/// refinement. Only a photo hides one ([`crate::video::is_photo`]): beside a PDF, a drawing, a
/// 3D model or a piece of scene art, a film of the same name is listed.
pub fn dedup_companions(mut paths: Vec<PathBuf>, exempt: Option<&Path>) -> Vec<PathBuf> {
    use crate::video::{companion_key, is_companion_candidate};
    use std::collections::HashSet;
    // Only a photo has a movie of its own. A PDF, a drawing, a model or a piece of scene art is
    // an image here too, and a film of its name is a film: the filing asks the same.
    let image_keys: HashSet<(PathBuf, String)> = paths
        .iter()
        .filter(|p| crate::video::is_photo(p))
        .filter_map(|p| companion_key(p))
        .collect();
    // A song's karaoke graphics are its picture. Without a song they're listed.
    let is_graphics = |p: &Path| p.to_str().is_some_and(crate::karaoke::is_graphics);
    let mut song_keys: HashSet<(PathBuf, String)> = HashSet::new();
    if paths.iter().any(|p| is_graphics(p)) {
        let songs = paths.iter().filter(|p| is_audio(p) && !is_graphics(p));
        song_keys.extend(songs.filter_map(|p| companion_key(p)));
    }
    paths.retain(|p| {
        if exempt == Some(p.as_path()) {
            return true;
        }
        if is_graphics(p) {
            return companion_key(p).is_none_or(|k| !song_keys.contains(&k));
        }
        if !is_companion_candidate(p) {
            return true;
        }
        companion_key(p).is_none_or(|k| !image_keys.contains(&k))
    });
    paths
}

/// Streaming companion dedup for the incremental scan: batches must **never publish a
/// companion and remove it later**, so a file is withheld until its same-stem run is
/// complete. Correct because [`image_walker`]'s order compares names before extensions, which
/// makes same-(dir, stem) files contiguous. So a run ends the moment a file with a different key
/// arrives, and resolved entries publish in their original positions.
pub struct CompanionFilter {
    exempt: Option<PathBuf>,
    run_key: Option<(PathBuf, String)>,
    run: Vec<PathBuf>,
}

impl CompanionFilter {
    pub fn new(exempt: Option<PathBuf>) -> Self {
        CompanionFilter {
            exempt,
            run_key: None,
            run: Vec::new(),
        }
    }

    /// Feed the next file in walk order; returns the entries now fully resolved
    /// (possibly empty while a same-stem run is still open).
    pub fn push(&mut self, path: PathBuf) -> Vec<PathBuf> {
        let key = crate::video::companion_key(&path);
        let mut out = Vec::new();
        // A keyless path (no parent / non-UTF-8 stem) can't pair; give it its own run.
        if key.is_none() || key != self.run_key {
            out = self.flush();
            self.run_key = key;
        }
        self.run.push(path);
        out
    }

    /// Resolve and drain anything still buffered (end of walk, or cancellation).
    pub fn finish(&mut self) -> Vec<PathBuf> {
        self.run_key = None;
        self.flush()
    }

    fn flush(&mut self) -> Vec<PathBuf> {
        if self.run.is_empty() {
            return Vec::new();
        }
        dedup_companions(std::mem::take(&mut self.run), self.exempt.as_deref())
    }
}

/// A scanned directory's path relative to the scan root, as a display string for the
/// Scanning dialog's "current folder" caption. The root itself (empty relative path)
/// shows as its own folder name so the caption is never blank.
pub fn rel_display(path: &Path, root: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.display().to_string(),
        _ => root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string()),
    }
}

/// The order of names in one folder: [`blaze_source::order::name_cmp`], as in the folder tree.
pub(crate) fn os_name_cmp(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> std::cmp::Ordering {
    let order = blaze_source::order::name_cmp(&a.to_string_lossy(), &b.to_string_lossy());
    // Two names that aren't text can look alike.
    order.then_with(|| a.cmp(b))
}

/// The component-wise path order for the deck: **a folder's own photos come before anything
/// in its subfolders** ("files before folders"), then by name, numbers by value. So the
/// deck reads like the tree — you finish a folder's photos, then descend into its subfolders,
/// instead of interleaving a folder's files with its subfolders' files by raw name (which
/// made ⌘←/→ bounce in and out of subfolders and the current-folder highlight thrash).
///
/// At the first differing component, whichever path **terminates** there (a file directly in
/// the shared parent) sorts before one that **descends** into a subfolder. This is the
/// global-sort analog of [`image_walker`]'s per-directory "files before dirs" order, so the
/// streaming walk reproduces exactly what a single `sort_by(path_cmp)` would produce.
pub fn path_cmp(a: &Path, b: &Path) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut ac, mut bc) = (a.components().peekable(), b.components().peekable());
    loop {
        match (ac.next(), bc.next()) {
            (Some(x), Some(y)) => {
                let c = os_name_cmp(x.as_os_str(), y.as_os_str());
                if c != Ordering::Equal {
                    // A file here (no further components) sorts before a subfolder descent.
                    return match (ac.peek().is_none(), bc.peek().is_none()) {
                        (true, false) => Ordering::Less,
                        (false, true) => Ordering::Greater,
                        _ => c,
                    };
                }
            }
            (Some(_), None) => return Ordering::Greater,
            (None, Some(_)) => return Ordering::Less,
            (None, None) => return Ordering::Equal,
        }
    }
}

/// The configured directory walker shared by the streaming scan and its tests: depth-first,
/// each directory's entries **files before subdirectories, then by [`os_name_cmp`]**
/// — so it yields a folder's photos, *then* recurses into its subfolders, reproducing
/// `sort_by(path_cmp)` order exactly. Symlinks are yielded but never followed, so the walk
/// can't cycle. `recursive` sets the depth.
pub fn image_walker(root: &Path, recursive: bool) -> Walk {
    folder_walker(root, recursive, false)
}

// Use the entries the walk already sorted for us. Put a potential
// disc before the first published batch, even in a large folder of artwork.
fn disc_dir(e: &Entry) -> bool {
    e.is_folder()
        && e.depth() == 1
        && (e.file_name() == "BDMV" || e.file_name().eq_ignore_ascii_case("VIDEO_TS"))
}

#[cfg(test)]
thread_local!(static DISCS_SOUGHT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// A disc's own folder inside `dir`, if `dir` holds a disc.
fn disc_inside(dir: &Path) -> Option<PathBuf> {
    #[cfg(test)]
    DISCS_SOUGHT.with(|n| n.set(n.get() + 1));
    ["VIDEO_TS", "BDMV", "video_ts"]
        .map(|name| dir.join(name))
        .into_iter()
        .find(|disc| disc.is_dir())
}

type Titles = Vec<Arc<blaze_source::bluray::MainFeature>>;

/// What a `VIDEO_TS` or `BDMV` folder turned out to be.
enum Disc {
    /// Its titles, and what to say about them, if anything.
    Titles(Titles, Option<ScanUpdate>),
    /// A disc Blaze can't play as it is, and why.
    Unusable(ScanUpdate),
    NotOne,
}

fn read_disc(dir: &Path, cancelled: impl Fn() -> bool) -> Disc {
    let warning = ScanUpdate::DiscWarning;
    if dir
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("VIDEO_TS"))
    {
        use blaze_source::dvd::{scan, Unavailable};
        if !cfg!(any(feature = "ffvideo", all(windows, feature = "ffprobe"))) {
            return Disc::Unusable(warning("This build lacks DVD playback support."));
        }
        return match scan(dir, cancelled) {
            Ok(disc) => Disc::Titles(
                disc.titles
                    .into_iter()
                    .map(blaze_source::bluray::MainFeature::from_dvd)
                    .map(Arc::new)
                    .collect(),
                disc.incomplete
                    .then(|| warning("Incomplete DVD. Showing only complete titles.")),
            ),
            Err(Unavailable::NotRecognized) => Disc::NotOne,
            Err(Unavailable::Incomplete) => {
                Disc::Unusable(warning("Blaze couldn’t find a complete title on this DVD."))
            }
            Err(Unavailable::Unsupported) => {
                Disc::Unusable(warning("This DVD has no supported titles."))
            }
        };
    }
    use blaze_source::bluray::{disc_titles, Unavailable};
    let reason = match disc_titles(dir, cancelled) {
        Ok(titles) => return Disc::Titles(titles.into_iter().map(Arc::new).collect(), None),
        Err(Unavailable::NotRecognized) => return Disc::NotOne,
        Err(Unavailable::Ambiguous) => "No clear main feature on this Blu-ray.",
        Err(Unavailable::Unsupported) => "Blaze can't play this Blu-ray as one movie.",
    };
    Disc::Unusable(ScanUpdate::DiscFallback {
        reason,
        clips: dir.join("STREAM"),
    })
}

/// What stands for a disc in a folder of discs: its film, or its episodes. A disc with neither,
/// such as one of music videos, gives everything on it.
fn for_the_shelf(mut titles: Titles) -> Titles {
    let episodes = blaze_source::bluray::episode_count(&titles);
    if titles.first().is_some_and(|t| t.is_main()) {
        titles.truncate(1);
    } else if episodes > 0 {
        titles.truncate(episodes);
    }
    titles
}

/// So many text files in a folder say nothing about whether it's a shelf of discs.
const A_FEW_NOTES: usize = 16;

fn folder_walker(root: &Path, recursive: bool, disc_first: bool) -> Walk {
    let order = move |a: &Entry, b: &Entry| {
        if disc_first && a.depth() == 1 && (a.is_folder() || b.is_folder()) {
            let order = disc_dir(b).cmp(&disc_dir(a));
            if !order.is_eq() {
                return order;
            }
        }
        match (a.is_folder(), b.is_folder()) {
            (false, true) => std::cmp::Ordering::Less,
            (true, false) => std::cmp::Ordering::Greater,
            _ => os_name_cmp(a.file_name(), b.file_name()),
        }
    };
    Walk::new(root, recursive, Box::new(order))
}

/// What [`dir_has_image`] concluded — `Aborted` is distinct from `Empty` so a
/// cancelled or over-budget probe never mislabels a folder as photo-less.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Probe {
    Found,
    Empty,
    Aborted,
}

/// Whether opening `path` means looking through a folder. A photo library is a folder on disk,
/// but it opens like a file: the folder it's in, with the library on screen.
pub fn opens_as_folder(path: &Path) -> bool {
    !blaze_source::is_photo_library(path) && path.is_dir()
}

/// Early-exit "does this folder contain at least one supported image anywhere
/// under it?" — the per-candidate check of the ⌘←/→ empty-folder skip (#49).
/// Deliberately NOT the streaming scan: it stops at the **first** hit, drives
/// no playlist/dialog machinery, and bails at `cancel`/`deadline` (checked per
/// entry, so a dead share aborts within one entry's latency). Shares
/// [`image_walker`]'s hostile-tree hardening: iterative, symlinks never
/// followed, unreadable entries skipped rather than fatal.
pub fn dir_has_image(
    dir: &Path,
    recursive: bool,
    shown: Shown,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Probe {
    // Probe as deep as the open will scan: with "Open new folders recursively" off, a folder
    // whose photos are all in subfolders opens empty, so it must not count (task #230).
    // A disc, or a folder of them, opens as films. Its name isn't enough: opening half a copy
    // shows nothing, and the next press would find it again.
    let opens = |folder: PathBuf| {
        let Some(disc) = disc_inside(&folder) else {
            return false;
        };
        let stop = || cancel.load(Ordering::Relaxed) || Instant::now() > deadline;
        match read_disc(&disc, stop) {
            Disc::Titles(titles, _) => !titles.is_empty(),
            // Half a copy is refused at once. This one is only slow.
            _ => !cancel.load(Ordering::Relaxed) && Instant::now() > deadline,
        }
    };
    // Finding and reading a disc can take seconds on a slow share, so a folder's own files are
    // looked at before anything about a disc in it.
    let mut folder = None;
    for entry in image_walker(dir, recursive) {
        if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
            return Probe::Aborted;
        }
        if entry.is_folder() {
            if folder.take().is_some_and(opens) {
                return Probe::Found;
            }
            folder = Some(entry.path().to_owned());
        }
        // Honors Show Archives (task #104): with archives hidden, a folder of only
        // archives reads as empty here too, so ⌘←/→ skips it instead of dead-ending
        // on a deck that would show nothing.
        if entry.is_item() && lets_in_here(&entry, shown) {
            return Probe::Found;
        }
    }
    if folder.is_some_and(opens) {
        return Probe::Found;
    }
    if cancel.load(Ordering::Relaxed) {
        return Probe::Aborted;
    }
    Probe::Empty
}

/// Walk `dir` for supported images, appending them to `out` (unsorted — the caller
/// sorts once across all roots). `recursive` descends every subfolder; otherwise only
/// the immediate children are listed.
///
/// This is deliberately **crash-proof on hostile trees**, the bug that made opening a
/// large nested folder (e.g. macOS's `~/Library`) beachball then die:
/// * **iterative** ([`crate::walk`], not recursion) — a tree thousands of levels deep can't
///   overflow the stack the old recursive walk did, and open directory handles stay
///   bounded instead of one-per-level;
/// * **never follows symlinks** — a directory symlink/alias that
///   points back at an ancestor can't send it into an infinite loop;
/// * **error-tolerant** — a permission-denied folder (macOS TCC guards much of
///   `~/Library`) or a file that vanished mid-walk is skipped, not fatal.
///
/// `cancel`, if set, stops the walk at the next entry so a superseding open can abandon
/// a huge in-flight scan; whatever was gathered so far is left in `out`.
pub fn collect_images(
    dir: &Path,
    recursive: bool,
    shown: Shown,
    progress: Option<&ScanProgress>,
    out: &mut Vec<PathBuf>,
) {
    for entry in image_walker(dir, recursive) {
        if progress.is_some_and(|p| p.is_cancelled()) {
            return;
        }
        if entry.is_folder() {
            // Publish the directory now being walked so the Scanning dialog shows real
            // motion. Cheap: once per directory (a mutex write), not per file.
            if let Some(p) = progress {
                p.set_current(rel_display(entry.path(), dir));
            }
        } else if entry.is_item() && lets_in_here(&entry, shown) {
            if let Some(p) = progress {
                p.incr_found();
            }
            out.push(entry.into_path());
        }
    }
}

/// Without what comes with a folder that was chosen as well.
pub(crate) fn apart(roots: Vec<PathBuf>, recursive: bool) -> Vec<PathBuf> {
    if roots.len() < 2 {
        return roots;
    }
    let all: std::collections::HashSet<_> = roots.iter().cloned().collect();
    let above = |r: &Path| match recursive {
        true => r.ancestors().skip(1).any(|a| all.contains(a)),
        false => false,
    };
    let beside = |r: &Path| r.parent().is_some_and(|p| all.contains(p)) && !r.is_dir();
    let mut seen = std::collections::HashSet::new();
    let mut apart = Vec::new();
    for r in roots {
        if !above(&r) && !beside(&r) && seen.insert(r.clone()) {
            apart.push(r);
        }
    }
    apart
}

/// What names are shown relative to, and the folder that can be read again. Several that were opened together have none of the second.
pub(crate) fn root_of(roots: &[PathBuf]) -> (PathBuf, Option<PathBuf>) {
    let here = || PathBuf::from(".");
    match roots {
        [] => (here(), None),
        [one] => (one.clone(), Some(one.clone())),
        [first, ..] => (first.parent().map_or_else(here, Path::to_path_buf), None),
    }
}

/// Execute an [`open::OpenPlan`]'s [`Source`]: scan the roots (or filter the
/// explicit list) into the ordered image paths to play. Returns the paths, the
/// root for relative-path display, the scan root (for `Ctrl+R`; `None` for an
/// explicit list), and whether the scan was recursive.
pub fn resolve_source(
    source: &Source,
    shown: Shown,
    progress: Option<&ScanProgress>,
) -> (Vec<PathBuf>, PathBuf, Option<PathBuf>, bool) {
    match source {
        Source::Scan { roots, recursive } => {
            let roots = apart(roots.clone(), *recursive);
            let together = roots.len() > 1;
            let all = |shown: Shown| {
                let mut paths = Vec::new();
                for r in &roots {
                    if together && !r.is_dir() {
                        let shows = lets_in(r, shown.with_audio());
                        paths.extend(shows.then(|| r.clone()));
                        continue;
                    }
                    let mut inside = Vec::new();
                    collect_images(r, *recursive, shown, progress, &mut inside);
                    inside.sort_by(|a, b| path_cmp(a, b));
                    paths.append(&mut inside);
                }
                paths
            };
            let mut paths = all(shown);
            if paths.is_empty() && !shown.has(Media::Audio) {
                // Nothing but songs, so they aren't in the way of anything.
                paths = all(shown.with_audio());
            }
            let (root, scan_root) = root_of(&roots);
            (paths, root, scan_root, *recursive)
        }
        Source::Explicit(files) => {
            // No folder is listed for these, so nobody else asks: one that somebody once looked into is asked whether it's still that file.
            // One that nobody has looked into isn't looked into for being in a list: that's for the single file somebody opens.
            for file in files {
                if progress.is_some_and(|p| p.is_cancelled()) {
                    break;
                }
                text_file::proven::look_again(file);
            }
            let paths: Vec<PathBuf> = files
                .iter()
                // Somebody has chosen each of them, whatever a folder shows.
                .filter(|p| admits_library_file(p, Shown::ALL))
                .cloned()
                .collect();
            let root = files
                .first()
                .and_then(|p| p.parent())
                .filter(|d| !d.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            (paths, root, None, false)
        }
        // Archives don't resolve to a path list; `resolve_playlist` routes them to
        // `open_archive` instead. This arm only keeps the match exhaustive.
        Source::Archive(_) => (Vec::new(), PathBuf::from("."), None, false),
    }
}

/// Resolve a filesystem [`Source`] (folder scan or explicit list) into a playlist,
/// driving `progress` (image count + current folder) and honoring its cancel flag so a
/// superseding open / the Scanning dialog can abandon a huge in-flight scan. The cursor
/// math + `FsSource` build is shared with [`resolve_playlist`]; this carries the
/// (cancellable) directory I/O, so it's what the off-thread scan worker runs.
pub fn resolve_scan(
    source: &Source,
    cursor: &open::Cursor,
    shown: Shown,
    progress: Option<&ScanProgress>,
) -> Resolved {
    if let open::Cursor::At(p) = cursor {
        text_file::proven::look(p);
    }
    let shown = shown.opened_at(cursor);
    let (paths, root, scan_root, recursive) = resolve_source(source, shown, progress);
    // Hide Live-Photo companion .movs — except an explicitly-opened one (Cursor::At),
    // which must appear even if a same-stem still sits beside it.
    let exempt = match cursor {
        open::Cursor::At(p) => Some(p.as_path()),
        open::Cursor::First => None,
    };
    let paths = dedup_companions(paths, exempt);
    let start = open::resolve_cursor(&paths, cursor);
    Resolved {
        source: Arc::new(FsSource::new(paths)),
        root,
        scan_root,
        recursive,
        start,
    }
}

/// Shared, thread-safe progress + cancellation for an off-thread directory scan — the
/// folder-walk analogue of [`blaze_source::OpenProgress`]. A folder walk has no knowable
/// total (you'd have to walk the tree twice), so this carries *indeterminate* progress:
/// a running count of images found and the directory currently being walked, plus the
/// cancel flag the Scanning dialog's Cancel / Esc (and a superseding open / teardown)
/// set. Cheap to [`clone`](Clone) — it's an `Arc` — so the walk worker and the UI thread
/// each hold one.
#[derive(Clone, Default)]
pub struct ScanProgress {
    inner: Arc<ScanProgressInner>,
}

#[derive(Default)]
struct ScanProgressInner {
    /// Supported images found so far (bumped per match by the walk worker).
    found: AtomicUsize,
    /// Set by the UI to stop the walk at its next entry (Cancel / Esc / a superseding open).
    cancel: AtomicBool,
    /// The directory currently being walked, relative to the scan root (display string).
    current: std::sync::Mutex<String>,
}

impl ScanProgress {
    pub fn new() -> Self {
        Self::default()
    }

    /// Supported images found so far (read by the Scanning dialog each frame).
    pub fn found(&self) -> usize {
        self.inner.found.load(Ordering::Relaxed)
    }

    /// Worker-side: record one more supported image.
    fn incr_found(&self) {
        self.inner.found.fetch_add(1, Ordering::Relaxed);
    }

    /// Ask the walk to stop at its next entry (the Cancel button / Esc / a superseding open).
    pub fn request_cancel(&self) {
        self.inner.cancel.store(true, Ordering::Relaxed);
    }

    /// Whether cancellation has been requested (polled by the walk loop, and asserted by
    /// the shells' worker-supersession tests). `pub` for parity with
    /// [`blaze_source::OpenProgress::is_cancelled`] — the two progress handles are the two
    /// halves of the same cross-type cancellation contract (#109 item 1).
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancel.load(Ordering::Relaxed)
    }

    /// Worker-side: publish the directory now being walked (relative to the scan root).
    /// A poisoned lock just means a prior writer panicked mid-update — drop the value
    /// rather than propagate; a stale caption is harmless.
    pub(crate) fn set_current(&self, dir: String) {
        if let Ok(mut g) = self.inner.current.lock() {
            *g = dir;
        }
    }

    /// The directory currently being walked (empty until the worker sets one).
    pub fn current(&self) -> String {
        self.inner
            .current
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

/// Walk `roots` off the event loop, **streaming** the playlist in: emit a growing snapshot
/// every [`SCAN_BATCH_INTERVAL`] (and a final one), then [`ScanUpdate::Done`]. The first
/// non-empty batch lets the app show a photo almost immediately; later batches extend the
/// playlist in place, so the user browses while the rest of a big tree is still being walked.
/// Drives `progress` (image count + current folder) and bails at the next entry once its
/// cancel flag is set. Each snapshot is built here (off-thread) so the UI swap is O(1).
/// Sending stops early if the receiver is gone (a superseding open dropped it).
#[allow(clippy::too_many_arguments)]
pub fn stream_scan(
    roots: Vec<PathBuf>,
    recursive: bool,
    shown: Shown,
    cursor: open::Cursor,
    root: PathBuf,
    scan_root: Option<PathBuf>,
    generation: u64,
    progress: ScanProgress,
    tx: std::sync::mpsc::Sender<(u64, ScanUpdate)>,
) {
    if let open::Cursor::At(p) = &cursor {
        text_file::proven::look(p);
    }
    let shown = shown.opened_at(&cursor);
    let mut paths: Vec<PathBuf> = Vec::new();
    // Songs that are hidden, unless it turns out that there's nothing else.
    let mut songs: Vec<PathBuf> = Vec::new();
    let mut last_emit = Instant::now();
    let mut sent_len = 0usize;
    // For a single-file open (`Cursor::At`) we must not bootstrap until the opened file is
    // in the snapshot — otherwise `resolve_cursor` falls back to index 0 and we'd show the
    // wrong photo. So hold interval emits until the target is found (it always will be: it's
    // in the flat parent dir being scanned). `Cursor::First` never gates. The *final* emit
    // below is unconditional, so a target that's since been deleted still shows the folder.
    let target = match &cursor {
        open::Cursor::At(p) => Some(p.clone()),
        open::Cursor::First => None,
    };
    let mut gated = target.is_some();
    // Live-Photo companion dedup, batch-safe: entries publish only once their same-stem
    // run resolves, so a companion .mov is never in a batch and later gone (task #79).
    // The explicitly-opened target is exempt — it must appear even if it's a companion.
    let mut filter = CompanionFilter::new(target.clone());
    // Never steal the selection from an explicit file or multi-root open.
    let discover = roots.len() == 1 && target.is_none();
    let together = roots.len() > 1;
    let roots = apart(roots, recursive); // or what's in two of them comes twice
    let mut features: Titles = Vec::new();
    // A folder of discs is a shelf: each disc in it is an item. A folder that starts with files
    // of its own is an ordinary one, and its folders aren't searched for discs (#202).
    let mut shelf = false;
    let mut has_files = false;
    // Text files among them. Before Blaze showed texts, nobody saw them here, so a few of them don't make the folder an
    // ordinary one. More than a few do: a folder of texts isn't searched for discs folder by folder, and what's in it
    // isn't held back until the search is over.
    let mut notes = 0;
    // A disc on it that can't be played as a film. Its clips are still files to browse.
    let mut unusable: Option<(PathBuf, ScanUpdate)> = None;
    let snapshot = |paths: &[PathBuf], features: &Titles, shelf: bool| {
        let (files, discs) = (paths.to_vec(), features.clone());
        let source = if shelf {
            FsSource::with_disc_library(files, discs)
        } else {
            FsSource::with_features(files, discs)
        };
        let (root, scan_root) = (root.clone(), scan_root.clone());
        let resolved = build_folder(paths, Arc::new(source), &cursor, root, scan_root, recursive);
        ScanUpdate::Batch(resolved)
    };
    let mut completion = ScanUpdate::Done;
    let mut roots = roots.into_iter();
    let mut disc_assets = None;
    // A recognized disc is one browsable unit even in flat mode. Walk its
    // assets last so any files alongside BDMV keep their normal positions.
    'outer: while let Some(r) = roots.next().or_else(|| disc_assets.take()) {
        if together && !r.is_dir() {
            // A file among folders. Somebody has chosen this one, so it may be a song.
            if lets_in(&r, shown.with_audio()) {
                for p in filter.push(r) {
                    progress.incr_found();
                    paths.push(p);
                }
            }
            continue;
        }
        let assets = !features.is_empty(); // only a single disc gets a second round
        let inside = discover
            && !assets
            && r.file_name().is_some_and(|n| {
                n.eq_ignore_ascii_case("BDMV") || n.eq_ignore_ascii_case("VIDEO_TS")
            });
        let called_off = {
            let progress = progress.clone();
            move || progress.is_cancelled()
        };
        let walk = folder_walker(&r, recursive || assets, discover && !inside && !assets);
        let mut walk = walk.until(called_off);
        while let Some(entry) = walk.next() {
            if progress.is_cancelled() {
                break 'outer;
            }
            // Discs come before files in the deck, and a published item never moves. So while
            // another disc may turn up, only discs are published.
            let more_discs =
                discover && !inside && !assets && (shelf || (features.is_empty() && !has_files));
            if entry.is_folder() {
                // What Browse doesn't list, a scan doesn't go into either: the Recycle Bin, System Volume Information and
                // other hidden folders. A recursive scan of C: brought the bin's deleted photos and their `$I` records
                // into the deck (JD, 2026-12-31). The folder that was opened is opened, whatever it's called.
                let name = entry.file_name().to_string_lossy();
                let left_out = crate::folder_tree::hidden(&name, entry.path())
                    || crate::folder_tree::is_recycle_bin(entry.path());
                if entry.depth() > 0 && left_out {
                    walk.skip_folder();
                    continue;
                }
                progress.set_current(rel_display(entry.path(), &r));
                // Disc discovery visits VIDEO_TS first. Keep the bundled
                // PC site's buttons and manuals out of the DVD deck. An
                // explicit open of DVD-ROM is still an ordinary folder.
                if entry.depth() == 1
                    && !shelf
                    && features.first().is_some_and(|f| f.dvd.is_some())
                    && entry.file_name().eq_ignore_ascii_case("DVD-ROM")
                {
                    walk.skip_folder();
                    continue;
                }
                if assets {
                    if entry.depth() == 1 && entry.file_name() == "BACKUP" {
                        walk.skip_folder();
                    }
                    continue;
                }
                let candidate = if inside {
                    entry.depth() == 0
                } else {
                    discover && disc_dir(&entry)
                };
                if candidate && features.is_empty() {
                    match read_disc(entry.path(), || progress.is_cancelled()) {
                        Disc::NotOne => continue,
                        Disc::Unusable(why) => completion = why,
                        Disc::Titles(titles, note) => {
                            features = titles;
                            completion = note.unwrap_or(completion);
                        }
                    }
                    if progress.is_cancelled() {
                        return;
                    }
                    if !features.is_empty() {
                        for _ in &features {
                            progress.incr_found();
                        }
                        disc_assets = Some(entry.into_path());
                        if inside {
                            break; // restart the disc directory in asset mode
                        }
                        if recursive {
                            walk.skip_folder();
                        }
                    }
                } else if more_discs && entry.depth() > 0 {
                    let Some(disc) = disc_inside(entry.path()) else {
                        continue;
                    };
                    match read_disc(&disc, || progress.is_cancelled()) {
                        Disc::NotOne => continue,
                        Disc::Unusable(why) => {
                            unusable = Some((entry.into_path(), why));
                            continue;
                        }
                        Disc::Titles(titles, _) => {
                            for title in for_the_shelf(titles) {
                                progress.incr_found();
                                features.push(title);
                                shelf = true;
                            }
                        }
                    }
                    if recursive {
                        walk.skip_folder(); // the disc's files belong to it
                    }
                    if progress.is_cancelled() {
                        break 'outer;
                    }
                    let found = features.len();
                    if paths.is_empty()
                        && found > sent_len
                        && (sent_len == 0 || last_emit.elapsed() >= SCAN_BATCH_INTERVAL)
                    {
                        let batch = snapshot(&paths, &features, shelf);
                        if tx.send((generation, batch)).is_err() {
                            return;
                        }
                        sent_len = found;
                        last_emit = Instant::now();
                    }
                }
            } else if entry.is_item()
                // A disc's own lists and notes aren't for anybody to read, and the subtitles beside it belong to its film.
                && !(assets && entry.here() != Here::Else)
                && (features.is_empty() || media_here(&entry) != Media::Code)
                && (lets_in_here(&entry, shown)
                    // The file that somebody opened is there, also one that's only about the picture beside it.
                    || target.as_deref() == Some(entry.path()) && lets_in(entry.path(), shown))
            {
                // Leave an explicitly requested stream accessible.
                if (assets
                    || r.file_name()
                        .is_some_and(|n| n.eq_ignore_ascii_case("STREAM")))
                    && target.is_none()
                    && blaze_source::bluray::menu_graphics_only(entry.path())
                {
                    continue;
                }
                // The virtual title already represents this exact stream.
                if features.iter().any(|movie| movie.includes(entry.path())) {
                    continue;
                }
                // A note or two says nothing about the folder: a shelf with a README beside its discs is still one.
                let note = entry.here() != Here::Else;
                notes += usize::from(note);
                has_files |= (!note || notes > A_FEW_NOTES)
                    && !unusable
                        .as_ref()
                        .is_some_and(|(disc, _)| entry.path().starts_with(disc));
                for p in filter.push(entry.into_path()) {
                    progress.incr_found();
                    if gated && target.as_ref() == Some(&p) {
                        gated = false; // the opened file is now in the snapshot — emits may start
                    }
                    paths.push(p);
                }
                let found = paths.len() + features.len();
                let more_discs = more_discs && (shelf || !has_files);
                if !gated
                    && !more_discs
                    && found > sent_len
                    && last_emit.elapsed() >= SCAN_BATCH_INTERVAL
                {
                    let batch = snapshot(&paths, &features, shelf);
                    if tx.send((generation, batch)).is_err() {
                        return; // receiver dropped — superseded; stop and free our buffers
                    }
                    sent_len = found;
                    last_emit = Instant::now();
                }
            } else if paths.is_empty() && entry.is_item() && is_shown_song(entry.path()) {
                songs.push(entry.into_path());
            }
        }
    }
    // Resolve whatever the last same-stem run still holds (end of walk / cancellation).
    // No gate update needed: the final batch below is unconditional.
    for p in filter.finish() {
        progress.incr_found();
        paths.push(p);
    }
    if paths.is_empty() && features.is_empty() {
        for _ in &songs {
            progress.incr_found();
        }
        paths = songs;
    }
    // Final batch: the un-emitted remainder, or the only batch for a fast folder.
    if paths.len() + features.len() > sent_len {
        let _ = tx.send((generation, snapshot(&paths, &features, shelf)));
    }
    if let Some((_, why)) = unusable {
        if shelf {
            completion = ScanUpdate::DiscWarning("Some discs here can’t be played as movies.");
        } else if paths.is_empty() {
            completion = why;
        }
    }
    let _ = tx.send((generation, completion));
}

// ── Archive open + top-level playlist resolution (NS0 5.6 Step 2c) ──

/// Open `path` as an archive playlist, dispatching on the
/// [`archive_kind`] classifier. This is the synchronous safety-net entry
/// ([`resolve_playlist`]'s archive arm, tests): the interactive paths spawn a
/// worker thread that calls [`load_archive`] with a live progress handle,
/// because every kind but ZIP can be slow to open
/// ([`ArchiveKind::background_open`]). Entries are read into RAM, never
/// extracted to disk.
///
/// `password` decrypts an encrypted archive (`None` on the first open; an encrypted
/// archive then returns [`PasswordRequired`](crate::archive::ArchiveOpenError::PasswordRequired)
/// so the app can prompt, and a re-open carries the entered password). A ZIP's
/// directory reads without one, and a *wrong* password still opens — so an actual
/// entry decrypt ([`ZipSource::password_ok`]) is what catches it. The tar family
/// has no standard encryption; the password is ignored there.
pub fn open_archive(
    path: &Path,
    password: Option<String>,
) -> Result<Resolved, crate::archive::ArchiveOpenError> {
    // Callers pre-filter through `archive_kind`; an unclassifiable path (only
    // reachable through a stale caller) gets ZIP's error reporting.
    let kind = archive_kind(path).unwrap_or(ArchiveKind::Zip);
    load_archive(path, kind, password, &blaze_source::OpenProgress::new())
}

/// The one background-open worker entry point (plan #102 rev2 §1): both shells'
/// `begin_archive_open` workers call this for every
/// [`background_open`](ArchiveKind::background_open) kind, so the per-kind
/// dispatch — including the 7z RAM pre-flight, which used to be duplicated in
/// each shell — lives in exactly one place. `progress` drives the determinate
/// bar and the Cancel button for every kind.
pub fn load_archive(
    path: &Path,
    kind: ArchiveKind,
    password: Option<String>,
    progress: &blaze_source::OpenProgress,
) -> Result<Resolved, crate::archive::ArchiveOpenError> {
    // PB_PERF (#106.2): time the open itself — for a ZIP this is the central-directory read
    // (small; the entry data is NOT read here), so if it's a big share of the 7 s first-photo
    // the sync-on-the-event-loop open is the stall to chase, not the first entry's read.
    let t0 = crate::perf::env_enabled().then(std::time::Instant::now);
    let result = load_archive_impl(path, kind, password, progress);
    if let Some(t) = t0 {
        let outcome = match &result {
            Ok(r) => format!("{} entries", r.source.len()),
            Err(e) => format!("{e:?}"),
        };
        eprintln!(
            "[perf] archive open ({kind:?}) in {} ms -> {outcome}",
            t.elapsed().as_millis()
        );
    }
    result
}

/// Open an archive, auto-trying `cached` session passwords (MRU-first) when it turns out to be
/// encrypted, before giving up with [`PasswordRequired`](crate::archive::ArchiveOpenError::PasswordRequired)
/// (session-archive-password-cache). Returns on the FIRST success — an unencrypted archive
/// (opens with `None`, `winner = None`) or a cached password that works (`winner = Some(pw)`,
/// which the shell then promotes/harvests to MRU) — or the first hard error. Only
/// `PasswordRequired` advances to the next candidate; a corrupt / too-large / unsupported / I/O
/// error stops immediately (retrying it is pointless). Bounded by `cached.len()`
/// (≤ [`MAX_ARCHIVE_PASSWORDS`](crate::AppCore::MAX_ARCHIVE_PASSWORDS)).
///
/// Cancellation is honoured **before** the first open and **between** candidates (each
/// `load_archive` for a wrong password can read the whole first encrypted entry — up to a
/// gigabyte for ZIP — so this must run on the shell's archive-open worker thread, never the
/// event loop). The progress counters are reset per attempt (`done`/`total` are cumulative).
///
/// The returned `winner` is what a plain `Ok` cannot tell the caller: *which* candidate
/// matched, so the shell can move it to the front of the cache (MRU). A password that unlocks
/// an *empty* archive is still returned as the winner — it was correct, so it is worth
/// remembering for the next same-password archive.
pub fn load_archive_with_cache(
    path: &Path,
    kind: ArchiveKind,
    cached: &[crate::SecretString],
    progress: &blaze_source::OpenProgress,
) -> (
    Result<Resolved, crate::archive::ArchiveOpenError>,
    Option<crate::SecretString>,
) {
    use crate::archive::ArchiveOpenError;
    if progress.is_cancelled() {
        return (Err(ArchiveOpenError::Cancelled), None);
    }
    match load_archive(path, kind, None, progress) {
        Err(ArchiveOpenError::PasswordRequired) => {} // encrypted — try the cache
        other => return (other, None),                // Ok (unencrypted), or a hard error
    }
    for pw in cached {
        if progress.is_cancelled() {
            return (Err(ArchiveOpenError::Cancelled), None);
        }
        progress.reset_counters(); // done/total are cumulative; each attempt restarts the bar
        match load_archive(path, kind, Some(pw.expose().to_owned()), progress) {
            Err(ArchiveOpenError::PasswordRequired) => continue, // wrong password → next
            Ok(r) => return (Ok(r), Some(pw.clone())),           // unlocked, has images
            // Unlocked but no images: an image-less archive resolves to `Empty`, not `Ok`. The
            // password was still correct, so report it as the winner (the shell remembers it —
            // the next same-password archive shouldn't re-ask).
            Err(ArchiveOpenError::Empty) => {
                return (Err(ArchiveOpenError::Empty), Some(pw.clone()));
            }
            Err(e) => return (Err(e), None), // hard error (corrupt/too-large/io) / cancelled
        }
    }
    // Nothing in the cache worked — the shell prompts (a fresh prompt, not "incorrect": the
    // user never typed these).
    (Err(ArchiveOpenError::PasswordRequired), None)
}

/// The most a text in an archive may have: its view reads one whole, and none that's larger (`text_file::session`). `None` for
/// everything else, also for what's a picture, a film or a song as well as a text by its ending.
fn text_ceiling(name: &str) -> Option<u64> {
    let name = crate::browse::file_name(name);
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let media = is_supported_extension(ending)
        || crate::scene_art::is_picture_ending(ending)
        || crate::video::VideoContainer::from_extension(ending).is_some()
        || crate::audio::container(ending).is_some();
    let text = !media && text_file::kind_of(name).is_some();
    text.then_some(text_file::session::MOST_INSIDE)
}

/// Whoever opens an archive says this first: the source crate doesn't know which entries are texts.
fn say_the_ceilings() {
    blaze_source::entry_ceilings_of_the_app(text_ceiling);
}

fn load_archive_impl(
    path: &Path,
    kind: ArchiveKind,
    password: Option<String>,
    progress: &blaze_source::OpenProgress,
) -> Result<Resolved, crate::archive::ArchiveOpenError> {
    say_the_ceilings();
    match kind {
        ArchiveKind::Zip => {
            let has_password = password.is_some();
            let zs = ZipSource::open(path, password, is_supported_archive_entry)?;
            // Encrypted but no password supplied -> prompt for one, if it's for something that shows.
            if zs.needs_password() && shown_is_locked(&zs) {
                return Err(crate::archive::ArchiveOpenError::PasswordRequired);
            }
            // A password was supplied but it doesn't decrypt -> prompt again (open
            // succeeds regardless of the password; the entry read is the real check).
            if has_password && zs.is_encrypted() && !zs.password_ok() {
                return Err(crate::archive::ArchiveOpenError::PasswordRequired);
            }
            nonempty_resolved(path, zs)
        }
        ArchiveKind::SevenZ => {
            // Predict-and-refuse before the eager decompress (a true allocation
            // failure aborts uncatchably); the unused budget becomes the
            // within-block MT headroom (the solid-archive ~3x speedup).
            let projected = seven_z_preflight(path, password.as_deref())?;
            let mt_headroom = crate::archive::ram_budget().saturating_sub(projected);
            load_seven_z(path, password, progress, mt_headroom)
        }
        // Plain tar: lazy (ZIP's access model), but still opened off-thread —
        // the header walk is O(entries) of file I/O.
        ArchiveKind::Tar => {
            let src = TarSource::open_tar(path, is_supported_archive_entry, Some(progress))?;
            nonempty_resolved(path, src)
        }
        ArchiveKind::Disc => {
            let known = is_supported_archive_entry;
            let src = blaze_source::DiscImage::open(path, known, Some(progress))?;
            nonempty_resolved(path, src)
        }
        // Compressed tar: eager decode-to-RAM. No size table exists up front,
        // so the budget is enforced mid-stream by the source itself.
        ArchiveKind::TarGz | ArchiveKind::TarBz2 | ArchiveKind::TarZst | ArchiveKind::TarXz => {
            let src = TarSource::open_compressed(
                path,
                kind,
                is_supported_archive_entry,
                Some(progress),
                crate::archive::ram_budget(),
            )?;
            nonempty_resolved(path, src)
        }
        // RAR5 (.rar/.cbr, task #103): non-solid entries lazy, solid groups
        // eagerly decoded by the open against the RAM budget. Encrypted archives
        // (per-file `-p` or full-header `-hp`) decrypt with the supplied
        // password; a missing or wrong one surfaces as `PasswordRequired` (from
        // the source's header password-check), routing to the prompt like ZIP/7z.
        ArchiveKind::Rar => {
            let src = RarSource::open(
                path,
                is_supported_archive_entry,
                Some(progress),
                crate::archive::ram_budget(),
                password.as_deref(),
            )?;
            nonempty_resolved(path, src)
        }
        // StuffIt (task #423): lazy, one fork for one picture. The budget is the most that one entry may unpack to, and
        // the most that a BinHex file may hold, as that's unwrapped into memory.
        ArchiveKind::StuffIt => {
            let budget = crate::archive::ram_budget();
            let src = blaze_source::SitSource::open(
                path,
                is_supported_archive_entry,
                Some(progress),
                budget,
            )?;
            nonempty_resolved(path, src)
        }
    }
}

/// An opened archive source becomes a [`Resolved`] playlist — unless nothing in
/// it is viewable, which reports [`Empty`](crate::archive::ArchiveOpenError::Empty)
/// so the current photo is never blanked for a dud archive.
fn nonempty_resolved(
    path: &Path,
    src: impl ItemSource + 'static,
) -> Result<Resolved, crate::archive::ArchiveOpenError> {
    if src.is_empty() {
        return Err(crate::archive::ArchiveOpenError::Empty);
    }
    Ok(archive_resolved(path, Arc::new(src)))
}

/// The RAM pre-flight for a 7z: predict-and-refuse before the (uncatchable) eager
/// decompress, so an archive whose resident image bytes won't fit the budget is
/// rejected instantly rather than aborting partway in. `password` is only needed
/// for a header-encrypted archive (else the header reads without one); a wrong /
/// missing one surfaces as `PasswordRequired` here, routing to the prompt.
///
/// On success returns the projected resident bytes, so the caller can hand the
/// *unused* budget to [`load_seven_z`] as MT headroom without a second header read
/// (an encrypted header pays a full AES key derivation per read).
pub fn seven_z_preflight(
    path: &Path,
    password: Option<&str>,
) -> Result<u64, crate::archive::ArchiveOpenError> {
    seven_z_preflight_within(path, password, crate::archive::ram_budget())
}

/// The pre-flight comparison against an explicit `budget`, split out from
/// [`seven_z_preflight`] so tests can drive the over-budget refusal path
/// *deterministically* with an injected ceiling — rather than racing on the
/// process-global `PB_ARCHIVE_RAM_BUDGET` env var (Rust runs tests in parallel
/// threads, so mutating the environment from one test corrupts the others).
pub fn seven_z_preflight_within(
    path: &Path,
    password: Option<&str>,
    budget: u64,
) -> Result<u64, crate::archive::ArchiveOpenError> {
    say_the_ceilings();
    let needed = seven_z_projected_bytes(path, password, is_supported_archive_entry)?;
    if needed > budget {
        return Err(crate::archive::ArchiveOpenError::TooLarge { needed, budget });
    }
    Ok(needed)
}

/// Eager-decompress a 7z into a [`Resolved`] (no pre-flight here — the caller runs
/// [`seven_z_preflight`] first). This is the slow step the runtime path runs on a
/// background thread (see `App::begin_archive_open`). `password` decrypts an
/// encrypted archive; a wrong one fails decode and surfaces as `PasswordRequired`.
///
/// `mt_headroom` is the transient RAM (beyond the resident entries) the open may
/// spend on within-block multithreaded LZMA2 decode — the solid-archive speedup
/// (see `SevenZSource::open_with_progress`). Callers pass the budget the pre-flight
/// left unused (`ram_budget() - projected`); `0` keeps the single-threaded path.
pub fn load_seven_z(
    path: &Path,
    password: Option<String>,
    progress: &blaze_source::OpenProgress,
    mt_headroom: u64,
) -> Result<Resolved, crate::archive::ArchiveOpenError> {
    say_the_ceilings();
    let src = SevenZSource::open_with_progress(
        path,
        password,
        is_supported_archive_entry,
        Some(progress),
        mt_headroom,
    )?;
    if src.is_empty() {
        return Err(crate::archive::ArchiveOpenError::Empty);
    }
    Ok(archive_resolved(path, Arc::new(src)))
}

/// Turn a planned [`Source`] into a concrete [`ItemSource`] plus playlist framing.
/// Scans and explicit lists become an [`FsSource`]; an archive opens a
/// [`ZipSource`] (entries read into RAM on demand, never extracted to disk). On a
/// hard archive failure it logs and falls back to an empty source.
pub fn resolve_playlist(source: &Source, cursor: &open::Cursor, shown: Shown) -> Resolved {
    match source {
        Source::Scan { .. } | Source::Explicit(_) => resolve_scan(source, cursor, shown, None),
        // The launch / picker / drop paths open archives via the async-aware
        // `App::begin_archive_open` (which surfaces failures through the egui
        // dialog), so this arm is only a safety net: log and show empty on failure.
        Source::Archive(path) => match open_archive(path, None) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{}: {}", crate::APP_NAME, e.user_message());
                Resolved::empty()
            }
        },
    }
}

#[cfg(test)]
pub(crate) mod archive_video_tests {
    use super::*;
    use std::io::Write;

    fn write_zip(tag: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "blaze_scan_av_{tag}_{}_{}.zip",
            std::process::id(),
            std::thread::current().name().unwrap_or("t").len()
        ));
        let f = std::fs::File::create(&path).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        for (name, bytes) in files {
            zw.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(bytes).unwrap();
        }
        zw.finish().unwrap();
        path
    }

    /// An AES-256-encrypted ZIP for the password-cache tests. The central directory (names) is
    /// readable without the password, so `load_archive(None)` sees the encrypted entries and
    /// returns `PasswordRequired`; the right password decrypts.
    pub(crate) fn write_encrypted_zip(
        tag: &str,
        password: &str,
        files: &[(&str, &[u8])],
    ) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "blaze_scan_enc_{tag}_{}_{}.zip",
            std::process::id(),
            std::thread::current().name().unwrap_or("t").len()
        ));
        let f = std::fs::File::create(&path).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .with_aes_encryption(zip::AesMode::Aes256, password);
        for (name, bytes) in files {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(bytes).unwrap();
        }
        zw.finish().unwrap();
        path
    }

    /// A text in an archive is read whole, so one over 64 MB isn't read at all
    /// (`text_file::session::MOST_INSIDE`). An archive that's unpacked as a whole kept it in
    /// memory all the same, as any file up to 1 GB, and counted it in what opening would
    /// take: a 7z of a small photo and its notes of 600 MB was refused as too large, or the
    /// notes stayed in memory for as long as it was open (the review of 2027-01-01). In 0.12.0
    /// nobody saw the notes. A text that nobody could read is passed over now, as scene art
    /// that's too large is.
    #[test]
    fn a_7z_keeps_no_text_thats_too_large_to_read() {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
        let _text = text_file::force(true);
        let path = std::env::temp_dir().join(format!("blaze_scan_text_{}.7z", std::process::id()));
        let large = vec![b' '; text_file::session::MOST_INSIDE as usize + 1];
        let mut sz = ArchiveWriter::create(&path).unwrap();
        let files: [(&str, &[u8]); 3] = [
            ("p.jpg", b"photo"),
            ("p.jpg.json", &large),
            ("small.txt", b"notes"),
        ];
        for (name, bytes) in files {
            sz.push_archive_entry(ArchiveEntry::new_file(name), Some(bytes))
                .unwrap();
        }
        sz.finish().unwrap();
        // What opening will take: the photo and the small text.
        let needed = seven_z_preflight_within(&path, None, 1 << 20);
        assert_eq!(needed.ok(), Some(10));
        let deck = load_seven_z(&path, None, &blaze_source::OpenProgress::new(), 0).unwrap();
        let _ = std::fs::remove_file(&path);
        // And what's kept: those two, also counting what doesn't show.
        let all = deck.source.with_those_aside().unwrap_or(deck.source);
        let mut names: Vec<_> = (0..all.len()).map(|i| all.name(i).to_owned()).collect();
        names.sort();
        assert_eq!(names, ["p.jpg", "small.txt"]);
        // The limit is the text view's, and only a text has it: what's a picture, a film or a
        // song by its ending may be as large as any entry.
        let most = text_file::session::MOST_INSIDE;
        for text in [
            "notes.txt",
            "in/a folder/data.JSON",
            "main.rs",
            "read.me.md",
        ] {
            assert_eq!(text_ceiling(text), Some(most), "{text}");
        }
        for other in [
            "p.jpg",
            "film.mkv",
            "song.mp3",
            "piece.ans",
            "drawing.svg",
            "x.zip",
        ] {
            assert_eq!(text_ceiling(other), None, "{other}");
            assert!(blaze_source::entry_ceiling(other) >= 16 << 20, "{other}");
        }
        assert_eq!(blaze_source::entry_ceiling("notes.txt"), most);
    }

    /// Some files of a ZIP locked with a password, and the others not.
    fn write_partly_locked_zip(tag: &str, open: &[&str], locked: &[&str]) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "blaze_scan_part_{tag}_{}_{}.zip",
            std::process::id(),
            std::thread::current().name().unwrap_or("t").len()
        ));
        let mut zw = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let plain = zip::write::SimpleFileOptions::default();
        let secret = plain.with_aes_encryption(zip::AesMode::Aes256, "pw123");
        let files = open.iter().map(|name| (name, plain));
        for (name, how) in files.chain(locked.iter().map(|name| (name, secret))) {
            zw.start_file(*name, how).unwrap();
            zw.write_all(b"what's in it").unwrap();
        }
        zw.finish().unwrap();
        path
    }

    /// A password is asked for when something that shows is locked. A photo's notes don't
    /// show: they're only about the photo. Since text files are files, a locked `p.jpg.json`
    /// beside an open `p.jpg` made Blaze ask before it showed the photo, and Cancel left the
    /// archive closed (the review of 2027-01-01). In 0.12.0 nobody saw the notes.
    #[test]
    fn a_locked_file_that_doesnt_show_asks_for_no_password() {
        let _text = text_file::force(true);
        let prog = blaze_source::OpenProgress::new();
        let open = |zip: &Path| {
            let opened = load_archive(zip, ArchiveKind::Zip, None, &prog);
            let _ = std::fs::remove_file(zip);
            opened.map(|deck| {
                let names = (0..deck.source.len()).map(|i| deck.source.name(i).to_owned());
                names.collect::<Vec<_>>()
            })
        };
        // The photo's notes are locked: the photo shows.
        let notes = write_partly_locked_zip("notes", &["p.jpg"], &["p.jpg.json", "p.txt"]);
        assert_eq!(open(&notes).unwrap(), ["p.jpg"]);
        // A photo is locked, or a text that has a place of its own: that's asked for.
        for (tag, locked) in [("photo", "q.jpg"), ("story", "a story.txt")] {
            let zip = write_partly_locked_zip(tag, &["p.jpg"], &[locked]);
            let asked = open(&zip);
            let needs = matches!(
                asked,
                Err(crate::archive::ArchiveOpenError::PasswordRequired)
            );
            assert!(needs, "{locked}: {asked:?}");
        }
    }

    /// The auto-try helper (session-archive-password-cache): unencrypted opens with no
    /// candidates; an encrypted archive is unlocked by a cached password that need not be first;
    /// a miss (or empty cache) reports `PasswordRequired`; a cancel short-circuits.
    #[test]
    fn load_archive_with_cache_unencrypted_never_tries_a_password() {
        use crate::SecretString;
        let zip = write_zip("plain_cache", &[("a.jpg", b"img".as_slice())]);
        let cached = [SecretString::new("nope")];
        let prog = blaze_source::OpenProgress::new();
        let (res, winner) = load_archive_with_cache(&zip, ArchiveKind::Zip, &cached, &prog);
        assert!(res.is_ok(), "unencrypted archive opens");
        assert!(winner.is_none(), "no password was used");
        let _ = std::fs::remove_file(&zip);
    }

    #[test]
    fn load_archive_with_cache_unlocks_with_a_non_first_cached_password() {
        use crate::SecretString;
        let zip = write_encrypted_zip("hit", "correct-horse", &[("a.jpg", b"secret img")]);
        // The right password is NOT first — the wrong one is tried and skipped.
        let cached = [
            SecretString::new("wrong-one"),
            SecretString::new("correct-horse"),
        ];
        let prog = blaze_source::OpenProgress::new();
        let (res, winner) = load_archive_with_cache(&zip, ArchiveKind::Zip, &cached, &prog);
        assert!(
            res.is_ok(),
            "a cached password unlocks the archive: {res:?}"
        );
        assert_eq!(
            winner.as_ref().map(|s| s.expose()),
            Some("correct-horse"),
            "the winning password is reported for MRU promotion"
        );
        let _ = std::fs::remove_file(&zip);
    }

    #[test]
    fn load_archive_with_cache_reports_password_required_on_a_miss() {
        use crate::SecretString;
        let zip = write_encrypted_zip("miss", "the-real-one", &[("a.jpg", b"secret img")]);
        // No matching password.
        let cached = [SecretString::new("nope1"), SecretString::new("nope2")];
        let prog = blaze_source::OpenProgress::new();
        let (res, winner) = load_archive_with_cache(&zip, ArchiveKind::Zip, &cached, &prog);
        assert!(
            matches!(res, Err(crate::archive::ArchiveOpenError::PasswordRequired)),
            "all-miss reports PasswordRequired so the shell prompts: {res:?}"
        );
        assert!(winner.is_none());

        // An empty cache short-circuits to the same result.
        let (res2, _) = load_archive_with_cache(&zip, ArchiveKind::Zip, &[], &prog);
        assert!(matches!(
            res2,
            Err(crate::archive::ArchiveOpenError::PasswordRequired)
        ));
        let _ = std::fs::remove_file(&zip);
    }

    /// An image-less *per-file*-encrypted ZIP needs no password to be judged empty: the
    /// central directory (names) is readable in the clear, so the non-image entry is filtered
    /// out and the archive resolves to `Empty` at the no-password open — no candidate is tried
    /// and there is nothing to harvest. (The `Empty`-with-a-winner path in
    /// `load_archive_with_cache` is for the rarer *header*-encrypted (`-hp`) image-less case,
    /// where the header itself needs the password; the `zip` crate can't produce that fixture,
    /// so that arm is validated by inspection + the shell's `opened` harvest.)
    #[test]
    fn load_archive_with_cache_on_an_image_less_encrypted_zip_needs_no_password() {
        use crate::SecretString;
        let zip = write_encrypted_zip("emptyenc", "pw123", &[("notes.docx", b"no images here")]);
        let cached = [SecretString::new("pw123")];
        let prog = blaze_source::OpenProgress::new();
        let (res, winner) = load_archive_with_cache(&zip, ArchiveKind::Zip, &cached, &prog);
        assert!(
            matches!(res, Err(crate::archive::ArchiveOpenError::Empty)),
            "an image-less archive resolves to Empty without a password: {res:?}"
        );
        assert!(
            winner.is_none(),
            "no password was needed, so nothing to harvest"
        );
        let _ = std::fs::remove_file(&zip);
    }

    #[test]
    fn load_archive_with_cache_honours_a_precancel() {
        use crate::SecretString;
        let zip = write_encrypted_zip("cancel", "pw", &[("a.jpg", b"img")]);
        let cached = [SecretString::new("pw")];
        let prog = blaze_source::OpenProgress::new();
        prog.request_cancel();
        let (res, winner) = load_archive_with_cache(&zip, ArchiveKind::Zip, &cached, &prog);
        assert!(matches!(
            res,
            Err(crate::archive::ArchiveOpenError::Cancelled)
        ));
        assert!(winner.is_none());
        let _ = std::fs::remove_file(&zip);
    }

    #[test]
    fn the_archive_predicate_unions_images_and_video_containers() {
        for ext in ["jpg", "PNG", "mp4", "MOV", "mkv", "webm"] {
            assert!(is_supported_archive_entry(ext), "{ext} must be indexable");
        }
        assert_eq!(
            is_supported_archive_entry("PDF"),
            blaze_decode::pdf::AVAILABLE
        );
        for ext in ["docx", "exe", ""] {
            assert!(!is_supported_archive_entry(ext), "{ext} must be excluded");
        }
    }

    /// Nothing but songs are shown even when songs are off. That's no way in for anything else, such as a hidden file with passwords.
    #[test]
    fn only_songs_come_back_when_theres_nothing_else() {
        let _songs = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        for name in [".env", ".private.txt", "data.json", "._song.mp3"] {
            std::fs::write(dir.path().join(name), "secret").unwrap();
        }
        let shown = Shown {
            kinds: Types::ALL
                .with(Media::Audio, false)
                .with(Media::Code, false),
            code: AsFits::Never,
            ..Shown::ALL
        };
        let scan = || {
            let (tx, rx) = std::sync::mpsc::channel();
            let root = dir.path().to_path_buf();
            let (cursor, progress) = (open::Cursor::First, ScanProgress::new());
            stream_scan(
                vec![root.clone()],
                false,
                shown,
                cursor,
                root.clone(),
                Some(root),
                1,
                progress,
                tx,
            );
            let last = rx.into_iter().filter_map(|(_, u)| match u {
                ScanUpdate::Batch(r) => Some(r.source),
                _ => None,
            });
            let last = last.last();
            last.map_or(Vec::new(), |s| {
                (0..s.len()).map(|i| s.name(i).to_string()).collect()
            })
        };
        assert!(scan().is_empty(), "{:?}", scan());
        std::fs::write(dir.path().join("a.mp3"), "x").unwrap();
        assert_eq!(scan(), ["a.mp3"]);
    }

    /// The packs that scene art came in are ZIPs of `.ans` files. A `.bin` or an `.adf` in one
    /// isn't listed: what it is, only a look into it could say.
    #[test]
    fn scene_art_in_an_archive_is_listed_by_its_ending() {
        for ext in ["ans", "ANS", "ice", "xb", "idf", "tnd"] {
            assert!(is_supported_archive_entry(ext), "{ext}");
        }
        assert!(!is_supported_archive_entry("bin"));
        assert!(!is_supported_archive_entry("adf"));
        let _off = text_file::force(false);
        for ext in ["ans", "ice", "xb", "idf", "tnd"] {
            assert!(!is_supported_archive_entry(ext), "{ext} without the switch");
        }
    }

    /// Listing a folder looks into its `.bin` files: a screen's memory is let in as a picture,
    /// and a file of something else stays out.
    #[test]
    fn a_folders_bin_is_let_in_when_its_scene_art() {
        let dir = tempfile::tempdir().unwrap();
        let screen = dir.path().join("screen.bin");
        std::fs::write(&screen, [0xDB, 0x1F, b' ', 0x07].repeat(160)).unwrap();
        let other = dir.path().join("firmware.bin");
        let noise: Vec<u8> = (0..6400u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(&other, noise).unwrap();
        assert!(lets_in(&screen, Shown::ALL));
        assert!(!lets_in(&other, Shown::ALL));
        assert_eq!(
            crate::video::classify_library_file(&screen),
            Some(crate::video::LibraryItemKind::Image)
        );
    }

    /// Show Archives (task #104): the `show_archives` flag gates only the archive
    /// "doors" — images and videos are admitted either way, junk never is, and with
    /// the flag on `admits_library_file` is exactly `is_supported_library_file`.
    /// A photo library is one item among the files of its folder, and nothing opens it (task #256).
    #[test]
    fn a_photo_library_is_an_item_and_no_scan_looks_inside() {
        use crate::walk::OPENED;
        let root = std::env::temp_dir().join(format!("blaze_library_scan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let library = root.join("Photos Library.photoslibrary");
        for f in [
            "a.jpg",
            "z.jpg",
            "Trip/b.jpg",
            "Photos Library.photoslibrary/originals/3/3F2A.jpeg",
            "Photos Library.photoslibrary/resources/derivatives/3/3F2A_1_105_c.jpeg",
        ] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        OPENED.with(|o| o.borrow_mut().clear());
        let never = || OPENED.with(|o| !o.borrow().iter().any(|p| p.starts_with(&library)));
        let want = [
            "a.jpg",
            "Photos Library.photoslibrary",
            "z.jpg",
            "Trip/b.jpg",
        ]
        .map(|f| root.join(f));
        for (recursive, want) in [(true, &want[..]), (false, &want[..3])] {
            let (tx, rx) = std::sync::mpsc::channel();
            stream_scan(
                vec![root.clone()],
                recursive,
                Shown::ALL,
                open::Cursor::First,
                root.clone(),
                Some(root.clone()),
                1,
                ScanProgress::new(),
                tx,
            );
            let last = rx
                .into_iter()
                .filter_map(|(_, u)| match u {
                    ScanUpdate::Batch(r) => Some(r),
                    _ => None,
                })
                .last()
                .unwrap();
            let found: Vec<_> = (0..last.source.len())
                .map(|i| last.source.path(i).unwrap().to_owned())
                .collect();
            assert_eq!(found, want, "subfolders: {recursive}");
            let source = Source::Scan {
                roots: vec![root.clone()],
                recursive,
            };
            assert_eq!(resolve_source(&source, Shown::ALL, None).0, want);
        }
        // Next Folder stops at a folder with only a library in it: its card is something to show.
        for f in ["a.jpg", "z.jpg", "Trip/b.jpg"] {
            std::fs::remove_file(root.join(f)).unwrap();
        }
        let soon = Instant::now() + Duration::from_secs(20);
        let found = dir_has_image(&root, true, Shown::ALL, &AtomicBool::new(false), soon);
        assert_eq!(found, Probe::Found);
        // The folder list has it neither as a folder nor as an archive.
        assert_eq!(crate::folder_tree::subdirs(&root), ["Trip"]);
        let children = crate::folder_tree::dir_children(&root, true);
        assert_eq!(children.len(), 1, "{children:?}");
        assert!(never(), "something looked inside the library");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mac_side_files_are_not_photos() {
        for name in ["._IMG_1.CR3", "._a.jpg", "._film.mov", "._album.zip"] {
            assert!(
                !admits_library_file(&Path::new("/card").join(name), Shown::ALL),
                "{name}"
            );
        }
        assert!(admits_library_file(
            Path::new("/card/.hidden.jpg"),
            Shown::ALL
        ));
        assert!(admits_library_file(Path::new("/._card/a.jpg"), Shown::ALL));
    }

    #[test]
    fn admits_library_file_gates_only_archive_doors() {
        let jpg = Path::new("/p/a.jpg");
        let mp4 = Path::new("/p/clip.mp4");
        let zip = Path::new("/p/pack.zip");
        let tgz = Path::new("/p/backup.tar.gz");
        let txt = Path::new("/p/notes.docx");

        // Images/videos: admitted regardless of the flag.
        for p in [jpg, mp4] {
            assert!(admits_library_file(p, Shown::ALL), "{p:?} shown");
            assert!(
                admits_library_file(p, NO_ARCHIVES),
                "{p:?} shown even with archives off"
            );
        }
        // Archives: admitted only when show_archives is on.
        for p in [zip, tgz] {
            assert!(
                admits_library_file(p, Shown::ALL),
                "{p:?} is a door when archives shown"
            );
            assert!(
                !admits_library_file(p, NO_ARCHIVES),
                "{p:?} hidden when archives off"
            );
        }
        // Junk: never admitted.
        assert!(!admits_library_file(txt, Shown::ALL));
        assert!(!admits_library_file(txt, NO_ARCHIVES));
        // `admits(_, true)` == the archive-always base predicate.
        for p in [jpg, mp4, zip, tgz, txt] {
            assert_eq!(
                admits_library_file(p, Shown::ALL),
                is_supported_library_file(p)
            );
        }
    }

    /// Songs can be hidden (View ▸ Show Audio Files), but not when they're all there is, nor the
    /// ones that somebody opens.
    #[test]
    fn hidden_songs() {
        let _on = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "a.jpg",
            "b.mp3",
            "c.flac",
            "._d.mp3",
            "Album/e.mp3",
            "Album/f.mp3",
        ] {
            std::fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            std::fs::write(root.join(name), b"x").unwrap();
        }
        let hidden = Shown {
            kinds: Types::ALL.with(Media::Audio, false),
            ..Shown::ALL
        };
        let album = root.join("Album");
        let at = |name: &str| open::Cursor::At(root.join(name));
        let cases = [
            (root, open::Cursor::First, Shown::ALL, "a.jpg b.mp3 c.flac"),
            (root, open::Cursor::First, hidden, "a.jpg"),
            (root, at("a.jpg"), hidden, "a.jpg"),
            (root, at("c.flac"), hidden, "a.jpg b.mp3 c.flac"),
            (&album, open::Cursor::First, hidden, "e.mp3 f.mp3"),
        ];
        let names = |r: &Resolved| {
            let name = |i| r.source.path(i).unwrap().file_name().unwrap().to_str();
            let names: Vec<_> = (0..r.source.len()).filter_map(name).collect();
            names.join(" ")
        };
        for (root, cursor, shown, want) in cases {
            let source = Source::Scan {
                roots: vec![root.to_owned()],
                recursive: false,
            };
            assert_eq!(names(&resolve_scan(&source, &cursor, shown, None)), want);
            let (tx, rx) = std::sync::mpsc::channel();
            let progress = ScanProgress::new();
            stream_scan(
                vec![root.to_owned()],
                false,
                shown,
                cursor,
                root.to_owned(),
                None,
                1,
                progress.clone(),
                tx,
            );
            let last = rx.into_iter().filter_map(|(_, u)| match u {
                ScanUpdate::Batch(r) => Some(names(&r)),
                _ => None,
            });
            assert_eq!(last.last().as_deref(), Some(want));
            assert_eq!(progress.found(), want.split(' ').count());
        }
        let picked = Source::Explicit(vec![root.join("a.jpg"), root.join("b.mp3")]);
        let picked = resolve_scan(&picked, &open::Cursor::First, hidden, None);
        assert_eq!(names(&picked), "a.jpg b.mp3");
        let (no, soon) = (
            AtomicBool::new(false),
            Instant::now() + Duration::from_secs(9),
        );
        let next_folder = |shown| dir_has_image(&album, true, shown, &no, soon) == Probe::Found;
        assert!(next_folder(Shown::ALL) && !next_folder(hidden));
    }

    /// The deck builder drops archive doors when Show Archives is off: a folder with a
    /// photo, a video, and a `.zip` yields only the photo + video.
    #[test]
    fn collect_images_hides_archives_when_show_archives_is_off() {
        let dir = std::env::temp_dir().join(format!("blaze_show_arch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.jpg", "clip.mp4", "pack.zip"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }

        let mut shown = Vec::new();
        collect_images(&dir, false, Shown::ALL, None, &mut shown);
        shown.sort();
        assert_eq!(
            shown,
            vec![
                dir.join("a.jpg"),
                dir.join("clip.mp4"),
                dir.join("pack.zip")
            ],
            "with archives on, the door is listed"
        );

        let mut hidden = Vec::new();
        collect_images(&dir, false, NO_ARCHIVES, None, &mut hidden);
        hidden.sort();
        assert_eq!(
            hidden,
            vec![dir.join("a.jpg"), dir.join("clip.mp4")],
            "with archives off, the .zip door is dropped"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The reported bug: an archive containing ONLY videos refused to open
    /// (`ArchiveOpenError::Empty`). It must open as a playlist of typed video items.
    #[test]
    fn a_video_only_zip_opens_with_typed_video_items() {
        let zip = write_zip(
            "vidonly",
            &[
                ("b_clip.MOV", b"fake mov".as_slice()),
                ("a_clip.mp4", b"fake mp4"),
            ],
        );
        let r = open_archive(&zip, None).expect("a video-only archive must open");
        assert_eq!(r.source.len(), 2);
        let names: Vec<&str> = (0..2).map(|i| r.source.name(i)).collect();
        assert_eq!(names, vec!["a_clip.mp4", "b_clip.MOV"]);
        for i in 0..2 {
            assert!(
                matches!(
                    crate::video::item_kind(r.source.as_ref(), i),
                    crate::video::LibraryItemKind::Video(_)
                ),
                "entry {i} must classify as a video"
            );
        }
        let _ = std::fs::remove_file(&zip);
    }

    /// Mixed archives interleave images and videos in one sorted deck, and the
    /// classification per entry follows the name.
    #[test]
    fn a_mixed_zip_lists_images_and_videos_together() {
        let zip = write_zip(
            "mixed",
            &[
                ("photo.jpg", b"J".as_slice()),
                ("clip.mp4", b"fake mp4"),
                ("notes.docx", b"never indexed"),
            ],
        );
        let r = open_archive(&zip, None).expect("open");
        let names: Vec<&str> = (0..r.source.len()).map(|i| r.source.name(i)).collect();
        assert_eq!(names, vec!["clip.mp4", "photo.jpg"]);
        assert!(matches!(
            crate::video::item_kind(r.source.as_ref(), 0),
            crate::video::LibraryItemKind::Video(crate::video::VideoContainer::Mp4)
        ));
        assert!(matches!(
            crate::video::item_kind(r.source.as_ref(), 1),
            crate::video::LibraryItemKind::Image
        ));
        let _ = std::fs::remove_file(&zip);
    }

    /// A truly empty archive (nothing indexable at all) still refuses with `Empty`.
    #[test]
    fn a_zip_with_no_indexable_entries_still_reports_empty() {
        let zip = write_zip("empty", &[("readme.docx", b"nope".as_slice())]);
        match open_archive(&zip, None) {
            Err(crate::archive::ArchiveOpenError::Empty) => {}
            other => panic!("expected Empty, got {other:?}"),
        }
        let _ = std::fs::remove_file(&zip);
    }

    fn write_tar(tag: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("blaze_scan_av_{tag}_{}.tar", std::process::id()));
        let f = std::fs::File::create(&path).unwrap();
        let mut tw = tar::Builder::new(f);
        for &(name, bytes) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(bytes.len() as u64);
            h.set_mode(0o644);
            tw.append_data(&mut h, name, bytes).unwrap();
        }
        tw.finish().unwrap();
        path
    }

    /// The tar family routes through the same `open_archive` dispatch (#102):
    /// mixed image + video tars open as one sorted deck with typed video items
    /// (archived videos play from RAM via `VideoInput::Bytes`, like ZIP).
    #[test]
    fn a_tar_opens_with_typed_video_items_through_the_dispatch() {
        let tar = write_tar(
            "tarvid",
            &[
                ("photo.jpg", b"J".as_slice()),
                ("clip.mp4", b"fake mp4"),
                ("notes.docx", b"never indexed"),
            ],
        );
        let r = open_archive(&tar, None).expect("a tar must open through the dispatch");
        let names: Vec<&str> = (0..r.source.len()).map(|i| r.source.name(i)).collect();
        assert_eq!(names, vec!["clip.mp4", "photo.jpg"]);
        assert!(matches!(
            crate::video::item_kind(r.source.as_ref(), 0),
            crate::video::LibraryItemKind::Video(crate::video::VideoContainer::Mp4)
        ));
        assert!(matches!(
            crate::video::item_kind(r.source.as_ref(), 1),
            crate::video::LibraryItemKind::Image
        ));
        assert_eq!(r.root, tar, "the archive path is the display root");
        let _ = std::fs::remove_file(&tar);
    }

    /// `load_archive` is the one worker entry point for every kind — the same
    /// dispatch the shells' background opens use (plan #102 rev2 §1).
    #[test]
    fn load_archive_dispatches_zip_and_tar_alike() {
        let zip = write_zip("la_zip", &[("a.jpg", b"A".as_slice())]);
        let tar = write_tar("la_tar", &[("b.png", b"B".as_slice())]);
        let progress = blaze_source::OpenProgress::new();
        let z = load_archive(&zip, ArchiveKind::Zip, None, &progress).expect("zip");
        assert_eq!(z.source.name(0), "a.jpg");
        let t = load_archive(&tar, ArchiveKind::Tar, None, &progress).expect("tar");
        assert_eq!(t.source.name(0), "b.png");
        let _ = std::fs::remove_file(&zip);
        let _ = std::fs::remove_file(&tar);
    }

    /// A `.cbr` (RAR renamed) routes through the same dispatch and opens as a
    /// playlist (#103); the fixture is blaze-source's committed WinRAR archive.
    #[test]
    fn a_cbr_opens_through_the_dispatch() {
        const RAR: &[u8] = include_bytes!("../../blaze-source/tests/fixtures/rar/lz_nonsolid.rar");
        let path =
            std::env::temp_dir().join(format!("blaze_scan_av_cbr_{}.cbr", std::process::id()));
        std::fs::write(&path, RAR).unwrap();
        assert_eq!(archive_kind(&path), Some(ArchiveKind::Rar));
        let r = open_archive(&path, None).expect("a cbr must open");
        let names: Vec<&str> = (0..r.source.len()).map(|i| r.source.name(i)).collect();
        assert_eq!(names, vec!["a.jpg", "b.png", "notes.txt", "sub/c.webp"]);
        assert!(r.source.bytes(0).is_ok(), "entries decode");
        let _ = std::fs::remove_file(&path);
    }

    /// A StuffIt archive of the classic Mac opens through the same dispatch (task #423). Its pages are text by their Mac
    /// type alone, as old Mac files have no ending, and each is what that type says. The fixture is one that was made
    /// for `blaze-source`'s tests.
    #[test]
    fn a_stuffit_archive_opens_through_the_dispatch() {
        const SIT: &[u8] = include_bytes!("../../blaze-source/tests/fixtures/stuffit/folders.sit");
        let path = std::env::temp_dir().join(format!("blaze_scan_sit_{}.sit", std::process::id()));
        std::fs::write(&path, SIT).unwrap();
        assert_eq!(archive_kind(&path), Some(ArchiveKind::StuffIt));
        let r = open_archive(&path, None).expect("a StuffIt archive must open");
        let names: Vec<&str> = (0..r.source.len()).map(|i| r.source.name(i)).collect();
        assert_eq!(
            names,
            [
                "Cover.txt",
                "Notebook/Page 1.txt",
                "Notebook/Loose pages/Page 2.txt"
            ]
        );
        for item in 0..3 {
            assert!(
                matches!(
                    crate::video::item_kind(r.source.as_ref(), item),
                    LibraryItemKind::Text(_)
                ),
                "{item}"
            );
            assert_eq!(r.source.bytes(item).expect("a page").len(), 209);
        }
        let _ = std::fs::remove_file(&path);
    }

    /// Most of the classic Mac's archives travelled inside MacBinary, and many of those files are called `.bin`. The
    /// ending says nothing, so it's an archive once whoever lists the folder has looked into it, and not before.
    #[test]
    fn a_macbinary_archive_called_bin_opens_once_it_was_looked_into() {
        const WRAPPED: &[u8] =
            include_bytes!("../../blaze-source/tests/fixtures/stuffit/wrapped.sit.bin");
        let path =
            std::env::temp_dir().join(format!("blaze_scan_sit_bin_{}.bin", std::process::id()));
        std::fs::write(&path, WRAPPED).unwrap();
        assert_eq!(archive_kind(&path), None);
        assert_eq!(crate::video::classify_library_file(&path), None);
        crate::karaoke::look_into_bin(&path);
        assert_eq!(archive_kind(&path), Some(ArchiveKind::StuffIt));
        let kind = crate::video::classify_library_file(&path);
        assert_eq!(kind, Some(LibraryItemKind::Archive(ArchiveKind::StuffIt)));
        let r = open_archive(&path, None).expect("it must open");
        let names: Vec<&str> = (0..r.source.len()).map(|i| r.source.name(i)).collect();
        assert_eq!(
            names,
            [
                "Cover.txt",
                "Notebook/Page 1.txt",
                "Notebook/Loose pages/Page 2.txt"
            ]
        );
        assert_eq!(r.source.bytes(1).expect("a page").len(), 209);
        let _ = std::fs::remove_file(&path);
    }

    /// Browse lists what's in the archive that's open, with the files that Blaze can't show, and reads its names once
    /// more for that. The viewer's items have to be among them under the same names, or Browse takes it for another
    /// archive and shows an empty list. A StuffIt archive's pages are known by their Mac type alone, and are listed as
    /// the viewer calls them (found by reading, before anybody saw it: the list had `Cover`, the viewer `Cover.txt`).
    #[test]
    fn the_list_inside_a_stuffit_archive_has_the_viewers_names() {
        const SIT: &[u8] = include_bytes!("../../blaze-source/tests/fixtures/stuffit/folders.sit");
        const A_DOT: &[u8] = include_bytes!("../../blaze-source/tests/fixtures/stuffit/a-dot.sit");
        for (name, bytes, inside, says) in [
            ("pages", SIT, 3, "3 documents"),
            ("dot", A_DOT, 1, "1 photo"),
        ] {
            let path = std::env::temp_dir().join(format!(
                "blaze_scan_sit_list_{name}_{}.sit",
                std::process::id()
            ));
            std::fs::write(&path, bytes).unwrap();
            let r = open_archive(&path, None).expect("it opens");
            assert_eq!(r.source.len(), inside);
            let archive = crate::packed_folder::Packed {
                at: path.clone(),
                whole: r.source.clone(),
                contents: std::sync::Arc::new([]),
                aside: Default::default(),
            };
            let readers = crate::readers::Readers::default();
            let mut names =
                crate::packed_folder::Names::read(&archive, &readers, std::time::Instant::now());
            while names.coming_since().is_some() {
                names.poll();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let listed: Vec<&str> = names.files.iter().map(|f| f.name.as_str()).collect();
            for item in 0..r.source.len() {
                assert!(
                    listed.contains(&r.source.name(item)),
                    "{name}: {:?} isn't in {listed:?}",
                    r.source.name(item)
                );
            }
            // The archive's card counts what's inside by the same names.
            let card = crate::archive_card::Inside::of(&names.files);
            assert!(card.opens, "{name}: {}", card.what);
            assert_eq!(card.what, says, "{name}");
            let _ = std::fs::remove_file(&path);
        }
    }

    /// An archive of icons or fonts of an old Mac has nothing that Blaze shows, and says so in words for somebody who
    /// has never heard of a resource fork. The owner opened a pack of icons, read "This archive only holds parts of Mac
    /// files that Blaze can't show.", and asked "What does this mean?" (2027-01-02).
    #[test]
    fn an_archive_of_old_mac_icons_says_what_it_is_in_plain_words() {
        const FONTS: &[u8] =
            include_bytes!("../../blaze-source/tests/fixtures/stuffit/resource-only.sit");
        let path =
            std::env::temp_dir().join(format!("blaze_scan_sit_fonts_{}.sit", std::process::id()));
        std::fs::write(&path, FONTS).unwrap();
        let Err(why) = open_archive(&path, None) else {
            panic!("there's nothing in it to show")
        };
        let said = why.user_message();
        assert_eq!(said, "Blaze can't show these files. They're in a format that only old Macs used, such as icons or fonts.");
        let _ = std::fs::remove_file(&path);
    }

    /// A picture that somebody mailed, as BinHex: one file with the Mac type `GIFf` and no ending. From the `.hqx` to
    /// the picture's own pixels, it's found, called what it is, and decoded.
    #[test]
    fn a_picture_inside_binhex_is_shown() {
        // A picture of one dot, as the Mac's own `binhex` wrote it.
        const DOT: &str = "(This file must be converted with BinHex 4.0)\n\
            :!d4[G!\"(58CQEfGXC3#3\"5-!N!5QaNG*4MJjB3%!!3#!!!$r!!$rN!-X!*!%!3!\n\
            \"!!!#!N3\"!$ZD5!!!:\n";
        let path = std::env::temp_dir().join(format!("blaze_scan_hqx_{}.hqx", std::process::id()));
        std::fs::write(&path, DOT).unwrap();
        assert_eq!(archive_kind(&path), Some(ArchiveKind::StuffIt));
        let r = open_archive(&path, None).expect("BinHex must open");
        assert_eq!(r.source.len(), 1);
        assert_eq!(r.source.name(0), "Dot.gif");
        assert_eq!(
            crate::video::item_kind(r.source.as_ref(), 0),
            LibraryItemKind::Image
        );
        let name = crate::engine::item_decode_name(r.source.as_ref(), 0);
        let picture =
            blaze_decode::decode_named_bytes(&name, &r.source.bytes(0).unwrap(), None, false)
                .expect("a picture");
        assert_eq!((picture.width, picture.height), (1, 1));
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod dedup_tests {
    use super::{dedup_companions, CompanionFilter};
    use std::path::PathBuf;

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn companion_mov_is_hidden_next_to_a_same_stem_image() {
        // The still is a `.jpg` so the pair resolves in every build config: HEIC is an
        // image only where a still decoder exists (WIC/ImageIO, or Linux + `libheif`),
        // and this test asserts the companion-dedup mechanics, not the still's format.
        let got = dedup_companions(
            vec![
                p(r"D:\x\IMG_1.jpg"),
                p(r"D:\x\IMG_1.MOV"),
                p(r"D:\x\IMG_2.jpg"),
            ],
            None,
        );
        assert_eq!(got, vec![p(r"D:\x\IMG_1.jpg"), p(r"D:\x\IMG_2.jpg")]);
    }

    /// Only a photo has a Live Photo's movie. A piece of scene art, a PDF, a drawing and a 3D
    /// model are pictures in the deck too, and a film of the same name beside one is a film:
    /// it stays in the list (task #173).
    #[test]
    fn a_film_beside_a_picture_that_is_no_photo_stays_listed() {
        for still in [
            "intro.ans",
            "intro.ICE",
            "intro.xb",
            "intro.idf",
            "intro.tnd",
            "intro.pdf",
            "intro.svg",
            "intro.stl",
        ] {
            let pair = vec![p("x").join(still), p("x").join("intro.mov")];
            assert_eq!(dedup_companions(pair.clone(), None), pair, "{still}");
        }
        // A `.bin` that a look has found to be scene art is a picture from then on, and no
        // photo either.
        let dir = tempfile::tempdir().unwrap();
        let screen = dir.path().join("intro.bin");
        std::fs::write(&screen, [0xDB, 0x1F].repeat(160)).unwrap();
        crate::scene_art::look_into_bin(&screen);
        assert_eq!(
            crate::video::classify_library_file(&screen),
            Some(crate::video::LibraryItemKind::Image)
        );
        let pair = vec![screen, dir.path().join("intro.mov")];
        assert_eq!(dedup_companions(pair.clone(), None), pair);
        // The streaming filter agrees.
        let mut filter = CompanionFilter::new(None);
        let mut listed = Vec::new();
        for path in [
            p("x").join("intro.ans"),
            p("x").join("intro.mov"),
            p("x").join("z.jpg"),
        ] {
            listed.extend(filter.push(path));
        }
        listed.extend(filter.finish());
        assert_eq!(listed.len(), 3);
    }

    #[test]
    fn only_mov_qt_are_companions_and_solo_videos_stay() {
        // An .mp4 beside a same-stem image is NOT a Live pair; a solo .mov stays.
        let got = dedup_companions(
            vec![
                p(r"D:\x\IMG_1.jpg"),
                p(r"D:\x\IMG_1.mp4"),
                p(r"D:\x\clip.mov"),
                p(r"D:\x\IMG_9.qt"),
                p(r"D:\x\IMG_9.png"),
            ],
            None,
        );
        assert_eq!(
            got,
            vec![
                p(r"D:\x\IMG_1.jpg"),
                p(r"D:\x\IMG_1.mp4"),
                p(r"D:\x\clip.mov"),
                p(r"D:\x\IMG_9.png"),
            ],
            ".qt companions hide; .mp4 and solo .mov stay"
        );
    }

    #[test]
    fn pairing_is_per_directory_and_case_insensitive() {
        // Forward-slash paths so the directory split is real on every platform (Windows
        // Path treats `/` as a separator too; `D:\a\…` would collapse to one component on
        // Unix and defeat the per-directory check). A `.jpg` still resolves in every config.
        let got = dedup_companions(
            vec![
                p("/a/img_1.jpg"),
                p("/a/IMG_1.MOV"), // pairs (case-insensitive stem, same dir)
                p("/b/IMG_1.MOV"), // different dir — no still there, stays
            ],
            None,
        );
        assert_eq!(got, vec![p("/a/img_1.jpg"), p("/b/IMG_1.MOV")]);
    }

    #[test]
    fn the_explicitly_opened_companion_is_exempt() {
        let target = p(r"D:\x\IMG_1.MOV");
        let got = dedup_companions(
            vec![p(r"D:\x\IMG_1.HEIC"), p(r"D:\x\IMG_1.MOV")],
            Some(target.as_path()),
        );
        assert_eq!(got, vec![p(r"D:\x\IMG_1.HEIC"), p(r"D:\x\IMG_1.MOV")]);
    }

    #[test]
    fn streaming_filter_matches_the_batch_dedup_even_when_the_mov_sorts_first() {
        // "AAA.MOV" < "AAA.PNG": the companion arrives BEFORE the image that hides it.
        // Feeding sorted walk order must give exactly the batch result, entry by entry,
        // and no published entry may ever be one the batch pass would drop
        // (batches never publish-then-remove).
        let sorted = vec![
            p(r"D:\x\AAA.MOV"),
            p(r"D:\x\AAA.PNG"),
            p(r"D:\x\IMG_1.HEIC"),
            p(r"D:\x\IMG_1.MOV"),
            p(r"D:\x\IMG_2.MOV"),
            p(r"D:\x\ZZZ.jpg"),
            p(r"D:\y\IMG_1.MOV"),
        ];
        let expect = dedup_companions(sorted.clone(), None);

        let mut filter = CompanionFilter::new(None);
        let mut streamed = Vec::new();
        for path in sorted {
            streamed.extend(filter.push(path));
            // Invariant: everything published so far survives the batch dedup.
            for s in &streamed {
                assert!(expect.contains(s), "{s:?} published but batch-dropped");
            }
        }
        streamed.extend(filter.finish());
        assert_eq!(streamed, expect);
    }
}

#[cfg(test)]
mod stream_video_tests {
    use super::*;
    use std::sync::mpsc;

    /// A recursive scan leaves out what Browse doesn't list: the Recycle Bin, with its deleted photos and their `$I`
    /// records, and hidden folders (JD, 2026-12-31). Inside the bin, Browse lists nothing.
    #[test]
    fn a_recursive_scan_leaves_the_recycle_bin_and_hidden_folders_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for rel in [
            "a.jpg",
            "sub/c.jpg",
            "$Recycle.Bin/S-1-5-21/$R4KV674.JPG",
            "$Recycle.Bin/S-1-5-21/$I4KV674.JPG",
            ".hidden/b.jpg",
            "Recycled/art.jpg",
        ] {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"x").unwrap();
        }
        #[cfg(windows)]
        {
            std::fs::create_dir_all(root.join("AppData")).unwrap();
            std::fs::write(root.join("AppData/d.jpg"), b"x").unwrap();
            let made = std::process::Command::new("attrib")
                .arg("+h")
                .arg(root.join("AppData"))
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
        let (tx, rx) = mpsc::channel();
        stream_scan(
            vec![root.to_owned()],
            true,
            Shown::ALL,
            open::Cursor::First,
            root.to_owned(),
            Some(root.to_owned()),
            1,
            ScanProgress::new(),
            tx,
        );
        let deck = rx
            .into_iter()
            .filter_map(|(_, u)| match u {
                ScanUpdate::Batch(r) => Some(r),
                _ => None,
            })
            .last()
            .unwrap();
        let mut found: Vec<PathBuf> = (0..deck.source.len())
            .filter_map(|i| deck.source.path(i).map(Path::to_path_buf))
            .collect();
        found.sort();
        let art = root.join("Recycled").join("art.jpg");
        let own = [art, root.join("a.jpg"), root.join("sub").join("c.jpg")];
        assert_eq!(
            found, own,
            "a folder that somebody has called Recycled is theirs"
        );
        let read = |folder: &Path| {
            crate::browse_folder::read(
                folder,
                Shown::ALL,
                &std::sync::atomic::AtomicBool::new(false),
            )
        };
        let theirs = read(&root.join("Recycled"));
        assert!(theirs.is_ok_and(|l| l.files.len() == 1));
        let listed = read(&root.join("$Recycle.Bin").join("S-1-5-21"));
        let listed = listed.unwrap_or_else(|_| panic!("the bin's folder can be read"));
        assert!(listed.files.is_empty() && listed.folders.is_empty() && listed.left_out == 0);
    }

    /// `PB_DISC_SHELF=<folder of discs>` lists what opening it shows. Read only.
    #[test]
    #[ignore = "set PB_DISC_SHELF to a folder of discs"]
    fn a_real_folder_of_discs() {
        let dir = PathBuf::from(std::env::var_os("PB_DISC_SHELF").expect("PB_DISC_SHELF"));
        for recursive in [false, true] {
            let (tx, rx) = mpsc::channel();
            let started = Instant::now();
            stream_scan(
                vec![dir.clone()],
                recursive,
                Shown::ALL,
                open::Cursor::First,
                dir.clone(),
                Some(dir.clone()),
                1,
                ScanProgress::new(),
                tx,
            );
            println!("recursive {recursive}: {:?}", started.elapsed());
            let decks = rx.into_iter().filter_map(|(_, update)| match update {
                ScanUpdate::Batch(deck) => Some(deck.source),
                _ => None,
            });
            let deck = decks.last().expect("discs");
            for i in 0..deck.len() {
                println!("  {}", deck.name(i));
            }
        }
    }

    /// What stands for a disc: its film, its episodes, or everything when it has neither.
    #[test]
    fn a_disc_on_a_shelf_is_its_film_or_its_episodes() {
        let titles = |list: &[(Option<u32>, u64)]| -> Titles {
            let title = |&(playlist, secs): &(Option<u32>, u64)| {
                Arc::new(blaze_source::bluray::MainFeature {
                    dvd: None,
                    playlist,
                    parts: vec![],
                    artwork: Default::default(),
                    title: None,
                    path: format!("Disc/BDMV/STREAM/{secs:05}.m2ts").into(),
                    duration: Duration::from_secs(secs),
                    chapters: vec![],
                    stream_languages: Default::default(),
                })
            };
            list.iter().map(title).collect()
        };
        let film = [(None, 7200), (Some(3), 600), (Some(4), 300)];
        let show = [
            (Some(1), 1296),
            (Some(2), 1254),
            (Some(3), 1296),
            (Some(4), 7),
        ];
        let clips = [(Some(1), 240), (Some(2), 610), (Some(3), 95)];
        for (disc, items) in [(&film[..], 1), (&show, 3), (&clips, 3)] {
            assert_eq!(for_the_shelf(titles(disc)).len(), items);
        }
    }

    #[cfg(any(feature = "ffvideo", all(windows, feature = "ffprobe")))]
    #[test]
    fn dvd_titles_are_virtual_read_only_items_only_on_an_explicit_open() {
        use std::fs;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Movie");
        let ts = root.join("VIDEO_TS");
        fs::create_dir_all(&ts).unwrap();
        for name in ["VIDEO_TS.IFO", "VTS_01_0.IFO"] {
            fs::copy(
                Path::new("../blaze-dvd/tests/fixtures").join(name),
                ts.join(name),
            )
            .unwrap();
        }
        fs::write(root.join("Movie.srt"), []).unwrap();
        let video = fs::File::create(ts.join("VTS_01_1.VOB")).unwrap();
        video.set_len(12_304_384).unwrap();
        let photo = root.join("cover.jpg");
        fs::write(&photo, []).unwrap();
        let extras = root.join("dvd-Rom");
        fs::create_dir(&extras).unwrap();
        let bullet = extras.join("bullet.gif");
        fs::write(&bullet, []).unwrap();
        let scan = |root: &Path, cursor, recursive| {
            let (tx, rx) = mpsc::channel();
            stream_scan(
                vec![root.to_owned()],
                recursive,
                Shown::ALL,
                cursor,
                root.to_owned(),
                Some(root.to_owned()),
                1,
                ScanProgress::new(),
                tx,
            );
            let mut source = None;
            let mut warning = false;
            for (_, message) in rx {
                match message {
                    ScanUpdate::Batch(r) => source = Some(r.source),
                    ScanUpdate::DiscWarning(_) => warning = true,
                    _ => {}
                }
            }
            (source.unwrap(), warning)
        };
        for recursive in [false, true] {
            for dir in [&root, &ts] {
                let (src, warn) = scan(dir, open::Cursor::First, recursive);
                assert!(!warn);
                assert!(src.name(0).contains("DVD") && src.name(0).contains("3 chapters"));
                assert_eq!(src.feature(0).unwrap().disc_root(), Some(root.as_path()));
                assert!(src.name(1).contains("Title 1"));
                assert_eq!(crate::sidecar::discover(src.as_ref(), 0).len(), 1);
                assert!(crate::sidecar::discover(src.as_ref(), 1).is_empty());
                assert!(src.path(0).is_none() && src.path(1).is_none());
                assert!(src.bytes(0).is_err());
                if dir == &root {
                    assert_eq!(src.path(2), Some(photo.as_path()));
                    assert_eq!(src.len(), 3, "keep DVD-ROM assets out of the title deck");
                }
            }
        }
        let (rom, _) = scan(&extras, open::Cursor::First, true);
        assert_eq!(rom.path(0), Some(bullet.as_path()));
        // A folder of discs is a shelf with one item for each, and a disc's own cover, extras
        // and further titles stay on the disc.
        for name in ["A Film", "Shows/Another"] {
            let to = tmp.path().join(name).join("VIDEO_TS");
            fs::create_dir_all(&to).unwrap();
            for file in ["VIDEO_TS.IFO", "VTS_01_0.IFO", "VTS_01_1.VOB"] {
                fs::hard_link(ts.join(file), to.join(file)).unwrap();
            }
        }
        fs::create_dir(tmp.path().join("Empty")).unwrap();
        for (recursive, films) in [
            (false, &["A Film", "Movie"][..]),
            (true, &["A Film", "Movie", "Another"]),
        ] {
            let (shelf, warn) = scan(tmp.path(), open::Cursor::First, recursive);
            assert!(!warn && shelf.is_disc_library());
            let names: Vec<_> = (0..shelf.len())
                .map(|i| shelf.name(i).split(" · ").next().unwrap())
                .collect();
            assert_eq!(names, films);
            assert!((0..shelf.len()).all(|i| shelf.feature(i).unwrap().is_main()));
            assert_eq!(shelf.disc_episode_count(), 0);
        }
        // A note beside the discs, or in a folder among them, doesn't make the shelf an ordinary
        // folder: before there were text files, nobody saw it (the review of 2027-01-01). It's
        // after the discs, as any file on a shelf is.
        let notes = tmp.path().join("About");
        fs::create_dir(&notes).unwrap();
        fs::write(notes.join("where they're from.txt"), "A shop").unwrap();
        fs::write(tmp.path().join("README.txt"), "About these films").unwrap();
        for (recursive, films) in [
            (false, &["A Film", "Movie", "README.txt"][..]),
            (
                true,
                &[
                    "A Film",
                    "Movie",
                    "Another",
                    "README.txt",
                    "where they're from.txt",
                ],
            ),
        ] {
            let (shelf, warn) = scan(tmp.path(), open::Cursor::First, recursive);
            assert!(!warn && shelf.is_disc_library(), "recursive: {recursive}");
            let names: Vec<_> = (0..shelf.len())
                .map(|i| shelf.name(i).split(" · ").next().unwrap())
                .collect();
            assert_eq!(names, films);
        }
        fs::remove_dir_all(&notes).unwrap();
        fs::remove_file(tmp.path().join("README.txt")).unwrap();
        let found = |dir: &Path, recursive| {
            let deadline = Instant::now() + Duration::from_secs(5);
            dir_has_image(
                dir,
                recursive,
                Shown::ALL,
                &AtomicBool::new(false),
                deadline,
            ) == Probe::Found
        };
        // Discs, with a folder of photos between them. What's on screen while the rest loads
        // keeps its place: each batch only adds to the one before.
        let photos = tmp.path().join("Holiday");
        fs::create_dir(&photos).unwrap();
        for name in ["1.jpg", "2.jpg", "3.jpg"] {
            fs::write(photos.join(name), []).unwrap();
        }
        let (tx, rx) = mpsc::channel();
        stream_scan(
            vec![tmp.path().to_owned()],
            true,
            Shown::ALL,
            open::Cursor::First,
            tmp.path().to_owned(),
            Some(tmp.path().to_owned()),
            1,
            ScanProgress::new(),
            tx,
        );
        let decks: Vec<Vec<String>> = rx
            .into_iter()
            .filter_map(|(_, update)| match update {
                ScanUpdate::Batch(deck) => Some(deck.source),
                _ => None,
            })
            .map(|deck| (0..deck.len()).map(|i| deck.name(i).to_owned()).collect())
            .collect();
        assert!(decks.windows(2).all(|two| two[1].starts_with(&two[0])));
        assert_eq!(decks[0].len(), 1, "the first disc shows at once");
        assert_eq!(decks.last().unwrap().len(), 6);
        fs::remove_dir_all(&photos).unwrap();
        // Next Folder stops at a disc, and at a folder of them.
        assert!(found(&tmp.path().join("A Film"), false) && found(tmp.path(), false));
        assert!(found(&tmp.path().join("Shows"), false));
        assert!(!found(&tmp.path().join("Empty"), true));
        // Half a copy opens as nothing, so it's passed over and can't hold up the next press.
        let half = tmp.path().join("Half");
        fs::create_dir_all(half.join("VIDEO_TS")).unwrap();
        fs::create_dir_all(tmp.path().join("Half 2/BDMV/STREAM")).unwrap();
        for recursive in [false, true] {
            assert!(!found(&half, recursive) && !found(&tmp.path().join("Half 2"), recursive));
        }
        fs::remove_dir_all(half).unwrap();
        fs::remove_dir_all(tmp.path().join("Half 2")).unwrap();
        // A folder's own photo answers before its disc is read, which can be slow.
        let slow = tmp.path().join("Movie");
        assert!(slow.join("cover.jpg").exists() && slow.join("VIDEO_TS").exists());
        let looks = DISCS_SOUGHT.with(std::cell::Cell::get);
        assert!(found(&slow, false) && found(&slow, true));
        assert_eq!(DISCS_SOUGHT.with(std::cell::Cell::get), looks);
        // A folder that starts with files of its own is an ordinary one.
        let loose = tmp.path().join("notes.png");
        fs::write(&loose, []).unwrap();
        for recursive in [false, true] {
            let (deck, _) = scan(tmp.path(), open::Cursor::First, recursive);
            assert!(deck.feature(0).is_none() && deck.path(0) == Some(loose.as_path()));
        }
        fs::remove_file(loose).unwrap();
        // So is a folder of texts: more than a few of them, and its folders aren't searched for discs.
        for n in 0..=A_FEW_NOTES {
            fs::write(tmp.path().join(format!("chapter {n:02}.txt")), "Once").unwrap();
        }
        for recursive in [false, true] {
            let looks = DISCS_SOUGHT.with(std::cell::Cell::get);
            let (deck, _) = scan(tmp.path(), open::Cursor::First, recursive);
            assert!(!deck.is_disc_library() && deck.feature(0).is_none());
            assert_eq!(DISCS_SOUGHT.with(std::cell::Cell::get), looks);
        }
        for n in 0..=A_FEW_NOTES {
            fs::remove_file(tmp.path().join(format!("chapter {n:02}.txt"))).unwrap();
        }
        for name in ["A Film", "Shows"] {
            fs::remove_dir_all(tmp.path().join(name)).unwrap();
        }
        assert!(scan(&root, open::Cursor::At(photo.clone()), false)
            .0
            .feature(0)
            .is_none());
        video.set_len(5 * 1024 * 1024).unwrap();
        let (incomplete, warn) = scan(&root, open::Cursor::First, false);
        assert!(warn);
        assert!(incomplete.name(0).contains("Title 1"));
        assert_eq!(incomplete.path(1), Some(photo.as_path()));
        video.set_len(0).unwrap();
        let (empty, warn) = scan(&root, open::Cursor::First, false);
        assert!(warn);
        assert_eq!(empty.path(0), Some(photo.as_path()));
    }

    #[test]
    fn bluray_is_first_only_for_an_explicit_disc_folder() {
        use std::fs;
        let parent = std::env::temp_dir().join(format!("blaze_scanbd_{}", std::process::id()));
        let root = parent.join("A. Film (2026)");
        let bd = root.join("BDMV");
        let streams = bd.join("STREAM");
        let clip = streams.join("00011.m2ts");
        let cover = root.join("cover.jpg");
        for dir in ["STREAM", "PLAYLIST", "CLIPINF"] {
            fs::create_dir_all(bd.join(dir)).unwrap();
        }
        fs::write(bd.join("index.bdmv"), b"INDX0200").unwrap();
        fs::write(&clip, [0u8; 192]).unwrap();
        let mut list = [0u8; 102];
        list[..8].copy_from_slice(b"MPLS0200");
        list[11] = 40;
        list[15] = 96;
        list[43] = 52;
        list[47] = 1;
        list[51] = 44;
        list[52..61].copy_from_slice(b"00011M2TS");
        list[68..72].copy_from_slice(&(3600_u32 * 45000).to_be_bytes());
        list[99] = 2;
        fs::write(bd.join("PLAYLIST/00001.mpls"), list).unwrap();
        let mut info = [0u8; 106];
        info[..8].copy_from_slice(b"HDMV0200");
        info[11] = 80;
        info[59] = 1;
        info[83] = 22;
        info[85] = 1;
        info[90] = 1;
        info[98..106].copy_from_slice(&list[64..72]);
        fs::write(bd.join("CLIPINF/00011.clpi"), info).unwrap();
        let scan = |dir: &Path, recursive, cursor| {
            let (tx, rx) = mpsc::channel();
            stream_scan(
                vec![dir.to_owned()],
                recursive,
                // As people have it. A caption without its film isn't listed by itself.
                Shown {
                    code: AsFits::Automatic,
                    ..Shown::ALL
                },
                cursor,
                dir.to_owned(),
                Some(dir.to_owned()),
                1,
                ScanProgress::new(),
                tx,
            );
            rx.into_iter()
                .filter_map(|(_, u)| match u {
                    ScanUpdate::Batch(r) => Some(r),
                    _ => None,
                })
                .last()
                .unwrap()
        };
        for dir in [&root, &bd] {
            let deck = scan(dir, false, open::Cursor::First);
            assert_eq!(deck.source.len(), 1);
            assert_eq!(deck.source.name(0), "A. Film (2026) · Blu-ray · 1:00:00");
            assert_eq!(deck.source.path(0), None);
            assert_eq!(deck.source.media_path(0), Some(clip.as_path()));
        }
        let caption = b"1\n00:00:01,000 --> 00:00:02,000\nHello\n";
        fs::write(root.join("A. Film (2026).en.srt"), caption).unwrap();
        fs::write(root.join("A. Film (2026).fr.forced.vtt"), b"WEBVTT").unwrap();
        fs::write(root.join("A. Film (2026)2.en.srt"), b"wrong").unwrap();
        fs::write(root.join("00011.eng.srt"), b"wrong").unwrap();
        fs::create_dir_all(bd.join("META/DL")).unwrap();
        let dl = bd.join("META/DL");
        for (name, w, h) in [("small.jpg", 40, 24), ("large.jpg", 64, 36)] {
            let rgba = vec![130; (w * h * 4) as usize];
            fs::write(
                dl.join(name),
                blaze_encode::encode_jpeg_rgba8(&rgba, w, h, 90).unwrap(),
            )
            .unwrap();
        }
        // Some discs omit sizes entirely. Rank the actual JPEGs, even if
        // the XML says the smaller file is a full-screen image.
        fs::write(
            bd.join("META/DL/bdmt_eng.xml"),
            r#"<disclib xmlns:di="urn:BDA:bdmv;discinfo"><di:discinfo>
            <di:title><di:name>The Film - Blu-ray™</di:name></di:title>
            <di:description><di:thumbnail href="small.jpg" size="1920x1080"/>
            <di:thumbnail href="./large.jpg"/></di:description></di:discinfo></disclib>"#,
        )
        .unwrap();
        for dir in [&root, &bd] {
            let deck = scan(dir, false, open::Cursor::First);
            let source = deck.source.as_ref();
            let tracks = crate::sidecar::discover(source, 0);
            assert_eq!(tracks.len(), 2);
            assert_eq!(tracks[0].language.as_deref(), Some("en"));
            assert!(tracks[1].flags.forced);
            assert_eq!(
                source
                    .sibling_bytes(0, "A. Film (2026).en.srt", 1 << 20)
                    .unwrap(),
                caption
            );
            assert!(source
                .sibling_bytes(0, "../elsewhere.srt", 1 << 20)
                .is_err());
            assert_eq!(source.path(0), None);
            assert_eq!(source.name(0), "The Film · Blu-ray · 1:00:00");
            let img = crate::engine::decode_item(source, 0, None, false).unwrap();
            assert_eq!((img.width, img.height), (64, 36));
            let cancel = std::sync::atomic::AtomicBool::new(false);
            let still = crate::frame_capture::capture(
                source,
                0,
                &crate::frame_capture::FrameSource::Still,
                &cancel,
            )
            .unwrap();
            assert_eq!(still.pixels, img.pixels);
            // Windows asks for a selection instead, including on a replay
            // after resize. The clip itself is deliberately unplayable.
            let sel =
                crate::engine::select_item(source, 0, None, true, Some((0, 42)), &cancel).unwrap();
            assert_eq!(sel.fit_img.unwrap().width, 64);
            assert_eq!(sel.thumb_img.unwrap().width, 64);
        }
        // A larger, parseable SOF with no image data. The next candidate
        // still works when the failure occurs during decode.
        fs::write(
            dl.join("large.jpg"),
            [
                0xff, 0xd8, 0xff, 0xc0, 0, 11, 8, 0, 36, 0, 64, 1, 1, 0x11, 0,
            ],
        )
        .unwrap();
        let deck = scan(&root, false, open::Cursor::First);
        let img = crate::engine::decode_item(deck.source.as_ref(), 0, None, false).unwrap();
        assert_eq!((img.width, img.height), (40, 24));
        for name in ["small.jpg", "large.jpg"] {
            fs::remove_file(dl.join(name)).unwrap();
        }
        let extra = streams.join("00012.m2ts");
        let art = bd.join("META/DL/cover.jpg");
        fs::create_dir_all(art.parent().unwrap()).unwrap();
        fs::write(&extra, b"x").unwrap();
        fs::write(&art, b"x").unwrap();
        for dir in [&root, &bd] {
            for recursive in [false, true] {
                let deck = scan(dir, recursive, open::Cursor::First);
                assert_eq!(deck.source.len(), 3, "feature once, artwork and extra");
                assert_eq!(deck.source.media_path(0), Some(clip.as_path()));
                assert_eq!(deck.source.path(1), Some(art.as_path()));
                assert_eq!(deck.source.path(2), Some(extra.as_path()));
            }
        }
        fs::write(&cover, b"x").unwrap();
        let deck = scan(&root, true, open::Cursor::First);
        assert_eq!(deck.source.len(), 4);
        assert_eq!(deck.start, 0);
        assert!(deck.source.feature(0).is_some());
        assert_eq!(deck.source.path(1), Some(cover.as_path()));
        let deck = scan(&root, false, open::Cursor::At(cover.clone()));
        assert_eq!(deck.source.path(deck.start), Some(cover.as_path()));
        let deck = scan(&streams, false, open::Cursor::First);
        assert_eq!(deck.source.path(0), Some(clip.as_path()));
        // A folder of discs shows the film. The disc's cover and clips stay on the disc.
        for recursive in [false, true] {
            let deck = scan(&parent, recursive, open::Cursor::First);
            assert!(deck.source.is_disc_library() && deck.source.feature(0).is_some());
            assert_eq!(deck.source.len(), 1);
        }
        fs::write(bd.join("PLAYLIST/00002.mpls"), b"bad").unwrap();
        // A damaged one is an ordinary folder.
        let deck = scan(&parent, true, open::Cursor::First);
        assert!(deck.source.feature(0).is_none());
        assert_eq!(deck.source.path(0), Some(cover.as_path()));
        assert!((0..deck.source.len()).any(|i| deck.source.path(i) == Some(clip.as_path())));
        // One that can't be played as a film hides nothing, and the disc after it still counts.
        fs::remove_file(bd.join("PLAYLIST/00002.mpls")).unwrap();
        let next = parent.join("B. Film (2026)/BDMV");
        for dir in ["STREAM", "PLAYLIST", "CLIPINF"] {
            fs::create_dir_all(next.join(dir)).unwrap();
        }
        for file in [
            "index.bdmv",
            "STREAM/00011.m2ts",
            "PLAYLIST/00001.mpls",
            "CLIPINF/00011.clpi",
        ] {
            fs::copy(bd.join(file), next.join(file)).unwrap();
        }
        fs::remove_file(bd.join("CLIPINF/00011.clpi")).unwrap();
        assert!(matches!(read_disc(&bd, || false), Disc::Unusable(_)));
        let deck = scan(&parent, true, open::Cursor::First);
        assert!(deck.source.name(0).starts_with("B. Film (2026)"));
        assert_eq!(deck.source.path(1), Some(cover.as_path()));
        assert!((0..deck.source.len()).any(|i| deck.source.path(i) == Some(clip.as_path())));
        fs::remove_dir_all(parent.join("B. Film (2026)")).unwrap();
        fs::write(bd.join("PLAYLIST/00002.mpls"), b"bad").unwrap();
        let deck = scan(&root, false, open::Cursor::First);
        assert_eq!(deck.source.path(0), Some(cover.as_path()));
        fs::remove_dir_all(parent).unwrap();
    }

    /// End-to-end task #79 phase 1 scan behavior on a real tree: loose videos are listed,
    /// a Live-Photo companion .mov never appears in ANY batch (not published-then-removed
    /// — never published), batches only grow, and the streamed result equals the sync
    /// resolver's.
    #[test]
    fn scanning_lists_videos_hides_companions_and_batches_only_grow() {
        let dir = std::env::temp_dir().join(format!("blaze_scanvid_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        // `.jpg` still (not `.heic`) so the companion pairs in every build config — HEIC
        // is only a recognized image where a still decoder exists (WIC/ImageIO, or Linux
        // + `libheif`); this test is about the scanner hiding the companion, not the format.
        for name in ["IMG_1.jpg", "IMG_1.mov", "clip.mp4", "photo.jpg"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join("sub").join("solo.mov"), b"x").unwrap();

        let (tx, rx) = mpsc::channel();
        stream_scan(
            vec![dir.clone()],
            true,
            Shown::ALL,
            open::Cursor::First,
            dir.clone(),
            Some(dir.clone()),
            1,
            ScanProgress::new(),
            tx, // consumed: dropped when stream_scan returns, ending rx.iter()
        );
        let companion = dir.join("IMG_1.mov");
        let mut prev: Vec<PathBuf> = Vec::new();
        let mut finished = false;
        for (_, upd) in rx.iter() {
            match upd {
                ScanUpdate::Batch(r) => {
                    let paths: Vec<PathBuf> = (0..r.source.len())
                        .filter_map(|i| r.source.path(i).map(Path::to_path_buf))
                        .collect();
                    assert!(
                        !paths.contains(&companion),
                        "companion .mov must never be published"
                    );
                    assert_eq!(
                        &paths[..prev.len()],
                        &prev[..],
                        "batches must only ever grow (append-only)"
                    );
                    prev = paths;
                }
                ScanUpdate::Done | ScanUpdate::DiscWarning(_) | ScanUpdate::DiscFallback { .. } => {
                    finished = true
                }
            }
        }
        assert!(finished, "scan must complete");
        // Case-insensitive name order: clip < IMG_1 < photo, then the subfolder.
        let expect = [
            dir.join("clip.mp4"),
            dir.join("IMG_1.jpg"),
            dir.join("photo.jpg"),
            dir.join("sub").join("solo.mov"),
        ];
        assert_eq!(
            prev, expect,
            "videos listed, companion hidden, sorted order"
        );

        // The sync resolver agrees with the stream.
        let sync = resolve_scan(
            &Source::Scan {
                roots: vec![dir.clone()],
                recursive: true,
            },
            &open::Cursor::First,
            Shown::ALL,
            None,
        );
        let sync_paths: Vec<PathBuf> = (0..sync.source.len())
            .filter_map(|i| sync.source.path(i).map(Path::to_path_buf))
            .collect();
        assert_eq!(sync_paths, expect);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Opening the companion itself (Cursor::At) keeps it visible — the user asked for
    /// that exact file.
    #[test]
    fn an_explicitly_opened_companion_stays_visible_in_the_stream() {
        let dir = std::env::temp_dir().join(format!("blaze_scanvid_at_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("IMG_1.heic"), b"x").unwrap();
        std::fs::write(dir.join("IMG_1.mov"), b"x").unwrap();
        let target = dir.join("IMG_1.mov");

        let (tx, rx) = mpsc::channel();
        stream_scan(
            vec![dir.clone()],
            false,
            Shown::ALL,
            open::Cursor::At(target.clone()),
            dir.clone(),
            Some(dir.clone()),
            1,
            ScanProgress::new(),
            tx,
        );
        let mut last: Vec<PathBuf> = Vec::new();
        let mut start = 0usize;
        for (_, upd) in rx.iter() {
            if let ScanUpdate::Batch(r) = upd {
                last = (0..r.source.len())
                    .filter_map(|i| r.source.path(i).map(Path::to_path_buf))
                    .collect();
                start = r.start;
            }
        }
        assert!(last.contains(&target), "the opened companion must appear");
        assert_eq!(last[start], target, "and the cursor must land on it");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod order_tests {
    use super::{os_name_cmp, path_cmp};
    use std::cmp::Ordering;
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    #[test]
    fn case_insensitive_name_order_beats_raw_bytes() {
        // The reported case: lowercase "onlinethumbnailcache" (o) sorts BEFORE uppercase
        // "Screenshots" (S) — raw byte order (S=0x53 < o=0x6F) wrongly reverses them.
        assert_eq!(
            os_name_cmp(
                OsStr::new("onlinethumbnailcache"),
                OsStr::new("Screenshots")
            ),
            Ordering::Less
        );
        // Deterministic tiebreak on exact-but-for-case names (total order).
        assert_eq!(
            os_name_cmp(OsStr::new("Foo"), OsStr::new("foo")),
            Ordering::Less
        );
    }

    /// The deck, the folder tree and archives must agree on what comes next.
    #[test]
    fn numbers_sort_by_value_in_folders_and_file_names() {
        let sorted = [
            "trip/photo2.jpg",
            "trip/photo10.jpg",
            "trip/Day 2/1.jpg",
            "trip/Day 10/1.jpg",
        ];
        let mut v: Vec<PathBuf> = sorted.iter().rev().map(PathBuf::from).collect();
        v.sort_by(|a, b| path_cmp(a, b));
        assert_eq!(v, sorted.map(PathBuf::from));
        let mut entries = sorted.map(String::from);
        entries.sort_by(|a, b| blaze_source::order::entry_cmp(b, a));
        entries.sort_by(|a, b| blaze_source::order::entry_cmp(a, b));
        assert_eq!(entries, sorted);
    }

    #[test]
    fn path_sort_orders_folders_like_finder() {
        let mut v = [
            PathBuf::from("d/Screenshots/1.jpg"),
            PathBuf::from("d/apple/2.jpg"),
            PathBuf::from("d/Banana/3.jpg"),
        ];
        v.sort_by(|a, b| path_cmp(a, b));
        let names: Vec<&str> = v
            .iter()
            .map(|p| p.parent().unwrap().file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["apple", "Banana", "Screenshots"]);
    }

    #[test]
    fn path_cmp_is_component_wise_not_string() {
        // A shallower path sorts before a deeper one sharing its prefix.
        assert_eq!(
            path_cmp(Path::new("a/b"), Path::new("a/b/c")),
            Ordering::Less
        );
    }

    #[test]
    fn files_sort_before_subfolders_in_the_same_parent() {
        // A folder's own photos — even "zebra" — come before anything in its subfolders,
        // even a subfolder named "sub" (which would otherwise interleave by name).
        let mut v = [
            PathBuf::from("a/sub/1.jpg"),
            PathBuf::from("a/zebra.jpg"),
            PathBuf::from("a/apple.jpg"),
        ];
        v.sort_by(|x, y| path_cmp(x, y));
        let got: Vec<&str> = v.iter().map(|p| p.to_str().unwrap()).collect();
        assert_eq!(got, ["a/apple.jpg", "a/zebra.jpg", "a/sub/1.jpg"]);
    }
}

#[cfg(test)]
mod scan_timing {
    use super::*;
    use std::time::Instant;

    /// Time the streaming walk to the FIRST supported file vs. completion, on a
    /// real (possibly network) directory — the "why does a tree-structured NAS
    /// folder wait for the whole scan before a poster" measurement. Run:
    /// `PB_SCAN_DIR="/Volumes/Media/TV Shows" cargo test -p blaze-app-core \
    ///   scan_timing -- --nocapture --ignored`
    #[test]
    #[ignore = "needs PB_SCAN_DIR pointing at a (network) folder"]
    fn scan_first_file_vs_total() {
        let Ok(dir) = std::env::var("PB_SCAN_DIR") else {
            eprintln!("skipping: set PB_SCAN_DIR");
            return;
        };
        let root = std::path::Path::new(&dir);
        let t = Instant::now();
        let mut first: Option<std::time::Duration> = None;
        let mut count = 0usize;
        let mut dirs = 0usize;
        for entry in image_walker(root, true) {
            if entry.is_folder() {
                dirs += 1;
            } else if entry.is_item() && is_supported_library_file(entry.path()) {
                if first.is_none() {
                    first = Some(t.elapsed());
                    eprintln!(
                        "[scan] FIRST file after {:?}: {}",
                        first.unwrap(),
                        entry.path().display()
                    );
                }
                count += 1;
            }
        }
        eprintln!(
            "[scan] first-file {:?} | total {:?} for {count} files across {dirs} dirs → the gap is what a tree costs before the first poster",
            first.unwrap_or_default(),
            t.elapsed()
        );
    }

    /// Does the recursive scan walk STARVE the poster's SMB reads? Time the first
    /// video's poster (a) alone, then (b) while a background thread walks the whole
    /// tree (what the real scan does). Run:
    /// `PB_SCAN_DIR="/Volumes/Media/TV Shows" cargo test -p blaze-app-core --release \
    ///   --features ffvideo scan_contends -- --nocapture --ignored`
    #[cfg(feature = "ffvideo")]
    #[test]
    #[ignore = "needs PB_SCAN_DIR pointing at a (network) tree with a video"]
    fn scan_contends_with_the_poster() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let Ok(dir) = std::env::var("PB_SCAN_DIR") else {
            eprintln!("skipping: set PB_SCAN_DIR");
            return;
        };
        let root = std::path::PathBuf::from(&dir);
        // First supported video in the tree.
        let first_vid = image_walker(&root, true).map(|e| e.into_path()).find(|p| {
            let s = p.to_string_lossy().to_lowercase();
            [".mkv", ".mp4", ".mov", ".m4v", ".avi", ".webm"]
                .iter()
                .any(|e| s.ends_with(e))
        });
        let Some(vid) = first_vid else {
            eprintln!("no video found under {dir}");
            return;
        };
        let fit = blaze_decode::FitBox {
            max_width: 7680,
            max_height: 2160,
        };
        let poster = |label: &str| {
            let t = Instant::now();
            let _ = blaze_decode::ff_decode_video_poster(
                &blaze_decode::VideoInput::Path(vid.clone()),
                Some(fit),
                &AtomicBool::new(false),
            );
            eprintln!("[contend] poster {label}: {:?}", t.elapsed());
        };
        poster("ALONE");
        // Now hammer the tree walk on a background thread and re-time the poster.
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (r2, s2) = (root.clone(), stop.clone());
        let walker = std::thread::spawn(move || {
            while !s2.load(Ordering::Relaxed) {
                for e in image_walker(&r2, true) {
                    if s2.load(Ordering::Relaxed) {
                        break;
                    }
                    let _ = e.is_folder(); // the walk has read its type, like the scan
                }
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(50)); // let the walk get going
        poster("DURING SCAN");
        stop.store(true, Ordering::Relaxed);
        let _ = walker.join();
    }

    /// What's in a folder that was chosen as well comes with that one, and once.
    #[test]
    fn nothing_is_opened_twice() {
        let dir = tempfile::tempdir().unwrap();
        let path = |p: &str| dir.path().join(p);
        std::fs::create_dir_all(path("a/deep")).unwrap();
        std::fs::create_dir(path("b")).unwrap();
        for file in ["a/1.jpg", "a/deep/2.jpg", "b/3.jpg"] {
            std::fs::write(path(file), "x").unwrap();
        }
        let all = |names: &[&str]| names.iter().map(|n| path(n)).collect::<Vec<_>>();
        let chosen = all(&["b", "a/deep", "a", "a/1.jpg", "b"]);
        assert_eq!(apart(chosen.clone(), true), all(&["b", "a"]));
        assert_eq!(apart(chosen.clone(), false), all(&["b", "a/deep", "a"]));
        for (recursive, source) in [true, false].map(|r| (r, chosen.clone())) {
            let roots = source;
            let source = Source::Scan { roots, recursive };
            let (paths, root, scan_root, _) = resolve_source(&source, Shown::ALL, None);
            let expected = match recursive {
                true => all(&["b/3.jpg", "a/1.jpg", "a/deep/2.jpg"]),
                false => all(&["b/3.jpg", "a/deep/2.jpg", "a/1.jpg"]),
            };
            assert_eq!(paths, expected, "recursive: {recursive}");
            assert_eq!((&*root, scan_root), (dir.path(), None));
        }
    }
}
