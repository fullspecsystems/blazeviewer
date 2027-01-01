//! **Quick Sort** (tasks.json #136) — file the displayed photo into a configured folder with
//! one keypress. [`SLOT_COUNT`] slots, each holding a destination folder, a label, and a
//! Move/Copy mode; the first [`DEFAULT_BOUND_SLOTS`] carry a digit chord out of the box.
//! Press the key, the photo is filed, the deck advances. The long tedious sort becomes one
//! key at a time.
//!
//! This module is the **first half** (`docs/where-code-goes.md`): the slot model, the pure
//! naming/sidecar rules, and the file I/O. The `impl AppCore` half — validating the slot,
//! retiring the item from the deck, dispatching off-thread — lives in
//! `app_core_impl/quick_sort.rs`.
//!
//! **Privacy (root `CLAUDE.md` #2), stated here so a future audit need not re-litigate it:**
//! both halves are in-bounds. The slot *folders* are user-chosen preferences set deliberately
//! in Settings — the same category as `settings::picker_dir` (ADR-018), never a viewing trace.
//! The *moves* are explicit user edits — the same allowed category as delete and save-rotation,
//! reachable only from a keypress, never as a byproduct of viewing. What we deliberately do
//! **not** keep: no MRU of destinations, no log of what was sorted where, no per-slot counter.
//!
//! **Why the I/O never runs on the event loop.** A quick-sort key is a nav key in disguise, and
//! it is meant to be *hammered*. [`perform`] is called from a worker: an `fs::rename` onto an
//! SMB share is tens of milliseconds and a cross-volume copy of a 40 MB RAW is hundreds — the
//! synchronous shape `delete::recycle` gets away with for an occasional `Del` would blow the
//! one-refresh budget on every press here.

use std::path::{Path, PathBuf};

use crate::delete::NotTrashed;
use crate::file_stamp::{Asked, FileStamp};
use crate::folder_work::{FolderJob, FolderWork};
use crate::rename::respelled;

use serde::{Deserialize, Serialize};

use crate::batch::BatchId;
use crate::copying::Command;
use crate::delete::{not_in_a_photo_library, RestoreHandle, IN_PHOTO_LIBRARY};
use crate::export_worker::{commit_no_clobber, temp_path};
use crate::trashed::{Discard, Key, Noted, Stays};
use crate::undo::{folder_is_there, UndoAction};

/// How many quick-sort slots exist.
///
/// Sixteen, of which [`DEFAULT_BOUND_SLOTS`] carry a key out of the box. The count and the
/// binding are deliberately **different numbers**: how many destinations a sort needs is a
/// property of the user's corpus, while how many chords are free is a property of the keymap.
/// Tying them together would have capped the feature at whatever the keyboard could spare.
/// Slots past the bound bank are configured the same way and reached by binding a chord in
/// Settings ▸ Shortcuts.
pub const SLOT_COUNT: usize = 16;

/// How many slots ship with a default key: `Shift+1`–`Shift+9` and `Shift+0`. Until 0.12 the first seven had the bare digits. Those file a photo when somebody types a name
/// while the photo has the keys, and `1`–`5` are kept free for ratings (the owner, 2026-12-30).
///
/// Chords are matched on the **physical** key plus modifier flags (`KeyChord`), so `Shift+1`
/// is a real chord on every layout — it never has to become `!`.
pub const DEFAULT_BOUND_SLOTS: usize = 10;

/// A slot that ships with a chord must exist. Checked at **compile** time rather than in a
/// test: raising `DEFAULT_BOUND_SLOTS` past `SLOT_COUNT` should fail the build, not wait for
/// someone to run the suite.
const _: () = assert!(DEFAULT_BOUND_SLOTS <= SLOT_COUNT);

/// What a slot does with the file it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortMode {
    /// Move the file out of the deck's folder. The default, and the one that makes the source
    /// folder draining toward empty your progress bar.
    #[default]
    Move,
    /// Copy it, leaving the original in place. ⚠ A copy leaves the item **in the deck**, so
    /// the viewer does not advance — the photo you just filed is still the one on screen.
    Copy,
}

/// One configurable destination slot.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickSortSlot {
    /// Where files go. `None` = the slot is unconfigured and its key does nothing.
    pub folder: Option<PathBuf>,
    /// What the pill says when you press the key ("→ Portraits"). Empty falls back to the
    /// folder's own name, so a configured slot always has something to show.
    pub label: String,
    pub mode: SortMode,
}

impl QuickSortSlot {
    /// The name to show for this slot — the user's label, else the destination folder's own
    /// name, else empty (an unconfigured slot).
    pub fn display_label(&self) -> String {
        if !self.label.trim().is_empty() {
            return self.label.trim().to_string();
        }
        self.folder
            .as_deref()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Whether pressing this slot's key does anything.
    pub fn is_configured(&self) -> bool {
        self.folder.is_some()
    }
}

/// The verb of the selection's command (the Thumbnails panel's button, File ▸ … Selected To):
/// `Copy` when every slot that's set copies, else `Move`, also with none set. With mixed slots
/// each row still says its own verb.
pub fn selection_verb(slots: &[QuickSortSlot]) -> SortMode {
    let mut set = slots
        .iter()
        .take(SLOT_COUNT)
        .filter(|s| s.is_configured())
        .peekable();
    match set.peek().is_some() && set.all(|s| s.mode == SortMode::Copy) {
        true => SortMode::Copy,
        false => SortMode::Move,
    }
}

impl SortMode {
    /// The selection's button: "Move to…" or "Copy to…".
    pub fn selection_button(self) -> &'static str {
        match self {
            SortMode::Move => "Move to\u{2026}",
            SortMode::Copy => "Copy to\u{2026}",
        }
    }

    /// The menu of the same: "Move Checked To" or "Copy Checked To".
    pub fn selection_menu(self) -> &'static str {
        match self {
            SortMode::Move => "Move Checked To",
            SortMode::Copy => "Copy Checked To",
        }
    }
}

/// One configured slot as a **menu row** — a shell's Quick Sort flyout, in either the menu
/// bar or the right-click menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    /// The action this row fires. Shells dispatch it directly, or by
    /// [`id`](crate::action::Action::id) where they route menu items as strings.
    pub action: crate::action::Action,
    /// The full item text: `"Move to Portraits"` / `"Copy to Keepers"`. The verb leads
    /// because it is the part that differs *and* the part with consequences — a row that
    /// read only "Portraits" would hide whether the original survives.
    pub title: String,
    /// The slot's primary chord for the accelerator column, empty when unbound.
    pub chord: String,
}

/// The configured slots as menu rows, in slot order.
///
/// **Unconfigured slots are omitted.** Sixteen "Slot 12 (unset)" rows would be noise, and a
/// flyout's own "Configure Slots…" footer is the route to setting one up — so an empty
/// result means "offer only that footer", not "hide the menu".
///
/// Pure, and shared so the two shells cannot word the same row differently. `chord_for`
/// supplies the live binding, since chords are remappable and must not be derived from the
/// slot index.
pub fn menu_rows(
    slots: &[QuickSortSlot],
    chord_for: impl Fn(u8) -> Option<String>,
) -> Vec<MenuRow> {
    slots
        .iter()
        .enumerate()
        .take(SLOT_COUNT)
        .filter(|(_, s)| s.is_configured())
        .map(|(i, s)| MenuRow {
            action: crate::action::Action::QuickSort(i as u8),
            title: format!(
                "{} to {}",
                match s.mode {
                    SortMode::Move => "Move",
                    SortMode::Copy => "Copy",
                },
                s.display_label()
            ),
            chord: chord_for(i as u8).unwrap_or_default(),
        })
        .collect()
}

/// How many keys a folder's right-click menu offers (task #286): all that have one out of the box, as on the Mac.
pub const FOLDER_MENU_KEYS: usize = DEFAULT_BOUND_SLOTS;

/// One row of a folder's **Quick Sort Key** menu (task #286).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderKey {
    pub slot: usize,
    /// The key, and the other folder's name in brackets when that key already sorts into one:
    /// `"3"`, `"4 (Portraits)"`.
    pub title: String,
    /// This folder has that key. Choosing it again takes the key away.
    pub on: bool,
}

/// The keys `folder` can be given: the first [`FOLDER_MENU_KEYS`] slots that answer to a key.
/// Pure, so the Windows and Linux menus word it the same way as the Mac's `keysToGive`.
pub fn folder_keys(
    slots: &[QuickSortSlot],
    folder: &Path,
    chord_for: impl Fn(usize) -> String,
) -> Vec<FolderKey> {
    let its = slots
        .iter()
        .position(|s| s.folder.as_deref() == Some(folder));
    slots
        .iter()
        .enumerate()
        .take(FOLDER_MENU_KEYS)
        .filter_map(|(i, s)| {
            let chord = chord_for(i);
            if chord.is_empty() {
                return None;
            }
            let other = s.display_label();
            let title = match its != Some(i) && !other.is_empty() {
                true => format!("{chord} ({other})"),
                false => chord,
            };
            Some(FolderKey {
                slot: i,
                title,
                on: its == Some(i),
            })
        })
        .collect()
}

/// Pad/trim a persisted slot list to exactly [`SLOT_COUNT`], so the rest of the code can index
/// slots without bounds-checking a user-edited `settings.toml`.
pub fn normalize_slots(mut slots: Vec<QuickSortSlot>) -> Vec<QuickSortSlot> {
    slots.truncate(SLOT_COUNT);
    slots.resize_with(SLOT_COUNT, QuickSortSlot::default);
    slots
}

/// A fully cleared slot list — what **Settings ▸ Quick Sort ▸ Clear All** writes.
///
/// This exists as a named operation because it is the feature's **privacy escape hatch**, not
/// merely a convenience. Slot folders are legitimate preferences (ADR-018) and stay in
/// `settings.toml` until removed — but folder names are chosen by the user and can be telling
/// on their own (a bank of slots named after people says something even though no photo path
/// was ever recorded). One obvious control that empties the lot, rather than sixteen individual
/// Clear buttons, is what makes "get this off my disk" a single deliberate action.
///
/// It clears the *destinations*, not the key bindings: chords live in `keymap.toml` and name
/// only slot numbers, which reveal nothing.
pub fn cleared_slots() -> Vec<QuickSortSlot> {
    normalize_slots(Vec::new())
}

// ── Pure naming rules ─────────────────────────────────────────────────────────────────────

/// The compound suffixes where the extension is two dot-segments, not one. Deliberately a tiny
/// explicit list rather than a heuristic: a rule like "trailing short alphanumeric segments"
/// mangles `IMG_1234.2026.01.05.jpg`, and unpredictable renaming is worse than a missed case.
/// (Kept local rather than reaching for `blaze_source::archive_kind` — that classifier answers
/// "is this an archive", a different question from "where does the extension start".)
const COMPOUND_EXTS: &[&str] = &[".tar.gz", ".tar.bz2", ".tar.zst", ".tar.xz"];

/// Split a file name into `(stem, extension)`, where the extension keeps its leading dot and is
/// `""` when there is none. Compound archive suffixes stay whole (`a.tar.gz` → `("a",
/// ".tar.gz")`), and a dotfile is all stem (`.gitignore` → `(".gitignore", "")`) — a leading dot
/// names the file, it does not introduce an extension.
pub fn split_name(name: &str) -> (&str, &str) {
    let lower = name.to_ascii_lowercase();
    for compound in COMPOUND_EXTS {
        if lower.ends_with(compound) && lower.len() > compound.len() {
            return name.split_at(name.len() - compound.len());
        }
    }
    match name.rfind('.') {
        // `> 0` skips the dotfile case: `.gitignore`'s dot is at 0.
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// A file name that does not collide in the destination: `name` itself when it is free, else
/// `stem-1.ext`, `stem-2.ext`, … until one is. `is_taken` probes the destination (the real
/// caller does a `try_exists`, so this costs one syscall per collision rather than a `read_dir`
/// of a folder that may hold 50k files).
///
/// The separator is a bare hyphen, not Windows' `" (1)"` or macOS' `" 2"`: a sorted-out corpus
/// is very often the input to a script, and spaces and parentheses in file names are a menace
/// there. Refusing on collision was the alternative and it is wrong — a stall defeats the
/// entire point of a one-key sort.
pub fn unique_name(name: &str, is_taken: impl Fn(&str) -> bool) -> String {
    if !is_taken(name) {
        return name.to_string();
    }
    let (stem, ext) = split_name(name);
    // Bounded only by the collision count; a folder that somehow defeats this is pathological
    // and the caller's I/O will report it honestly rather than us guessing.
    (1u32..)
        .map(|n| format!("{stem}-{n}{ext}"))
        .find(|candidate| !is_taken(candidate))
        .expect("the range is unbounded")
}

/// A destination name free for the image **and every one of its sidecars at once**.
///
/// ⚠ This is the fix for a real, deterministic data-loss bug (found by a Codex review,
/// 2026-08-03, and reproduced before fixing). Naming the image alone is not enough: with
/// `IMG_1.jpg` + `IMG_1.txt` incoming, and a destination that already holds `IMG_1.txt` but
/// **no** `IMG_1.jpg`, the image took the free `IMG_1.jpg` and the sidecar was then written
/// straight over the existing label — `fs::rename` replaces silently on POSIX, and the
/// `fs::copy` fallback does the same on Windows. A training set's label was destroyed with no
/// error and nothing to undo it, which is precisely the silent corruption the sidecar feature
/// exists to prevent.
///
/// Suffixing the group as a unit — rather than giving each file its own suffix — is what keeps
/// a sidecar attached to its image: `IMG_1-2.jpg` must be accompanied by `IMG_1-2.txt`, never
/// by an independently-numbered `IMG_1-5.txt`.
///
/// The original collision test missed this because it seeded *both* `IMG_1.jpg` and
/// `IMG_1.txt`, so the image was pushed to `IMG_1-1.jpg` and `IMG_1-1.txt` happened to be free.
/// The asymmetric case is the dangerous one.
fn unique_name_for_group(
    name: &str,
    sidecars: &[SidecarCandidate],
    is_taken: impl Fn(&str) -> bool,
    numbered: impl Fn(&str, u32) -> String,
) -> String {
    let group_free =
        |image: &str| !is_taken(image) && !sidecars.iter().any(|s| is_taken(&s.renamed_for(image)));
    if group_free(name) {
        return name.to_string();
    }
    let (stem, ext) = split_name(name);
    (1u32..)
        .map(|n| format!("{}{ext}", numbered(stem, n)))
        .find(|candidate| group_free(candidate))
        .expect("the range is unbounded")
}

// ── Sidecars ──────────────────────────────────────────────────────────────────────────────

/// Extensions we treat as belonging to the image beside them. `xmp`/`pp3`/`dop`/`on1`/`arp` are
/// RAW-editor sidecars; `txt`/`json`/`yaml`/`yml` are the ML-annotation conventions (YOLO writes
/// `IMG_1234.txt`, COCO-style tooling `IMG_1234.json`); `aae` is Apple's edit record; `thm` is a
/// camera thumbnail.
///
/// This list is the reason quick sort moves sidecars at all: filing an image out of a training
/// set and orphaning its label file corrupts the set *silently*, which is the worst failure
/// mode a sort tool can have.
pub(crate) const SIDECAR_EXTS: &[&str] = &[
    "xmp", "txt", "json", "yaml", "yml", "aae", "thm", "pp3", "dop", "on1", "arp",
];

/// What goes with a song: its lyrics, its karaoke graphics, and the tracks of a CD that's one file. Not when another song
/// has the same name, since it's just as much that one's. An album's other files stay.
const SONG_EXTS: &[&str] = &["lrc", "cue", "cdg", "mcg"];

/// Which prefix of the companion's name the image owns. Both conventions exist in the wild,
/// and they must be *renamed differently* when the image collides in the destination — which
/// is why the form is carried rather than re-derived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidecarForm {
    /// The image's **stem** leads: `IMG_1234.xmp` beside `IMG_1234.cr2` (Adobe's RAW
    /// convention, YOLO's labels), `IMG_1234.MOV` beside `IMG_1234.HEIC` (a Live Photo), and
    /// `movie.en.forced.srt` beside `movie.mkv`.
    Stem,
    /// The image's **whole name** leads: `IMG_1234.jpg.xmp` beside `IMG_1234.jpg`.
    FullName,
}

/// A file that travels with the image.
///
/// Discovered from the directory's own listing rather than generated as a fixed candidate set.
/// That change (2026-08-03) is what makes three things possible at once, none of which the
/// generate-and-probe model could express:
///
/// - **case-insensitive matching** — the module claimed it and did not do it, because the
///   generated candidates were always lowercase, so `IMG_1.XMP` was missed on a
///   case-sensitive volume;
/// - **Live Photo motion** — `IMG_1234.HEIC` + `IMG_1234.MOV`, where sorting the still alone
///   orphans the motion component and silently breaks the Live Photo;
/// - **qualified subtitle names** — `movie.en.forced.srt`, whose language/flag tokens are
///   unbounded and so cannot be enumerated ahead of time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidecarCandidate {
    pub name: String,
    pub form: SidecarForm,
    /// How many leading bytes of `name` the image owns — its full name or its stem, per
    /// `form`. Stored rather than re-derived so [`renamed_for`](Self::renamed_for) can swap
    /// the prefix exactly, whatever the companion's own dots and case look like.
    owned_prefix_len: usize,
}

impl SidecarCandidate {
    /// This companion's name once the image has been renamed to `new_image_name` — so it stays
    /// attached even when a destination collision forced `IMG_1234.jpg` to land as
    /// `IMG_1234-1.jpg`. Getting this wrong silently detaches every label in a colliding batch.
    ///
    /// Swaps the leading prefix and keeps the entire tail, so a qualified name survives whole:
    /// `movie.en.forced.srt` → `movie-1.en.forced.srt`, never `movie-1.srt`.
    pub fn renamed_for(&self, new_image_name: &str) -> String {
        let (new_stem, _) = split_name(new_image_name);
        // The prefix length is taken from the *stored* form, so the swap is exact even when
        // the companion's case differs from the image's (`img_1.jpg` + `IMG_1.MOV`).
        let tail = &self.name[self.owned_prefix_len..];
        match self.form {
            SidecarForm::Stem => format!("{new_stem}{tail}"),
            SidecarForm::FullName => format!("{new_image_name}{tail}"),
        }
    }
}

/// Extensions that make a same-stem video the still's **motion component** rather than a
/// separate clip. Mirrors [`crate::video::is_companion_candidate`] — the app's existing rule,
/// reused so the scan's companion dedup and the sort cannot disagree about what a Live Photo
/// is. An `IMG_1234.mp4` beside `IMG_1234.jpg` is deliberately *not* one.
const MOTION_EXTS: &[&str] = &["mov", "qt"];

/// Every sibling that belongs to `image_name`, given the directory's listing.
///
/// Pure — the caller supplies the names (the same rules-over-names discipline as
/// [`crate::sidecar`], which this delegates to for subtitles). Matching is case-insensitive
/// **by rule**, not by whatever the host filesystem happens to do, so a corpus behaves the
/// same on APFS and on a case-sensitive volume.
pub fn companions_in(image_name: &str, siblings: &[String]) -> Vec<SidecarCandidate> {
    companions_at(None, image_name, siblings)
}

/// Texts that are about a picture, film or song with their name.
pub(crate) const TEXTS: &[&str] = &["txt", "json", "yaml", "yml"];

/// The same for a file in `folder`. What it is can have come out by a look into it, and then that's known by its place.
pub fn companions_at(
    folder: Option<&Path>,
    image_name: &str,
    siblings: &[String],
) -> Vec<SidecarCandidate> {
    let at = &folder.map_or(PathBuf::from(image_name), |f| f.join(image_name));
    let (stem, _) = split_name(image_name);
    let lower_name = image_name.to_ascii_lowercase();
    let lower_stem = stem.to_ascii_lowercase();
    // Only a still can own a `.mov`: `movie.mkv` + `movie.mov` are two films, and `trip.zip` has
    // nothing to do with `trip.mov`.
    let is_photo = crate::video::is_photo(at);
    let is_song = is_song_at(at);
    // `report.docx` and `report.txt` are two documents, and moving one of them must never move the other.
    let shares_its_stem = shares_its_stem(at);
    if !shares_its_stem && !is_drawn_at(at) {
        return Vec::new();
    }
    // Other files with this stem, such as the RAW beside a JPEG, may have the better claim to a
    // companion named after the stem alone.
    let rivals: Vec<&str> = siblings
        .iter()
        .filter(|sib| !sib.eq_ignore_ascii_case(image_name))
        .filter(|sib| split_name(sib).0.eq_ignore_ascii_case(stem))
        .map(String::as_str)
        .collect();
    let better_owner = |ext: &str| {
        let mine = claim(image_name, ext);
        rivals.iter().any(|rival| claim(rival, ext) > mine)
    };
    let shared = is_song && rivals.iter().any(|rival| is_song_name(rival));
    let is_wavpack = lower_name.ends_with(".wv");

    // On a disk where `A` and `a` are two files, a companion belongs to the picture spelled the
    // way it is, if there is one.
    let twins: Vec<&str> = siblings
        .iter()
        .filter(|sib| sib.eq_ignore_ascii_case(image_name) && *sib != image_name)
        .map(String::as_str)
        .collect();
    let owns = |picture: &str, sib: &str| {
        sib.strip_prefix(picture)
            .is_some_and(|t| t.starts_with('.'))
    };
    let twins_file = |sib: &str| {
        // `A.jpg.xmp` names the whole file, so `A.JPG` has no claim to it.
        let whole = |twin: &&str| owns(twin, sib) && !owns(image_name, sib);
        let by_stem = |twin: &&str| !sib.starts_with(stem) && sib.starts_with(split_name(twin).0);
        twins.iter().any(|twin| whole(twin) || by_stem(twin))
    };

    let mut out: Vec<SidecarCandidate> = Vec::new();
    for sib in siblings {
        if sib.eq_ignore_ascii_case(image_name) {
            continue; // a file is never its own companion
        }
        if twins_file(sib) {
            continue;
        }
        let lower = sib.to_ascii_lowercase();

        // `IMG_1234.jpg.xmp` — the whole image name leads, then a known sidecar extension.
        if let Some(tail) = lower
            .strip_prefix(&lower_name)
            .and_then(|t| t.strip_prefix('.'))
        {
            if SIDECAR_EXTS.contains(&tail) || is_song && SONG_EXTS.contains(&tail) {
                out.push(SidecarCandidate {
                    name: sib.clone(),
                    form: SidecarForm::FullName,
                    owned_prefix_len: image_name.len(),
                });
                continue;
            }
        }

        // Everything else must start at the stem, at a dot boundary — the rule that stops
        // `IMG_12345.txt` from being claimed by `IMG_1234.jpg`.
        let Some(tail) = lower.strip_prefix(&lower_stem) else {
            continue;
        };
        if !tail.starts_with('.') || !shares_its_stem {
            continue;
        }
        let ext = tail.rsplit('.').next().unwrap_or("");
        // `module.mts` can be TypeScript, and `module.json` a file of its own.
        let own = TEXTS.contains(&ext) && crate::text_file::proven::is_unsure(at);
        let is_sidecar = SIDECAR_EXTS.contains(&ext) && tail.matches('.').count() == 1 && !own;
        let is_motion = is_photo && MOTION_EXTS.contains(&ext) && tail.matches('.').count() == 1;
        // The other half of a WavPack hybrid file is nothing without this one.
        let is_songs = tail.matches('.').count() == 1
            && (is_song && !shared && SONG_EXTS.contains(&ext) || is_wavpack && ext == "wvc");
        // Subtitles last, and delegated: `sidecar::parse_sidecar` already owns the
        // exact-or-dot-separated stem rule and the language/flag token grammar, so
        // `movie.en.forced.srt` matches without this module learning what "forced" means.
        let is_subtitle = crate::sidecar::parse_sidecar(image_name, sib).is_some();
        if (is_sidecar || is_motion) && better_owner(ext) {
            continue; // it goes when its own picture goes
        }
        if is_sidecar || is_motion || is_songs || is_subtitle {
            out.push(SidecarCandidate {
                name: sib.clone(),
                form: SidecarForm::Stem,
                owned_prefix_len: stem.len(),
            });
        }
    }
    // Stable order regardless of what `read_dir` returned, so an outcome (and its undo entry)
    // is reproducible.
    out.sort_by(|a, b| a.name.cmp(&b.name));
    // Two labels that differ only in case would land under one name. The one spelled like the
    // picture goes, and the other stays.
    out.sort_by_key(|c| !c.name.starts_with(stem));
    let mut taken = std::collections::HashSet::new();
    out.retain(|c| taken.insert(c.renamed_for(image_name)));
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// How strong a picture's claim is to a companion named after their shared stem. A RAW editor's
/// settings belong to the RAW, not to the JPEG shot with it. A Live Photo's movie and Apple's
/// edits belong to the HEIC, not to a JPEG exported beside it. Labels (`.txt`, `.json`) have no
/// owner to prefer, so whichever picture is sorted takes them.
fn claim(picture: &str, companion_ext: &str) -> u8 {
    let (_, ext) = split_name(picture);
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    match companion_ext {
        "xmp" | "pp3" | "dop" | "on1" | "arp" | "thm" => {
            u8::from(blaze_decode::is_raw_extension(&ext))
        }
        "mov" | "qt" | "aae" => match ext.as_str() {
            "heic" | "heif" => 2,
            "jpg" | "jpeg" => 1,
            _ => 0,
        },
        _ => 0,
    }
}

/// What has only a name's beginning in common with this file can belong to it: a photo's settings, a film's subtitles, a song's words. Browse asks the same,
/// so that it hides only what goes along. A photo is one that could have a Live Photo's film ([`crate::video::is_photo`]).
pub(crate) fn shares_its_stem(at: &Path) -> bool {
    use crate::video::{classify_library_file, LibraryItemKind};
    let film = matches!(classify_library_file(at), Some(LibraryItemKind::Video(_)));
    film || is_song_at(at) || crate::video::is_photo(at)
}

/// A PDF, a drawing, a 3D model or a piece of scene art. Blaze shows it like a picture, and it's a document all the same: only a file that has the whole
/// name in its own, such as `plan.pdf.xmp`, belongs to it.
fn is_drawn_at(at: &Path) -> bool {
    use crate::video::{classify_library_file, LibraryItemKind};
    let kind = classify_library_file(at);
    matches!(kind, Some(LibraryItemKind::Image)) && !crate::video::is_photo(at)
}

fn is_song_at(at: &Path) -> bool {
    is_song_name(&at.file_name().unwrap_or_default().to_string_lossy())
}

pub(crate) fn is_song_name(name: &str) -> bool {
    let (_, ext) = split_name(name);
    let known = crate::audio::AudioContainer::from_extension(ext.trim_start_matches('.'));
    known.is_some() && !crate::karaoke::is_graphics(name)
}

// ── The I/O ───────────────────────────────────────────────────────────────────────────────

/// What a completed sort actually did — enough for the undo entry to put every piece back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SortOutcome {
    /// Where the image landed (its name may differ from the source's if the destination
    /// collided).
    pub dest: PathBuf,
    /// `(from, to)` for every sidecar that actually moved.
    pub sidecars: Vec<(PathBuf, PathBuf)>,
    /// Sidecars that matched but could not be moved. Reported, never fatal: the image is the
    /// operation, and failing the whole sort because a `.xmp` was locked would be worse.
    pub sidecar_failures: usize,
    /// What really happened. A Move whose original couldn't be removed (a locked card) ends as a
    /// `Copy`.
    pub mode: SortMode,
    /// Every file that arrived, so Undo can tell whether it is still the one we put there.
    pub files: Vec<SortedFile>,
    /// It had gone along with its photo already ([`WentAlong`]), and that one's Undo brings it back.
    pub along: bool,
}

/// Files that went with a photo of the same command, such as a Live Photo's movie. When somebody has selected both, the movie's own
/// turn comes after that: it's no longer there, or it would be copied twice.
#[derive(Default)]
struct WentAlong {
    /// Blaze is quitting, so a long copy ends.
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    batch: BatchId,
    files: std::collections::HashSet<PathBuf>,
    /// The same by how their names begin.
    alike: std::collections::HashMap<String, Vec<PathBuf>>,
}

impl WentAlong {
    /// Two photos can have one caption. It goes with the first of them, as it does when they're moved. Copied with each, the second photo would get
    /// another name only so that its caption finds a place.
    fn leave_out(&self, job: &mut SortJob) {
        let name = job.src.file_name().and_then(|n| n.to_str());
        let went = name.and_then(|n| self.alike.get(&begins(n)));
        if let Some(went) = went.filter(|_| job.mode == SortMode::Copy) {
            job.along = std::mem::take(&mut job.along).but(went);
        }
    }

    fn run(&mut self, work: SortWork) -> SortDone {
        let batch = match &work {
            SortWork::File(job) => job.batch,
            _ => None,
        };
        if batch != self.batch {
            (self.batch, self.files) = (batch, Default::default());
            self.alike.clear();
        }
        match work {
            SortWork::File(job) if batch.is_some() && self.files.contains(&job.src) => {
                let outcome = SortOutcome {
                    mode: job.mode,
                    along: true,
                    ..Default::default()
                };
                SortDone::Filed(job, Ok(outcome))
            }
            mut work => {
                if let SortWork::File(job) = &mut work {
                    self.leave_out(job);
                }
                let done = work.run(&self.stop);
                if let SortDone::Filed(_, Ok(outcome)) = &done {
                    let went = outcome.sidecars.iter().map(|(from, _)| from);
                    for file in went.filter(|_| batch.is_some()) {
                        let name = file.file_name().and_then(|n| n.to_str());
                        if let Some(name) = name {
                            let alike = self.alike.entry(begins(name)).or_default();
                            alike.push(file.clone());
                        }
                        self.files.insert(file.clone());
                    }
                }
                done
            }
        }
    }
}

/// Whether a file can go along with a photo: those come after the photos when they're filed, and before them on the way to the Trash.
pub(crate) fn may_go_along(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str());
    // A song's karaoke graphics as well.
    let all = || MOTION_EXTS.iter().chain(&["cdg", "mcg"]);
    ending.is_some_and(|e| all().any(|m| e.eq_ignore_ascii_case(m)))
}

/// Whose turn it is when several are filed. First what others can belong to, such as a photo, then films, which can go along with a photo and have data of
/// their own, and the rest after those. So nobody's companion is filed before them and found beside them once more.
pub(crate) fn turn(path: &Path) -> u8 {
    u8::from(may_belong(path)) + u8::from(may_belong(path) && !may_go_along(path))
}

/// The same where all files are listed and somebody has chosen the companions themselves.
pub(crate) fn may_belong(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str());
    let all = || {
        SIDECAR_EXTS
            .iter()
            .chain(SONG_EXTS)
            .chain(&["srt", "ass", "ssa", "vtt", "sub", "idx"])
    };
    may_go_along(path) || ending.is_some_and(|e| all().any(|m| e.eq_ignore_ascii_case(m)))
}

/// One file a sort filed: the original as it was before, and what arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortedFile {
    from: PathBuf,
    to: PathBuf,
    from_stamp: Option<FileStamp>,
    to_stamp: Option<FileStamp>,
}

impl SortedFile {
    /// `before` is the original's stamp from before the transfer. A big file takes a while, and
    /// one saved over it meanwhile is not what was copied.
    /// `there`: what's at `to`, if that's surely what was put there. Otherwise Undo leaves it alone.
    fn new(from: &Path, before: Option<FileStamp>, to: &Path, there: Option<FileStamp>) -> Self {
        Self {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            from_stamp: before,
            to_stamp: there,
        }
    }

    /// The folder of one of them has another name.
    pub(crate) fn follow(&mut self, m: &crate::folder_work::Moved) {
        m.follow(&mut self.from);
        m.follow(&mut self.to);
    }

    fn arrival_changed(&self) -> bool {
        !FileStamp::is_still(&self.to, self.to_stamp)
    }

    /// See [`UndoAction::restamp`].
    pub(crate) fn restamp(&mut self, path: &Path, was: Option<FileStamp>, now: Option<FileStamp>) {
        for (at, stamp) in [
            (&self.from, &mut self.from_stamp),
            (&self.to, &mut self.to_stamp),
        ] {
            if at == path && *stamp == was {
                *stamp = now;
            }
        }
    }

    /// The original is back in its place. A memory card keeps times to two seconds, so one that
    /// comes back from there looks like another file until it has its own time again.
    fn restore_time(&self) {
        if let Some(before) = self.from_stamp {
            if FileStamp::changed(&self.from, Some(before)) {
                before.give_time_to(&self.from);
            }
        }
    }
}

/// Undo leaves a stranger in the Trash that only has the name of what somebody threw away.
pub(crate) const NOT_IN_TRASH: &str = "It isn't in the Trash anymore.";
const COPY_GONE: &str = "Another program took the copy away or changed it, so the original stays.";

/// Why a sort failed, in words for the person, at the start of the error. The rest is for the log.
const REASONS: [&str; 23] = [
    COPY_GONE,
    NOT_IN_TRASH,
    crate::folder_work::TOO_MUCH,
    crate::folder_work::UNREADABLE,
    DRIVE_GONE,
    SOURCE_GONE,
    TAKEN,
    crate::folder_work::NOT_EMPTY,
    crate::folder_work::ANOTHER,
    crate::folder_work::EDITED,
    crate::folder_work::LIBRARY,
    crate::folder_work::AWAY,
    crate::folder_work::STAYS,
    crate::folder_work::INTO_ITSELF,
    THERE_ALREADY,
    DISK_FULL,
    CHANGED,
    GONE,
    NO_FOLDER,
    NO_TRASH,
    LOCKED,
    READ_ONLY,
    IN_PHOTO_LIBRARY,
];
pub(crate) const TAKEN: &str = "That name is taken.";
/// Somebody has checked "Locked" in Finder's Get Info. The system changes nothing about such a file, and deletes it for nobody, so there's no point in asking.
pub(crate) const LOCKED: &str = "A file that's locked in Finder can't be changed.";
/// Somebody may only look at what's in there, or the whole drive is like that, as a memory card with its switch on.
pub(crate) const READ_ONLY: &str = "Nothing in that folder can be changed.";
pub(crate) const THERE_ALREADY: &str = "It's in that folder already.";
const DISK_FULL: &str = "The disk is full.";
pub(crate) const CHANGED: &str = "Another program has changed it.";
pub(crate) const GONE: &str = "It's no longer there.";
pub(crate) const NO_FOLDER: &str = "That folder can't be opened.";
/// In the middle of it, as when somebody pulls a stick out or a server goes.
pub(crate) const DRIVE_GONE: &str = "The drive or folder isn't there anymore.";
/// The one that something was to come from. After "couldn't be copied to here" the other sentence read as if that had gone (Fabio, 2026-12-30).
pub(crate) const SOURCE_GONE: &str = "The source drive or folder isn't there anymore.";

/// Which of these a command needs has gone: where its file is, which is the first one, or where it goes.
fn which_is_gone(folders: &[PathBuf], is_gone: impl Fn(&PathBuf) -> bool) -> Option<&'static str> {
    match folders {
        [from, to] if is_gone(from) && !is_gone(to) => Some(SOURCE_GONE),
        _ => folders.iter().any(is_gone).then_some(DRIVE_GONE),
    }
}

/// Something failed with `why`. Whether that's only because a folder has gone, and which ones, or the file by itself. **Asks the drive.**
///
/// The first one to fail may have lost its drive in the middle of being looked at, and then it looks changed or deleted. Said of a single file, that would blame
/// another program (Armin, 2026-12-30).
fn gone_meanwhile(
    why: &str,
    folders: &[PathBuf],
    source: Option<&Path>,
) -> Option<(&'static str, Vec<PathBuf>)> {
    let unsure = matches!(reason(why), None | Some(NO_FOLDER | CHANGED | GONE));
    if !unsure || crate::batch::is_stop(why) {
        return None;
    }
    let lost: Vec<_> = folders.iter().filter(|f| !f.is_dir()).cloned().collect();
    let now = which_is_gone(folders, |f| lost.contains(f));
    // The file alone, or its drive, where that leaves an empty folder.
    let alone = || source.is_some_and(|s| !s.exists()).then_some(GONE);
    // Somebody has locked it, and the system says no more than "Operation not permitted".
    let locked = || {
        let no = reason(why).is_none() && why.contains("(os error 1)");
        (no && source.is_some_and(crate::delete::is_locked)).then_some(LOCKED)
    };
    let read_only = || {
        let no = why.contains("(os error 13)") || why.contains("(os error 30)");
        let folder = source.and_then(Path::parent);
        let no = no && reason(why).is_none();
        (no && folder.is_some_and(crate::delete::is_read_only)).then_some(READ_ONLY)
    };
    let known = now.or_else(alone).or_else(locked).or_else(read_only);
    known.map(|now| (now, lost))
}

/// The part of a sort's error that the person can use, if there is one.
pub(crate) fn reason(error: &str) -> Option<&'static str> {
    REASONS.into_iter().find(|r| error.starts_with(r))
}

pub(crate) fn io_text(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => format!("{DISK_FULL} {e}"),
        _ => e.to_string(),
    }
}

/// File `src` into `dest_dir` per `mode`, taking its sidecars along.
///
/// Creates `dest_dir` if it is missing — the folder was configured deliberately, so recreating
/// it keeps the flow uninterrupted (owner decision, 2026-08-02); a failure to create is
/// reported rather than swallowed.
///
/// `seen` is the photo as it was on screen. A Move never takes away another file that has its
/// name by now. Copying whatever is there loses nothing.
///
/// `name`: what it's called there. That's Rename, with the folder it's in (task #360). What belongs to the photo gets the new
/// name, too, and if any of those names is taken, nothing happens at all.
///
/// `along`: what goes with it. For somebody who sees every file there is, only what they have chosen as well does, so that the two
/// have one name there: a photo beside a stranger's `.xmp` of the same name would get the stranger's edits.
///
/// **Runs on a worker, never the event loop** (see the module doc).
pub(crate) fn file_photo(
    src: &Path,
    dest_dir: &Path,
    mode: SortMode,
    seen: Option<FileStamp>,
    name: Option<&str>,
    along: &Along,
) -> Result<SortOutcome, String> {
    if mode == SortMode::Move {
        not_in_a_photo_library(src)?;
    }
    not_in_a_photo_library(&dest_dir.join("a"))?; // the folder itself can be a link into one
    let src_name = utf8_name(src)?;
    let src_dir = src
        .parent()
        .ok_or_else(|| format!("{} has no parent folder", src.display()))?;

    // The photo was a file when its key was pressed. Another program can have been quicker.
    if !std::fs::metadata(src).is_ok_and(|m| m.is_file()) {
        let why = if src.exists() { CHANGED } else { GONE };
        return Err(format!("{why} {}", src.display()));
    }
    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("{NO_FOLDER} {}: {e}", dest_dir.display()))?;

    // Which companions actually sit beside the image. One `read_dir` rather than a fixed set
    // of `try_exists` probes: matching case-insensitively, spotting a Live Photo's `.MOV`, and
    // recognizing `movie.en.forced.srt` all need to *see* the names, not guess them. The cost
    // scales with the folder, but this runs on the worker — it never touches the keypress.
    let siblings: Vec<String> = std::fs::read_dir(src_dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                // A folder called `IMG_1.txt` is not a label file, and nor is a link to one.
                .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    let mut present = companions_at(Some(src_dir), src_name, &siblings);
    present.retain(|one| along.takes(&src_dir.join(&one.name)));

    // By another way, such as /tmp for /private/tmp. The file itself would be in its own way, and get a number.
    if mode == SortMode::Move && name.is_none() && same_folder(src_dir, dest_dir) {
        return Err(format!("{THERE_ALREADY} {}", src.display()));
    }
    let taken = |name: &str| dest_dir.join(name).try_exists().unwrap_or(false);
    let dest_name = match name {
        // Beside the first one it's a copy of that, and is called so. Elsewhere it's another file of that name.
        None if src_dir == dest_dir => {
            unique_name_for_group(src_name, &present, taken, crate::rename::twin_name)
        }
        None => unique_name_for_group(src_name, &present, taken, |stem, n| format!("{stem}-{n}")),
        Some(name) => {
            // Its own name in other letters is on the disk already, on most of them.
            let taken = |old: &str, new: &str| {
                taken(new) && !respelled(&src_dir.join(old), &dest_dir.join(new))
            };
            let theirs = present
                .iter()
                .find(|s| taken(&s.name, &s.renamed_for(name)));
            if taken(src_name, name) || theirs.is_some() {
                return Err(format!("{TAKEN} {}", dest_dir.join(name).display()));
            }
            name.to_string()
        }
    };
    let dest = dest_dir.join(&dest_name);

    // Checked now, because all of the above can take a while on a slow drive or in a big folder.
    let before = FileStamp::of(src);
    if mode == SortMode::Move && !FileStamp::is_still(src, seen) {
        return Err(format!("{CHANGED} {}", src.display()));
    }
    // An original that couldn't be removed is still in its folder, so its companions stay too.
    let (mode, there) = transfer(src, &dest, mode)?;

    // Sidecars are best-effort from here: the image has already moved, and a stalled `.xmp`
    // must not turn a completed sort into a failure. Their destinations are already known
    // free — `unique_name_for_group` above cleared the whole set together.
    let mut outcome = SortOutcome {
        mode,
        ..Default::default()
    };
    outcome
        .files
        .push(SortedFile::new(src, before, &dest, there));
    outcome.dest = dest;
    for candidate in present {
        let from = src_dir.join(&candidate.name);
        let to = dest_dir.join(candidate.renamed_for(&dest_name));
        let before = FileStamp::of(&from);
        match transfer(&from, &to, mode) {
            Ok((done, there)) => {
                if done != mode {
                    outcome.sidecar_failures += 1; // copied, but still in the old folder too
                }
                outcome
                    .files
                    .push(SortedFile::new(&from, before, &to, there));
                outcome.sidecars.push((from, to));
            }
            Err(e) => {
                eprintln!(
                    "quick sort: sidecar {} not moved: {e}",
                    crate::console::file(&from)
                );
                outcome.sidecar_failures += 1;
            }
        }
    }
    Ok(outcome)
}

/// [`file_photo`] for a photo that hasn't changed.
#[cfg(test)]
pub(crate) fn perform(src: &Path, dest_dir: &Path, mode: SortMode) -> Result<SortOutcome, String> {
    let along = Along::default();
    file_photo(src, dest_dir, mode, FileStamp::of(src), None, &along)
}

/// Whether both lead to one folder. **Asks the drive.**
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Move or copy one file, per `mode`. Returns what really happened: a Move whose original
/// couldn't be removed is a `Copy`. And what's at `to` now, if that's surely what was put there.
fn transfer(
    from: &Path,
    to: &Path,
    mode: SortMode,
) -> Result<(SortMode, Option<FileStamp>), String> {
    match mode {
        SortMode::Move => move_file_there(from, to),
        SortMode::Copy => copy_whole(from, to).map(|there| (SortMode::Copy, there)),
    }
}

/// Copy `from` to `to`, which must be free, so that `to` only ever appears complete. The copy is
/// written under a temporary name, flushed and measured before it gets its real one, so a full
/// disk, a dropped share or a quit can't leave part of a photo behind.
///
/// Returns what's at `to` afterwards, if that's the very file that was written here, or one with the same bytes. Another program can put something else there at any
/// moment, just as large and as old, and nobody may take that for the copy (Flint, 2026-12-30). `None`: it isn't, or nobody can say.
fn copy_whole(from: &Path, to: &Path) -> Result<Option<FileStamp>, String> {
    let temp = temp_path(to, "sort");
    let copy = || -> Result<Option<FileStamp>, String> {
        let original = std::fs::metadata(from).map_err(|e| e.to_string())?;
        crate::copying::copy(from, &temp).map_err(io_text)?;
        // A read-only original makes a read-only copy, which can only be opened for reading.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(&temp)
            .or_else(|_| std::fs::File::open(&temp))
            .map_err(|e| e.to_string())?;
        // Linux doesn't carry the date over. A failure only costs the date.
        if let Ok(modified) = original.modified() {
            let _ = file.set_modified(modified);
        }
        match file.sync_all() {
            Err(e) if !flush_unsupported(&e) => return Err(io_text(e)),
            _ => {}
        }
        let written = file.metadata().map_err(|e| e.to_string())?.len();
        drop(file);
        if written != original.len() {
            return Err(format!(
                "only {written} of {} bytes arrived",
                original.len()
            ));
        }
        crate::copying::made_when(&original, &temp);
        // Locked in Finder, it couldn't even get its name.
        let locked = crate::copying::unlock(&temp);
        // It stays open until it has its name and somebody has looked, so that no other one can have its number.
        let ours = std::fs::File::open(&temp).ok();
        let ours = ours.and_then(|file| Some((FileStamp::of_open(&file)?, file)));
        commit_no_clobber(&temp, to).map_err(|e| format!("{e:?}"))?;
        crate::copying::lock_again(to, locked);
        #[cfg(test)]
        if let Some(somebody_does) = NAMED.take() {
            somebody_does();
        }
        let arrived = what_arrived(ours, from, to);
        // Esc, while the two were compared. Nobody has done anything to the copy, and it stays, as nobody knows either that it's ours.
        if arrived.is_none() && crate::copying::is_stopped() {
            return Err(crate::copying::STOPPED.into());
        }
        Ok(arrived)
    };
    copy().inspect_err(|_| crate::copying::take_away(&temp))
}

#[cfg(test)]
thread_local! {
    /// What another program does in the moment that a copy has got its name.
    pub(crate) static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static NAMED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

fn what_arrived(
    ours: Option<(FileStamp, std::fs::File)>,
    from: &Path,
    to: &Path,
) -> Option<FileStamp> {
    let there = FileStamp::of(to).filter(|t| !t.is_folder())?;
    if ours.is_some_and(|(before, file)| before.is_that(&file, there)) {
        return Some(there);
    }
    // Some shares give a file another number with each name, or have none. Then the bytes have to say it.
    let same = same_bytes(from, to).unwrap_or(false);
    (same && FileStamp::is_still(to, Some(there))).then_some(there)
}

/// Whether both files hold the same, to the last byte. Esc ends it, and then nobody knows.
pub(crate) fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    #[cfg(test)]
    COMPARED.set(COMPARED.get() + 1);
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut one, mut two) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    loop {
        if crate::copying::is_stopped() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = a.read(&mut one)?;
        if n == 0 {
            return Ok(b.read(&mut two)? == 0);
        }
        if b.read_exact(&mut two[..n]).is_err() || one[..n] != two[..n] {
            return Ok(false);
        }
    }
}

/// Some network drives refuse a flush, and so does a read-only file on Windows. The size check
/// still covers the copy.
pub(crate) fn flush_unsupported(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidInput, PermissionDenied, Unsupported};
    matches!(e.kind(), InvalidInput | PermissionDenied | Unsupported)
}

/// Move a file, falling back to copy-then-remove when the rename cannot cross the boundary
/// between `from` and `to` (`EXDEV` — a different volume, or an SMB/NFS mount). Returns
/// `SortMode::Copy` if the file was copied but the original couldn't be removed, or was edited
/// while it was being copied. Never replaces a file at `to`.
pub fn move_file(from: &Path, to: &Path) -> Result<SortMode, String> {
    move_file_there(from, to).map(|(mode, _)| mode)
}

/// And what's at `to` afterwards, if that's surely what was moved.
fn move_file_there(from: &Path, to: &Path) -> Result<(SortMode, Option<FileStamp>), String> {
    // Only other letters, such as IMG for img. There's no file in the way but itself.
    if respelled(from, to) {
        let before = FileStamp::of(from);
        std::fs::rename(from, to).map_err(|e| e.to_string())?;
        return Ok((SortMode::Move, renamed_to(before, to)));
    }
    // Wrapped in a closure rather than passed as `std::fs::rename`: the generic fn item binds
    // its lifetimes early, so it doesn't satisfy the `for<'a>` bound `move_file_with` needs.
    move_file_with(
        from,
        to,
        crate::rename::rename_no_replace,
        copy_whole,
        remove_even_read_only,
    )
}

/// Remove a file that has arrived elsewhere, or a copy that an Undo takes back, also when it's read-only, as Explorer does:
/// Windows deletes no read-only file. The mark is put back if it still can't be removed.
fn remove_even_read_only(path: &Path) -> std::io::Result<()> {
    let refused = match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => e,
        done => return done,
    };
    let about = std::fs::symlink_metadata(path)?;
    // Elsewhere it's the folder that says no, and then the file's own rights are none of our business.
    if cfg!(not(windows)) || !about.is_file() || !about.permissions().readonly() {
        return Err(refused);
    }
    let set = |read_only: bool| {
        let mut rights = about.permissions();
        rights.set_readonly(read_only);
        std::fs::set_permissions(path, rights)
    };
    set(false)?;
    std::fs::remove_file(path).inspect_err(|_| {
        let _ = set(true);
    })
}

/// What's at `to` after a file got that name, if it's that file. It keeps its number, but on a memory card in Windows, or on some shares, it may not. Then size and time
/// have to do: nothing was deleted here, and an Undo only gives it its old name back.
fn renamed_to(before: Option<FileStamp>, to: &Path) -> Option<FileStamp> {
    let (before, there) = (before?, FileStamp::of(to)?);
    (before.is_the_one(there) || before.looks_like(there)).then_some(there)
}

/// [`move_file`] with its steps injected, so a test can force the cross-volume path without
/// needing two real filesystems. `copy` says what has arrived, as [`copy_whole`] does.
fn move_file_with(
    from: &Path,
    to: &Path,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
    copy: impl Fn(&Path, &Path) -> Result<Option<FileStamp>, String>,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<(SortMode, Option<FileStamp>), String> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(format!("{} already exists", to.display()));
    }
    let before = FileStamp::of(from);
    match rename(from, to) {
        Ok(()) => {
            // Into another folder on this drive: the rights its new folder passes on, as Explorer gives them (task #429).
            if let Some(folder) = from.parent() {
                crate::rights::after_a_move(folder, to);
            }
            return Ok((SortMode::Move, renamed_to(before, to)));
        }
        // It couldn't go away afterwards, and there would be two. On one drive the system says no as well.
        Err(e)
            if e.kind() == std::io::ErrorKind::CrossesDevices && crate::delete::is_locked(from) =>
        {
            return Err(format!("{LOCKED} {e}"));
        }
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {}
        Err(e) => return Err(e.to_string()),
    }
    // The only other one has to be there, and all of it, before this one goes for good. A program that keeps two folders alike can have taken it away already, or have put
    // another one there.
    let Some(arrived) = copy(from, to)? else {
        return Err(COPY_GONE.into());
    };
    if !FileStamp::is_surely(from, before) {
        eprintln!(
            "copied, but the original changed meanwhile: {}",
            crate::console::file(&from)
        );
        return Ok((SortMode::Copy, Some(arrived)));
    }
    if !FileStamp::is_still(to, Some(arrived)) {
        return Err(COPY_GONE.into());
    }
    if let Err(e) = remove(from) {
        eprintln!(
            "copied, but the original couldn't be removed: {}: {e}",
            crate::console::file(&from)
        );
        return Ok((SortMode::Copy, Some(arrived)));
    }
    Ok((SortMode::Move, Some(arrived)))
}

// ── The worker ────────────────────────────────────────────────────────────────────────────

/// What goes along with a file that a command is about, of all that belongs to it. **Nothing does that has a row of its own** (the owner, 2026-12-31): somebody
/// who sees two files and chooses one of them means that one. What they don't see goes along, or a photo would lose its edits or its film without anybody noticing.
/// It's decided when the command is given, and stays, whatever the list shows by the time the work begins.
#[derive(Clone, Debug, Default)]
pub(crate) struct Along {
    /// For files from another program, which shows them all: only what's among these.
    only: Option<Files>,
    /// These have rows of their own, and nobody has chosen them.
    apart: Files,
}

/// By what [`same`] makes of each path.
type Files = std::sync::Arc<std::collections::HashMap<String, PathBuf>>;

fn files(all: impl IntoIterator<Item = PathBuf>) -> Files {
    std::sync::Arc::new(all.into_iter().map(|f| (same(&f), f)).collect())
}

impl Along {
    /// Exactly these files, and nothing else that belongs to one of them.
    pub(crate) fn only<'a>(these: impl IntoIterator<Item = &'a PathBuf>) -> Along {
        Along {
            only: Some(files(these.into_iter().cloned())),
            ..Default::default()
        }
    }

    /// Everything that belongs to `chosen` but what's in `rows`, which somebody sees as well.
    pub(crate) fn beside<'a>(chosen: &[PathBuf], rows: impl Iterator<Item = &'a Path>) -> Along {
        use std::collections::HashSet;
        let name = |path: &Path| Some(begins(path.file_name()?.to_str()?));
        let alike: HashSet<String> = chosen.iter().filter_map(|f| name(f)).collect();
        let chosen: HashSet<String> = chosen.iter().map(|f| same(f)).collect();
        // What belongs to a file begins like it. Whether one of these really does, only the worker says, by one rule ([`companions_in`]). There can be a hundred
        // thousand rows, so nothing is set aside for each.
        let mut small = String::new();
        let mut is_alike = |path: &Path| {
            let first = path.file_name().and_then(|n| n.to_str()?.split('.').next());
            small.clear();
            small.extend(
                first
                    .unwrap_or_default()
                    .chars()
                    .map(|c| c.to_ascii_lowercase()),
            );
            alike.contains(&small)
        };
        let apart = rows.filter(|p| is_alike(p) && !chosen.contains(&same(p)));
        Along {
            only: None,
            apart: files(apart.map(PathBuf::from)),
        }
    }

    /// These stay as well.
    pub(crate) fn but(mut self, more: &[PathBuf]) -> Along {
        if !more.is_empty() {
            let all: Vec<PathBuf> = self.apart.values().chain(more).cloned().collect();
            self.apart = files(all);
        }
        self
    }

    pub(crate) fn takes(&self, one: &Path) -> bool {
        let one = same(one);
        let only = self.only.as_ref();
        only.is_none_or(|only| only.contains_key(&one)) && !self.apart.contains_key(&one)
    }

    /// Files and folders have other names now.
    pub(crate) fn follow(&mut self, new: impl Fn(&Path) -> Option<PathBuf>) {
        for all in self.only.iter_mut().chain([&mut self.apart]) {
            let renamed = all.values().map(|f| new(f).unwrap_or_else(|| f.clone()));
            *all = files(renamed.collect::<Vec<_>>());
        }
    }
}

/// Windows and most Macs take other letters for the same file, and somebody can have typed a folder in those. On Windows also `/` for `\`, so it goes by the parts
/// of a path, as comparing two of them does.
fn same(path: &Path) -> String {
    let path: PathBuf = path.components().collect();
    let path = path.to_string_lossy();
    match cfg!(any(windows, target_os = "macos")) {
        true => path.to_lowercase(),
        false => path.into_owned(),
    }
}

/// How a name begins, up to its first dot. What belongs together begins alike, whatever letters it has.
pub(crate) fn begins(name: &str) -> String {
    let first = name.split('.').next().unwrap_or_default();
    first.to_ascii_lowercase()
}

/// One queued sort, as handed to the worker.
#[derive(Clone, Debug)]
pub struct SortJob {
    /// The item's playlist index at press time, so a failure can put it back where it was. `None`: the viewer doesn't have it.
    pub index: Option<usize>,
    pub src: PathBuf,
    pub dest_dir: PathBuf,
    pub mode: SortMode,
    /// Make the folder if it isn't there. A Quick Sort's own is one that somebody has set up. One that files are dropped on in Browse
    /// has been deleted, or its drive is away.
    pub(crate) makes_folder: bool,
    /// A new name for it, in the folder it's in: a Rename.
    pub(crate) name: Option<String>,
    /// The slot's display name, carried so the completion toast can name it without the core
    /// re-reading settings that may have changed since the press.
    pub slot_label: String,
    /// The photo as it was at the press, which the queue notes: its turn can be minutes away,
    /// behind a film.
    pub(crate) seen: Option<FileStamp>,
    /// Somebody was asked about it, or typed a new name for it. Then it's the one from that time.
    pub(crate) asked: Option<Asked>,
    pub(crate) along: Along,
    pub(crate) batch: BatchId,
    /// Where the undo of a single one goes ([`crate::undo::UndoStack::reserve`]).
    pub(crate) undo_place: u64,
}

impl SortJob {
    pub(crate) fn command(&self) -> Command {
        let alone = Command::Alone(self.undo_place);
        self.batch.map_or(alone, Command::Batch)
    }
}

/// One file that was sent somewhere by itself, until it's there. A photo is there at once, but a film on its way to another drive says how far it is, and Esc
/// stops it, as with many.
#[derive(Debug)]
pub(crate) struct Alone {
    pub command: Command,
    pub mode: SortMode,
    pub to: String,
    /// Its turn has come, and it's large.
    pub since: Option<std::time::Instant>,
    /// When a message last said how far it is, and that Esc stops it.
    pub said: Option<std::time::Instant>,
    pub stopping: bool,
}

impl Alone {
    fn new(job: &SortJob) -> Self {
        Self {
            command: job.command(),
            mode: job.mode,
            to: job.slot_label.clone(),
            since: None,
            said: None,
            stopping: false,
        }
    }
}

/// A file on its way to the Trash, or gone for good: one of many ([`crate::batch`]). A single one
/// goes there right away, see `app_core_impl/delete.rs`.
#[derive(Clone, Debug)]
pub(crate) struct TrashJob {
    pub index: Option<usize>,
    pub path: PathBuf,
    pub permanent: bool,
    /// It was playing, so its reader may hold it a moment longer.
    pub held: bool,
    /// The file as it was when the command was given. For good: when the question was asked.
    pub seen: Option<FileStamp>,
    /// Its Live Photo's movie. For good, it's the one from when the question was asked. Otherwise
    /// it's found on the way.
    pub movie: Option<(PathBuf, Option<FileStamp>)>,
    /// Whether its Live Photo's movie goes along.
    pub(crate) along: Along,
    /// What it was when somebody was asked about it.
    pub asked: Option<Asked>,
    pub batch: u64,
}

pub(crate) struct PurgeJob {
    pub what: Discard,
    pub batch: u64,
}

impl PurgeJob {
    /// All its parts, or none of them if one isn't what it was.
    fn run(&self, stop: &std::sync::atomic::AtomicBool) -> (Result<(), Stays>, Vec<Key>) {
        let mut gone = Vec::new();
        for part in &self.what.parts {
            if let Err(stays) = crate::delete::still_in_trash(part, stop) {
                return (Err(stays), gone);
            }
        }
        for part in &self.what.parts {
            if let Err(stays) = crate::delete::delete_from_trash(part, stop) {
                // A photo without its movie: "Nothing was deleted" would be wrong.
                let stays = if gone.is_empty() {
                    stays
                } else {
                    Stays::Partly
                };
                return (Err(stays), gone);
            }
            gone.push(part.handle.key());
        }
        (Ok(()), gone)
    }
}

/// A photo's file gets its rotation, or its old one back.
pub(crate) struct TurnJob {
    pub path: PathBuf,
    pub how: Turn,
    /// The photo on screen, to read it again right away.
    pub on_screen: Option<OnScreen>,
    /// Its place among what can be undone.
    pub undo_place: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Turn {
    By(blaze_render::Rotation),
    /// Undo: this orientation again. The file was `was` before it was saved, and `saved` after that.
    Back {
        to: u8,
        was: Option<FileStamp>,
        saved: Option<FileStamp>,
    },
}

pub(crate) struct OnScreen {
    pub source: std::sync::Arc<dyn blaze_source::ItemSource>,
    pub item: usize,
    pub fit: Option<blaze_decode::FitBox>,
}

pub(crate) type Again = Result<blaze_decode::DecodedImage, blaze_decode::DecodeError>;

impl OnScreen {
    fn read(&self) -> Again {
        crate::engine::decode_first(self.source.as_ref(), self.item, self.fit)
    }
}

pub(crate) struct Turned {
    /// Its orientation from before.
    pub before: u8,
    pub was: Option<FileStamp>,
    pub now: Option<FileStamp>,
}

#[derive(Debug)]
pub(crate) enum NotTurned {
    /// Another program has saved the photo since.
    Changed,
    Failed {
        why: std::io::Error,
        there: bool,
    },
}

impl TurnJob {
    fn run(&self) -> Result<Turned, NotTurned> {
        let path = &self.path;
        let done = match self.how {
            Turn::By(rot) => {
                let was = FileStamp::of(path);
                let done = crate::save_rotation::write_orientation(path, rot);
                done.map(|(before, now)| Turned { before, was, now })
            }
            Turn::Back { saved, .. } if FileStamp::changed(path, saved) => {
                return Err(NotTurned::Changed)
            }
            Turn::Back { to, was, .. } => {
                let done = crate::save_rotation::set_orientation(path, to);
                done.map(|now| Turned {
                    before: to,
                    was,
                    now,
                })
            }
        };
        done.map_err(|why| {
            let there = path.exists();
            NotTurned::Failed { why, there }
        })
    }
}

/// Where a file or folder went that was to go to the Trash.
pub(crate) enum Binned {
    /// It can be brought back.
    Here(RestoreHandle),
    /// It's there, but there's no telling which one it is.
    Somewhere,
    /// Its drive had no Trash after all.
    ForGood,
}

impl Binned {
    pub fn handle(self) -> Option<RestoreHandle> {
        match self {
            Self::Here(handle) => Some(handle),
            Self::Somewhere | Self::ForGood => None,
        }
    }
}

/// What it takes to bring a trashed photo back. Nothing when it's gone for good.
pub(crate) struct Trashed {
    /// It was to go to the Trash, and its drive had none after all.
    pub for_good: bool,
    pub handle: Option<RestoreHandle>,
    pub movie: Option<RestoreHandle>,
    /// It has a movie that couldn't be deleted with it.
    pub movie_stayed: bool,
    /// It and its movie, where they are now in the Trash.
    pub noted: Vec<Noted>,
}

/// All edits share the same FIFO, including Undo. Otherwise undo can race
/// a later move that is choosing a free destination or reading sidecars.
pub(crate) enum SortWork {
    File(SortJob),
    Undo {
        index: Option<usize>,
        from: PathBuf,
        to: PathBuf,
        sidecars: Vec<(PathBuf, PathBuf)>,
        files: Vec<SortedFile>,
        name: String,
        mode: SortMode,
        batch: BatchId,
    },
    Trash(TrashJob),
    /// One of the things that somebody has thrown away goes for good (task #412).
    Purge(Box<PurgeJob>),
    Turn(TurnJob),
    Folder(FolderJob),
    Restore {
        index: Option<usize>,
        path: PathBuf,
        handle: RestoreHandle,
        movie: Option<RestoreHandle>,
        batch: u64,
    },
}

pub(crate) enum SortDone {
    Filed(SortJob, Result<SortOutcome, String>),
    Undone {
        index: Option<usize>,
        from: PathBuf,
        /// Where it had been sorted to.
        to: PathBuf,
        name: String,
        mode: SortMode,
        /// What really happened: a Move that came back as a `Copy` left the sorted file there.
        result: Result<SortMode, UndoError>,
        /// How many files that belong to it stayed there: another program has changed them, or the old place is taken.
        stayed: usize,
        /// And which ones came back, each with where it had been.
        came: Vec<(PathBuf, PathBuf)>,
        /// All of it once more, when it failed because a folder wasn't there.
        again: Option<Box<UndoAction>>,
        batch: BatchId,
    },
    Trashed(TrashJob, Result<Trashed, String>),
    /// And which entries of the Trash are gone: of a Live Photo it can be only one.
    Purged(Box<PurgeJob>, Result<(), Stays>, Vec<Key>),
    /// And the photo as it is now, if it's on screen.
    Turned(TurnJob, Result<Turned, NotTurned>, Option<Box<Again>>),
    /// Where the folder is now, or was.
    Folder(FolderJob, Result<crate::folder_work::Done, String>),
    Restored {
        index: Option<usize>,
        path: PathBuf,
        batch: u64,
        /// The photo is back, but its movie is still in the Trash.
        movie_stayed: bool,
        result: Result<(), String>,
        again: Option<Box<UndoAction>>,
        /// The entries of the Trash that are out of it again.
        out: Vec<Key>,
    },
}

impl SortDone {
    fn failure(&mut self) -> Option<&mut String> {
        match self {
            Self::Filed(_, result) => result.as_mut().err(),
            Self::Trashed(_, result) => result.as_mut().err(),
            Self::Folder(_, result) => result.as_mut().err(),
            Self::Undone { .. } | Self::Restored { .. } | Self::Turned(..) | Self::Purged(..) => {
                None
            }
        }
    }
}

/// Why a sort couldn't be undone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoError {
    /// What's there isn't the file we put there any more, so it stays.
    Changed,
    /// There's no Trash for the copy, and the original isn't what was copied any more. So the copy may be the only one of its kind.
    OnlyOne,
    /// Something is away with its drive. Undo tries once more when it's there again.
    Away,
    Failed(String),
}

impl SortWork {
    /// The command it belongs to, if that can be stopped. Undo can't: the rest of it would have none.
    fn command(&self) -> Option<Command> {
        match self {
            Self::File(job) => Some(job.command()),
            Self::Trash(job) => Some(Command::Batch(job.batch)),
            Self::Purge(job) => Some(Command::Batch(job.batch)),
            Self::Folder(job) => Some(Command::Batch(job.batch)),
            Self::Undo { .. } | Self::Restore { .. } | Self::Turn(_) => None,
        }
    }

    /// The file or folder it's about.
    fn source(&self) -> Option<&Path> {
        match self {
            Self::File(job) => Some(&job.src),
            Self::Trash(job) => Some(&job.path),
            Self::Folder(job) => match &job.work {
                FolderWork::Move { from, .. } | FolderWork::Copy { from, .. } => Some(from),
                _ => None,
            },
            Self::Undo { .. } | Self::Restore { .. } | Self::Turn(_) | Self::Purge(_) => None,
        }
    }

    /// The folders it needs: where that is, and where it goes.
    fn folders(&self) -> Vec<PathBuf> {
        let to = match self {
            Self::File(job) => Some(job.dest_dir.as_path()),
            Self::Folder(job) => match &job.work {
                FolderWork::Move { to, .. } | FolderWork::Copy { to, .. } => to.parent(),
                _ => None,
            },
            _ => None,
        };
        let from = self.source().and_then(Path::parent);
        from.into_iter().chain(to).map(Path::to_path_buf).collect()
    }

    /// Its command was stopped before its turn, or its drive has gone, so nothing happens to it.
    fn stays(self, why: &str) -> SortDone {
        let why = || why.to_string();
        match self {
            Self::File(job) => SortDone::Filed(job, Err(why())),
            Self::Trash(job) => SortDone::Trashed(job, Err(why())),
            Self::Purge(job) => SortDone::Purged(job, Err(Stays::Stopped), Vec::new()),
            Self::Folder(job) => SortDone::Folder(job, Err(why())),
            Self::Undo { .. } | Self::Restore { .. } | Self::Turn(_) => {
                unreachable!("they aren't stopped")
            }
        }
    }

    fn run(self, stop: &std::sync::atomic::AtomicBool) -> SortDone {
        match self {
            Self::Purge(job) => {
                let (result, gone) = job.run(stop);
                SortDone::Purged(job, result, gone)
            }
            Self::Turn(job) => {
                let result = job.run();
                let again = match &result {
                    Ok(_) => job.on_screen.as_ref().map(|p| Box::new(p.read())),
                    Err(_) => None,
                };
                SortDone::Turned(job, result, again)
            }
            Self::File(job) if !job.makes_folder && !job.dest_dir.is_dir() => {
                let why = format!("{NO_FOLDER} {}", job.dest_dir.display());
                SortDone::Filed(job, Err(why))
            }
            Self::File(job) => {
                let result = file_photo(
                    &job.src,
                    &job.dest_dir,
                    job.mode,
                    job.seen,
                    job.name.as_deref(),
                    &job.along,
                );
                SortDone::Filed(job, result)
            }
            Self::Undo {
                index,
                from,
                to,
                sidecars,
                files,
                name,
                mode,
                batch,
            } => {
                let result = match mode {
                    SortMode::Move => undo_move(&from, &to, &sidecars, &files),
                    SortMode::Copy => undo_copy(&files, to_trash).map(|()| (mode, Vec::new(), 0)),
                };
                let (result, came, stayed) = match result {
                    Ok((mode, came, stayed)) => (Ok(mode), came, stayed),
                    Err(why) => (Err(why), Vec::new(), 0),
                };
                let away = || !(folder_is_there(&from) && folder_is_there(&to));
                let result = match result {
                    Err(UndoError::Failed(e)) if away() => {
                        eprintln!("undo: a folder is away: {}", crate::console::reason(&e));
                        Err(UndoError::Away)
                    }
                    other => other,
                };
                // A copy that another program has open is still there, and can go once it's closed.
                let later = match &result {
                    Err(UndoError::Away) => true,
                    Err(UndoError::Failed(_)) => mode == SortMode::Copy && to.exists(),
                    _ => false,
                };
                let again = later.then(|| {
                    Box::new(UndoAction::Sorted {
                        index,
                        from: from.clone(),
                        to: to.clone(),
                        sidecars,
                        files,
                        name: name.clone(),
                        mode,
                        checked: false,
                    })
                });
                SortDone::Undone {
                    index,
                    from,
                    to,
                    name,
                    mode,
                    result,
                    stayed,
                    came,
                    again,
                    batch,
                }
            }
            Self::Folder(job) => {
                let result = job.work.run(stop, &job.expects.clone().unwrap_or_default());
                SortDone::Folder(job, result)
            }
            Self::Trash(mut job) => {
                let result = trash_photo(&mut job, trash_one);
                SortDone::Trashed(job, result)
            }
            Self::Restore {
                index,
                path,
                handle,
                movie,
                batch,
            } => {
                let result = crate::delete::restore(handle.clone());
                let mut out: Vec<Key> = result.iter().map(|()| handle.key()).collect();
                let away = !folder_is_there(&path);
                // Somebody has made a new one of that name. It can go, and then Undo works.
                let taken = result.is_err() && !away && path.symlink_metadata().is_ok();
                let result = result.map_err(|e| match taken {
                    true => format!("{TAKEN} {e}"),
                    false => e,
                });
                let again = (result.is_err() && (away || taken)).then(|| {
                    Box::new(UndoAction::Deletion {
                        index,
                        name: crate::engine::file_name_of(&path.to_string_lossy()),
                        path: path.clone(),
                        handle,
                        movie: movie.clone(),
                        checked: false,
                    })
                });
                let mut movie_stayed = false;
                if let (Ok(()), Some(movie)) = (&result, movie) {
                    let key = movie.key();
                    match crate::delete::restore(movie) {
                        Ok(()) => out.push(key),
                        Err(e) => {
                            eprintln!("undo: a Live Photo's movie stayed in the Trash: {e}");
                            movie_stayed = true;
                        }
                    }
                }
                SortDone::Restored {
                    index,
                    path,
                    batch,
                    movie_stayed,
                    result,
                    again,
                    out,
                }
            }
        }
    }
}

/// This drive has no Trash, or the system wouldn't use it. The file is still there, and can only be
/// deleted for good.
pub(crate) const NO_TRASH: &str = if cfg!(target_os = "windows") {
    "This drive has no Recycle Bin."
} else {
    "This drive has no Trash."
};

/// The Trash is there, or nobody knows. Another program may have the file open. **That's never a reason to offer to delete it for good.**
pub(crate) const NOT_BINNED: &str = if cfg!(target_os = "windows") {
    "This couldn't be moved to the Recycle Bin."
} else {
    "This couldn't be moved to the Trash."
};

/// Trash the photo of `job`, or delete it for good, with its Live Photo's movie. Only while it's still
/// the file that was selected.
fn trash_photo(
    job: &mut TrashJob,
    trash: impl Fn(&Path) -> Result<Binned, NotTrashed>,
) -> Result<Trashed, String> {
    not_in_a_photo_library(&job.path)?;
    let movie = crate::live_pair::other_half(&job.path);
    let movie = movie.filter(|(movie, _)| job.along.takes(movie));
    if job.permanent {
        // Only the one that was there when the question was asked, while it still belongs to it.
        let now = movie.map(|(path, _)| path);
        job.movie = job
            .movie
            .take()
            .filter(|(path, _)| Some(path) == now.as_ref());
    } else {
        // Somebody can have selected it as well. Then it's the one from the question, or it stays.
        let asked = |path: &PathBuf| job.asked.as_ref().and_then(|a| a.if_asked(path));
        job.movie = movie.map(|(path, now)| match asked(&path) {
            Some(was) => (path, was.seen),
            None => (path, now),
        });
    }
    let remove = |path: &Path| match job.permanent {
        true => crate::delete::delete_permanently(path)
            .map(|()| Binned::ForGood)
            .map_err(NotTrashed::Failed),
        false => trash(path),
    };
    let another = |path: &Path, seen| match job.permanent {
        // A drive that can't say whether it's there can't say either that it's the same.
        true => !matches!(path.try_exists(), Ok(false)) && !FileStamp::is_surely(path, seen),
        false => FileStamp::changed(path, seen),
    };
    let mut tries = if job.held { 8 } else { 0 };
    let (binned, before) = loop {
        let before = FileStamp::of(&job.path);
        // Another program can have put something else there, a folder even. Look every time.
        if another(&job.path, job.seen) || job.path.is_dir() {
            return Err(CHANGED.into());
        }
        match remove(&job.path) {
            Ok(binned) => break (binned, before),
            Err(_) if tries > 0 => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(e) if job.path.symlink_metadata().is_err() => {
                // With its folder away as well it's the drive, and that says nothing about the file.
                let folder = job.path.parent().is_some_and(Path::is_dir);
                let what = if folder { GONE } else { SOURCE_GONE };
                return Err(format!("{what} {}", e.why()));
            }
            Err(e) if crate::delete::is_locked(&job.path) => {
                return Err(format!("{LOCKED} {}", e.why()))
            }
            Err(e) if job.permanent => return Err(e.why()),
            Err(NotTrashed::NoBin(e) | NotTrashed::Stopped(e)) => {
                return Err(format!("{NO_TRASH} {e}"))
            }
            Err(NotTrashed::Failed(e)) => return Err(format!("{NOT_BINNED} {e}")),
        }
    };
    // Which one it is there: the very one that was here a moment ago.
    let handle = |b: Binned, before| b.handle().map(|h| (crate::delete::note(&h, before), h));
    let for_good = !job.permanent && matches!(binned, Binned::ForGood);
    let binned = handle(binned, before);
    let before = job.movie.as_ref().and_then(|(m, _)| FileStamp::of(m));
    let movie = match &job.movie {
        Some((movie, stamp)) if !another(movie, *stamp) => remove(movie).map(Some),
        _ => Ok(None),
    };
    let movie_stayed = movie.is_err();
    let movie = movie.ok().flatten().and_then(|m| handle(m, before));
    // Both of a Live Photo, or nobody could say later what belongs together.
    let noted = [&binned, &movie].into_iter().flatten().map(|b| b.0.clone());
    let noted: Option<Vec<Noted>> = noted.collect();
    Ok(Trashed {
        for_good,
        noted: noted.unwrap_or_default(),
        handle: binned.map(|b| b.1),
        movie_stayed,
        movie: movie.map(|b| b.1),
    })
}

pub(crate) fn trash_one(path: &Path) -> Result<Binned, NotTrashed> {
    #[cfg(test)]
    return match crate::delete::test_trash(path) {
        Ok(Some(handle)) => Ok(Binned::Here(handle)),
        Ok(None) if path.to_string_lossy().contains("forgood") => Ok(Binned::ForGood),
        Ok(None) => Ok(Binned::Somewhere),
        Err(e) => Err(NotTrashed::NoBin(e)),
    };
    #[cfg(not(test))]
    {
        // Windows can be told to delete for good instead, and `recycle` then reports success.
        if !crate::delete::will_recycle(path) {
            return Err(NotTrashed::NoBin("it's turned off".into()));
        }
        Ok(match crate::delete::try_recycle(path)? {
            crate::delete::RecycleOutcome::Recycled(handle) => Binned::Here(handle),
            crate::delete::RecycleOutcome::Unfound => Binned::Somewhere,
            crate::delete::RecycleOutcome::Permanent => Binned::ForGood,
        })
    }
}

/// The quick-sort worker: **one** thread draining a queue, plus the channel results come back
/// on. Created lazily on the first sort, so a session that never uses the feature (and every
/// headless test) spawns nothing.
///
/// **Why exactly one thread, not a pool.** [`perform`] picks a free destination name and *then*
/// renames into it. Two sorts racing into the same folder could both probe `IMG_1.jpg`, both
/// find it free, and the second would clobber the first — a silent data-loss TOCTOU. Draining
/// the queue in order removes the race by construction, and it costs nothing: the bottleneck
/// is the filesystem, which does not go faster for being asked concurrently. It also makes
/// undo order equal press order, which is what the user expects from a stack.
pub struct SortQueue {
    jobs: std::sync::mpsc::Sender<(u64, SortWork)>,
    done: std::sync::mpsc::Receiver<(u64, SortDone)>,
    // Both counters belong to the event loop. Count even completed jobs until
    // the UI consumes their results, so the last result cannot sleep forever.
    pending: usize,
    deck: u64,
    /// Files on their way out of their folder. A folder read meanwhile still lists them.
    leaving: std::collections::HashSet<PathBuf>,
    /// Files that were sent somewhere one by one, and aren't there yet.
    pub(crate) alone: Vec<Alone>,
    /// What the worker is at, and which commands are to be stopped.
    pub(crate) meter: std::sync::Arc<crate::copying::Meter>,
    /// Tells the worker to finish the file it is on and leave the rest.
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl SortQueue {
    pub fn new() -> SortQueue {
        let (jobs, pressed) = std::sync::mpsc::channel::<(u64, SortWork)>();
        let (noted, rx) = std::sync::mpsc::channel::<(u64, SortWork)>();
        let (tx, done) = std::sync::mpsc::channel();
        // Looking at a file can take a moment on a share, so the keypress doesn't wait for it
        // either.
        std::thread::Builder::new()
            .name("blaze-quick-sort-note".into())
            .spawn(move || {
                for (deck, mut work) in pressed {
                    match &mut work {
                        SortWork::File(job) => {
                            let now = FileStamp::of(&job.src);
                            job.seen = match &job.asked {
                                None => now,
                                // Somebody has typed a name for it, or was asked. It's still that one if it was edited meanwhile, as a film that's still
                                // coming down. Another one in its place isn't.
                                Some(asked) => {
                                    let was = asked.was(&job.src).seen;
                                    now.filter(|now| was.is_some_and(|w| w.is_the_one(*now)))
                                }
                            };
                        }
                        SortWork::Trash(job) => match &job.asked {
                            Some(asked) => {
                                let was = asked.was(&job.path);
                                (job.seen, job.movie) = (was.seen, was.movie);
                            }
                            None => job.seen = FileStamp::of(&job.path),
                        },
                        SortWork::Folder(job) => job.note(),
                        SortWork::Undo { .. }
                        | SortWork::Restore { .. }
                        | SortWork::Turn(_)
                        | SortWork::Purge(_) => {}
                    }
                    if noted.send((deck, work)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn the quick-sort note taker");
        let stop = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
        let stopped = stop.clone();
        let meter = std::sync::Arc::<crate::copying::Meter>::default();
        let its_meter = meter.clone();
        std::thread::Builder::new()
            .name("blaze-quick-sort".into())
            .spawn(move || {
                its_meter.of_this_thread();
                // Folders that weren't there any more when something of a command failed.
                let mut gone: Vec<(Option<Command>, PathBuf)> = Vec::new();
                let mut tidied = None;
                let mut along = WentAlong {
                    stop: stopped.clone(),
                    ..Default::default()
                };
                for (deck, work) in rx {
                    if stopped.load(std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    let (command, folders) = (work.command(), work.folders());
                    let source = work.source().map(Path::to_path_buf);
                    // Once for each command: a server that's gone lets everybody wait.
                    if std::mem::replace(&mut tidied, command) != command {
                        crate::copying::take_halves_away();
                    }
                    let on = its_meter.begin(command);
                    let lost = |f: &PathBuf| gone.contains(&(command, f.clone()));
                    let done = if !on {
                        work.stays(crate::copying::STOPPED)
                    } else if let Some(why) = which_is_gone(&folders, lost) {
                        // Each of a thousand files would wait for a server that's gone, before.
                        work.stays(why)
                    } else {
                        let mut done = along.run(work);
                        if let Some(why) = done.failure() {
                            if let Some((now, lost)) =
                                gone_meanwhile(why, &folders, source.as_deref())
                            {
                                let before = crate::console::reason(why);
                                eprintln!("something has gone, or is locked: {before}");
                                *why = now.into();
                                gone.extend(lost.into_iter().map(|f| (command, f)));
                            }
                        }
                        done
                    };
                    if tx.send((deck, done)).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn the quick-sort worker");
        SortQueue {
            jobs,
            done,
            pending: 0,
            deck: 0,
            leaving: Default::default(),
            alone: Vec::new(),
            meter,
            stop,
        }
    }

    /// Let the file being sorted land, for up to `timeout`, and leave the rest where they are. A film that takes longer is stopped, and gets a moment to
    /// take away what's there of it: 50 GB of half a film stayed behind before (Ember, 2026-12-30).
    pub(crate) fn stop(self, timeout: std::time::Duration) {
        const TO_TIDY_UP: std::time::Duration = std::time::Duration::from_secs(3);
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(self.jobs); // an idle worker is waiting for a job
        if !worker_ends(&self.done, timeout) {
            self.meter.stop_now();
            worker_ends(&self.done, TO_TIDY_UP);
        }
    }

    pub(crate) fn leaving(&self) -> impl Iterator<Item = &PathBuf> {
        self.leaving.iter()
    }

    /// How many files are still to be sorted or returned.
    pub(crate) fn pending(&self) -> usize {
        self.pending
    }

    pub(crate) fn submit(&mut self, work: SortWork) -> bool {
        let leaves = match &work {
            SortWork::File(job) if job.mode == SortMode::Move => Some(job.src.clone()),
            SortWork::Trash(job) => Some(job.path.clone()),
            _ => None,
        };
        let alone = match &work {
            SortWork::File(job) if job.batch.is_none() => Some(Alone::new(job)),
            _ => None,
        };
        if self.jobs.send((self.deck, work)).is_err() {
            return false;
        }
        self.leaving.extend(leaves);
        self.alone.extend(alone);
        self.pending += 1;
        true
    }

    pub(crate) fn busy(&self) -> bool {
        self.pending != 0
    }

    /// Another folder was opened. An ordinary sort itself rebuilds
    /// the playlist, so content_gen would reject the sort's own result.
    pub(crate) fn new_deck(&mut self) {
        self.deck = self.deck.wrapping_add(1);
    }

    pub(crate) fn poll(&mut self) -> Option<(bool, SortDone)> {
        if !self.busy() {
            return None;
        }
        match self.done.try_recv() {
            Ok((deck, done)) => {
                if let SortDone::Filed(job, _) = &done {
                    self.alone.retain(|one| one.command != job.command());
                }
                match &done {
                    SortDone::Turned(..) | SortDone::Purged(..) => false,
                    SortDone::Filed(job, _) => self.leaving.remove(&job.src),
                    SortDone::Trashed(job, _) => self.leaving.remove(&job.path),
                    SortDone::Undone { .. } | SortDone::Restored { .. } | SortDone::Folder(..) => {
                        false
                    }
                };
                self.pending -= 1;
                Some((deck == self.deck, done))
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending = 0;
                self.alone.clear();
                None
            }
        }
    }
}

/// `false`: it's still at something after that time.
fn worker_ends(
    done: &std::sync::mpsc::Receiver<(u64, SortDone)>,
    within: std::time::Duration,
) -> bool {
    use std::sync::mpsc::RecvTimeoutError::Disconnected;
    let deadline = std::time::Instant::now() + within;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        match done.recv_timeout(left) {
            Ok(_) => {}
            Err(e) => return e == Disconnected,
        }
    }
}

impl Default for SortQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SortQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SortQueue")
    }
}

fn to_trash(path: &Path) -> Result<(), NotTrashed> {
    if cfg!(test) {
        return Err(NotTrashed::NoBin("tests leave the real Trash alone".into()));
    }
    // Windows can be told to delete for good instead, and `recycle` then reports success.
    if !crate::delete::will_recycle(path) {
        return Err(NotTrashed::NoBin("this drive has no Recycle Bin".into()));
    }
    crate::delete::try_recycle(path).map(drop)
}

/// Reverse a Copy — take back the files it made. The originals never moved, so there is nothing
/// to restore.
///
/// A copy that was edited since is the user's work, so then everything is kept. Otherwise the
/// copies go to the Trash (`trash`). Where there is no Trash, a copy is removed only if its
/// original is still there and unchanged too, so nothing is lost. When the Trash is there and it
/// didn't work, the copy stays, and Undo can be tried again.
fn undo_copy(
    files: &[SortedFile],
    trash: impl Fn(&Path) -> Result<(), NotTrashed>,
) -> Result<(), UndoError> {
    // One the user already removed needs no undoing.
    let present: Vec<&SortedFile> = files.iter().filter(|c| c.to.exists()).collect();
    if present.is_empty() {
        return Err(UndoError::Failed("the copy is gone".into()));
    }
    if present.iter().any(|c| c.arrival_changed()) {
        return Err(UndoError::Changed);
    }
    for copy in &present {
        not_in_a_photo_library(&copy.to).map_err(UndoError::Failed)?;
    }
    let mut kept = false;
    for copy in present {
        // Looked at again: the Trash can take a while with the one before it.
        if copy.arrival_changed() {
            kept = true;
            continue;
        }
        let e = match trash(&copy.to) {
            Ok(()) => continue,
            Err(NotTrashed::Failed(e) | NotTrashed::Stopped(e)) => {
                return Err(UndoError::Failed(e))
            }
            Err(NotTrashed::NoBin(e)) => e,
        };
        // For good, and nobody was asked. So both have to be the very files, and not only look like them.
        if !FileStamp::is_the_very_one(&copy.from, copy.from_stamp) {
            eprintln!("undo: a copy stays: {}", crate::console::reason(&e));
            return Err(UndoError::OnlyOne);
        }
        if !FileStamp::is_the_very_one(&copy.to, copy.to_stamp) {
            kept = true;
            continue;
        }
        remove_even_read_only(&copy.to).map_err(|e| UndoError::Failed(e.to_string()))?;
    }
    if kept {
        return Err(UndoError::Changed);
    }
    Ok(())
}

/// What [`undo_move`] did.
type CameBack = (SortMode, Vec<(PathBuf, PathBuf)>, usize);

/// Reverse a Move — the I/O half of [`crate::undo::UndoAction::Sorted`]. Renames every piece
/// back. Refuses if the original path is occupied again rather than overwriting whatever now
/// lives there — the same collision stance as `delete::restore`, and the file stays safely at its
/// sorted location.
///
/// Only what the sort put there comes back. A file that another program edited or replaced since
/// stays where it is. A sorted file that can't be removed stays too, and so do its companions:
/// the original's folder gets copies of them all, and the answer is `Copy`. The list has the companions that came back, each with where it
/// had been, and the number is how many stayed there.
fn undo_move(
    from: &Path,
    to: &Path,
    sidecars: &[(PathBuf, PathBuf)],
    files: &[SortedFile],
) -> Result<CameBack, UndoError> {
    let changed = |at: &Path| {
        let ours = files.iter().find(|f| f.to == at);
        ours.is_none_or(|f| f.to.exists() && f.arrival_changed())
    };
    for path in [from, to] {
        not_in_a_photo_library(path).map_err(UndoError::Failed)?;
    }
    if from.try_exists().unwrap_or(false) && !respelled(to, from) {
        return Err(UndoError::Failed(format!(
            "{} already exists",
            from.display()
        )));
    }
    if changed(to) {
        return Err(UndoError::Changed);
    }
    let restore_time = |at: &Path| {
        if let Some(file) = files.iter().find(|f| f.to == at) {
            file.restore_time();
        }
    };
    let mode = move_file(to, from).map_err(UndoError::Failed)?;
    restore_time(to);
    // Sidecars are best-effort on the way back too: the image is the operation, and a stuck
    // `.xmp` must not leave the undo half-done and unreportable.
    let (mut came, mut stayed) = (Vec::new(), 0);
    for (orig, moved) in sidecars {
        // ⚠ The same no-clobber rule the image gets above. Undo used to move a sidecar back
        // unconditionally, so an editor that wrote a fresh `a.xmp` after the sort had it
        // silently replaced by the stale one we were returning (Codex review, 2026-08-03).
        // Leaving ours at the destination is recoverable; overwriting the user's newer file
        // is not.
        if orig.try_exists().unwrap_or(false) && !respelled(moved, orig) {
            eprintln!(
                "quick sort undo: {} reappeared — leaving the sorted copy alone",
                crate::console::file(&orig)
            );
            stayed += 1;
            continue;
        }
        if changed(moved) {
            eprintln!(
                "quick sort undo: {} has changed, so it stays",
                crate::console::file(&moved)
            );
            stayed += 1;
            continue;
        }
        match transfer(moved, orig, mode) {
            Ok(_) => {
                restore_time(moved);
                came.push((orig.clone(), moved.clone()));
            }
            Err(e) => {
                eprintln!(
                    "quick sort undo: sidecar {} not restored: {e}",
                    crate::console::file(&moved)
                );
                stayed += 1;
            }
        }
    }
    Ok((mode, came, stayed))
}

/// A path's file name as UTF-8. Refuses rather than going lossy: a lossy conversion would have
/// us create a *differently named* file and then delete the user's original.
fn utf8_name(path: &Path) -> Result<&str, String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{} has no usable file name", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn it_says_which_of_the_two_has_gone() {
        let (from, to) = (
            PathBuf::from("/stick/trip"),
            PathBuf::from("/home/pictures"),
        );
        let both = [from.clone(), to.clone()];
        assert_eq!(which_is_gone(&both, |f| *f == from), Some(SOURCE_GONE));
        assert_eq!(which_is_gone(&both, |f| *f == to), Some(DRIVE_GONE));
        assert_eq!(which_is_gone(&both, |_| true), Some(DRIVE_GONE));
        assert_eq!(which_is_gone(&both, |_| false), None);
        assert_eq!(
            which_is_gone(&both[..1], |_| true),
            Some(DRIVE_GONE),
            "to the Trash"
        );
    }

    // ── menu_rows ─────────────────────────────────────────────────────────────────────────

    fn slot(folder: Option<&str>, label: &str, mode: SortMode) -> QuickSortSlot {
        QuickSortSlot {
            folder: folder.map(PathBuf::from),
            label: label.to_string(),
            mode,
        }
    }

    /// The selection's "Move to…" says "Copy to…" when every slot that's set copies (JD,
    /// 2026-12-24). Mixed slots, or none, keep "Move": each row says its own verb.
    #[test]
    fn the_selection_command_copies_only_when_every_set_slot_does() {
        let copy = |name| slot(Some(name), "", SortMode::Copy);
        let unset = slot(None, "", SortMode::Move);
        assert_eq!(selection_verb(&[]), SortMode::Move);
        assert_eq!(selection_verb(std::slice::from_ref(&unset)), SortMode::Move);
        let copies = [copy("/a"), unset.clone(), copy("/b")];
        assert_eq!(selection_verb(&copies), SortMode::Copy);
        let mixed = [copy("/a"), slot(Some("/b"), "", SortMode::Move)];
        assert_eq!(selection_verb(&mixed), SortMode::Move);
        assert_eq!(SortMode::Copy.selection_button(), "Copy to\u{2026}");
        assert_eq!(SortMode::Move.selection_menu(), "Move Checked To");
    }

    #[test]
    fn menu_rows_lead_with_the_verb_and_carry_the_live_chord() {
        let slots = vec![
            slot(Some("/pics/Portraits"), "Portraits", SortMode::Move),
            slot(Some("/pics/Keepers"), "Keepers", SortMode::Copy),
        ];
        let rows = menu_rows(&slots, |i| Some(format!("{}", i + 1)));
        assert_eq!(rows.len(), 2);
        // The verb leads: it differs between rows AND it is the part with consequences.
        assert_eq!(rows[0].title, "Move to Portraits");
        assert_eq!(rows[1].title, "Copy to Keepers");
        assert_eq!(rows[0].action, crate::action::Action::QuickSort(0));
        assert_eq!(rows[1].action, crate::action::Action::QuickSort(1));
        assert_eq!(rows[0].chord, "1");
        assert_eq!(rows[1].chord, "2");
    }

    #[test]
    fn menu_rows_omit_unconfigured_slots_but_keep_slot_identity() {
        // Sixteen "(unset)" rows would be noise; the flyout's Configure footer is the route
        // to setting one up. The surviving rows must still carry their ORIGINAL slot index,
        // or the third configured slot would fire the first slot's folder.
        let mut slots = normalize_slots(Vec::new());
        slots[4] = slot(Some("/pics/Five"), "Five", SortMode::Move);
        let rows = menu_rows(&slots, |_| None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action, crate::action::Action::QuickSort(4));
        assert_eq!(
            rows[0].chord, "",
            "an unbound slot gets an empty accelerator"
        );
    }

    #[test]
    fn menu_rows_fall_back_to_the_folder_name() {
        // The label is optional; a configured slot always has something to show.
        let rows = menu_rows(&[slot(Some("/pics/Selects"), "  ", SortMode::Move)], |_| {
            None
        });
        assert_eq!(rows[0].title, "Move to Selects");
    }

    #[test]
    fn menu_rows_are_empty_when_nothing_is_configured() {
        assert!(menu_rows(&normalize_slots(Vec::new()), |_| None).is_empty());
        assert!(menu_rows(&[], |_| None).is_empty());
    }

    // ── split_name ────────────────────────────────────────────────────────────────────────

    #[test]
    fn split_name_handles_the_ordinary_case() {
        assert_eq!(split_name("IMG_1234.jpg"), ("IMG_1234", ".jpg"));
        assert_eq!(split_name("photo.jpeg"), ("photo", ".jpeg"));
    }

    #[test]
    fn split_name_keeps_compound_archive_suffixes_whole() {
        assert_eq!(split_name("trip.tar.gz"), ("trip", ".tar.gz"));
        assert_eq!(split_name("trip.TAR.GZ"), ("trip", ".TAR.GZ"));
        assert_eq!(split_name("backup.tar.zst"), ("backup", ".tar.zst"));
        // Not a compound: the stem doesn't end in `.tar`.
        assert_eq!(split_name("photo.jpg.gz"), ("photo.jpg", ".gz"));
    }

    #[test]
    fn split_name_treats_a_dotfile_as_all_stem() {
        assert_eq!(split_name(".gitignore"), (".gitignore", ""));
        assert_eq!(split_name("README"), ("README", ""));
        // A dotfile that also has an extension still splits at the last dot.
        assert_eq!(split_name(".config.toml"), (".config", ".toml"));
    }

    #[test]
    fn split_name_survives_non_ascii_stems() {
        assert_eq!(split_name("naïve-café.jpg"), ("naïve-café", ".jpg"));
        assert_eq!(split_name("写真.png"), ("写真", ".png"));
    }

    #[test]
    fn split_name_does_not_mistake_a_bare_compound_suffix_for_one() {
        // A file literally named "tar.gz" is stem "tar", ext ".gz" — there is no name left
        // in front of the compound, so treating it as one would give an empty stem.
        assert_eq!(split_name("tar.gz"), ("tar", ".gz"));
    }

    // ── unique_name ───────────────────────────────────────────────────────────────────────

    #[test]
    fn unique_name_passes_a_free_name_through() {
        assert_eq!(unique_name("IMG_1234.jpg", |_| false), "IMG_1234.jpg");
    }

    #[test]
    fn unique_name_suffixes_before_the_extension() {
        let taken: HashSet<&str> = ["IMG_1234.jpg"].into_iter().collect();
        assert_eq!(
            unique_name("IMG_1234.jpg", |n| taken.contains(n)),
            "IMG_1234-1.jpg"
        );
    }

    #[test]
    fn unique_name_counts_up_past_a_run_of_collisions() {
        let taken: HashSet<&str> = ["a.jpg", "a-1.jpg", "a-2.jpg"].into_iter().collect();
        assert_eq!(unique_name("a.jpg", |n| taken.contains(n)), "a-3.jpg");
    }

    #[test]
    fn unique_name_respects_compound_and_missing_extensions() {
        let taken: HashSet<&str> = ["trip.tar.gz", "README"].into_iter().collect();
        assert_eq!(
            unique_name("trip.tar.gz", |n| taken.contains(n)),
            "trip-1.tar.gz"
        );
        assert_eq!(unique_name("README", |n| taken.contains(n)), "README-1");
    }

    #[test]
    fn unique_name_uses_a_hyphen_not_a_space_or_parens() {
        let taken: HashSet<&str> = ["a.jpg"].into_iter().collect();
        let out = unique_name("a.jpg", |n| taken.contains(n));
        assert!(
            !out.contains(' '),
            "no spaces in a script-hostile name: {out}"
        );
        assert!(!out.contains('('), "no parentheses: {out}");
    }

    // ── companions ────────────────────────────────────────────────────────────────────────

    /// Match `image` against a directory listing, returning the companion names found.
    fn found(image: &str, siblings: &[&str]) -> Vec<String> {
        let sibs: Vec<String> = siblings.iter().map(|s| s.to_string()).collect();
        companions_in(image, &sibs)
            .into_iter()
            .map(|c| c.name)
            .collect()
    }

    #[test]
    fn both_sidecar_conventions_are_found() {
        let out = found(
            "IMG_1234.jpg",
            &[
                "IMG_1234.jpg",
                "IMG_1234.xmp",
                "IMG_1234.jpg.xmp",
                "IMG_1234.txt",
                "IMG_1234.json",
            ],
        );
        assert!(
            out.contains(&"IMG_1234.xmp".to_string()),
            "stem form: {out:?}"
        );
        assert!(
            out.contains(&"IMG_1234.jpg.xmp".to_string()),
            "full-name form: {out:?}"
        );
        assert!(out.contains(&"IMG_1234.txt".to_string()), "YOLO label");
        assert!(out.contains(&"IMG_1234.json".to_string()), "COCO-style");
    }

    /// The claim this module makes in its docs, which the old generate-and-probe model quietly
    /// did NOT honour: candidates were emitted lowercase, so an uppercase sidecar was missed
    /// entirely on a case-sensitive volume.
    #[test]
    fn matching_is_case_insensitive_by_rule() {
        let out = found(
            "IMG_1234.JPG",
            &["IMG_1234.JPG", "img_1234.XMP", "IMG_1234.Txt"],
        );
        assert!(out.contains(&"img_1234.XMP".to_string()), "{out:?}");
        assert!(out.contains(&"IMG_1234.Txt".to_string()), "{out:?}");
    }

    /// A Live Photo: the still owns the same-stem `.MOV`. Sorting the still alone would
    /// orphan the motion component and break it — and the app already pairs these
    /// (`video::is_companion_candidate`), so the sort must agree.
    #[test]
    fn a_live_photos_motion_component_travels_with_the_still() {
        let out = found("IMG_1234.HEIC", &["IMG_1234.HEIC", "IMG_1234.MOV"]);
        assert_eq!(out, vec!["IMG_1234.MOV".to_string()]);
        // Lowercase and `.qt` too.
        assert_eq!(
            found("IMG_1.jpg", &["IMG_1.jpg", "IMG_1.mov"]),
            vec!["IMG_1.mov".to_string()]
        );
        assert_eq!(
            found("IMG_1.jpg", &["IMG_1.jpg", "IMG_1.QT"]),
            vec!["IMG_1.QT".to_string()]
        );
    }

    /// ⚠ The same-stem `.mp4` is deliberately NOT a companion — Apple only pairs `.mov`/`.qt`,
    /// and `video::is_companion_candidate` says so. Claiming it would drag an unrelated clip.
    #[test]
    fn a_same_stem_mp4_is_not_a_live_photo_companion() {
        assert!(found("IMG_1234.jpg", &["IMG_1234.jpg", "IMG_1234.mp4"]).is_empty());
    }

    /// And a VIDEO never claims a same-stem `.mov`: `movie.mkv` + `movie.mov` are two films,
    /// not a still and its motion.
    #[test]
    fn a_video_does_not_claim_a_same_stem_mov() {
        assert!(found("movie.mkv", &["movie.mkv", "movie.mov"]).is_empty());
    }

    /// Nor does anything else that isn't a photo: `trip.zip` and `trip.mov` are two items in the deck.
    #[test]
    fn only_a_photo_takes_a_film_along() {
        for name in [
            "trip.zip", "trip.7z", "trip.pdf", "trip.STL", "trip.iso", "trip.dwg", "trip.svg",
        ] {
            assert!(found(name, &[name, "trip.mov"]).is_empty(), "{name}");
        }
        // A piece of scene art is a picture in the deck and no photo: `intro.ans` beside
        // `intro.mov` is a piece and a film (task #173).
        for name in [
            "intro.ans",
            "intro.ICE",
            "intro.xb",
            "intro.idf",
            "intro.tnd",
        ] {
            assert!(
                found(name, &[name, "intro.mov", "intro.QT"]).is_empty(),
                "{name}"
            );
        }
        for name in ["trip.CR3", "trip.png", "trip.avif"] {
            assert_eq!(found(name, &[name, "trip.mov"]), ["trip.mov"], "{name}");
        }
    }

    /// Filing a piece of scene art leaves the film of the same name where it is, and takes
    /// what's named after the whole file.
    #[test]
    fn filing_scene_art_leaves_a_film_of_its_name_behind() {
        let t = TempTree::new("scene-art-film");
        let piece = t.write("src/intro.ans", "piece");
        t.write("src/intro.mov", "a film");
        t.write("src/intro.ans.xmp", "about the piece");
        let dest = t.path("out");
        let outcome = perform(&piece, &dest, SortMode::Move).expect("file the piece");
        assert!(dest.join("intro.ans").exists() && !piece.exists());
        assert!(t.path("src/intro.mov").exists(), "the film stays");
        assert!(!dest.join("intro.mov").exists());
        assert!(dest.join("intro.ans.xmp").exists(), "its own label follows");
        assert_eq!(outcome.sidecars.len(), 1);
    }

    /// Where `A` and `a` are two files, each picture takes its own labels, and never two that
    /// would land under one name.
    #[test]
    fn names_that_differ_only_in_case_keep_to_their_own_picture() {
        let folder = ["A.jpg", "A.txt", "a.jpg", "a.txt", "a.xmp"];
        assert_eq!(found("A.jpg", &folder), ["A.txt"]);
        assert_eq!(found("a.jpg", &folder), ["a.txt", "a.xmp"]);
        let folder = ["A.JPG", "A.jpg", "A.jpg.xmp", "A.JPG.pp3"];
        assert_eq!(found("A.JPG", &folder), ["A.JPG.pp3"]);
        assert_eq!(found("A.jpg", &folder), ["A.jpg.xmp"]);
        // Alone, a picture still takes a label whose case differs.
        assert_eq!(found("A.jpg", &["A.jpg", "a.txt"]), ["a.txt"]);
        assert_eq!(found("A.jpg", &["A.jpg", "a.txt", "A.txt"]), ["A.txt"]);
        assert_eq!(found("Ab.jpg", &["Ab.jpg", "aB.txt", "AB.txt"]).len(), 1);
    }

    /// A move never replaces a file, even one that appeared after its name was found free.
    #[test]
    fn a_move_never_replaces_a_file() {
        let dir = std::env::temp_dir().join(format!("blaze_no_replace_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&from, b"mine").unwrap();
        std::fs::write(&to, b"theirs").unwrap();
        assert!(move_file(&from, &to).is_err());
        assert_eq!(std::fs::read(&from).unwrap(), b"mine");
        assert_eq!(std::fs::read(&to).unwrap(), b"theirs");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Qualified subtitle names — the case a fixed candidate set can never express, since the
    /// language and flag tokens are unbounded. Delegated to `sidecar::parse_sidecar`.
    #[test]
    fn qualified_subtitle_sidecars_travel_with_a_video() {
        let out = found(
            "movie.mkv",
            &[
                "movie.mkv",
                "movie.srt",
                "movie.en.srt",
                "movie.en.forced.srt",
                "movie.fr.vtt",
            ],
        );
        for want in [
            "movie.srt",
            "movie.en.srt",
            "movie.en.forced.srt",
            "movie.fr.vtt",
        ] {
            assert!(
                out.contains(&want.to_string()),
                "{want} missing from {out:?}"
            );
        }
    }

    #[test]
    fn a_songs_files_go_with_it() {
        let folder = [
            "01 Song.flac",
            "01 Song.lrc",
            "Album.cue",
            "Album.log",
            "Album.wv",
            "Album.wv.cue",
            "Album.wvc",
            "cover.jpg",
            "both.mp3",
            "both.FLAC",
            "both.lrc",
            "both.flac.cue",
            "film.mkv",
            "film.cue",
        ];
        assert_eq!(found("01 Song.flac", &folder), ["01 Song.lrc"]);
        assert_eq!(
            found("Album.wv", &folder),
            ["Album.cue", "Album.wv.cue", "Album.wvc"]
        );
        // The lyrics are just as much the other one's.
        assert!(found("both.mp3", &folder).is_empty());
        assert_eq!(found("both.FLAC", &folder), ["both.flac.cue"]);
        assert!(found("film.mkv", &folder).is_empty());
        assert!(found("cover.jpg", &folder).is_empty());
    }

    /// The sequel's subtitles are not this film's (the dot-boundary rule).
    #[test]
    fn a_near_miss_stem_is_not_a_companion() {
        let out = found(
            "IMG_1234.jpg",
            &["IMG_1234.jpg", "IMG_12345.txt", "IMG_123.txt"],
        );
        assert!(out.is_empty(), "{out:?}");
        assert!(found("movie.mkv", &["movie.mkv", "movie2.srt"]).is_empty());
    }

    #[test]
    fn an_unrelated_extension_is_not_a_companion() {
        let out = found(
            "IMG_1234.jpg",
            &["IMG_1234.jpg", "IMG_1234.png", "IMG_1234.cr2"],
        );
        assert!(out.is_empty(), "a sibling image is its own item: {out:?}");
    }

    #[test]
    fn a_file_is_never_its_own_companion() {
        let out = found("a.jpg", &["a.jpg", "A.jpg", "a.jpg.txt"]);
        assert_eq!(out, vec!["a.jpg.txt".to_string()], "{out:?}");
    }

    /// Only a photo, a film or a song takes others along. Two documents with one name are two documents (a review, 2026-12-30).
    #[test]
    fn a_document_takes_no_other_file_along() {
        let beside = [
            "report.txt",
            "report.xmp",
            "report.srt",
            "report.json",
            "report.pdf.xmp",
        ];
        for document in ["report.docx", "report.zip", "report.txt", "report"] {
            assert!(found(document, &beside).is_empty(), "{document}");
        }
        // Blaze shows these like a picture. What has the whole name in its own is about nothing else.
        assert_eq!(found("report.pdf", &beside), ["report.pdf.xmp"]);
        assert!(found("report.svg", &beside).is_empty());
        assert_eq!(found("report.jpg", &["report.xmp"]), ["report.xmp"]);
    }

    #[test]
    fn a_companion_follows_the_image_through_a_collision_rename() {
        let sibs: Vec<String> = [
            "IMG_1234.jpg",
            "IMG_1234.txt",
            "IMG_1234.jpg.xmp",
            "IMG_1234.MOV",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let found = companions_in("IMG_1234.jpg", &sibs);
        let renamed: Vec<String> = found
            .iter()
            .map(|c| c.renamed_for("IMG_1234-1.jpg"))
            .collect();
        assert!(
            renamed.contains(&"IMG_1234-1.txt".to_string()),
            "{renamed:?}"
        );
        assert!(
            renamed.contains(&"IMG_1234-1.jpg.xmp".to_string()),
            "{renamed:?}"
        );
        assert!(
            renamed.contains(&"IMG_1234-1.MOV".to_string()),
            "{renamed:?}"
        );
        // Unchanged image name → unchanged companion names.
        for c in &found {
            assert_eq!(c.renamed_for("IMG_1234.jpg"), c.name);
        }
    }

    /// A qualified subtitle keeps its whole tail through a rename — `movie-1.en.forced.srt`,
    /// never a flattened `movie-1.srt` (which would lose the language and the forced flag).
    #[test]
    fn a_qualified_subtitle_keeps_its_tokens_through_a_rename() {
        let sibs = vec!["movie.mkv".to_string(), "movie.en.forced.srt".to_string()];
        let found = companions_in("movie.mkv", &sibs);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].renamed_for("movie-1.mkv"), "movie-1.en.forced.srt");
    }

    // ── slots ─────────────────────────────────────────────────────────────────────────────

    #[test]
    fn a_slot_labels_itself_from_its_folder_when_unnamed() {
        let slot = QuickSortSlot {
            folder: Some(PathBuf::from("/data/faces/Portraits")),
            label: String::new(),
            mode: SortMode::Move,
        };
        assert_eq!(slot.display_label(), "Portraits");
        assert!(slot.is_configured());
    }

    #[test]
    fn an_explicit_label_wins_over_the_folder_name() {
        let slot = QuickSortSlot {
            folder: Some(PathBuf::from("/data/faces/cls_003")),
            label: "  Ada  ".into(),
            mode: SortMode::Move,
        };
        assert_eq!(slot.display_label(), "Ada", "trimmed");
    }

    #[test]
    fn an_unconfigured_slot_has_no_label_and_does_nothing() {
        let slot = QuickSortSlot::default();
        assert!(!slot.is_configured());
        assert_eq!(slot.display_label(), "");
        assert_eq!(slot.mode, SortMode::Move, "Move is the default");
    }

    #[test]
    fn normalize_pads_and_trims_to_the_slot_count() {
        assert_eq!(normalize_slots(vec![]).len(), SLOT_COUNT);
        let too_many = vec![QuickSortSlot::default(); SLOT_COUNT + 4];
        assert_eq!(normalize_slots(too_many).len(), SLOT_COUNT);
        // Padding preserves what was there.
        let one = vec![QuickSortSlot {
            folder: Some(PathBuf::from("/x")),
            label: "keep".into(),
            mode: SortMode::Copy,
        }];
        let out = normalize_slots(one);
        assert_eq!(out[0].label, "keep");
        assert_eq!(out[0].mode, SortMode::Copy);
        assert!(!out[1].is_configured());
    }

    #[test]
    fn clear_all_leaves_no_configured_slot_and_no_label_behind() {
        let out = cleared_slots();
        assert_eq!(out.len(), SLOT_COUNT, "the slots remain, emptied");
        assert!(
            out.iter().all(|s| !s.is_configured()),
            "no destination survives a Clear All"
        );
        assert!(
            out.iter().all(|s| s.display_label().is_empty()),
            "and no user-chosen name survives either"
        );
    }

    // ── I/O ───────────────────────────────────────────────────────────────────────────────

    /// A throwaway directory tree for the I/O tests, removed on drop.
    struct TempTree(PathBuf);

    impl TempTree {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "blaze_quick_sort_{tag}_{}_{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("mkdir");
            TempTree(dir)
        }
        fn write(&self, rel: &str, body: &str) -> PathBuf {
            let p = self.0.join(rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).expect("mkdir parent");
            }
            std::fs::write(&p, body).expect("write");
            p
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn perform_moves_the_image_and_creates_a_missing_destination() {
        let t = TempTree::new("move");
        let src = t.write("src/IMG_1.jpg", "pixels");
        let dest_dir = t.path("out/Portraits"); // deliberately does not exist

        let outcome = perform(&src, &dest_dir, SortMode::Move).expect("sort");

        assert_eq!(outcome.dest, dest_dir.join("IMG_1.jpg"));
        assert!(!src.exists(), "the original left the source folder");
        assert_eq!(
            std::fs::read_to_string(&outcome.dest).expect("read"),
            "pixels"
        );
    }

    #[test]
    fn perform_copies_without_removing_the_original() {
        let t = TempTree::new("copy");
        let src = t.write("src/IMG_1.jpg", "pixels");
        let dest_dir = t.path("out");

        let outcome = perform(&src, &dest_dir, SortMode::Copy).expect("sort");

        assert!(src.exists(), "a copy leaves the original in place");
        assert_eq!(
            std::fs::read_to_string(&outcome.dest).expect("read"),
            "pixels"
        );
    }

    #[test]
    fn perform_takes_sidecars_along_in_both_conventions() {
        let t = TempTree::new("sidecars");
        let src = t.write("src/IMG_1.jpg", "pixels");
        t.write("src/IMG_1.txt", "0 0.5 0.5 0.2 0.2"); // YOLO label, stem form
        t.write("src/IMG_1.jpg.xmp", "<xmp/>"); // full-name form
        t.write("src/IMG_1.mp4", "unrelated"); // NOT a sidecar
        let dest_dir = t.path("out");

        let outcome = perform(&src, &dest_dir, SortMode::Move).expect("sort");

        assert_eq!(outcome.sidecars.len(), 2, "both conventions moved");
        assert_eq!(outcome.sidecar_failures, 0);
        assert!(
            dest_dir.join("IMG_1.txt").exists(),
            "the YOLO label followed"
        );
        assert!(dest_dir.join("IMG_1.jpg.xmp").exists());
        assert!(
            t.path("src/IMG_1.mp4").exists(),
            "an unrelated sibling stayed put"
        );
    }

    #[test]
    fn a_destination_collision_suffixes_the_image_and_keeps_sidecars_attached() {
        let t = TempTree::new("collide");
        let src = t.write("src/IMG_1.jpg", "second");
        t.write("src/IMG_1.txt", "second label");
        let dest_dir = t.path("out");
        t.write("out/IMG_1.jpg", "first"); // already filed an IMG_1.jpg earlier
        t.write("out/IMG_1.txt", "first label");

        let outcome = perform(&src, &dest_dir, SortMode::Move).expect("sort");

        assert_eq!(outcome.dest, dest_dir.join("IMG_1-1.jpg"));
        assert_eq!(
            std::fs::read_to_string(dest_dir.join("IMG_1.jpg")).expect("read"),
            "first",
            "the earlier file is untouched"
        );
        // The whole point: the label must follow its own image, not overwrite the other one.
        assert_eq!(
            std::fs::read_to_string(dest_dir.join("IMG_1-1.txt")).expect("read"),
            "second label"
        );
        assert_eq!(
            std::fs::read_to_string(dest_dir.join("IMG_1.txt")).expect("read"),
            "first label",
            "the earlier label is untouched"
        );
    }

    /// ⚠ REGRESSION (Codex review, 2026-08-03 — reproduced as real data loss before fixing).
    /// The destination holds `IMG_1.txt` but **no** `IMG_1.jpg`. The image alone would have
    /// found `IMG_1.jpg` free and its sidecar would then have been written straight over the
    /// existing label. The whole group must move aside together.
    #[test]
    fn an_incoming_sidecar_never_overwrites_one_already_at_the_destination() {
        let t = TempTree::new("sidecar_clobber");
        let src = t.write("src/IMG_1.jpg", "new pixels");
        t.write("src/IMG_1.txt", "NEW label");
        let dest_dir = t.path("out");
        t.write("out/IMG_1.txt", "OLD label"); // present; the IMAGE name is free

        let outcome = perform(&src, &dest_dir, SortMode::Move).expect("sort");

        assert_eq!(
            std::fs::read_to_string(dest_dir.join("IMG_1.txt")).expect("read"),
            "OLD label",
            "the label already at the destination survives"
        );
        assert_eq!(
            outcome.dest,
            dest_dir.join("IMG_1-1.jpg"),
            "the image moves aside even though its own name was free, so its label can follow"
        );
        assert_eq!(
            std::fs::read_to_string(dest_dir.join("IMG_1-1.txt")).expect("read"),
            "NEW label",
            "and the incoming label lands beside its own image"
        );
    }

    /// The mirror case: the IMAGE name is taken but the sidecar's is free. The group still
    /// moves as a unit, so the pair stays attached.
    #[test]
    fn the_group_moves_as_a_unit_when_only_the_image_name_collides() {
        let t = TempTree::new("image_clobber");
        let src = t.write("src/IMG_1.jpg", "new pixels");
        t.write("src/IMG_1.txt", "NEW label");
        let dest_dir = t.path("out");
        t.write("out/IMG_1.jpg", "old pixels");

        let outcome = perform(&src, &dest_dir, SortMode::Move).expect("sort");

        assert_eq!(outcome.dest, dest_dir.join("IMG_1-1.jpg"));
        assert_eq!(
            std::fs::read_to_string(dest_dir.join("IMG_1-1.txt")).expect("read"),
            "NEW label"
        );
    }

    /// Undo must not clobber a sidecar that reappeared at the source while the photo was away.
    #[test]
    fn undo_leaves_a_sidecar_that_came_back_while_the_photo_was_sorted() {
        let t = TempTree::new("undo_clobber");
        let src = t.write("src/a.jpg", "pixels");
        t.write("src/a.txt", "original label");
        let dest_dir = t.path("out");

        let outcome = perform(&src, &dest_dir, SortMode::Move).expect("sort");
        // An editor writes a NEW label at the source before the user undoes.
        t.write("src/a.txt", "freshly written label");

        undo_move(&src, &outcome.dest, &outcome.sidecars, &outcome.files).expect("undo");

        assert_eq!(
            std::fs::read_to_string(t.path("src/a.txt")).expect("read"),
            "freshly written label",
            "the newer file wins; undo must not restore the stale one over it"
        );
        assert!(src.exists(), "the image itself still came home");
    }

    /// Pictures that share a stem: each companion goes with the picture it belongs to.
    #[test]
    fn a_companion_stays_for_the_picture_it_belongs_to() {
        let folder = [
            "A.CR3",
            "A.JPG",
            "A.xmp",
            "A.JPG.xmp",
            "A.txt",
            "B.HEIC",
            "B.JPG",
            "B.MOV",
            "B.AAE",
            "C.JPG",
            "C.MOV",
            "C.xmp",
        ]
        .map(String::from);
        let taken = |image: &str| -> Vec<String> {
            let found = companions_in(image, &folder);
            found.into_iter().map(|c| c.name).collect()
        };
        assert_eq!(
            taken("A.JPG"),
            ["A.JPG.xmp", "A.txt"],
            "the RAW's edits stay with the RAW"
        );
        assert_eq!(taken("A.CR3"), ["A.txt", "A.xmp"]);
        assert!(taken("B.JPG").is_empty(), "the movie is the HEIC's");
        assert_eq!(taken("B.HEIC"), ["B.AAE", "B.MOV"]);
        assert_eq!(
            taken("C.JPG"),
            ["C.MOV", "C.xmp"],
            "alone, a JPEG takes its own"
        );
    }

    /// End to end on real files: sorting a Live Photo's still takes its `.MOV` along, and a
    /// video takes its qualified subtitle. Neither was true before 2026-08-03 — the still was
    /// filed alone and the Live Photo silently broke.
    #[test]
    fn perform_takes_a_live_photo_and_a_subtitle_along() {
        let t = TempTree::new("companions");
        let still = t.write("src/IMG_9.HEIC", "still");
        t.write("src/IMG_9.MOV", "motion"); // the Live Photo's motion component
        t.write("src/IMG_9.mp4", "unrelated clip"); // NOT a companion
        let dest = t.path("out");

        let outcome = perform(&still, &dest, SortMode::Move).expect("sort the still");

        assert!(
            dest.join("IMG_9.MOV").exists(),
            "the motion component followed"
        );
        assert!(!still.exists());
        assert!(
            t.path("src/IMG_9.mp4").exists(),
            "the same-stem mp4 is a separate item and stays"
        );
        assert_eq!(outcome.sidecars.len(), 1);

        let movie = t.write("src/film.mkv", "video");
        t.write("src/film.en.forced.srt", "subs");
        let outcome = perform(&movie, &dest, SortMode::Move).expect("sort the video");
        assert!(
            dest.join("film.en.forced.srt").exists(),
            "the qualified subtitle followed, tokens intact"
        );
        assert_eq!(outcome.sidecars.len(), 1);
    }

    #[test]
    fn a_denied_rename_does_not_copy_and_delete() {
        let t = TempTree::new("denied");
        let src = t.write("src/a.jpg", "pixels");
        let dst = t.path("src/b.jpg");
        let result = move_file_with(
            &src,
            &dst,
            |_, _| Err(std::io::ErrorKind::PermissionDenied.into()),
            copy_whole,
            |a| std::fs::remove_file(a),
        );
        assert!(result.is_err());
        assert!(src.exists() && !dst.exists());
    }

    #[test]
    fn move_file_falls_back_to_copy_when_the_rename_cannot_cross() {
        let t = TempTree::new("exdev");
        let src = t.write("src/a.jpg", "bytes");
        let dst = t.path("out/a.jpg");
        std::fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");

        // Force the cross-volume path without needing a second filesystem.
        let out = move_file_with(
            &src,
            &dst,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            copy_whole,
            |a| std::fs::remove_file(a),
        );

        assert!(out.is_ok(), "the copy fallback carried it: {out:?}");
        assert!(!src.exists(), "the source was removed after a good copy");
        assert_eq!(std::fs::read_to_string(&dst).expect("read"), "bytes");
    }

    /// Edited while it was on its way to another disk: the newer version is the original.
    #[test]
    fn an_original_edited_during_the_copy_is_kept() {
        let t = TempTree::new("edited");
        let src = t.write("src/a.jpg", "old");
        let dst = t.path("out/a.jpg");
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        let out = move_file_with(
            &src,
            &dst,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            |from, to| {
                let there = copy_whole(from, to)?;
                std::fs::write(from, "newer").map_err(|e| e.to_string())?;
                Ok(there)
            },
            |a| std::fs::remove_file(a),
        );
        assert_eq!(out.map(|o| o.0), Ok(SortMode::Copy));
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "newer");
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), "old");
    }

    #[test]
    fn flint3_move_destination_swapped_before_first_stamp() {
        let t = TempTree::new("arrival_swapped");
        let src = t.write("src/a.jpg", "one");
        let dst = t.path("out/a.jpg");
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        let result = move_file_with(
            &src,
            &dst,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            |from, to| {
                let there = copy_whole(from, to)?;
                let copy = FileStamp::of(to).unwrap();
                // A synchroniser publishes different three-byte contents at the fresh path.
                let external = t.write("out/incoming.tmp", "two");
                std::fs::rename(external, to).unwrap();
                assert!(!FileStamp::is_still(to, Some(copy)));
                Ok(there)
            },
            |p| std::fs::remove_file(p),
        );
        assert_eq!(std::fs::read(&dst).unwrap(), b"two");
        assert!(
            src.is_file(),
            "neither path holds the original bytes: {result:?}"
        );
    }

    /// Only files travel with a photo, never a folder that happens to be called `a.txt`.
    #[test]
    fn a_folder_is_not_a_companion() {
        let t = TempTree::new("folder");
        let src = t.write("src/a.jpg", "pixels");
        let label = t.write("src/a.json", "label");
        let inside = t.write("src/a.txt/other.jpg", "pixels");
        let out = perform(&src, &t.path("out"), SortMode::Move).unwrap();
        assert_eq!(out.sidecars.len(), 1);
        assert!(!label.exists() && inside.exists());
    }

    #[test]
    fn move_file_never_removes_the_source_when_the_copy_fails() {
        let t = TempTree::new("nocopy");
        let src = t.write("src/a.jpg", "bytes");
        // A destination directory that does not exist → the copy fails.
        let dst = t.path("nope/deeper/a.jpg");

        let out = move_file_with(
            &src,
            &dst,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            copy_whole,
            |a| std::fs::remove_file(a),
        );

        assert!(out.is_err(), "reports the copy's own error");
        assert!(src.exists(), "the user's file is still there");
    }

    #[test]
    fn a_move_whose_original_stays_is_reported_as_a_copy() {
        let t = TempTree::new("locked");
        let src = t.write("card/a.jpg", "bytes");
        let dst = t.path("a.jpg");
        let out = move_file_with(
            &src,
            &dst,
            |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
            copy_whole,
            |_| Err(std::io::ErrorKind::PermissionDenied.into()),
        );
        assert_eq!(out.map(|o| o.0), Ok(SortMode::Copy));
        assert!(src.exists() && dst.exists());
    }

    /// A copy gets its real name only once all of it is there, and never replaces a file.
    #[test]
    fn a_copy_that_fails_leaves_nothing_behind() {
        let t = TempTree::new("whole");
        let taken = t.write("out/taken.jpg", "someone else's");
        let src = t.write("src/a.jpg", "bytes");
        assert!(copy_whole(&src, &taken).is_err());
        assert!(copy_whole(&t.path("src/gone.jpg"), &t.path("out/gone.jpg")).is_err());
        assert_eq!(
            std::fs::read_to_string(&taken).expect("read"),
            "someone else's"
        );
        assert_eq!(std::fs::read_dir(t.path("out")).expect("list").count(), 1);
    }

    #[test]
    fn a_copy_keeps_the_date_and_works_on_a_read_only_original() {
        let t = TempTree::new("date");
        let src = t.write("src/a.jpg", "bytes");
        let day = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        let file = std::fs::File::options()
            .write(true)
            .open(&src)
            .expect("open");
        file.set_modified(day).expect("date");
        drop(file);
        let writable = std::fs::metadata(&src).expect("meta").permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&src, locked).expect("lock");

        let out = perform(&src, &t.path("out"), SortMode::Copy).expect("sort");

        let copied = std::fs::metadata(&out.dest).expect("meta");
        assert_eq!(copied.len(), 5);
        // Linux can't set the date on a read-only copy.
        #[cfg(not(target_os = "linux"))]
        assert_eq!(copied.modified().expect("date"), day);
        for file in [&src, &out.dest] {
            std::fs::set_permissions(file, writable.clone()).expect("unlock");
        }
        std::fs::remove_file(&out.dest).expect("again, from a normal original");
        let out = perform(&src, &t.path("out"), SortMode::Copy).expect("sort");
        let copied = std::fs::metadata(&out.dest).expect("meta");
        assert_eq!(copied.modified().expect("date"), day);
    }

    // ── Undoing a copy ────────────────────────────────────────────────────────────────────

    /// `a.jpg` and its label, copied into `out`.
    fn copied(t: &TempTree) -> (PathBuf, SortOutcome) {
        let src = t.write("src/a.jpg", "pixels");
        t.write("src/a.txt", "label");
        let outcome = perform(&src, &t.path("out"), SortMode::Copy).expect("sort");
        assert_eq!(outcome.files.len(), 2);
        (src, outcome)
    }

    #[test]
    fn undoing_a_copy_sends_what_it_made_to_the_trash() {
        let t = TempTree::new("undo_copy");
        let (_, outcome) = copied(&t);
        let trashed = std::cell::RefCell::new(Vec::new());
        undo_copy(&outcome.files, |path| {
            trashed.borrow_mut().push(path.to_path_buf());
            Ok(())
        })
        .expect("undo");
        let out = t.path("out");
        assert_eq!(*trashed.borrow(), [out.join("a.jpg"), out.join("a.txt")]);
    }

    #[test]
    fn undoing_a_copy_keeps_it_all_once_any_of_it_was_edited() {
        for edited in ["out/a.jpg", "out/a.txt"] {
            let t = TempTree::new("undo_edited");
            let (_, outcome) = copied(&t);
            t.write(edited, "hours of retouching");
            let result = undo_copy(&outcome.files, |_| panic!("nothing may be trashed"));
            assert_eq!(result, Err(UndoError::Changed), "{edited}");
            assert!(t.path("out/a.jpg").exists() && t.path("out/a.txt").exists());
        }
    }

    #[test]
    fn with_no_trash_a_copy_is_removed_only_while_its_original_is_unchanged() {
        let no_trash = |_: &Path| Err(NotTrashed::NoBin("no Trash here".to_string()));
        let t = TempTree::new("undo_no_trash");
        let (src, outcome) = copied(&t);
        undo_copy(&outcome.files, no_trash).expect("undo");
        assert!(!t.path("out/a.jpg").exists() && src.exists());

        let (src, outcome) = copied(&t);
        std::fs::remove_file(&src).expect("the original goes");
        assert!(undo_copy(&outcome.files, no_trash).is_err());
        assert!(t.path("out/a.jpg").exists(), "the last copy is kept");
    }

    /// The Trash is there, and it didn't work: somebody stopped it, or another program has the file open. That's no permission to delete anything for good.
    #[test]
    fn undo_deletes_for_good_only_the_very_copy() {
        let no_trash = |_: &Path| Err(NotTrashed::NoBin("no Trash here".to_string()));
        // The drive was away and came back as another one, and there's another file, just as large and just as old. Or it never says which file is which.
        for as_known in [FileStamp::on_another_drive, FileStamp::without_a_number] {
            let t = TempTree::new("undo_other_drive");
            let (src, out) = (t.write("src/a.jpg", "untouched"), t.path("out/a.jpg"));
            t.write("out/a.jpg", "untouched");
            let mut filed = SortedFile::new(&src, FileStamp::of(&src), &out, FileStamp::of(&out));
            filed.to_stamp = filed.to_stamp.map(as_known);
            std::fs::rename(&out, t.path("out/kept.jpg")).unwrap();
            t.write("out/a.jpg", "unrelated");
            filed.to_stamp.unwrap().give_time_to(&out);
            assert!(undo_copy(&[filed], no_trash).is_err());
            assert_eq!(std::fs::read_to_string(&out).unwrap(), "unrelated");
        }
    }

    /// Windows was stopped while it deleted, on a stick. That's no permission either.
    #[test]
    fn a_copy_stays_when_the_delete_was_stopped() {
        let t = TempTree::new("undo_stopped_stick");
        let (_, outcome) = copied(&t);
        let stopped = |_: &Path| Err(NotTrashed::Stopped("the delete was stopped".into()));
        assert!(undo_copy(&outcome.files, stopped).is_err());
        assert!(outcome.files.iter().all(|f| f.to.exists()));
    }

    /// Something else is there now, just as large and as old.
    fn another_one(at: &Path, bytes: &str) {
        let was = FileStamp::of(at).unwrap();
        std::fs::rename(at, at.with_file_name("away")).unwrap();
        std::fs::write(at, bytes).unwrap();
        was.give_time_to(at);
        assert!(was.looks_like(FileStamp::of(at).unwrap()));
    }

    /// Another program puts something else into the copy's place in the very moment that it gets its name (Flint, 2026-12-30). The original stays, and Undo leaves the
    /// stranger alone. With the same bytes in it nothing is lost.
    #[test]
    fn a_stranger_is_never_taken_for_the_copy() {
        for (bytes, same) in [("UNIQUE bytes", false), ("unique bytes", true)] {
            let t = TempTree::new("stranger");
            let (src, dst) = (t.write("src/a.jpg", "unique bytes"), t.path("out/a.jpg"));
            std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
            let come_in = |dst: &Path| {
                let dst = dst.to_path_buf();
                NAMED.set(Some(Box::new(move || another_one(&dst, bytes))));
            };
            come_in(&dst);
            let crosses = |_: &Path, _: &Path| Err(std::io::ErrorKind::CrossesDevices.into());
            let moved =
                move_file_with(&src, &dst, crosses, copy_whole, |p| std::fs::remove_file(p));
            assert_eq!((moved.is_ok(), src.exists()), (same, !same));
            assert_eq!(std::fs::read_to_string(&dst).unwrap(), bytes);

            let src = t.write("src/b.jpg", "unique bytes");
            come_in(&t.path("out/b.jpg"));
            let copied = perform(&src, &t.path("out"), SortMode::Copy).unwrap();
            assert_eq!(copied.files[0].to_stamp.is_some(), same);
        }
    }

    /// To a stick or a card and back, on a real one (a disk image): the original goes, Undo knows what it put there, and nobody has to read all of it again to be sure.
    #[test]
    #[ignore = "makes disk images, on the Mac"]
    #[cfg(target_os = "macos")]
    fn a_card_says_which_file_it_is() {
        use crate::folder_work::tests::{moves, undoes};
        let run = |args: &[&str]| {
            let done = std::process::Command::new("hdiutil").args(args).status();
            assert!(done.unwrap().success(), "{args:?}");
        };
        for fs in ["MS-DOS FAT32", "ExFAT", "HFS+", "APFS"] {
            let t = TempTree::new("card");
            let (image, card) = (t.path("card.dmg"), t.path("card"));
            std::fs::create_dir_all(&card).unwrap();
            let (image, at) = (image.to_str().unwrap(), card.to_str().unwrap());
            run(&[
                "create", "-quiet", "-size", "64m", "-fs", fs, "-volname", "CARD", image,
            ]);
            run(&["attach", "-quiet", "-nobrowse", "-mountpoint", at, image]);
            let done = std::panic::catch_unwind(|| {
                COMPARED.set(0);
                let src = t.write("src/a.jpg", "unique bytes");
                let there = perform(&src, &card, SortMode::Move).unwrap();
                assert!(!src.exists() && there.files[0].to_stamp.is_some(), "{fs}");
                let to = card.join("a.jpg");
                let mode = undo_move(&src, &to, &[], &there.files);
                let (mode, _, stayed) = mode.unwrap();
                assert_eq!((mode, stayed), (SortMode::Move, 0), "{fs}");
                assert!(src.exists() && !to.exists(), "{fs}");
                t.write("trip/in/b.jpg", "one");
                t.write("trip/c.jpg", "two");
                let trip = t.path("trip");
                let done = moves(&trip, &card.join("trip"));
                assert!(
                    !trip.exists() && card.join("trip/in/b.jpg").is_file(),
                    "{fs}"
                );
                undoes(&card.join("trip"), &done);
                assert!(!card.join("trip").exists(), "{fs}");
                assert_eq!(COMPARED.get(), 0, "{fs}");
            });
            run(&["detach", "-quiet", "-force", at]);
            done.unwrap();
        }
    }

    /// Nothing goes along that has a row of its own in the list (the owner, 2026-12-31). So once Blaze can show one of these, it's a file like any other, and has to leave
    /// these lists. Two are left out of the list beside what they belong to: a Live Photo's movie, and a song's karaoke graphics.
    #[test]
    fn what_goes_along_has_no_row_of_its_own() {
        use std::ffi::OsStr;
        let _on = crate::audio::force(true);
        for ending in SIDECAR_EXTS.iter().chain(SONG_EXTS) {
            let of = |name: String| Path::new("/music").join(name);
            if crate::karaoke::is_graphics(&format!("a.{ending}")) {
                let both = vec![of("a.mp3".into()), of(format!("a.{ending}"))];
                let listed = crate::scan::dedup_companions(both, None);
                assert_eq!(listed, [of("a.mp3".into())], ".{ending}");
                continue;
            }
            // A text with the name of a picture or a song beside it isn't listed (`text_file::beside`).
            let owner = if SONG_EXTS.contains(ending) {
                "a.mp3"
            } else {
                "a.jpg"
            };
            let name = format!("a.{ending}");
            let beside =
                crate::text_file::beside::Beside::of(None, [owner, &name].iter().map(OsStr::new));
            if beside
                .is_some_and(|b| b.is(OsStr::new(&name)) == crate::text_file::beside::Here::Sidecar)
            {
                continue;
            }
            let shown = crate::video::classify_library_file(Path::new(&name));
            assert!(
                shown.is_none(),
                ".{ending} is shown, so nothing may take it along"
            );
        }
    }

    #[test]
    fn bytes_are_compared_to_the_last_one() {
        let t = TempTree::new("bytes");
        let long = "x".repeat((1 << 20) + 5);
        let a = t.write("a", &long);
        let last = format!("{}y", &long[1..]);
        for (other, same) in [
            (long.as_str(), true),
            (last.as_str(), false),
            (&long[1..], false),
        ] {
            assert_eq!(same_bytes(&a, &t.write("b", other)).unwrap(), same);
        }
        assert!(same_bytes(&a, &t.path("none")).is_err());
    }

    /// Between two drives. A program that keeps folders alike takes the copy away, or puts something else there, before the original goes.
    #[test]
    fn the_original_stays_when_its_copy_doesnt() {
        type Change = (&'static str, fn(&Path));
        // Flint's, 2026-12-30: just as large and as old, but it's another one.
        let done_to_it: [Change; 4] = [
            ("gone", |to| std::fs::remove_file(to).unwrap()),
            ("cut short", |to| std::fs::write(to, "uni").unwrap()),
            ("edited", |to| std::fs::write(to, "UNIQUE bytes").unwrap()),
            ("another", |to| another_one(to, "UNIQUE bytes")),
        ];
        for (what, change) in done_to_it {
            let t = TempTree::new("move_copy_gone");
            let (src, dst) = (t.write("src/a.jpg", "unique bytes"), t.path("out/a.jpg"));
            std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
            let result = move_file_with(
                &src,
                &dst,
                |_, _| Err(std::io::ErrorKind::CrossesDevices.into()),
                |from, to| {
                    let there = copy_whole(from, to)?;
                    change(to);
                    Ok(there)
                },
                |p| std::fs::remove_file(p),
            );
            assert_eq!(result, Err(COPY_GONE.into()), "{what}");
            assert_eq!(std::fs::read_to_string(&src).unwrap(), "unique bytes");
        }
    }

    fn read_only(path: &Path, on: bool) {
        let mut rights = std::fs::metadata(path).unwrap().permissions();
        rights.set_readonly(on);
        std::fs::set_permissions(path, rights).unwrap();
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A read-only photo moved to another drive arrives under one name, still read-only, and nothing is left beside it; the
    /// way back is the same (Armin, 2026-12-31: `name.blaze-sort-….tmp` stayed for good, one file with two names).
    #[test]
    fn a_read_only_photo_moves_to_another_drive_and_back_under_one_name() {
        let t = TempTree::new("read_only_move");
        let src = t.write("src/a.jpg", "pixels");
        let dst = t.path("out/a.jpg");
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        read_only(&src, true);
        let crosses = |_: &Path, _: &Path| Err(std::io::ErrorKind::CrossesDevices.into());
        let moved = move_file_with(&src, &dst, crosses, copy_whole, remove_even_read_only);
        assert!(moved.is_ok(), "{moved:?}");
        assert!(!src.exists(), "the original went");
        assert_eq!(
            names_in(&t.path("out")),
            ["a.jpg"],
            "one name, nothing beside it"
        );
        assert!(
            std::fs::metadata(&dst).unwrap().permissions().readonly(),
            "still read-only"
        );
        let back = move_file_with(&dst, &src, crosses, copy_whole, remove_even_read_only);
        assert!(back.is_ok(), "{back:?}");
        assert_eq!(names_in(&t.path("out")), Vec::<String>::new());
        assert_eq!(names_in(&t.path("src")), ["a.jpg"]);
        assert!(
            std::fs::metadata(&src).unwrap().permissions().readonly(),
            "its mark came back with it"
        );
        read_only(&src, false);
    }

    /// Where a file can't be removed because its folder says no, its own rights stay as they are, also for a moment.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_says_no_changes_nothing_about_its_file() {
        use std::os::unix::fs::PermissionsExt;
        let t = TempTree::new("folder_says_no");
        let file = t.write("kept/a.jpg", "pixels");
        let set = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        set(&file, 0o440);
        let before = std::fs::metadata(&file).unwrap();
        set(&t.path("kept"), 0o500);
        let refused = remove_even_read_only(&file);
        let after = std::fs::metadata(&file);
        set(&t.path("kept"), 0o700);
        if refused.is_ok() {
            return; // as root, nothing says no
        }
        use std::os::unix::fs::MetadataExt;
        let after = after.unwrap();
        assert_eq!(
            (after.mode(), after.ctime_nsec()),
            (before.mode(), before.ctime_nsec())
        );
    }

    /// Undo of a copy takes back its own read-only copy, after the same check of what it is, and leaves nothing behind.
    #[test]
    fn undo_takes_back_a_read_only_copy() {
        let t = TempTree::new("read_only_copy");
        let src = t.write("src/a.jpg", "pixels");
        read_only(&src, true);
        let out = t.path("out/a.jpg");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        let before = FileStamp::of(&src);
        let there = copy_whole(&src, &out).unwrap();
        assert_eq!(
            names_in(&t.path("out")),
            ["a.jpg"],
            "one name, nothing beside it"
        );
        assert!(std::fs::metadata(&out).unwrap().permissions().readonly());
        let filed = SortedFile::new(&src, before, &out, there);
        let result = undo_copy(&[filed], |_| Err(NotTrashed::NoBin("no bin".into())));
        assert_eq!(result, Ok(()));
        assert_eq!(names_in(&t.path("out")), Vec::<String>::new());
        assert!(src.exists() && std::fs::metadata(&src).unwrap().permissions().readonly());
        read_only(&src, false);
    }

    #[test]
    fn a_copy_stays_when_the_trash_only_failed() {
        let t = TempTree::new("undo_stopped");
        let (_, outcome) = copied(&t);
        let stopped = |_: &Path| Err(NotTrashed::Failed("the delete was stopped".into()));
        let undone = undo_copy(&outcome.files, stopped);
        assert_eq!(
            undone,
            Err(UndoError::Failed("the delete was stopped".into()))
        );
        assert!(t.path("out/a.jpg").exists() && t.path("out/a.txt").exists());
        // And it can be tried again.
        undo_copy(&outcome.files, |path| {
            std::fs::remove_file(path).map_err(|e| NotTrashed::Failed(e.to_string()))
        })
        .expect("undo");
        assert!(!t.path("out/a.jpg").exists());
    }

    #[test]
    fn a_full_disk_is_said_in_words() {
        let full = std::io::Error::from_raw_os_error(if cfg!(windows) { 112 } else { 28 });
        assert_eq!(reason(&io_text(full)), Some("The disk is full."));
        let other = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(reason(&io_text(other)), None);
    }

    /// The label is edited while the Trash is still busy with the photo.
    #[test]
    fn undoing_a_copy_keeps_a_label_edited_meanwhile() {
        let t = TempTree::new("undo_meanwhile");
        let (_, outcome) = copied(&t);
        let undone = undo_copy(&outcome.files, |path| {
            assert!(path.ends_with("a.jpg"), "only the photo");
            t.write("out/a.txt", "hours of retouching");
            std::fs::remove_file(path).map_err(|e| NotTrashed::Failed(e.to_string()))
        });
        assert_eq!(undone, Err(UndoError::Changed));
        let label = std::fs::read_to_string(t.path("out/a.txt")).unwrap();
        assert_eq!(label, "hours of retouching");
    }

    /// A rotation that's saved and then undone puts a new file in place of the old one, twice. The move from before it can still be undone.
    #[test]
    fn an_edit_of_our_own_that_is_undone_isnt_somebody_elses() {
        let t = TempTree::new("restamp");
        let src = t.write("src/a.jpg", "pixels");
        let mut outcome = perform(&src, &t.path("out"), SortMode::Move).expect("sort");
        let was = FileStamp::of(&outcome.dest);
        t.write("out/new.jpg", "pixels");
        std::fs::rename(t.path("out/new.jpg"), &outcome.dest).unwrap();
        let undo = |files: &[SortedFile]| undo_move(&src, &outcome.dest, &[], files);
        assert_eq!(undo(&outcome.files), Err(UndoError::Changed));
        let now = FileStamp::of(&outcome.dest);
        for f in &mut outcome.files {
            f.restamp(&outcome.dest, was, now);
        }
        undo(&outcome.files).expect("undo");
        assert!(src.is_file());
    }

    /// The original was saved over while a big file was on its way: it isn't what was copied, so
    /// it's no reason to remove the copy for good.
    #[test]
    fn the_original_is_remembered_as_it_was_before_the_copy() {
        let t = TempTree::new("late_stamp");
        let src = t.write("src/a.jpg", "old");
        let before = FileStamp::of(&src);
        let copy = t.write("out/a.jpg", "old");
        t.write("src/a.jpg", "another photo");
        let filed = [SortedFile::new(&src, before, &copy, FileStamp::of(&copy))];
        let no_trash = |_: &Path| Err(NotTrashed::NoBin("no Trash here".to_string()));
        assert_eq!(undo_copy(&filed, no_trash), Err(UndoError::OnlyOne));
        assert!(copy.exists());
    }

    /// Undoing a move brings back what the move put there, never a file that took its place.
    #[test]
    fn undoing_a_move_leaves_a_replacement_where_it_is() {
        for replaced in ["out/a.jpg", "out/a.txt"] {
            let t = TempTree::new("undo_replaced");
            let src = t.write("src/a.jpg", "pixels");
            t.write("src/a.txt", "label");
            let out = perform(&src, &t.path("out"), SortMode::Move).unwrap();
            t.write(replaced, "somebody else's");
            let undone = undo_move(&src, &out.dest, &out.sidecars, &out.files);
            let photo = replaced == "out/a.jpg";
            assert_eq!(undone == Err(UndoError::Changed), photo);
            assert_eq!(src.exists(), !photo);
            let left = std::fs::read_to_string(t.path(replaced)).unwrap();
            assert_eq!(left, "somebody else's");
        }
    }

    /// A memory card keeps times to two seconds. A photo that comes back from one is still the
    /// photo that left, so undoing an earlier change to it has to recognize it.
    #[test]
    fn a_photo_back_from_a_memory_card_has_its_own_time_again() {
        let t = TempTree::new("card_time");
        let src = t.write("src/a.jpg", "pixels");
        t.write("src/a.xmp", "edits");
        let before = [src.clone(), t.path("src/a.xmp")].map(|p| (p.clone(), FileStamp::of(&p)));
        let mut out = perform(&src, &t.path("out"), SortMode::Move).unwrap();
        let card_time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1 << 30);
        for file in &mut out.files {
            let arrived = std::fs::File::options().write(true).open(&file.to).unwrap();
            arrived.set_modified(card_time).unwrap();
            file.to_stamp = FileStamp::of(&file.to);
        }
        undo_move(&src, &out.dest, &out.sidecars, &out.files).unwrap();
        for (path, stamp) in before {
            assert_eq!(FileStamp::of(&path), stamp);
        }
    }

    /// A photo replaced while it waited its turn isn't the one that was on screen.
    #[test]
    fn a_photo_replaced_while_it_waited_is_not_moved() {
        for (mode, replaced, sorted) in [
            (SortMode::Move, true, false),
            (SortMode::Move, false, true),
            (SortMode::Copy, true, true),
        ] {
            let t = TempTree::new("replaced_waiting");
            let src = t.write("src/a.jpg", "pixels");
            let seen = FileStamp::of(&src);
            if replaced {
                t.write("src/a.jpg", "another photo");
            }
            let work = SortWork::File(SortJob {
                asked: None,
                along: Along::default(),
                makes_folder: true,
                name: None,
                batch: None,
                undo_place: 0,
                index: Some(0),
                src: src.clone(),
                dest_dir: t.path("out"),
                mode,
                slot_label: String::new(),
                seen,
            });
            let SortDone::Filed(_, result) = work.run(&Default::default()) else {
                panic!("filed")
            };
            assert_eq!(result.is_ok(), sorted, "{mode:?} {replaced}");
            // Refused at the last moment, with everything else ready.
            assert!(t.path("out").is_dir());
            assert_eq!(src.exists(), mode == SortMode::Copy || !sorted);
        }
    }

    /// Whatever the first file says when its drive goes, it's the drive. With the folders there, what it said stays.
    #[test]
    fn a_lost_drive_is_never_another_program() {
        let t = TempTree::new("not_another_program");
        let src = t.write("stick/from/a.jpg", "pixels");
        t.write("stick/to/b.jpg", "pixels");
        let folders = [t.path("stick/from"), t.path("stick/to")];
        let now = |why: &str| gone_meanwhile(why, &folders, Some(&src));
        for why in [CHANGED, GONE, "input/output error"] {
            assert_eq!(now(why), None, "{why}");
        }
        std::fs::remove_file(&src).unwrap();
        for why in [CHANGED, GONE, "input/output error"] {
            assert_eq!(now(why), Some((GONE, vec![])), "{why}");
        }
        assert_eq!(now(TAKEN), None);
        std::fs::rename(t.path("stick"), t.path("pulled out")).unwrap();
        for why in [CHANGED, GONE, NO_FOLDER, "input/output error"] {
            let why = format!("{why} /some/where: os error 5");
            assert_eq!(now(&why), Some((DRIVE_GONE, folders.to_vec())), "{why}");
        }
        assert_eq!(now(TAKEN), None, "that was known before it went");
        assert_eq!(now(crate::copying::STOPPED), None, "somebody pressed Esc");
        // Only where it comes from.
        std::fs::create_dir_all(&folders[1]).unwrap();
        assert_eq!(now(CHANGED), Some((SOURCE_GONE, folders[..1].to_vec())));
    }

    #[test]
    fn the_queue_notes_the_photo_at_the_press() {
        let t = TempTree::new("noted");
        let src = t.write("src/a.jpg", "pixels");
        let stamp = FileStamp::of(&src);
        let mut queue = SortQueue::new();
        assert!(queue.submit(SortWork::File(SortJob {
            asked: None,
            along: Along::default(),
            batch: None,
            undo_place: 0,
            index: Some(0),
            src,
            dest_dir: t.path("out"),
            mode: SortMode::Move,
            makes_folder: true,
            name: None,
            slot_label: String::new(),
            seen: None,
        })));
        let done = queue.done.recv_timeout(std::time::Duration::from_secs(10));
        let Ok((_, SortDone::Filed(job, result))) = done else {
            panic!("filed")
        };
        assert!(stamp.is_some() && job.seen == stamp);
        assert!(result.is_ok());
    }

    /// Waiting its turn behind a big copy, the photo's name can end up on something else.
    #[test]
    fn a_folder_in_the_photos_place_is_not_sorted() {
        let t = TempTree::new("folder_instead");
        let inside = t.write("src/a.jpg/other.jpg", "pixels");
        assert!(perform(&t.path("src/a.jpg"), &t.path("out"), SortMode::Move).is_err());
        assert!(inside.exists());
    }

    #[test]
    fn perform_reports_a_destination_it_cannot_create() {
        let t = TempTree::new("baddest");
        let src = t.write("src/a.jpg", "bytes");
        // A *file* stands where the destination folder would go.
        let blocker = t.write("blocked", "not a folder");

        let out = perform(&src, &blocker, SortMode::Move);

        assert!(out.is_err(), "a create_dir_all failure is reported");
        assert!(src.exists(), "and nothing was moved");
    }

    /// Two ways to write a path are one file here as well, as they are for [`Path`] (Armin, 2027-01-01: on Windows a `/` made them two).
    #[test]
    fn what_has_a_row_is_known_however_its_path_is_written() {
        let root = std::env::temp_dir().join("photos");
        let row = root.join("a.xmp");
        let along = Along::beside(&[root.join("a.jpg")], [row.as_path()].into_iter());
        let text = row.to_string_lossy();
        let doubled = text.replace(
            std::path::MAIN_SEPARATOR,
            &std::path::MAIN_SEPARATOR_STR.repeat(2),
        );
        let other = text.replace(std::path::MAIN_SEPARATOR, "/");
        let capitals = root.join("A.XMP");
        for path in [
            text.as_ref(),
            &other,
            &format!("{}{}", &text[..1], &doubled[2..]),
        ] {
            if Path::new(path) == row {
                assert!(!along.takes(Path::new(path)), "{path}");
            }
        }
        let one_file = cfg!(any(windows, target_os = "macos"));
        assert_eq!(!along.takes(&capitals), one_file);
        assert!(along.takes(&root.join("a.json")));
    }

    /// All Files lists a photo and its settings, both are selected, and one of the names is taken there. They keep one name: beside a stranger's `.xmp` the photo would get the
    /// stranger's edits.
    #[test]
    fn what_was_chosen_together_keeps_one_name() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        for folder in [&a, &b] {
            std::fs::create_dir_all(folder).unwrap();
        }
        for name in ["IMG_1.jpg", "IMG_1.xmp", "IMG_1.txt"] {
            std::fs::write(a.join(name), "mine").unwrap();
        }
        std::fs::write(b.join("IMG_1.xmp"), "a stranger's").unwrap();
        let src = a.join("IMG_1.jpg");
        let chosen = [src.clone(), a.join("IMG_1.xmp")];
        let seen = FileStamp::of(&src);
        let out = file_photo(&src, &b, SortMode::Move, seen, None, &Along::only(&chosen)).unwrap();
        assert_eq!(out.dest, b.join("IMG_1-1.jpg"));
        let text = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        assert_eq!(text(b.join("IMG_1-1.xmp")), "mine");
        assert_eq!(text(b.join("IMG_1.xmp")), "a stranger's");
        assert!(a.join("IMG_1.txt").is_file(), "nobody has chosen that one");
        // Alone it goes alone.
        std::fs::write(a.join("IMG_2.jpg"), "x").unwrap();
        std::fs::write(a.join("IMG_2.xmp"), "x").unwrap();
        let src = a.join("IMG_2.jpg");
        let seen = FileStamp::of(&src);
        file_photo(&src, &b, SortMode::Move, seen, None, &Along::only(&[])).unwrap();
        assert!(a.join("IMG_2.xmp").is_file());
        for (name, is) in [
            ("a.xmp", true),
            ("a.MOV", true),
            ("a.srt", true),
            ("a.jpg", false),
        ] {
            assert_eq!(may_belong(Path::new(name)), is, "{name}");
        }
    }

    /// Locked in Finder. The copy was locked before it had its name, so it never got one, and nobody could remove it either.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_locked_file_can_be_copied() {
        use std::os::macos::fs::MetadataExt;
        let t = tempfile::tempdir().unwrap();
        let (from, to) = (t.path().join("from"), t.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        let src = from.join("a.jpg");
        std::fs::write(&src, "pixels").unwrap();
        let lock = |on: &str, p: &Path| {
            let done = std::process::Command::new("chflags")
                .args(["-R", on])
                .arg(p)
                .status();
            assert!(done.unwrap().success());
        };
        lock("uchg", &src);
        let there = to.join("moved.jpg");
        let other_drive = |_: &Path, _: &Path| Err(std::io::ErrorKind::CrossesDevices.into());
        let moved = move_file_with(&src, &there, other_drive, copy_whole, |p| {
            std::fs::remove_file(p)
        });
        assert!(moved.unwrap_err().starts_with(LOCKED) && !there.exists());
        let out = file_photo(
            &src,
            &to,
            SortMode::Copy,
            FileStamp::of(&src),
            None,
            &Along::default(),
        );
        let there: Vec<_> = std::fs::read_dir(&to)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        let flags = std::fs::metadata(to.join("a.jpg")).map(|m| m.st_flags() & libc::UF_IMMUTABLE);
        // Half of a copy with such a file in it can be taken away.
        let half = t.path().join("half");
        std::fs::create_dir(&half).unwrap();
        std::fs::write(half.join("b.jpg"), "x").unwrap();
        lock("uchg", &half);
        crate::copying::take_away(&half);
        let gone = !half.exists();
        lock("nouchg", t.path());
        assert_eq!(out.unwrap().dest, to.join("a.jpg"));
        assert_eq!(there, ["a.jpg"], "nothing else stays");
        assert_ne!(flags.unwrap(), 0, "and the copy is locked, as in Finder");
        assert!(gone);
    }

    /// The day it was made is the only date that a scan has. After a move to another drive it was the day of the move.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_day_it_was_made_goes_along() {
        use std::os::macos::fs::FileTimesExt;
        use std::time::{Duration, SystemTime};
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a.jpg"), t.path().join("b.jpg"));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let day = SystemTime::UNIX_EPOCH + Duration::from_secs(1_262_304_000);
        let times = std::fs::FileTimes::new().set_modified(day).set_created(day);
        std::fs::File::open(&a).unwrap().set_times(times).unwrap();
        crate::copying::made_when(&std::fs::metadata(&a).unwrap(), &b);
        assert_eq!(std::fs::metadata(&b).unwrap().created().unwrap(), day);
        let (from, to) = (t.path().join("from"), t.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        let run = |c: &str, a: &[&str], p: &Path| {
            let out = std::process::Command::new(c)
                .args(a)
                .arg(p)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run("xattr", &["-w", "com.example.tag", "red"], &from);
        run("chflags", &["hidden"], &from);
        crate::copying::like_the_folder(&from, &to);
        assert_eq!(run("xattr", &["-p", "com.example.tag"], &to), "red");
        assert_eq!(run("stat", &["-f", "%Sf"], &to), "hidden");
    }

    /// Another program has the file open. Blaze said that the drive has no Trash, and offered to delete it for good.
    #[test]
    fn a_file_in_use_is_never_offered_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        std::fs::write(&path, "x").unwrap();
        let why = |how: NotTrashed| {
            let mut job = TrashJob {
                index: None,
                seen: FileStamp::of(&path),
                path: path.clone(),
                permanent: false,
                held: false,
                movie: None,
                along: Along::default(),
                asked: None,
                batch: 1,
            };
            trash_photo(&mut job, |_| Err(how.clone())).err().unwrap()
        };
        let failed = why(NotTrashed::Failed("another program has it open".into()));
        assert!(failed.starts_with(NOT_BINNED), "{failed}");
        assert_eq!(reason(&failed), None);
        for none in [NotTrashed::NoBin, NotTrashed::Stopped] {
            assert_eq!(reason(&why(none("no".into()))), Some(NO_TRASH));
        }
    }
}
