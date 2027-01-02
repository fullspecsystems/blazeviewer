//! Configurable keyboard bindings: a `KeyChord → Action` map with embedded
//! defaults (task #8). The defaults make the viewer work with no config file; an
//! optional `keymap.toml` in the config dir (and, later, the Settings keybinding
//! editor) layer over them. Chords parse from / print to human strings like
//! `"Ctrl+S"`, `"Shift+R"`, `"="`.
//!
//! Privacy (task #2): the keymap is read-only config input — loading it writes
//! nothing and it never records anything photo-derived.

use std::collections::HashMap;
use std::fmt;

use crate::action::Action;
use crate::blaze_key::BlazeKey;

/// What the letter and punctuation keys print on the keyboard in use, by their place (task #353).
///
/// There's one keyboard for the whole app, and a key's name is spelled by its chord alone, in every shell, so this
/// is no field of anything. In this crate's own tests there's one for each thread, so that a test can set it
/// without disturbing those that run beside it.
mod printed {
    use super::BlazeKey;

    type Names = Vec<(BlazeKey, String)>;

    #[cfg(not(test))]
    static NAMES: std::sync::RwLock<Names> = std::sync::RwLock::new(Vec::new());
    #[cfg(test)]
    thread_local! {
        static NAMES: std::cell::RefCell<Names> = const { std::cell::RefCell::new(Vec::new()) };
    }

    pub(super) fn set(names: Names) {
        #[cfg(not(test))]
        {
            *NAMES.write().unwrap_or_else(|e| e.into_inner()) = names;
        }
        #[cfg(test)]
        NAMES.with(|n| *n.borrow_mut() = names);
    }

    /// No key has another name: the keyboard prints what a US one does, as far as anybody has said. Only the Mac's
    /// symbols ask it, so elsewhere it would be dead code, which `-D warnings` refuses.
    #[cfg(target_os = "macos")]
    pub(super) fn none() -> bool {
        #[cfg(not(test))]
        {
            NAMES.read().unwrap_or_else(|e| e.into_inner()).is_empty()
        }
        #[cfg(test)]
        NAMES.with(|n| n.borrow().is_empty())
    }

    pub(super) fn of(key: BlazeKey) -> Option<String> {
        let find = |names: &Names| {
            names
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, n)| n.clone())
        };
        #[cfg(not(test))]
        {
            find(&NAMES.read().unwrap_or_else(|e| e.into_inner()))
        }
        #[cfg(test)]
        NAMES.with(|n| find(&n.borrow()))
    }
}

/// Say what a key is called for people where that isn't its US name, each by its place: `(BracketLeft, "^")` on a
/// French keyboard, which has no key that prints `[` and keeps Slideshow Faster where a US keyboard has it. From
/// then on that's the name people see for the key, in a chord without Ctrl or Command. Which keys need one follows
/// from what the keyboard prints ([`names`](crate::shortcut_key::names)), and a shell says that through
/// [`AppCore::set_keyboard`](crate::app_core::AppCore::set_keyboard) when it starts and when the keyboard layout
/// changes. Until it does, and for a key that's left out, the US name stays.
///
/// Only the letter and punctuation keys take a name. The digit row, the number pad and the keys that print nothing
/// keep theirs, as they keep their place for a press. The keymap file always has the US names.
pub fn set_printed_keys(names: Vec<(BlazeKey, String)>) {
    let known = |(key, name): (BlazeKey, String)| {
        let name = name.trim();
        let named = crate::shortcut_key::may_follow_its_print(key) && !name.is_empty();
        named.then(|| (key, name.to_string()))
    };
    printed::set(names.into_iter().filter_map(known).collect());
}

/// A single key combination: a physical key plus the modifier flags that must be
/// held with it. Modifier order doesn't matter (equality is by the bool flags), so
/// `"Ctrl+Shift+R"` and `"Shift+Ctrl+R"` are the same chord.
///
/// `logo` is the platform "super" key — **Cmd (⌘) on macOS**, the Windows key
/// elsewhere. It's tracked separately from `ctrl` so a Mac binding like `Cmd+S` is
/// a distinct chord from bare `S` (otherwise the OS-standard ⌘-shortcuts would fall
/// through to the bare-key actions — ⌘S → Slideshow, ⌘R → Rotate — when Cmd is held).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct KeyChord {
    pub code: BlazeKey,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

impl KeyChord {
    /// Build a chord from a physical key + the current modifier state (what the
    /// press handler does on each key-down). `logo` = the Cmd/Win "super" key.
    pub fn new(code: BlazeKey, ctrl: bool, shift: bool, alt: bool, logo: bool) -> Self {
        Self {
            code,
            ctrl,
            shift,
            alt,
            logo,
        }
    }

    /// Parse `"Ctrl+Shift+R"` / `"Alt+Enter"` / `"Cmd+S"` / `"="` into a chord.
    /// Modifier tokens are case-insensitive (`ctrl`/`control`/`ctl`, `shift`,
    /// `alt`/`opt`/`option`, `cmd`/`command`/`super`/`win`/`meta`/`logo`); the final
    /// `+`-separated token is the key. `None` if a modifier token is unrecognized or
    /// the key name is unknown.
    pub fn parse(s: &str) -> Option<KeyChord> {
        let tokens: Vec<&str> = s.split('+').map(str::trim).collect();
        let (key_tok, mod_toks) = tokens.split_last()?;
        let (mut ctrl, mut shift, mut alt, mut logo) = (false, false, false, false);
        for m in mod_toks {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "ctl" => ctrl = true,
                "shift" => shift = true,
                "alt" | "opt" | "option" => alt = true,
                "cmd" | "command" | "super" | "win" | "windows" | "meta" | "logo" => logo = true,
                _ => return None,
            }
        }
        let code = BlazeKey::from_name(key_tok)?;
        Some(KeyChord {
            code,
            ctrl,
            shift,
            alt,
            logo,
        })
    }

    /// The shortcut hint shown in the UI: on macOS its compact symbol notation
    /// ([`mac_symbol`](Self::mac_symbol) — e.g. `⇧ O`); elsewhere the spelled-out
    /// [`word_label`](Self::word_label) (e.g. `Shift+O`), matching Windows habits.
    pub fn shortcut_label(&self) -> String {
        #[cfg(target_os = "macos")]
        {
            self.mac_symbol()
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.word_label()
        }
    }

    /// The spelled-out label the Windows and Linux shells show (`Shift+O`), with a number
    /// pad key as `Num -` so the Shortcuts editor's key fields can share one width.
    /// Display only: the saved keymap uses [`Display`](fmt::Display), which keeps
    /// `NumpadSubtract`.
    pub fn word_label(&self) -> String {
        let key = numpad_label(self.code).unwrap_or(self.code.as_str());
        format!("{}{}", self.modifier_words(), self.key_name(key))
    }

    /// What a menu calls it, given its label: Command with = is Zoom In in every program, and all of them call that key +.
    pub fn in_a_menu(&self, label: String) -> String {
        match self.code == BlazeKey::Equal && (self.ctrl || self.logo) && !self.shift {
            true => label.replace('=', "+"),
            false => label,
        }
    }

    /// The key's name for people. `us` is what it's called on a US keyboard, and on every other for a key that's
    /// reached by what it prints. One that the keyboard in use doesn't print goes by its place, and is called by
    /// what's on it there ([`set_printed_keys`]). Not with Ctrl or Command: a keyboard may print something else
    /// with them, and the shell says only what the keys print by themselves.
    fn key_name(&self, us: &str) -> String {
        let by_place = !(self.ctrl || self.logo);
        let printed = by_place.then(|| printed::of(self.code)).flatten();
        printed.unwrap_or_else(|| us.to_string())
    }

    /// The modifiers in canonical `Ctrl+Cmd+Alt+Shift+` order, each with its `+`.
    fn modifier_words(&self) -> String {
        let mut out = String::new();
        for (on, word) in [
            (self.ctrl, "Ctrl+"),
            (self.logo, "Cmd+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if on {
                out.push_str(word);
            }
        }
        out
    }

    /// A compact, Apple-HIG-ordered **symbol** rendering — the `⌃⌥⇧⌘` modifiers (Control,
    /// Option, Shift, Command) in that order, then the key (arrows as glyphs) — i.e. macOS's
    /// own shortcut notation. A **thin space** separates the modifier cluster from the key
    /// (`⇧ O`, `⌘ O`) so they don't crowd, matching how the menu bar spaces them. The
    /// word-style [`Display`](fmt::Display) drives menus and text.
    #[cfg(target_os = "macos")]
    pub fn mac_symbol(&self) -> String {
        self.mac_symbol_styled(false)
    }

    /// The Shortcuts editor's variant of [`mac_symbol`](Self::mac_symbol): identical
    /// except Escape renders as its ⎋ glyph — the editor's chord buttons speak the
    /// glyph language (⌫ ⏎ ⌅ →), while the help overlay keeps the teaching-friendly
    /// "Esc" (owner call, 2026-07-03: Esc-quits is the habit the help exists to teach).
    #[cfg(target_os = "macos")]
    pub fn mac_symbol_editor(&self) -> String {
        self.mac_symbol_styled(true)
    }

    #[cfg(target_os = "macos")]
    fn mac_symbol_styled(&self, editor: bool) -> String {
        // What the key types says more than "Shift and a comma". That's "<" on a keyboard whose signs are a US
        // one's. A French comma types "?" with Shift, so where any key has a name of its own the keys are named.
        if self.shift && !(self.ctrl || self.alt || self.logo) && printed::none() {
            match self.code {
                BlazeKey::Comma => return "<".into(),
                BlazeKey::Period => return ">".into(),
                _ => {}
            }
        }
        let mut mods = String::new();
        if self.ctrl {
            mods.push('\u{2303}'); // ⌃ Control
        }
        if self.alt {
            mods.push('\u{2325}'); // ⌥ Option
        }
        if self.shift {
            mods.push('\u{21e7}'); // ⇧ Shift
        }
        if self.logo {
            mods.push('\u{2318}'); // ⌘ Command
        }
        let key = if editor && self.code == BlazeKey::Escape {
            "\u{238b}" // ⎋ (in SFNS too, so it would be HUD-safe — the split is by choice)
        } else {
            key_symbol(self.code)
        };
        let key = self.key_name(key);
        if mods.is_empty() {
            key
        } else {
            format!("{mods}\u{2009}{key}") // U+2009 THIN SPACE before the key
        }
    }
}

/// A key's macOS glyph where one is conventional (Apple's own menu/HIG symbols), or a
/// compact `Num x` for the glyph-less numpad cluster, else its spelled-out
/// [`BlazeKey::as_str`] name — the key half of a shortcut hint. Display-only: the config
/// format and chord parsing always use the `as_str` names. Used by
/// [`KeyChord::mac_symbol`]; keeping every label short is what lets the Shortcuts
/// editor's chord buttons share one fixed column width without truncating.
///
/// ⚠ Every glyph here must exist in `/System/Library/Fonts/SFNS.ttf` — the HUD help
/// overlay rasterizes through that single file with **no font-fallback cascade**
/// (`blaze-hud`/fontdue), so a missing glyph draws as notdef bars on screen. That rules
/// out the classic ↩ Return (U+21A9), ⇥ Tab, and ⇞/⇟ page glyphs — SFNS doesn't
/// carry them (verified via CoreText against the file); Return uses ⏎ instead and
/// Tab/PageUp/PageDown stay spelled out. Escape stays "Esc" by choice, not coverage:
/// ⎋ is too obscure for the one key the help overlay exists to teach (Esc = quit) —
/// the Shortcuts editor opts back into the glyph via [`KeyChord::mac_symbol_editor`].
#[cfg(target_os = "macos")]
fn key_symbol(code: BlazeKey) -> &'static str {
    match code {
        BlazeKey::ArrowLeft => "\u{2190}",   // ←
        BlazeKey::ArrowRight => "\u{2192}",  // →
        BlazeKey::ArrowUp => "\u{2191}",     // ↑
        BlazeKey::ArrowDown => "\u{2193}",   // ↓
        BlazeKey::Backspace => "\u{232b}",   // ⌫ (erase-left; the Mac "delete" key, ⌘⌫ trash chord)
        BlazeKey::Enter => "\u{23ce}",       // ⏎ (Return; ↩ is absent from SFNS — see above)
        BlazeKey::NumpadEnter => "\u{2305}", // ⌅ (Apple's glyph for the numpad Enter key)
        BlazeKey::Delete => "\u{2326}",      // ⌦ (erase-right; the forward-delete key)
        BlazeKey::Home => "\u{2196}",        // ↖
        BlazeKey::End => "\u{2198}",         // ↘
        _ => numpad_label(code).unwrap_or(code.as_str()),
    }
}

/// The short `Num x` name of a number pad key (`Num -`, `Num Enter`), or `None` for any
/// other key. Display only, for every platform's labels: the config format and chord
/// parsing always use the [`BlazeKey::as_str`] names (`NumpadSubtract`).
fn numpad_label(code: BlazeKey) -> Option<&'static str> {
    Some(match code {
        BlazeKey::NumpadEnter => "Num Enter",
        BlazeKey::NumpadAdd => "Num +",
        BlazeKey::NumpadSubtract => "Num -",
        BlazeKey::NumpadMultiply => "Num *",
        BlazeKey::NumpadDivide => "Num /",
        BlazeKey::NumpadDecimal => "Num .",
        BlazeKey::Numpad0 => "Num 0",
        BlazeKey::Numpad1 => "Num 1",
        BlazeKey::Numpad2 => "Num 2",
        BlazeKey::Numpad3 => "Num 3",
        BlazeKey::Numpad4 => "Num 4",
        BlazeKey::Numpad5 => "Num 5",
        BlazeKey::Numpad6 => "Num 6",
        BlazeKey::Numpad7 => "Num 7",
        BlazeKey::Numpad8 => "Num 8",
        BlazeKey::Numpad9 => "Num 9",
        _ => return None,
    })
}

impl fmt::Display for KeyChord {
    /// Canonical `Ctrl+Cmd+Alt+Shift+Key` order (so `Ctrl+Cmd+F` reads as written),
    /// e.g. `"Ctrl+S"`, `"Cmd+S"`, `"Shift+R"`, `"="`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.modifier_words(), self.code.as_str())
    }
}

/// The keyboard-shortcut editor's command list, grouped into sections by area
/// (matching the menu). Shared by every shell's Shortcuts editor — the egui tab and
/// the SwiftUI settings pane render the SAME groups/order, so the editors can't
/// drift. Each command gets a Primary + Secondary chord slot (see [`Keymap::slot`]).
/// The Quick Sort slots as an editor group (task #136). Built in const off
/// [`crate::quick_sort::SLOT_COUNT`] rather than written out, so adding a slot cannot leave
/// the Shortcuts editor a row short — which is precisely the #94 bug this table's guard test
/// exists to catch.
const QUICK_SORT_ACTIONS: [Action; crate::quick_sort::SLOT_COUNT] = {
    let mut out = [Action::QuickSort(0); crate::quick_sort::SLOT_COUNT];
    let mut i = 0;
    while i < crate::quick_sort::SLOT_COUNT {
        out[i] = Action::QuickSort(i as u8);
        i += 1;
    }
    out
};

pub const EDITOR_GROUPS: &[(&str, &[Action])] = &[
    (
        "Navigation",
        &[
            Action::Next,
            Action::SkipNext,
            Action::Prev,
            Action::Random,
            Action::RandomPrev,
            Action::GoToFirst,
            Action::GoToLast,
            Action::PanLeft,
            Action::PanRight,
            Action::PanUp,
            Action::PanDown,
            Action::ZoomIn,
            Action::ZoomOut,
        ],
    ),
    (
        "View",
        &[
            Action::ScaleFit,
            Action::ScaleFill,
            Action::ScaleOriginal,
            Action::ToggleOriginal,
            Action::Info,
            Action::FullExif,
            Action::ShowImageText,
            Action::Help,
            Action::Browse,
            #[cfg(any(target_os = "macos", windows))]
            Action::BrowseGrid,
            Action::BrowseList,
            Action::GoToFolder,
            Action::ConnectToServer,
            Action::FolderTree,
            Action::Thumbnails,
            Action::TogglePanels,
            Action::OpenParent,
            Action::PrevFolder,
            Action::GoToPage,
            Action::NextFolder,
            Action::Fullscreen,
            Action::Recursive,
            Action::ShowArchives,
            Action::ShowAudio,
            Action::Refresh,
            Action::SlideshowToggle,
            Action::SlideshowFaster,
            Action::SlideshowSlower,
            Action::ShowSource,
            Action::CancelScan,
            // Winit-shell concept (macOS has the native toolbar) — listed because its
            // default binding exists on every platform and must be visible to the
            // editor's conflict handling (the #94 guard test's rule).
            Action::ToggleToolbar,
        ],
    ),
    (
        "Image & File",
        &[
            Action::RotateCw,
            Action::RotateCcw,
            Action::CompareToggle,
            Action::ComparePin,
            Action::Copy,
            Action::CopyPath,
            Action::CopyImageDetails,
            Action::CopyImageText,
            Action::CopyGenerationPrompt,
            Action::CopyGenerationData,
            Action::CopyDescription,
            Action::DescribeImage,
            Action::AskImage,
            Action::RevealInFileManager,
            Action::SaveRotation,
            Action::Export,
            Action::ExportMode,
            Action::RevealLastExport,
            Action::Delete,
            Action::DeletePermanent,
            Action::DeleteTrashed,
            Action::Rename,
            Action::AdvancedRename,
            Action::RenameChecked,
            Action::ToggleSelected,
            Action::ShowSelected,
            Action::SelectAll,
            Action::DeselectAll,
            Action::DeleteSelected,
            #[cfg(target_os = "macos")]
            Action::AddToAlbum,
            #[cfg(target_os = "macos")]
            Action::AddSelectedToAlbum,
            #[cfg(target_os = "macos")]
            Action::NewAlbum,
            #[cfg(target_os = "macos")]
            Action::RenameAlbum,
            #[cfg(target_os = "macos")]
            Action::RemoveFromAlbum,
            #[cfg(target_os = "macos")]
            Action::RemoveSelectedFromAlbum,
            #[cfg(target_os = "macos")]
            Action::ToggleFavorite,
            #[cfg(target_os = "macos")]
            Action::FavoriteSelected,
            Action::Undo,
            Action::OpenFile,
            Action::OpenFolder,
            #[cfg(target_os = "macos")]
            Action::OpenLibrary,
        ],
    ),
    // Every slot, not just the 14 with a default chord: binding one of the spares is exactly
    // how a user reaches slots 15–16, so hiding them would make the extra slots unreachable
    // rather than merely unbound.
    ("Quick Sort", &QUICK_SORT_ACTIONS),
    (
        "Animation",
        &[
            Action::PlayPause,
            Action::FrameNext,
            Action::FramePrev,
            Action::ChapterPrev,
            Action::ChapterNext,
            Action::SpeedSlower,
            Action::SpeedFaster,
            Action::SpeedNormal,
            Action::PlayFolder,
            Action::MuteLiveAudio,
            Action::ToggleSubtitles,
            Action::SubtitleCycle,
            Action::ShowTranscript,
            Action::AudioNext,
            Action::AudioPrev,
        ],
    ),
    (
        "Application",
        &[
            Action::Settings,
            Action::Documentation,
            Action::About,
            Action::Quit,
        ],
    ),
];

/// The configurable key→action table. Holds both directions: chord→action for the
/// input dispatch, and action→chords for the help overlay / editor. `Clone` so the
/// Settings editor can edit a draft and commit it on Save (or discard on Cancel).
#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    by_chord: HashMap<KeyChord, Action>,
    by_action: HashMap<Action, Vec<KeyChord>>,
}

/// What `keymap.toml` says it is. 1, or nothing: before 0.11.1, when a key that a later Blaze added could be missing. 2: before 0.12, when nothing about looking at a
/// photo had a combination with Command or Ctrl.
///
/// 4: those with a combination that only works beside the photo so far, as `V` and `O`, got theirs in saved files, too.
const VERSION: i64 = 4;

impl Keymap {
    /// The built-in defaults (today's hardcoded bindings). Always valid.
    pub fn defaults() -> Keymap {
        let mut km = Keymap {
            by_chord: HashMap::new(),
            by_action: HashMap::new(),
        };
        for (action, chords) in default_bindings() {
            km.by_action.insert(action, chords);
        }
        km.rebuild_index();
        km
    }

    /// Load the keymap: defaults with the user's `keymap.toml` (if present) merged
    /// over them. Best-effort + privacy-safe (read-only); a missing or unreadable or
    /// malformed file just means "use defaults." Any validation issues are logged.
    pub fn load() -> Keymap {
        let Some(text) = read_config() else {
            return Keymap::defaults();
        };
        let (km, warnings) = Keymap::from_config(&text);
        for w in warnings {
            eprintln!("{} keymap: {w}", crate::APP_NAME);
        }
        km
    }

    fn from_config(text: &str) -> (Keymap, Vec<String>) {
        let mut km = Keymap::defaults();
        let warnings = km.merge_toml(text);
        // A newer file lacks one of these keys only because somebody cleared it (task #248).
        let table = text.parse::<toml::Table>().unwrap_or_default();
        let version = table.get("version").and_then(toml::Value::as_integer);
        if version.unwrap_or(1) < 2 {
            km.migrate_seek_chords();
            km.migrate_fullscreen_f();
        }
        if version.unwrap_or(1) < 3 {
            km.migrate_combinations();
        }
        if version.unwrap_or(1) < 4 {
            km.migrate_what_the_list_needs();
        }
        (km, warnings)
    }

    /// Heal saved keymaps that predate the `Shift+Left`/`Shift+Right` defaults:
    /// `to_toml` writes **every** action, so a `keymap.toml` saved before those
    /// chords existed freezes them out forever and the video seek's Shift step
    /// (task #79) silently never fires. If the shift chord is unbound and the bare
    /// arrow still pans, ride the shift chord on the same pan action (the
    /// out-of-the-box behavior). A user who rebound either key keeps their intent:
    /// a bound shift chord, or a bare arrow that no longer pans, is left alone.
    fn migrate_seek_chords(&mut self) {
        for (bare, shifted, action) in [
            ("Left", "Shift+Left", Action::PanLeft),
            ("Right", "Shift+Right", Action::PanRight),
        ] {
            let (Some(bare), Some(shifted)) = (KeyChord::parse(bare), KeyChord::parse(shifted))
            else {
                continue;
            };
            if self.action_for(&shifted).is_none() && self.action_for(&bare) == Some(action) {
                self.by_action.entry(action).or_default().push(shifted);
            }
        }
        self.rebuild_index();
    }

    /// Heal saved keymaps that predate **`F`** becoming the primary fullscreen key (it used to be
    /// `F11` on Windows): `to_toml` writes every action, so a `keymap.toml` saved back then froze
    /// Fullscreen without `F` — and the memorable, cross-platform primary the menu badge, help
    /// overlay, and toolbar/exit hints all advertise silently never works. If `F` is unbound and
    /// Fullscreen is still bound (the old default), make `F` its **primary** (slot 0). A user who
    /// bound `F` to another action, or cleared Fullscreen entirely, is left alone.
    fn migrate_fullscreen_f(&mut self) {
        let Some(f) = KeyChord::parse("F") else {
            return;
        };
        if self.action_for(&f).is_none() && !self.bindings_for(Action::Fullscreen).is_empty() {
            let chords = self.by_action.entry(Action::Fullscreen).or_default();
            if !chords.contains(&f) {
                chords.insert(0, f);
            }
        }
        self.rebuild_index();
    }

    /// A saved keymap has every action in it, so it would keep the keys of before 0.12 for good, although nobody chose them. What somebody did choose stays, and
    /// nothing gets a key that's in use.
    fn migrate_combinations(&mut self) {
        let recursive = if cfg!(target_os = "macos") {
            ""
        } else {
            "Ctrl+R"
        };
        let before: [(&[Action], &[&[&str]]); 7] = [
            (&[Action::ZoomIn], &[&["=", "Shift+=", "NumpadAdd"]]),
            (&[Action::ZoomOut], &[&["-", "NumpadSubtract"]]),
            // They change places, so it's both or neither.
            (&[Action::ScaleFit, Action::ScaleFill], &[&["8"], &["9"]]),
            (&[Action::ToggleOriginal], &[&["0"]]),
            // Before the ones that turn a photo: Ctrl+R is one of theirs now.
            (&[Action::Recursive], &[&[recursive]]),
            (&[Action::RotateCw], &[&["R"]]),
            (&[Action::RotateCcw], &[&["Shift+R"]]),
        ];
        let quit: (&[Action], &[&[&str]]) = (&[Action::Quit], &[&["Esc"]]);
        self.migrate_quick_sort();
        self.give_new_keys(before.into_iter().chain([quit]));
    }

    /// Those that had only a bare key before 0.12, which Browse's list takes for the beginning of a name. A profile from 0.11.2 in which somebody had changed any one key kept
    /// them like that, so that Ctrl+O and Ctrl+K did nothing (Armin, 2026-12-31).
    fn migrate_what_the_list_needs(&mut self) {
        let before: [(&[Action], &[&[&str]]); 6] = [
            (&[Action::OpenFile], &[&["O"]]),
            (&[Action::OpenFolder], &[&["Shift+O"]]),
            (&[Action::ExportMode], &[&["E"]]),
            (&[Action::FullExif], &[&["Shift+I"]]),
            (&[Action::Help], &[&["/", "Shift+/"]]),
            (&[Action::ToggleSelected], &[&["V"]]),
        ];
        self.give_new_keys(before);
    }

    /// Those that still have the keys they had `before` get today's, as far as nothing else has them.
    fn give_new_keys<'a>(
        &mut self,
        before: impl IntoIterator<Item = (&'a [Action], &'a [&'a [&'a str]])>,
    ) {
        let now = Keymap::defaults();
        for (actions, old) in before {
            let untouched = actions.iter().zip(old).all(|(&action, old)| {
                let old: Option<Vec<_>> = old.iter().map(|s| KeyChord::parse(s)).collect();
                old.is_some_and(|old| self.bindings_for(action) == old)
            });
            if !untouched {
                continue;
            }
            for &action in actions {
                let free =
                    |chord: &&KeyChord| self.action_for(chord).is_none_or(|a| actions.contains(&a));
                let chords = now.bindings_for(action).iter().filter(free).copied();
                let chords = chords.collect();
                self.by_action.insert(action, chords);
            }
            self.rebuild_index();
        }
    }

    /// Quick Sort's first keys were the bare digits until 0.12, and Shift with them was for slots 8 to 14. Each slot that still has its old key gets its new one, or none if
    /// somebody uses that for something else.
    fn migrate_quick_sort(&mut self) {
        let old = |slot: usize| match slot {
            0..=6 => KeyChord::parse(&format!("{}", slot + 1)),
            7..=13 => KeyChord::parse(&format!("Shift+{}", slot - 6)),
            _ => None,
        };
        let untouched: Vec<_> = (0..crate::quick_sort::SLOT_COUNT)
            .filter(|&slot| {
                let has = self.bindings_for(Action::QuickSort(slot as u8));
                old(slot).is_some_and(|old| has == [old])
            })
            .map(|slot| Action::QuickSort(slot as u8))
            .collect();
        for &action in &untouched {
            self.by_action.insert(action, Vec::new());
        }
        self.rebuild_index();
        let now = Keymap::defaults();
        for action in untouched {
            let free = |chord: &&KeyChord| self.action_for(chord).is_none();
            let chords = now.bindings_for(action).iter().filter(free).copied();
            let chords = chords.collect();
            self.by_action.insert(action, chords);
        }
        self.rebuild_index();
    }

    /// The action bound to `chord`, if any (the input-dispatch lookup).
    pub fn action_for(&self, chord: &KeyChord) -> Option<Action> {
        self.by_chord.get(chord).copied()
    }

    /// The chords currently bound to `action` (for the help overlay / editor).
    pub fn bindings_for(&self, action: Action) -> &[KeyChord] {
        self.by_action.get(&action).map_or(&[], Vec::as_slice)
    }

    /// The chord in positional `slot` (0 = primary, 1 = secondary) of `action`, if
    /// any — what the two-slot editor displays.
    pub fn slot(&self, action: Action, slot: usize) -> Option<KeyChord> {
        self.bindings_for(action).get(slot).copied()
    }

    /// The key a **menu item** for `action` should show as its shortcut hint right now
    /// (task #142). Every shell's menu reads this, so they can't disagree.
    ///
    /// Usually that's the action's own primary binding. The exception is a key whose
    /// meaning changes with context while the menu item's doesn't: over a live video
    /// (`AppCore::space_toggles_video`, carried to the shells as
    /// `MenuState::space_toggles_video`) the keys bound to Next pause and resume it
    /// (task #94, `AppCore::nav_press`), but Image ▸ Next still navigates. So while
    /// that holds, Next advertises Skip Next's key (⇧Space, which still navigates), and
    /// Play/Pause advertises Next's key (Space, which now pauses), falling back to its own
    /// if Next is unbound.
    ///
    /// ⚠ **A new context override in `nav_press` (or the tick) that changes what a
    /// menu-listed action's key does must add its arm here**, or the menu advertises the
    /// wrong key. `menu_hints_do_what_they_say_over_a_live_video` pins this pair against
    /// the real input path.
    pub fn menu_hint(&self, action: Action, space_toggles_video: bool) -> Option<KeyChord> {
        let primary = |a| self.slot(a, 0);
        match action {
            Action::Next if space_toggles_video => primary(Action::SkipNext),
            Action::PlayPause if space_toggles_video => {
                primary(Action::Next).or_else(|| primary(Action::PlayPause))
            }
            // In Browse's list a bare V leads to a name, and the menu is the same in both places. So it names the key that works in either (task #384): a combination works
            // everywhere, and a bare key is for viewing (the owner, 2026-12-30).
            Action::ToggleSelected
            | Action::ZoomIn
            | Action::ZoomOut
            | Action::ScaleFit
            | Action::ScaleFill
            | Action::ToggleOriginal
            | Action::RotateCw
            | Action::RotateCcw => self.works_in_a_list(action).or_else(|| primary(action)),
            // It has none of its own, and from anywhere else 0 goes there.
            Action::ScaleOriginal => {
                primary(action).or_else(|| self.menu_hint(Action::ToggleOriginal, false))
            }
            _ => primary(action),
        }
    }

    /// Its first key with a modifier. Letters by themselves belong to the names in a list.
    pub fn works_in_a_list(&self, action: Action) -> Option<KeyChord> {
        let mut keys = self.bindings_for(action).iter();
        keys.find(|k| k.ctrl || k.logo || k.alt).copied()
    }

    /// Assign `chord` to `action`'s positional `slot` (0 = primary, 1 = secondary),
    /// stealing it from any other action so every chord has exactly one owner (the
    /// standard rebind behavior). Returns the action it was taken from, if it had been
    /// bound elsewhere, so the editor can note "moved from …". Rebuilds the index.
    pub fn set_slot(&mut self, action: Action, slot: usize, chord: KeyChord) -> Option<Action> {
        let stolen_from = self.action_for(&chord).filter(|&a| a != action);
        // Remove this chord from every other action, so it can't end up bound to two.
        for (_, chords) in self.by_action.iter_mut().filter(|(a, _)| **a != action) {
            chords.retain(|c| *c != chord);
        }
        // Place it in the requested slot. The editor shows two; any others stay as they are.
        let chords = self.by_action.entry(action).or_default();
        match chords.iter().position(|c| *c == chord) {
            // Its other visible key: the two change places.
            Some(at) if at < 2 && slot < chords.len() => chords.swap(at, slot),
            hidden => {
                match chords.get_mut(slot) {
                    Some(old) => *old = chord,
                    None => chords.push(chord),
                }
                if let Some(at) = hidden {
                    chords.remove(at);
                }
            }
        }
        self.rebuild_index();
        stolen_from
    }

    /// Clear the chord in positional `slot` of `action` (removing the binding; a
    /// cleared primary promotes the secondary). Rebuilds the index.
    pub fn clear_slot(&mut self, action: Action, slot: usize) {
        if let Some(chords) = self.by_action.get_mut(&action) {
            if slot < chords.len() {
                chords.remove(slot);
            }
        }
        self.rebuild_index();
    }

    /// Restore every binding to the built-in defaults (the editor's "reset").
    pub fn reset_to_defaults(&mut self) {
        *self = Keymap::defaults();
    }

    /// Serialize to the `keymap.toml` schema (`version`, and `[keys]` = id → array of chord strings),
    /// writing **every** action — including ones the user cleared (as `[]`) — so a
    /// reload reproduces the exact map (a cleared default stays cleared). Stable
    /// [`Action::ALL`] order for a clean, reviewable diff.
    pub fn to_toml(&self) -> String {
        let mut keys = toml::map::Map::new();
        for &action in Action::ALL {
            let arr: Vec<toml::Value> = self
                .bindings_for(action)
                .iter()
                .map(|c| toml::Value::String(c.to_string()))
                .collect();
            keys.insert(action.id().to_string(), toml::Value::Array(arr));
        }
        let mut root = toml::map::Map::new();
        root.insert("version".to_string(), toml::Value::Integer(VERSION));
        root.insert("keys".to_string(), toml::Value::Table(keys));
        let body = toml::to_string_pretty(&toml::Value::Table(root)).unwrap_or_default();
        format!(
            "# {} keymap (preferences only, never viewing data)\n{body}",
            crate::APP_NAME
        )
    }

    /// Persist to `keymap.toml`, atomically (temp + rename). Best-effort; an explicit
    /// user action only (Settings ▸ Save) — privacy #2 (config, never photo data).
    ///
    /// Merges into the file on disk (task #231): comments, other tables and bindings for
    /// actions this version doesn't have (a newer version's) survive, and a save that
    /// changes nothing writes nothing. A damaged file, whose keys could not be loaded, is kept
    /// as `keymap.toml.bad`, and one that can't be read is left alone.
    pub fn save(&self) -> bool {
        let Some(dir) = crate::config_dir() else {
            return false;
        };
        let path = dir.join("keymap.toml");
        let Ok(existing) = crate::settings::text_at(&path) else {
            return false;
        };
        let damaged = |old: &str| old.parse::<toml::Table>().is_err();
        if existing.as_deref().is_some_and(damaged)
            && (cfg!(test) || !crate::config::set_aside(&path))
        {
            return false;
        }
        match self.file_body(existing.as_deref()) {
            Some(body) => crate::config::write_atomic(&path, &body),
            None => true,
        }
    }

    /// What to write over `existing`: `None` when the file already says this. Every action
    /// is written, so nothing the file has and this lacks is a known binding to remove.
    fn file_body(&self, existing: Option<&str>) -> Option<String> {
        let fresh = self.to_toml();
        if let Some(old) = existing {
            if let Some(merged) = crate::config::merge_toml(old, &fresh, None, &|_| true) {
                return (merged != old).then_some(merged);
            }
        }
        Some(fresh)
    }

    /// Merge a `keymap.toml` over the current bindings. Schema: a `[keys]` table
    /// mapping action ids to a chord string or an array of chord strings, e.g.
    /// ```toml
    /// [keys]
    /// rotate_cw = "R"
    /// random_prev = ["Z", "Shift+X"]
    /// ```
    /// A configured action *replaces* that action's bindings, and its keys leave the defaults
    /// of every action the file doesn't mention. Returns human warnings
    /// (unparseable file, unknown action, bad chord, duplicate key) — collected
    /// rather than printed so it's unit-testable.
    pub fn merge_toml(&mut self, text: &str) -> Vec<String> {
        let mut warnings = Vec::new();
        let table: toml::Table = match text.parse() {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("ignoring config (parse error: {e})"));
                return warnings;
            }
        };
        let Some(keys) = table.get("keys").and_then(toml::Value::as_table) else {
            // No [keys] table — nothing to override (not an error).
            return warnings;
        };
        for (id, value) in keys {
            let Some(action) = Action::from_id(id) else {
                warnings.push(format!("unknown action {id:?} ignored"));
                continue;
            };
            let Some(raw) = chord_strings(value) else {
                warnings.push(format!("{id}: expected a key string or array of strings"));
                continue;
            };
            // An explicit empty array clears the action (it overrides the default with
            // "no binding") — that's how a cleared binding round-trips through `to_toml`.
            let mut chords = Vec::new();
            for s in raw {
                match KeyChord::parse(&s) {
                    Some(c) => chords.push(c),
                    None => warnings.push(format!("{id}: unrecognized key {s:?}")),
                }
            }
            self.by_action.insert(action, chords);
        }
        // A file from before a default existed can already use its key, even on an action that
        // comes later in ALL. The key the person chose wins.
        let chosen = |a: &Action| keys.contains_key(a.id());
        let taken: std::collections::HashSet<KeyChord> = self
            .by_action
            .iter()
            .filter(|(a, _)| chosen(a))
            .flat_map(|(_, chords)| chords.iter().copied())
            .collect();
        for (_, chords) in self.by_action.iter_mut().filter(|(a, _)| !chosen(a)) {
            chords.retain(|c| !taken.contains(c));
        }
        warnings.extend(self.rebuild_index());
        warnings
    }

    /// Rebuild the chord→action index from `by_action`, in stable [`Action::ALL`]
    /// order so a duplicate key resolves deterministically (first action in that
    /// order wins). Returns a warning per collision.
    fn rebuild_index(&mut self) -> Vec<String> {
        self.by_chord.clear();
        let mut warnings = Vec::new();
        for &action in Action::ALL {
            let Some(chords) = self.by_action.get(&action) else {
                continue;
            };
            for &chord in chords {
                if let Some(prev) = self.by_chord.get(&chord).copied() {
                    warnings.push(format!(
                        "key {chord} bound to both {} and {} (keeping {})",
                        prev.id(),
                        action.id(),
                        prev.id()
                    ));
                } else {
                    self.by_chord.insert(chord, action);
                }
            }
        }
        warnings
    }
}

/// Extract chord strings from a TOML value: a bare string → one, or an array of
/// strings → that list (possibly empty = "clear this action"). `None` for any other
/// type (the caller warns); an empty array is `Some(vec![])`, distinct from `None`.
fn chord_strings(value: &toml::Value) -> Option<Vec<String>> {
    match value {
        toml::Value::String(s) => Some(vec![s.clone()]),
        toml::Value::Array(items) => Some(
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        ),
        _ => None,
    }
}

/// The default bindings — today's hardcoded keymap, expressed as the config would.
/// Panics only on a typo in a literal here (caught by the `defaults_all_parse` test).
fn default_bindings() -> Vec<(Action, Vec<KeyChord>)> {
    let p = |s: &str| KeyChord::parse(s).expect("default chord must parse");
    let one = |a: Action, s: &str| (a, vec![p(s)]);
    let main = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    // The bare key, and the same with Command or Ctrl.
    let both = |a: Action, s: &str| (a, vec![p(s), p(&format!("{main}+{s}"))]);
    let (previous_chapter, next_chapter) = if cfg!(target_os = "macos") {
        ("Cmd+Shift+Left", "Cmd+Shift+Right")
    } else {
        ("Ctrl+Shift+Left", "Ctrl+Shift+Right")
    };
    let mut v = vec![
        (Action::Next, vec![p("Space")]),
        // Task #94: over a live video, plain Space toggles pause — Shift+Space is
        // "Space with intent": always the next item, and it hold-to-blazes.
        (Action::SkipNext, vec![p("Shift+Space")]),
        (Action::Prev, vec![p("Backspace")]),
        // Z and X sit side by side, so they read as back and forward (task #241). Keys match by
        // position, so they stay together on every layout, whatever the caps say.
        one(Action::Random, "X"),
        (Action::RandomPrev, vec![p("Z"), p("Shift+X")]),
        // Shift+Left/Right ride the same pan actions so the video-seek context
        // (task #79 phase 6: bare = ±2 s, Shift = ±10 s) works out of the box;
        // outside a video they do what bare does: pan, or change photos when there's
        // nothing to pan (task #242). (`migrate_seek_chords` heals saved keymaps that
        // predate these chords.)
        (Action::PanLeft, vec![p("Left"), p("Shift+Left")]),
        (Action::PanRight, vec![p("Right"), p("Shift+Right")]),
        one(Action::PanUp, "Up"),
        one(Action::PanDown, "Down"),
        // `Shift+=` is `+` on a US layout: the key people reach for (task #153 owner ask).
        // **With Command or Ctrl each of these does the same as without** (the owner, 2026-12-30), so they also work while Browse's list has the keys, where a bare
        // number or letter is a name's. There the ones for zooming change the size of the pictures, as in Finder and Explorer.
        (Action::ZoomIn, {
            let with = |key: &str| p(&format!("{main}+{key}"));
            vec![
                p("="),
                with("="),
                p("Shift+="),
                with("Shift+="),
                p("NumpadAdd"),
                with("NumpadAdd"),
            ]
        }),
        (Action::ZoomOut, {
            let with = |key: &str| p(&format!("{main}+{key}"));
            vec![
                p("-"),
                with("-"),
                p("NumpadSubtract"),
                with("NumpadSubtract"),
            ]
        }),
        // 9 fits and 0 is 1:1, as in Preview. Until 0.12 it was 8 that fitted. 0 goes to 1:1 **and back**, in both ways.
        both(Action::ScaleFill, "8"),
        both(Action::ScaleFit, "9"),
        both(Action::ToggleOriginal, "0"),
        // ScaleOriginal is menu-only (the keyboard's `0` toggles); no default key.
        (Action::ScaleOriginal, vec![]),
        // The bare ones are the owner's muscle memory. Preview has Command-R and Command-L, and Photos on Windows has Ctrl+R. Ctrl+L is the address bar's there.
        both(Action::RotateCw, "R"),
        #[cfg(target_os = "macos")]
        (Action::RotateCcw, vec![p("Shift+R"), p("Cmd+L")]),
        #[cfg(not(target_os = "macos"))]
        both(Action::RotateCcw, "Shift+R"),
        // Flicker compare (task #43): one bare key flips, its shifted twin manages
        // the pin — mirroring the R / Shift+R rotate pairing.
        one(Action::CompareToggle, "Y"),
        one(Action::ComparePin, "Shift+Y"),
        one(Action::Copy, "Ctrl+C"),
        // Copy the current file's path to the clipboard. Shift+Ctrl+C on Windows; on
        // macOS the menu's ⇧⌘C accelerator drives it (this real-Control chord also works).
        one(Action::CopyPath, "Shift+Ctrl+C"),
        // Copy the photo's details as text — context-menu only by default.
        (Action::CopyImageDetails, vec![]),
        // Copy the text recognized *in* the photo (OCR + QR, task #45) — menu/context
        // menu by default; a user can bind a key in Settings.
        (Action::CopyImageText, vec![]),
        // Copy an AI image's generation prompt / raw payload (task #137) — menu and
        // context menu only by default. Unbound rather than given a chord: they
        // apply to a small minority of files, and every free chord is worth more
        // to an action that works on any photo. Bindable in Settings ▸ Shortcuts.
        (Action::CopyGenerationPrompt, vec![]),
        (Action::CopyGenerationData, vec![]),
        // Show the recognized text in a HUD panel — read before copying.
        one(Action::ShowImageText, "T"),
        // W for words: what's said in a film or a recording (task #293).
        one(Action::ShowTranscript, "W"),
        // Describe the photo with a vision model (task #44); Shift+D asks a specific
        // question about it (the "detailed" companion the plan reserved ⇧D for).
        one(Action::DescribeImage, "D"),
        one(Action::AskImage, "Shift+D"),
        // Copy the AI description — menu / context-menu only by default.
        (Action::CopyDescription, vec![]),
        // Reveal in Finder / File Explorer — menu-only by default (no obvious cross-platform
        // key; ⇧⌘R is taken by other apps on macOS). A user can bind one in Settings.
        (Action::RevealInFileManager, vec![]),
        one(Action::SaveRotation, "Ctrl+S"),
        // Export (task #89): bare E — the owner's pick — toggles Export mode (rung 2);
        // ⌘↩ / Ctrl+Enter exports in it, and only there (Ask About Image's submit precedent).
        // ⌘ on the Mac (the platform's commit chord; the menu also carries the Photos-style
        // ⇧⌘E), Ctrl elsewhere — never Win+Enter, which starts Narrator.
        (Action::ExportMode, usual("Ctrl+E", &["E"])),
        (
            Action::Export,
            if cfg!(target_os = "macos") {
                vec![p("Cmd+Enter"), p("Cmd+NumpadEnter")]
            } else {
                vec![p("Ctrl+Enter"), p("Ctrl+NumpadEnter")]
            },
        ),
        (Action::RevealLastExport, vec![]),
        one(Action::Delete, "Delete"),
        one(Action::DeletePermanent, "Shift+Delete"),
        // Undo the last reversible edit (currently a saved rotation). Ctrl+Z on Windows;
        // on macOS the menu's ⌘Z accelerator drives it (this real-Control chord also works).
        one(Action::Undo, "Ctrl+Z"),
        (Action::OpenFile, usual("Ctrl+O", &["O"])),
        (Action::OpenFolder, usual("Ctrl+Shift+O", &["Shift+O"])),
        #[cfg(target_os = "macos")]
        one(Action::OpenLibrary, "Alt+Cmd+O"),
        one(Action::Info, "I"),
        // As Command-I on the Mac, and Finder's Get Info.
        (Action::FullExif, usual("Ctrl+I", &["Shift+I"])),
        (Action::Help, usual("F1", &["/", "Shift+/"])),
        // With a modifier, so that it also works while somebody types in Browse's filter (task #260).
        #[cfg(target_os = "macos")]
        one(Action::Browse, "Cmd+B"),
        #[cfg(not(target_os = "macos"))]
        one(Action::Browse, "Ctrl+B"),
        #[cfg(target_os = "macos")]
        one(Action::BrowseGrid, "Cmd+1"),
        #[cfg(target_os = "macos")]
        one(Action::BrowseList, "Cmd+2"),
        #[cfg(windows)]
        one(Action::BrowseGrid, "Ctrl+Shift+2"),
        #[cfg(not(target_os = "macos"))]
        one(Action::BrowseList, "Ctrl+Shift+6"),
        // Finder's, and those of Explorer and of most file managers on Linux.
        #[cfg(target_os = "macos")]
        one(Action::GoToFolder, "Cmd+Shift+G"),
        #[cfg(not(target_os = "macos"))]
        (Action::GoToFolder, vec![p("Ctrl+L"), p("Alt+D")]),
        // Finder's Command-K checks a photo here, and Explorer has no key for it: whoever wants one gives it one (task #432).
        (Action::ConnectToServer, vec![]),
        // The folder-tree overlay — Shift+F beside bare-F fullscreen (distinct chords).
        one(Action::FolderTree, "Shift+F"),
        // The Thumbnails strip — Shift+T beside Shift+F: the left pane's tab pair
        // (bare T is ShowImageText). Task #83.
        one(Action::Thumbnails, "Shift+T"),
        // V looks like the checkmark it makes (task #259).
        // In Browse's list a bare letter leads to a name, so there's one that works in both places (the owner, 2026-12-30).
        #[cfg(target_os = "macos")]
        (Action::ToggleSelected, vec![p("V"), p("Cmd+K")]),
        #[cfg(not(target_os = "macos"))]
        (Action::ToggleSelected, vec![p("V"), p("Ctrl+K")]),
        one(Action::ShowSelected, "Shift+V"),
        one(
            Action::SelectAll,
            if cfg!(target_os = "macos") {
                "Cmd+A"
            } else {
                "Ctrl+A"
            },
        ),
        one(
            Action::DeselectAll,
            if cfg!(target_os = "macos") {
                "Shift+Cmd+A"
            } else {
                "Ctrl+Shift+A"
            },
        ),
        (Action::DeleteSelected, vec![]),
        // Where Finder has Empty Trash. Nobody presses that by accident.
        #[cfg(target_os = "macos")]
        one(Action::DeleteTrashed, "Shift+Cmd+Backspace"),
        #[cfg(not(target_os = "macos"))]
        (Action::DeleteTrashed, vec![]),
        // Explorer's key everywhere, and one without Fn on the Mac is Browse's own (the owner, 2026-12-29).
        one(Action::Rename, "F2"),
        (Action::AdvancedRename, vec![]),
        (Action::RenameChecked, vec![]),
        (Action::AddToAlbum, vec![]),
        (Action::AddSelectedToAlbum, vec![]),
        (Action::NewAlbum, vec![]),
        (Action::RenameAlbum, vec![]),
        (Action::RemoveFromAlbum, vec![]),
        (Action::RemoveSelectedFromAlbum, vec![]),
        (Action::ToggleFavorite, vec![]),
        (Action::FavoriteSelected, vec![]),
        // Hide/show all rich panels without closing them (the Photoshop idiom) —
        // bare Tab (task #54); a no-op when no panel is open.
        one(Action::TogglePanels, "Tab"),
        // Go commands — the Explorer idioms (Alt+↑ up, Alt+←/→ between siblings; no
        // back/forward history to collide with). macOS also gets ⌘↑/⌘←/⌘→ as native
        // menu accelerators (MenuBar.swift), Finder-style. PageUp/PageDown are the
        // always-delivered secondaries: Windows hosts translate Alt+Left/Right into
        // browser back/forward app-commands for remoted (RDP/RAIL) windows, so under
        // WSLg those arrows never reach Linux at all (the microsoft/wslg#188 pattern).
        one(Action::OpenParent, "Alt+Up"),
        one(
            Action::GoToPage,
            if cfg!(target_os = "macos") {
                "Cmd+G"
            } else {
                "Ctrl+G"
            },
        ),
        one(Action::GoToFirst, "Home"),
        one(Action::GoToLast, "End"),
        (Action::PrevFolder, vec![p("Alt+Left"), p("PageUp")]),
        (Action::NextFolder, vec![p("Alt+Right"), p("PageDown")]),
        // Quick Full Screen (our borderless speed mode, distinct from the OS's native
        // Spaces fullscreen): bare `F` is primary everywhere — Mac-idiomatic, the most
        // memorable, and the one shown on the menu badge / help / toolbar hint. ⌥⏎ /
        // Alt+Enter is the cross-platform secondary. F11 is Windows muscle-memory but a
        // poor Mac citizen (needs `fn`, and collides with Mission Control's clear-desktop),
        // so on macOS it drops to the LAST slot — still bound for switchers who reach for
        // it, but past the two slots the Shortcuts editor shows, so it never surfaces there.
        // Windows keeps F11 as the visible secondary.
        (
            Action::Fullscreen,
            if cfg!(target_os = "macos") {
                vec![p("F"), p("Alt+Enter"), p("F11")]
            } else {
                vec![p("F"), p("F11"), p("Alt+Enter")]
            },
        ),
        // Ctrl+R turns the picture on Windows and Linux.
        #[cfg(target_os = "macos")]
        one(Action::Recursive, "Ctrl+R"),
        #[cfg(not(target_os = "macos"))]
        one(Action::Recursive, "Alt+R"),
        // Show/hide archives as folder doors (task #104) — View-menu only, no default key.
        (Action::ShowArchives, vec![]),
        (Action::ShowAudio, vec![]),
        // F5 is what Windows and Linux use. On a Mac that takes the fn key, and ⌘R is left alone: it
        // turns the picture in Preview and Photos.
        (
            Action::Refresh,
            if cfg!(target_os = "macos") {
                vec![p("Alt+Super+R"), p("F5")]
            } else {
                vec![p("F5")]
            },
        ),
        // Stop an in-flight folder scan — menu-only by default (Esc stays Quit); a user can
        // bind a key in Settings if they want one.
        // As browsers have it for a page's source.
        one(
            Action::ShowSource,
            if cfg!(target_os = "macos") {
                "Alt+Cmd+U"
            } else {
                "Ctrl+U"
            },
        ),
        (Action::CancelScan, vec![]),
        one(Action::SlideshowToggle, "S"),
        // `[` shortens the interval (faster), `]` lengthens it (slower).
        one(Action::SlideshowFaster, "["),
        one(Action::SlideshowSlower, "]"),
        // Animation playback (on-demand; `P` toggles play/pause). `.`/`,` step a
        // frame forward/back (hold to scrub); they pause playback first.
        //
        // ⌘↓ / Alt+↓ are **aliases**, not a separate action: on an archive door `P` means
        // *open* (task #105), which is exactly Finder's ⌘↓ — and it inverts the ⌘↑ / Alt+↑
        // that already climb out (`OpenParent` above), so the pair reads as one idiom. They
        // ride PlayPause rather than an `Open` action of their own because that is what the
        // key already does: enter the door, play the video, run the animation. Owner call
        // (2026-07-17): "cheap solution is to just have it be a second alias for P".
        //
        // `P` stays FIRST, and that is load-bearing: `AppCore::shortcut_for` takes
        // `.first()`, so the door card's Open button, the play hint and the toolbar all keep
        // showing the one key worth teaching. On Windows ⌘ is the Win key, so ⌘↓ never
        // arrives (the OS minimizes the window instead) — harmless, and Alt+↓ carries it
        // there.
        (
            Action::PlayPause,
            // Enter opens or plays, as it does elsewhere (task #241). Second, so the Shortcuts
            // editor's two columns show P and Enter.
            vec![
                p("P"),
                p("Enter"),
                p("Cmd+Down"),
                p("Alt+Down"),
                p("NumpadEnter"),
            ],
        ),
        one(Action::FrameNext, "."),
        one(Action::FramePrev, ","),
        one(Action::ChapterPrev, previous_chapter),
        one(Action::ChapterNext, next_chapter),
        // `<` and `>`, as on YouTube, on the keys that step a frame.
        one(Action::SpeedSlower, "Shift+,"),
        one(Action::SpeedFaster, "Shift+."),
        (Action::SpeedNormal, vec![]),
        (Action::PlayFolder, vec![]),
        one(Action::MuteLiveAudio, "M"),
        // Captions/subtitles on a video (task #90). `C` is free — Copy is Ctrl+C.
        one(Action::ToggleSubtitles, "C"),
        // Cycle subtitle tracks (task #99). Mnemonic, not lineage: mpv's `j`/`J` were
        // rejected — its `j` switches TRACK while its `v` toggles visibility, so
        // borrowing it would hand the wrong verb to the fingers it claimed to borrow
        // from. See task #99 for the full argument; don't re-derive it.
        one(Action::SubtitleCycle, "Shift+C"),
        one(Action::AudioNext, "A"),
        one(Action::AudioPrev, "Shift+A"),
        // Show/hide the docked windowed toolbar (#61) — View-menu only, no default key.
        (Action::ToggleToolbar, vec![]),
        one(Action::Settings, "Ctrl+,"),
        // Documentation and About have no default keys.
        (Action::Documentation, vec![]),
        (Action::About, vec![]),
        // One finger closes Blaze, wherever somebody is (the owner). Ctrl+Q is for those who look for it, above all on Linux. The Mac's Command-Q is the menu's.
        #[cfg(target_os = "macos")]
        one(Action::Quit, "Esc"),
        #[cfg(not(target_os = "macos"))]
        (Action::Quit, vec![p("Esc"), p("Ctrl+Q")]),
    ];
    v.extend(quick_sort_bindings());
    v
}

/// Quick Sort's default chords (task #136): `Shift+1`–`Shift+9` and `Shift+0` for slots 1–10, and every slot past that unbound.
///
/// **Why not the bare digits**, which the first seven had until 0.12: a bare letter or number never moves a file (the owner, 2026-12-30). Somebody who types "2026" for a name
/// while the photo has the keys would file four photos. `1`–`5` are kept free for ratings. A chord matches the **physical** key plus modifier flags, so `Shift+1` is a real
/// chord on every layout rather than `!` on some of them.
///
/// **No numpad secondaries**, though a one-handed numpad sort is the obvious wish — and this
/// is the feature that would want it most. Two things block it, both real: `BlazeKey`'s numpad
/// *digits* are deliberately display-only (named but with no `from_name` arm — see
/// `numpad_digits_are_named_but_not_parseable`), and `mac/…/KeyMap.swift` does not map them at
/// all, so a numpad binding would be dead on macOS even after teaching the parser. Wiring both
/// is its own change, not a rider on this one.
///
/// Unbound slots still appear in Settings and in the Shortcuts editor, so binding one is a
/// normal thing the user can do rather than a limit they run into.
fn quick_sort_bindings() -> Vec<(Action, Vec<KeyChord>)> {
    let p = |s: &str| KeyChord::parse(s).expect("default chord must parse");
    (0..crate::quick_sort::SLOT_COUNT)
        .map(|slot| {
            let chords = match slot < crate::quick_sort::DEFAULT_BOUND_SLOTS {
                true => vec![p(&format!("Shift+{}", (slot + 1) % 10))],
                false => vec![],
            };
            (Action::QuickSort(slot as u8), chords)
        })
        .collect()
}

/// A command that has the usual combination as well as a bare key. Typing a name in Browse takes a letter away from it, and never the combination, which people
/// also try without having been told (the owner, 2026-12-30). So that's the one that menus show. On the Mac the menu bar has its own ([`macos_menu_chord`]).
fn usual(combination: &str, bare: &[&str]) -> Vec<KeyChord> {
    let combination = (!cfg!(target_os = "macos")).then_some(combination);
    let all = combination.into_iter().chain(bare.iter().copied());
    all.map(|s| KeyChord::parse(s).expect("default chord must parse"))
        .collect()
}

/// Read the user's `keymap.toml` from the config dir, if it exists and is readable.
/// `None` (use defaults) on any failure — read-only, privacy-safe.
fn read_config() -> Option<String> {
    let path = crate::config_dir()?.join("keymap.toml");
    crate::settings::text_at(&path).ok()?
}

/// The macOS menu bar's ⌘-accelerator for an action, as a [`KeyChord`], or `None` for a
/// bare-key action with no menu accelerator.
///
/// **Must mirror the accelerators in the shell's `menu::build_menu` (macOS build).** Kept as a
/// small table rather than derived, because `build_menu` speaks muda's `Accelerator` type;
/// this speaks `KeyChord` so the keyboard-help overlay can format it through
/// [`KeyChord::mac_symbol`] (so Copy shows ⌘C, not the keymap's ⌃C). Lives here (core) rather
/// than the winit shell so `AppCore`'s help-overlay build can reach it (NS0 5.5 / Phase B).
#[cfg(target_os = "macos")]
pub fn macos_menu_chord(action: Action) -> Option<KeyChord> {
    let c = |s: &str| KeyChord::parse(s).expect("literal menu-accel chord parses");
    Some(match action {
        Action::OpenFile => c("Cmd+O"),
        Action::OpenFolder => c("Shift+Cmd+O"),
        Action::SaveRotation => c("Cmd+S"),
        Action::Export => c("Shift+Cmd+E"),
        Action::Copy => c("Cmd+C"),
        Action::CopyPath => c("Shift+Cmd+C"),
        Action::Undo => c("Cmd+Z"),
        // The Mac convention for "show info" (Finder Get Info, Preview, Photos) — in
        // addition to, not instead of, the cross-platform Shift+I in `default_bindings`.
        Action::FullExif => c("Cmd+I"),
        Action::Delete => c("Cmd+Backspace"), // Move to Trash (⌘⌫)
        Action::DeletePermanent => c("Alt+Cmd+Backspace"), // Delete Immediately (⌥⌘⌫)
        Action::Settings => c("Cmd+,"),
        Action::Quit => c("Cmd+Q"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Combinations that everybody knows, beside the letters, which still work by the photo. The menus show the combination.
    #[test]
    fn whats_used_often_has_the_usual_combination_too() {
        let km = Keymap::defaults();
        for (action, combination, bare) in [
            (Action::OpenFile, "Ctrl+O", "O"),
            (Action::OpenFolder, "Ctrl+Shift+O", "Shift+O"),
            (Action::ExportMode, "Ctrl+E", "E"),
            (Action::FullExif, "Ctrl+I", "Shift+I"),
            (Action::Help, "F1", "/"),
        ] {
            let of = |keys: &str| km.action_for(&KeyChord::parse(keys).unwrap());
            assert_eq!(of(bare), Some(action), "{bare}");
            let first = km.menu_hint(action, false).unwrap();
            match cfg!(target_os = "macos") {
                true => assert_eq!(first, KeyChord::parse(bare).unwrap()),
                false => {
                    assert_eq!(of(combination), Some(action), "{combination}");
                    assert_eq!(first, KeyChord::parse(combination).unwrap());
                }
            }
        }
    }

    /// Somebody who has once saved their shortcuts gets the new ones, too, and keeps what they chose.
    #[test]
    fn a_saved_keymap_gets_the_combinations() {
        let mac = cfg!(target_os = "macos");
        let recursive = if mac { "Ctrl+R" } else { "Alt+R" };
        let old = [
            ("zoom_in", "[\"=\", \"Shift+=\", \"NumpadAdd\"]"),
            ("zoom_out", "[\"-\", \"NumpadSubtract\"]"),
            ("scale_fit", "[\"8\"]"),
            ("scale_fill", "[\"9\"]"),
            ("toggle_original", "[\"0\"]"),
            ("rotate_cw", "[\"R\"]"),
            ("rotate_ccw", "[\"Shift+R\"]"),
            ("recursive", "[\"Ctrl+R\"]"),
            ("quit", "[\"Esc\"]"),
        ];
        let saved = |version: &str, but: &[(&str, &str)]| {
            let line = |&(id, keys): &(&str, &str)| {
                let keys = but.iter().find(|b| b.0 == id).map_or(keys, |b| b.1);
                format!("{id} = {keys}\n")
            };
            let keys: String = old.iter().map(line).collect();
            Keymap::from_config(&format!("{version}\n[keys]\n{keys}")).0
        };
        let of = |km: &Keymap, keys: &str| km.action_for(&KeyChord::parse(keys).unwrap());
        let main = if mac { "Cmd" } else { "Ctrl" };
        for version in ["", "version = 2"] {
            assert_eq!(saved(version, &[]), Keymap::defaults(), "{version:?}");
        }
        // This version's file is what somebody wants.
        let km = saved("version = 3", &[]);
        assert_eq!(of(&km, &format!("{main}+0")), None);
        assert_eq!(of(&km, "8"), Some(Action::ScaleFit));
        // Their own key for one of them stays, and the two that change places stay where they are.
        let km = saved(
            "version = 2",
            &[("scale_fill", "[\"F6\"]"), ("rotate_cw", "[\"F7\"]")],
        );
        assert_eq!(of(&km, "8"), Some(Action::ScaleFit));
        assert_eq!(
            (of(&km, "F6"), of(&km, "9")),
            (Some(Action::ScaleFill), None)
        );
        assert_eq!(
            (of(&km, "F7"), of(&km, "R")),
            (Some(Action::RotateCw), None)
        );
        assert_eq!(of(&km, recursive), Some(Action::Recursive));
        assert_eq!(of(&km, &format!("{main}+0")), Some(Action::ToggleOriginal));
        // A combination they use for something else stays with that.
        let km = saved("version = 2", &[("recursive", &format!("[\"{main}+0\"]"))]);
        assert_eq!(of(&km, &format!("{main}+0")), Some(Action::Recursive));
        assert_eq!(of(&km, "0"), Some(Action::ToggleOriginal));
        // Quick Sort's old keys, of which somebody has changed the third and uses Shift+2 for something else.
        let mut slots = String::from("version = 2\n[keys]\nmute_live_audio = [\"Shift+2\"]\n");
        for slot in 0..14 {
            let shift = if slot < 7 { "" } else { "Shift+" };
            let key = match slot {
                2 => "F3".to_string(),
                _ => format!("{shift}{}", slot % 7 + 1),
            };
            slots += &format!("{} = [\"{key}\"]\n", Action::QuickSort(slot).id());
        }
        let slots = slots.replace("Shift+2\"]\nquick_sort_10", "F4\"]\nquick_sort_10");
        let km = Keymap::from_config(&slots).0;
        let sorts = |slot| Some(Action::QuickSort(slot));
        assert_eq!(
            (of(&km, "Shift+1"), of(&km, "Shift+4")),
            (sorts(0), sorts(3))
        );
        assert_eq!((of(&km, "F3"), of(&km, "Shift+3")), (sorts(2), None));
        assert_eq!(of(&km, "Shift+2"), Some(Action::MuteLiveAudio));
        assert_eq!(
            (of(&km, "Shift+8"), of(&km, "Shift+0")),
            (sorts(7), sorts(9))
        );
        assert_eq!((of(&km, "1"), of(&km, "7")), (None, None));
        // Removed on purpose.
        let km = saved("version = 2", &[("quit", "[]")]);
        assert_eq!((of(&km, "Esc"), of(&km, "Ctrl+Q")), (None, None));
    }

    /// Looking at a photo has the usual combinations beside the bare keys, and both do the same (the owner, 2026-12-30).
    #[test]
    fn command_or_ctrl_does_what_the_bare_key_does() {
        let km = Keymap::defaults();
        let of = |keys: &str| km.action_for(&KeyChord::parse(keys).unwrap());
        let main = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        for (key, action) in [
            ("=", Action::ZoomIn),
            ("Shift+=", Action::ZoomIn),
            ("NumpadAdd", Action::ZoomIn),
            ("-", Action::ZoomOut),
            ("NumpadSubtract", Action::ZoomOut),
            ("8", Action::ScaleFill),
            ("9", Action::ScaleFit),
            ("0", Action::ToggleOriginal),
            ("R", Action::RotateCw),
        ] {
            assert_eq!(of(key), Some(action), "{key}");
            assert_eq!(of(&format!("{main}+{key}")), Some(action), "{main}+{key}");
        }
        let left = if cfg!(target_os = "macos") {
            "Cmd+L"
        } else {
            "Ctrl+Shift+R"
        };
        assert_eq!(
            (of("Shift+R"), of(left)),
            (Some(Action::RotateCcw), Some(Action::RotateCcw))
        );
        assert_eq!(
            (of("Home"), of("End")),
            (Some(Action::GoToFirst), Some(Action::GoToLast))
        );
        assert_eq!(of("Esc"), Some(Action::Quit));
        if !cfg!(target_os = "macos") {
            assert_eq!(
                (of("Ctrl+Q"), of("Ctrl+L")),
                (Some(Action::Quit), Some(Action::GoToFolder))
            );
        }
    }

    #[test]
    fn chapter_shortcuts_preserve_seeks_and_folder_navigation() {
        let km = Keymap::defaults();
        let modifier = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        for (arrow, chapter, seek, folder) in [
            (
                "Left",
                Action::ChapterPrev,
                Action::PanLeft,
                Action::PrevFolder,
            ),
            (
                "Right",
                Action::ChapterNext,
                Action::PanRight,
                Action::NextFolder,
            ),
        ] {
            let chord = KeyChord::parse(&format!("{modifier}+Shift+{arrow}")).unwrap();
            assert_eq!(km.action_for(&chord), Some(chapter));
            assert_eq!(km.menu_hint(chapter, true), Some(chord));
            for (prefix, expected) in [("", seek), ("Shift+", seek), ("Alt+", folder)] {
                let existing = KeyChord::parse(&format!("{prefix}{arrow}")).unwrap();
                assert_eq!(km.action_for(&existing), Some(expected));
            }
        }
    }

    #[test]
    fn chapter_shortcuts_yield_to_saved_bindings_and_explicit_unbinding() {
        let mut km = Keymap::defaults();
        let next = km.slot(Action::ChapterNext, 0).unwrap();
        // Earlier releases had no chapter rows. Even actions later in ALL keep their keys.
        let warnings = km.merge_toml(&format!("[keys]\naudio_next = [\"{next}\"]\n"));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(km.action_for(&next), Some(Action::AudioNext));
        assert!(km.menu_hint(Action::ChapterNext, true).is_none());
        assert!(km.menu_hint(Action::ChapterPrev, true).is_some());
        let mut km = Keymap::defaults();
        assert!(km
            .merge_toml("[keys]\nchapter_prev = []\nchapter_next = [\"F5\"]")
            .is_empty());
        assert!(km.bindings_for(Action::ChapterPrev).is_empty());
        assert_eq!(
            km.menu_hint(Action::ChapterNext, true),
            KeyChord::parse("F5")
        );
    }

    /// Task #142: with no live video every menu item advertises its own primary key.
    #[test]
    fn menu_hint_is_the_primary_binding_without_a_live_video() {
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s);
        assert_eq!(km.menu_hint(Action::Next, false), chord("Space"));
        // The key that checks in Browse's list as well, where V begins a name.
        let check = km.menu_hint(Action::ToggleSelected, false).unwrap();
        assert!(check.ctrl || check.logo, "{check:?}");
        let mut only_v = km.clone();
        only_v.clear_slot(Action::ToggleSelected, 1);
        assert_eq!(only_v.menu_hint(Action::ToggleSelected, false), chord("V"));
        assert_eq!(km.menu_hint(Action::PlayPause, false), chord("P"));
        assert_eq!(km.menu_hint(Action::SkipNext, false), chord("Shift+Space"));
        let mac = cfg!(target_os = "macos");
        let main = if mac { "Cmd" } else { "Ctrl" };
        for (action, key) in [
            (Action::RotateCw, "R"),
            (Action::ZoomIn, "="),
            (Action::ScaleFit, "9"),
            (Action::ScaleOriginal, "0"),
        ] {
            let both = chord(&format!("{main}+{key}"));
            assert_eq!(km.menu_hint(action, false), both, "{action:?}");
        }
        let zoom = km.menu_hint(Action::ZoomIn, false).unwrap();
        assert_eq!(zoom.in_a_menu(zoom.word_label()), format!("{main}++"));
        let out = km.menu_hint(Action::ZoomOut, false).unwrap();
        assert_eq!(out.in_a_menu(out.word_label()), format!("{main}+-"));
        // The others that only have a bare key show that.
        assert_eq!(km.menu_hint(Action::CompareToggle, false), chord("Y"));
    }

    /// Task #142: over a live video the keys bound to Next pause instead of navigating
    /// (#94), so Next advertises Skip Next's key and Play/Pause advertises Next's.
    #[test]
    fn menu_hint_swaps_next_and_play_pause_over_a_live_video() {
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s);
        assert_eq!(km.menu_hint(Action::Next, true), chord("Shift+Space"));
        assert_eq!(km.menu_hint(Action::PlayPause, true), chord("Space"));
        // Everything else is untouched, including Skip Next itself.
        assert_eq!(km.menu_hint(Action::SkipNext, true), chord("Shift+Space"));
        assert_eq!(km.menu_hint(Action::Prev, true), chord("Backspace"));
    }

    /// Task #142: the swap follows the user's bindings, not the defaults.
    #[test]
    fn menu_hint_follows_rebinds_and_unbound_actions() {
        let mut km = Keymap::defaults();
        let n = KeyChord::parse("N").unwrap();
        km.set_slot(Action::Next, 0, n);
        assert_eq!(
            km.menu_hint(Action::PlayPause, true),
            Some(n),
            "N pauses now"
        );

        // Nothing navigates by key over a video once Skip Next is unbound: no hint,
        // rather than a key that would pause.
        while km.slot(Action::SkipNext, 0).is_some() {
            km.clear_slot(Action::SkipNext, 0);
        }
        assert_eq!(km.menu_hint(Action::Next, true), None);

        // With Next unbound too, Play/Pause falls back to its own key.
        while km.slot(Action::Next, 0).is_some() {
            km.clear_slot(Action::Next, 0);
        }
        assert_eq!(km.menu_hint(Action::PlayPause, true), KeyChord::parse("P"));
    }

    /// The file that 0.11.2 saves when somebody has changed one key there. Nobody chose the others, so they're today's afterwards: every single one.
    #[test]
    fn a_file_from_0_11_2_gets_all_of_todays_keys() {
        let file = match cfg!(target_os = "macos") {
            true => include_str!("../tests/fixtures/keymap-0.11.2-mac.toml"),
            false => include_str!("../tests/fixtures/keymap-0.11.2-windows.toml"),
        };
        let (km, warnings) = Keymap::from_config(file);
        assert!(warnings.is_empty(), "{warnings:?}");
        let now = Keymap::defaults();
        let keys = |km: &Keymap| -> std::collections::BTreeMap<String, String> {
            let keys = |a: &Action| format!("{:?}", km.bindings_for(*a));
            let all = now.by_action.keys();
            all.map(|a| (format!("{a:?}"), keys(a))).collect()
        };
        assert_eq!(keys(&km), keys(&now));
        // What somebody chose stays, and nothing takes it away: here Ctrl+K, or Command-K, is for the first photo.
        let main = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        let chosen = format!("go_to_first = [\"{main}+K\"]");
        let own = file.replace("go_to_first = [\"Home\"]", &chosen);
        let own = own.replace("export_mode = [\"E\"]", "export_mode = [\"F9\"]");
        assert_ne!(own, file);
        let (km, _) = Keymap::from_config(&own);
        let of = |s: &str| km.action_for(&KeyChord::parse(s).unwrap());
        assert_eq!(of(&format!("{main}+K")), Some(Action::GoToFirst));
        assert_eq!(of("V"), Some(Action::ToggleSelected));
        assert_eq!((of("F9"), of("E")), (Some(Action::ExportMode), None));
        // On the Mac the menu bar has that one.
        let open = (!cfg!(target_os = "macos")).then_some(Action::OpenFile);
        assert_eq!(of(&format!("{main}+O")), open);
        // And a file from after that isn't changed any more, as when somebody takes one of them off.
        let text = km.to_toml();
        assert_eq!(keys(&Keymap::from_config(&text).0), keys(&km));
    }

    /// A `keymap.toml` saved before Shift+Left/Right became defaults wipes those
    /// chords (`to_toml` writes every action) — the migration must restore them,
    /// but never override a deliberate rebind.
    #[test]
    fn migrate_seek_chords_heals_a_pre_shift_seek_keymap() {
        let shl = KeyChord::parse("Shift+Left").unwrap();
        let shr = KeyChord::parse("Shift+Right").unwrap();

        // The stale file froze the pan actions at their old, bare-arrow bindings.
        let mut km = Keymap::defaults();
        let _ = km.merge_toml("[keys]\npan_left = [\"Left\"]\npan_right = [\"Right\"]\n");
        assert_eq!(km.action_for(&shl), None, "stale file wiped the chord");
        km.migrate_seek_chords();
        assert_eq!(km.action_for(&shl), Some(Action::PanLeft));
        assert_eq!(km.action_for(&shr), Some(Action::PanRight));

        // A deliberate rebind of the shift chord is respected…
        let mut km = Keymap::defaults();
        let _ =
            km.merge_toml("[keys]\npan_right = [\"Right\"]\nnext = [\"Space\", \"Shift+Right\"]\n");
        km.migrate_seek_chords();
        assert_eq!(km.action_for(&shr), Some(Action::Next));

        // …and so is a bare arrow that no longer pans (nothing to ride on).
        let mut km = Keymap::defaults();
        let _ = km.merge_toml("[keys]\npan_left = []\nprev = [\"Backspace\", \"Left\"]\n");
        km.migrate_seek_chords();
        assert_eq!(km.action_for(&shl), None, "no pan on Left → no shift chord");
    }

    /// Task #248: the second key of Pan Right was cleared in Settings, and it was back after a restart.
    #[test]
    fn a_cleared_default_stays_cleared_after_a_restart() {
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        let mut km = Keymap::defaults();
        km.clear_slot(Action::PanRight, 1);
        let f = (0..3).find(|&n| km.slot(Action::Fullscreen, n) == Some(chord("F")));
        km.clear_slot(Action::Fullscreen, f.unwrap());
        let saved = km.to_toml();
        let (back, warnings) = Keymap::from_config(&saved);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(back.action_for(&chord("Shift+Right")), None);
        assert_eq!(back.action_for(&chord("F")), None);
        assert_eq!(back.action_for(&chord("Shift+Left")), Some(Action::PanLeft));
        // A file from before these keys existed still gets them, and then says so.
        let old = "[keys]\npan_right = [\"Right\"]\nfullscreen = [\"F11\"]\n";
        let (healed, _) = Keymap::from_config(old);
        assert_eq!(
            healed.action_for(&chord("Shift+Right")),
            Some(Action::PanRight)
        );
        assert_eq!(healed.action_for(&chord("F")), Some(Action::Fullscreen));
        let mut healed = healed;
        healed.clear_slot(Action::PanRight, 1);
        let (again, _) = Keymap::from_config(&healed.file_body(Some(old)).unwrap());
        assert_eq!(again.action_for(&chord("Shift+Right")), None);
    }

    /// A `keymap.toml` saved before `F` became the primary fullscreen key froze Fullscreen at
    /// `["F11", "Alt+Enter"]` — the migration must restore `F` as the primary without disturbing
    /// a deliberate rebind.
    #[test]
    fn migrate_fullscreen_f_restores_the_primary_key() {
        let f = KeyChord::parse("F").unwrap();

        // Stale file: F11-first, no F. The migration prepends F as slot 0.
        let mut km = Keymap::defaults();
        let _ = km.merge_toml("[keys]\nfullscreen = [\"F11\", \"Alt+Enter\"]\n");
        assert_eq!(km.action_for(&f), None, "stale file has no F");
        km.migrate_fullscreen_f();
        assert_eq!(km.action_for(&f), Some(Action::Fullscreen));
        assert_eq!(
            km.slot(Action::Fullscreen, 0),
            Some(f),
            "F is the primary now"
        );

        // A user who bound F to another action keeps it — no re-add to Fullscreen.
        let mut km = Keymap::defaults();
        let _ = km.merge_toml("[keys]\nfullscreen = [\"F11\"]\nrotate_cw = [\"F\"]\n");
        km.migrate_fullscreen_f();
        assert_eq!(km.action_for(&f), Some(Action::RotateCw));
        assert!(!km.bindings_for(Action::Fullscreen).contains(&f));

        // A cleared Fullscreen (deliberately no binding) is left empty.
        let mut km = Keymap::defaults();
        let _ = km.merge_toml("[keys]\nfullscreen = []\n");
        km.migrate_fullscreen_f();
        assert!(km.bindings_for(Action::Fullscreen).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_menu_chords_format_as_the_menu_shows_them() {
        // The ⌘-chords the keyboard-help overlay shows come from here and must match the menu
        // bar's accelerators — Copy is ⌘C (not the keymap's ⌃C), Move to Trash is ⌘⌫, etc.
        let sym = |a: Action| macos_menu_chord(a).unwrap().mac_symbol();
        assert_eq!(sym(Action::Copy), "\u{2318}\u{2009}C"); // ⌘ C
        assert_eq!(sym(Action::OpenFolder), "\u{21e7}\u{2318}\u{2009}O"); // ⇧⌘ O
        assert_eq!(sym(Action::Delete), "\u{2318}\u{2009}\u{232b}"); // ⌘ ⌫
        assert_eq!(
            sym(Action::DeletePermanent),
            "\u{2325}\u{2318}\u{2009}\u{232b}"
        ); // ⌥⌘ ⌫
           // Bare-key actions have no menu accelerator (help falls back to the keymap binding).
        assert_eq!(macos_menu_chord(Action::Next), None);
        assert_eq!(macos_menu_chord(Action::PlayPause), None);
        assert_eq!(macos_menu_chord(Action::RotateCw), None);
    }

    /// The Finder-idiomatic Open aliases (2026-07-17): ⌘↓ / ⌥↓ enter an archive door, play
    /// a video, run an animation — all of which `P` already does, so they are extra chords
    /// on `PlayPause`, not an action of their own.
    ///
    /// The order is the real assertion. `shortcut_for` shows `bindings_for(..).first()`, so
    /// a well-meaning "alphabetize the chords" would silently relabel the door card's Open
    /// button, the play hint and the toolbar with ⌘↓ — a key the owner deliberately did not
    /// want taught there.
    #[test]
    fn the_open_aliases_ride_play_pause_and_never_displace_p() {
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.action_for(&chord("Cmd+Down")), Some(Action::PlayPause));
        assert_eq!(km.action_for(&chord("Alt+Down")), Some(Action::PlayPause));
        // Bare ↓ still pans: the aliases are distinct chords, not a modifier fall-through.
        assert_eq!(km.action_for(&chord("Down")), Some(Action::PanDown));
        assert_eq!(
            km.bindings_for(Action::PlayPause)
                .first()
                .map(|c| c.shortcut_label()),
            Some("P".to_string()),
            "P must stay the FIRST binding — it is the one every shell displays"
        );
    }

    #[test]
    fn defaults_cover_every_action() {
        let km = Keymap::defaults();
        // Every action appears in the table (some, like About, with no chord).
        for &a in Action::ALL {
            assert!(km.by_action.contains_key(&a), "default table missing {a:?}");
        }
    }

    #[test]
    fn defaults_have_no_duplicate_keys() {
        // `defaults()` calls `rebuild_index`; a clean default table must collide-free.
        let mut km = Keymap::defaults();
        assert!(
            km.rebuild_index().is_empty(),
            "default bindings have a duplicate key"
        );
    }

    #[test]
    fn chord_parse_and_display_round_trip() {
        for s in [
            "Ctrl+S",
            "Shift+R",
            "Ctrl+,",
            "Alt+Enter",
            "=",
            "F11",
            "/",
            "Cmd+S",
            "Ctrl+Cmd+F",
        ] {
            let c = KeyChord::parse(s).unwrap_or_else(|| panic!("parse {s:?}"));
            assert_eq!(c.to_string(), s, "round-trip {s:?}");
        }
    }

    #[test]
    fn cmd_aliases_parse_to_logo() {
        for s in ["Cmd+S", "Command+S", "Super+S", "Win+S", "Meta+S", "Logo+S"] {
            let c = KeyChord::parse(s).unwrap_or_else(|| panic!("parse {s:?}"));
            assert!(c.logo && !c.ctrl, "{s:?} should set logo, not ctrl");
            assert_eq!(c.code, BlazeKey::KeyS);
        }
    }

    #[test]
    fn cmd_is_distinct_from_bare_key_so_it_cannot_misfire() {
        // The whole point of the `logo` field: on macOS, holding Cmd must NOT fall
        // through to the bare-key action. `S` is Slideshow, but `Cmd+S` is a separate
        // chord (Save lives on the menu's ⌘S there) and resolves to nothing here.
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_ne!(chord("S"), chord("Cmd+S"));
        assert_eq!(km.action_for(&chord("S")), Some(Action::SlideshowToggle));
        assert_eq!(km.action_for(&chord("Cmd+S")), None);
        // Likewise ⌘O doesn't trigger the bare Open action.
        assert_eq!(km.action_for(&chord("Cmd+O")), None);
    }

    #[test]
    fn bare_f_toggles_fullscreen() {
        // F is the primary (slot 0 = the shown binding) everywhere; ⌥⏎ / Alt+Enter and F11
        // are alternates that also toggle. On macOS F11 sits in the last slot (past the
        // editor's two), so it's bound but never shown; on Windows it's the visible
        // secondary. See `default_bindings`.
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.action_for(&chord("F")), Some(Action::Fullscreen));
        assert_eq!(km.action_for(&chord("F11")), Some(Action::Fullscreen));
        assert_eq!(km.action_for(&chord("Alt+Enter")), Some(Action::Fullscreen));
        // F is the primary slot the menu badge / help / hint read.
        assert_eq!(km.slot(Action::Fullscreen, 0), Some(chord("F")));
    }

    #[test]
    fn folder_nav_has_pageup_pagedown_fallbacks() {
        // Windows hosts translate Alt+Left/Right into browser back/forward app-commands
        // for remoted windows (WSLg/RDP RAIL), so those arrows never reach Linux at all
        // (the microsoft/wslg#188 pattern). The folder jumps need chords that always
        // arrive: plain PageUp/PageDown. Alt+Left/Right stay the shown primaries.
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.action_for(&chord("PageUp")), Some(Action::PrevFolder));
        assert_eq!(km.action_for(&chord("PageDown")), Some(Action::NextFolder));
        assert_eq!(km.action_for(&chord("Alt+Left")), Some(Action::PrevFolder));
        assert_eq!(km.action_for(&chord("Alt+Right")), Some(Action::NextFolder));
        assert_eq!(km.slot(Action::PrevFolder, 0), Some(chord("Alt+Left")));
        assert_eq!(km.slot(Action::NextFolder, 0), Some(chord("Alt+Right")));
    }

    #[test]
    fn chord_parse_is_modifier_order_and_case_insensitive() {
        let a = KeyChord::parse("Ctrl+Shift+R").unwrap();
        let b = KeyChord::parse("shift+control+r").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.code, BlazeKey::KeyR);
        assert!(a.ctrl && a.shift && !a.alt);
    }

    #[test]
    fn chord_parse_rejects_unknown() {
        assert_eq!(KeyChord::parse("Hyper+R"), None); // unknown modifier
        assert_eq!(KeyChord::parse("Ctrl+Nope"), None); // unknown key
    }

    #[test]
    fn default_lookups_match_expectations() {
        let km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.action_for(&chord("Ctrl+C")), Some(Action::Copy));
        assert_eq!(km.action_for(&chord("Shift+R")), Some(Action::RotateCcw));
        assert_eq!(km.action_for(&chord("R")), Some(Action::RotateCw));
        let recursive = if cfg!(target_os = "macos") {
            "Ctrl+R"
        } else {
            "Alt+R"
        };
        assert_eq!(km.action_for(&chord(recursive)), Some(Action::Recursive));
        assert_eq!(km.action_for(&chord("Alt+Enter")), Some(Action::Fullscreen));
        assert_eq!(km.action_for(&chord("Space")), Some(Action::Next));
        assert_eq!(km.action_for(&chord("D")), Some(Action::DescribeImage));
        assert_eq!(km.action_for(&chord("Shift+D")), Some(Action::AskImage));
    }

    #[test]
    fn merge_rebinds_an_action() {
        let mut km = Keymap::defaults();
        let warnings = km.merge_toml("[keys]\nrotate_cw = \"F5\"\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.action_for(&chord("F5")), Some(Action::RotateCw));
        // The old default key is no longer bound (the action's set was replaced).
        assert_eq!(km.action_for(&chord("R")), None);
    }

    #[test]
    fn merge_accepts_an_array_of_keys() {
        let mut km = Keymap::defaults();
        let warnings = km.merge_toml("[keys]\nnext = [\"Space\", \"N\"]\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.action_for(&chord("Space")), Some(Action::Next));
        assert_eq!(km.action_for(&chord("N")), Some(Action::Next));
    }

    #[test]
    fn merge_warns_on_unknown_action_and_bad_key() {
        let mut km = Keymap::defaults();
        let warnings = km.merge_toml("[keys]\nteleport = \"T\"\ncopy = \"Ctrl+Nope\"\n");
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("teleport")));
        assert!(warnings.iter().any(|w| w.contains("Nope")));
    }

    #[test]
    fn merge_warns_on_a_duplicate_key() {
        let mut km = Keymap::defaults();
        // One file giving a key to two actions. (Taking a default's key is no clash:
        // `saved_keys_win_over_new_defaults`.)
        let warnings = km.merge_toml("[keys]\ninfo = \"Ctrl+C\"\ncopy = \"Ctrl+C\"\n");
        assert!(
            warnings.iter().any(|w| w.contains("bound to both")),
            "expected a duplicate-key warning, got {warnings:?}"
        );
    }

    #[test]
    fn malformed_toml_is_ignored_with_a_warning() {
        let mut km = Keymap::defaults();
        let warnings = km.merge_toml("this is not = = toml");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("parse error"));
        // Defaults survive intact.
        let chord = KeyChord::parse("Ctrl+C").unwrap();
        assert_eq!(km.action_for(&chord), Some(Action::Copy));
    }

    #[test]
    fn set_slot_steals_from_a_previous_owner() {
        let mut km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        // Assign Copy's key (Ctrl+C) to Info's primary slot → stolen from Copy.
        let stolen = km.set_slot(Action::Info, 0, chord("Ctrl+C"));
        assert_eq!(stolen, Some(Action::Copy));
        assert_eq!(km.action_for(&chord("Ctrl+C")), Some(Action::Info));
        // Copy no longer owns it (single-owner invariant), and no duplicate warning.
        assert!(!km.bindings_for(Action::Copy).contains(&chord("Ctrl+C")));
        assert!(km.clone().rebuild_index().is_empty());
    }

    #[test]
    fn set_slot_sets_primary_and_secondary_independently() {
        let mut km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(km.set_slot(Action::RotateCw, 0, chord("F6")), None);
        assert_eq!(km.set_slot(Action::RotateCw, 1, chord("F7")), None);
        assert_eq!(km.slot(Action::RotateCw, 0), Some(chord("F6")));
        assert_eq!(km.slot(Action::RotateCw, 1), Some(chord("F7")));
        assert_eq!(km.action_for(&chord("F6")), Some(Action::RotateCw));
        assert_eq!(km.action_for(&chord("F7")), Some(Action::RotateCw));
    }

    #[test]
    fn clear_slot_removes_a_binding_and_promotes() {
        let mut km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        // Previous Random defaults to [Z, Shift+X]; clearing the primary promotes the other.
        km.clear_slot(Action::RandomPrev, 0);
        assert_eq!(km.slot(Action::RandomPrev, 0), Some(chord("Shift+X")));
        assert_eq!(km.action_for(&chord("Z")), None);
    }

    /// The editor shows two keys. Changing one of them keeps the others that still work.
    #[test]
    fn set_slot_keeps_the_keys_the_editor_does_not_show() {
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        for slot in [0, 1] {
            let mut km = Keymap::defaults();
            km.set_slot(Action::PlayPause, slot, chord("F6"));
            assert_eq!(km.slot(Action::PlayPause, slot), Some(chord("F6")));
            for hidden in ["Cmd+Down", "Alt+Down", "NumpadEnter"] {
                let action = km.action_for(&chord(hidden));
                assert_eq!(action, Some(Action::PlayPause), "{hidden}, slot {slot}");
            }
            let replaced = ["P", "Enter"][slot];
            assert_eq!(km.action_for(&chord(replaced)), None);
        }
        // Taking one of its own hidden keys moves it into view.
        let mut km = Keymap::defaults();
        km.set_slot(Action::PlayPause, 1, chord("Alt+Down"));
        assert_eq!(km.slot(Action::PlayPause, 0), Some(chord("P")));
        assert_eq!(km.slot(Action::PlayPause, 1), Some(chord("Alt+Down")));
        assert_eq!(km.action_for(&chord("Enter")), None);
        // Its two visible keys change places, and nothing is lost.
        let mut km = Keymap::defaults();
        km.set_slot(Action::PlayPause, 1, chord("P"));
        assert_eq!(km.slot(Action::PlayPause, 0), Some(chord("Enter")));
        assert_eq!(km.slot(Action::PlayPause, 1), Some(chord("P")));
        assert_eq!(km.bindings_for(Action::PlayPause).len(), 5);
        // A single key put in the empty second place stays a single key.
        let mut km = Keymap::defaults();
        km.set_slot(Action::Next, 1, chord("Space"));
        assert_eq!(km.bindings_for(Action::Next), [chord("Space")]);
    }

    /// Task #241: Enter opens or plays, X is Random and Z goes back.
    #[test]
    fn enter_opens_x_is_random_and_z_goes_back() {
        let km = Keymap::defaults();
        let on = |s: &str| km.action_for(&KeyChord::parse(s).unwrap());
        for (key, action) in [
            ("P", Action::PlayPause),
            ("Enter", Action::PlayPause),
            ("NumpadEnter", Action::PlayPause),
            ("X", Action::Random),
            ("Z", Action::RandomPrev),
            ("Shift+X", Action::RandomPrev),
            ("Ctrl+Z", Action::Undo),
        ] {
            assert_eq!(on(key), Some(action), "{key}");
        }
        assert_eq!(on("Shift+Enter"), None);
        // The first key is the one menus, tooltips and hints teach; the editor shows two.
        let slot = |a, i| km.slot(a, i).unwrap().to_string();
        assert_eq!(slot(Action::PlayPause, 0), "P");
        assert_eq!(slot(Action::PlayPause, 1), "Enter");
        assert_eq!(slot(Action::Random, 0), "X");
        assert_eq!(slot(Action::RandomPrev, 0), "Z");
    }

    /// A shortcuts file from before #241 keeps its keys, and one that names only a few
    /// actions never loses a key to a default it doesn't mention.
    #[test]
    fn saved_keys_win_over_new_defaults() {
        let on = |km: &Keymap, s: &str| km.action_for(&KeyChord::parse(s).unwrap());
        let mut km = Keymap::defaults();
        let warnings = km.merge_toml(
            "[keys]\nrandom = [\"Enter\", \"NumpadEnter\"]\nrandom_prev = [\"Shift+Enter\"]\n\
             play_pause = [\"P\", \"Cmd+Down\", \"Alt+Down\"]\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(on(&km, "Enter"), Some(Action::Random));
        assert_eq!(on(&km, "Shift+Enter"), Some(Action::RandomPrev));
        assert_eq!(on(&km, "X"), None);

        for (line, key, action) in [
            ("random = \"Enter\"", "Enter", Action::Random),
            ("rotate_cw = \"X\"", "X", Action::RotateCw),
            ("mute_live_audio = \"Z\"", "Z", Action::MuteLiveAudio),
        ] {
            let mut km = Keymap::defaults();
            let warnings = km.merge_toml(&format!("[keys]\n{line}\n"));
            assert!(warnings.is_empty(), "{line}: {warnings:?}");
            assert_eq!(on(&km, key), Some(action), "{line}");
        }
        // The action that lost a default keeps its others, and shows the one that works.
        let mut km = Keymap::defaults();
        km.merge_toml("[keys]\nmute_live_audio = \"Z\"\n");
        let prev = km.slot(Action::RandomPrev, 0).unwrap();
        assert_eq!(prev.to_string(), "Shift+X");
    }

    #[test]
    fn a_keymap_save_keeps_comments_and_a_newer_versions_actions() {
        let km = Keymap::defaults();
        let text = format!(
            "# my keys\n{}\n[mine]\nnote = 1\n",
            km.to_toml()
                .replacen("[keys]\n", "[keys]\nfuture_action = [\"F13\"] # newer\n", 1)
        );
        assert_eq!(
            km.file_body(Some(&text)),
            None,
            "unchanged: nothing to write"
        );
        let mut edited = km.clone();
        edited.set_slot(Action::RotateCw, 0, KeyChord::parse("F6").unwrap());
        let out = edited.file_body(Some(&text)).expect("a change is written");
        assert!(out.starts_with("# my keys\n"));
        assert!(out.contains("future_action = [\"F13\"] # newer"));
        assert!(out.contains("[mine]\nnote = 1"));
        let mut back = Keymap::defaults();
        back.merge_toml(&out);
        assert_eq!(
            back.bindings_for(Action::RotateCw),
            edited.bindings_for(Action::RotateCw)
        );
    }

    #[test]
    fn to_toml_round_trips_including_a_cleared_action() {
        let mut km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        km.set_slot(Action::RotateCw, 0, chord("F6"));
        while !km.bindings_for(Action::Help).is_empty() {
            km.clear_slot(Action::Help, 0);
        }
        // Serialize, then load fresh defaults and merge the serialized text over them.
        let text = km.to_toml();
        let mut reloaded = Keymap::defaults();
        let warnings = reloaded.merge_toml(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(reloaded.action_for(&chord("F6")), Some(Action::RotateCw));
        // The cleared Help binding stays cleared (explicit `[]` in the file).
        assert_eq!(reloaded.action_for(&chord("/")), None);
        assert!(reloaded.bindings_for(Action::Help).is_empty());
    }

    #[test]
    fn reset_to_defaults_restores_bindings() {
        let mut km = Keymap::defaults();
        let chord = |s: &str| KeyChord::parse(s).unwrap();
        km.set_slot(Action::RotateCw, 0, chord("F6"));
        km.reset_to_defaults();
        assert_eq!(km.action_for(&chord("R")), Some(Action::RotateCw));
        assert_eq!(km.action_for(&chord("F6")), None);
    }

    #[test]
    fn every_default_chord_round_trips_through_its_string() {
        // The defaults are the contract the help overlay and editor render. Each
        // default chord must survive Display → parse, so what the user sees is what
        // reloads from config. (This is the guard that would catch binding a default
        // to a display-only key like the numpad digits.)
        let km = Keymap::defaults();
        for &action in Action::ALL {
            for chord in km.bindings_for(action) {
                let printed = chord.to_string();
                assert_eq!(
                    KeyChord::parse(&printed),
                    Some(*chord),
                    "{action:?} default chord {printed:?} does not round-trip",
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_symbol_uses_apple_modifier_glyphs_in_hig_order() {
        let p = |s: &str| KeyChord::parse(s).unwrap();
        // A bare key is just the key (no modifier → no thin space); the open-screen hints are
        // "O" and "⇧ O".
        assert_eq!(p("O").mac_symbol(), "O");
        assert_eq!(p("Shift+O").mac_symbol(), "\u{21e7}\u{2009}O");
        assert_eq!(p("Cmd+S").mac_symbol(), "\u{2318}\u{2009}S");
        // Modifiers always print ⌃⌥⇧⌘ (tight), then a thin space, then the key — regardless of
        // how the chord was written.
        assert_eq!(
            p("Shift+Ctrl+Alt+Cmd+F").mac_symbol(),
            "\u{2303}\u{2325}\u{21e7}\u{2318}\u{2009}F"
        );
        // Arrow keys render as glyphs; shortcut_label defers to mac_symbol on macOS.
        assert_eq!(p("Left").mac_symbol(), "\u{2190}");
        assert_eq!(p("Shift+O").shortcut_label(), "\u{21e7}\u{2009}O");
    }

    /// On a French keyboard the key that's called Z here prints W, and the two keys called [ and ] print ^ and $.
    /// Keys without Ctrl or Command go by their place, which is right, but people were shown the US name and looked
    /// for the wrong key (task #353). The host says what the keys print, and that's the name people see.
    #[test]
    fn a_key_without_ctrl_or_command_is_named_by_what_it_prints() {
        let p = |s: &str| KeyChord::parse(s).unwrap();
        let label = |s: &str| p(s).word_label();
        assert_eq!(label("Z"), "Z", "nobody has said what it prints");
        set_printed_keys(vec![
            (BlazeKey::KeyZ, "W".into()),
            (BlazeKey::KeyA, "Q".into()),
            (BlazeKey::BracketLeft, "^".into()),
            (BlazeKey::Comma, ";".into()),
            (BlazeKey::Digit6, "-".into()),
            (BlazeKey::ArrowLeft, "x".into()),
            (BlazeKey::KeyM, "".into()),
        ]);
        assert_eq!(label("Z"), "W");
        assert_eq!(label("Shift+Z"), "Shift+W");
        assert_eq!(label("Alt+Shift+Z"), "Alt+Shift+W");
        assert_eq!(label("["), "^");
        assert_eq!(label("X"), "X", "a key the host said nothing about");
        assert_eq!(label("M"), "M", "nor one it had no name for");
        // With Ctrl or Command the name already says what the key prints: a press goes by that
        // (`shortcut_key`).
        assert_eq!(label("Ctrl+Z"), "Ctrl+Z");
        assert_eq!(label("Cmd+A"), "Cmd+A");
        assert_eq!(label("Ctrl+Shift+Z"), "Ctrl+Shift+Z");
        // The digit row keeps its place and its name, as it does for a press. So do the keys that print nothing.
        assert_eq!(label("6"), "6");
        assert_eq!(label("Left"), "Left");
        // The keymap file keeps the US names, so it can go from one computer to another.
        assert_eq!(p("Z").to_string(), "Z");
        assert_eq!(p("Shift+[").to_string(), "Shift+[");
        #[cfg(target_os = "macos")]
        {
            assert_eq!(p("Z").mac_symbol(), "W");
            assert_eq!(p("Shift+Z").mac_symbol(), "\u{21e7}\u{2009}W");
            assert_eq!(p("Z").mac_symbol_editor(), "W");
            assert_eq!(p("Cmd+Z").mac_symbol(), "\u{2318}\u{2009}Z");
            // "<" and ">" stand for Shift with the comma and the period on a US keyboard. On another one those
            // keys type something else with Shift, so there the keys are named.
            assert_eq!(p("Shift+,").mac_symbol(), "\u{21e7}\u{2009};");
            assert_eq!(p("Shift+.").mac_symbol(), "\u{21e7}\u{2009}.");
        }
        // Another keyboard layout, and then none.
        set_printed_keys(vec![(BlazeKey::KeyZ, "Y".into())]);
        assert_eq!(label("Z"), "Y");
        assert_eq!(label("["), "[");
        set_printed_keys(Vec::new());
        assert_eq!(label("Z"), "Z");
        #[cfg(target_os = "macos")]
        assert_eq!(p("Shift+,").mac_symbol(), "<");
    }

    /// Every number pad key shows as a short `Num x` label (the owner's request: "NumpadSubtract"
    /// was far wider than the Shortcuts editor's key fields), but saves and reloads under
    /// its full name, so an existing keymap.toml still means the same keys.
    #[test]
    fn number_pad_keys_show_short_and_save_in_full() {
        let p = |s: &str| KeyChord::parse(s).unwrap();
        assert_eq!(p("NumpadSubtract").word_label(), "Num -");
        assert_eq!(p("Ctrl+NumpadAdd").word_label(), "Ctrl+Num +");
        assert_eq!(p("NumpadEnter").word_label(), "Num Enter");
        assert_eq!(p("Shift+Space").word_label(), "Shift+Space");
        use BlazeKey::*;
        let pad = [
            NumpadEnter,
            NumpadAdd,
            NumpadSubtract,
            NumpadMultiply,
            NumpadDivide,
            NumpadDecimal,
            Numpad0,
            Numpad1,
            Numpad2,
            Numpad3,
            Numpad4,
            Numpad5,
            Numpad6,
            Numpad7,
            Numpad8,
            Numpad9,
        ];
        for code in pad {
            let chord = KeyChord {
                code,
                ctrl: false,
                shift: false,
                alt: false,
                logo: false,
            };
            let label = chord.word_label();
            assert!(label.starts_with("Num ") && label.len() <= 9, "{label}");
            assert_eq!(chord.to_string(), code.as_str(), "saved in full");
        }
        // The others still parse back from what is saved.
        for name in ["NumpadSubtract", "Ctrl+NumpadAdd", "NumpadEnter"] {
            assert_eq!(p(name).to_string(), name);
        }
    }

    #[test]
    fn full_default_map_survives_a_toml_round_trip() {
        // Serialize the entire default keymap and reload it: every action's bindings
        // must come back identical (stronger than the single-cleared-action case).
        let km = Keymap::defaults();
        let mut reloaded = Keymap::defaults();
        let warnings = reloaded.merge_toml(&km.to_toml());
        assert!(warnings.is_empty(), "{warnings:?}");
        for &action in Action::ALL {
            assert_eq!(
                reloaded.bindings_for(action),
                km.bindings_for(action),
                "{action:?} bindings drifted across the TOML round-trip",
            );
        }
    }
}

#[cfg(test)]
mod subtitle_key_tests {
    use super::*;
    use crate::action::Action;

    /// Pressing `C` resolves to the captions toggle — through the same lookup a real
    /// keypress uses. A default that silently lost to an existing binding would look
    /// exactly like a broken feature.
    #[test]
    fn pressing_c_toggles_subtitles() {
        let km = Keymap::defaults();
        let c = KeyChord::parse("C").unwrap();
        assert_eq!(km.action_for(&c), Some(Action::ToggleSubtitles));
    }

    /// And nothing else claims bare `C`.
    #[test]
    fn nothing_else_claims_bare_c() {
        let km = Keymap::defaults();
        let c = KeyChord::parse("C").unwrap();
        let owners: Vec<Action> = Action::ALL
            .iter()
            .copied()
            .filter(|a| km.bindings_for(*a).contains(&c))
            .collect();
        assert_eq!(owners, vec![Action::ToggleSubtitles]);
    }
}

#[cfg(test)]
mod quick_sort_binding_tests {
    use super::*;

    /// The keys must actually resolve to a Quick Sort action — the whole feature is unreachable if they don't, and no other test walks chord → action for these.
    #[test]
    fn shift_and_a_digit_resolve_to_the_slots() {
        let km = Keymap::defaults();
        let of = |keys: &str| km.action_for(&KeyChord::parse(keys).unwrap());
        for slot in 0u8..10 {
            let keys = format!("Shift+{}", (slot + 1) % 10);
            assert_eq!(of(&keys), Some(Action::QuickSort(slot)), "{keys}");
        }
        for slot in 10..crate::quick_sort::SLOT_COUNT {
            assert!(km.bindings_for(Action::QuickSort(slot as u8)).is_empty());
        }
        // Free for ratings.
        for digit in 1..=7 {
            assert_eq!(of(&digit.to_string()), None, "{digit}");
        }
    }

    /// A bare letter or number never moves, copies or deletes a file: somebody types a name, and the photo has the keys (the owner, 2026-12-30).
    #[test]
    fn no_bare_letter_or_number_does_anything_to_a_file() {
        let km = Keymap::defaults();
        for key in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars() {
            let action = km.action_for(&KeyChord::parse(&key.to_string()).unwrap());
            let does = action.is_some_and(|a| {
                matches!(
                    a,
                    Action::QuickSort(_)
                        | Action::Delete
                        | Action::DeletePermanent
                        | Action::DeleteTrashed
                        | Action::DeleteSelected
                        | Action::Rename
                        | Action::AdvancedRename
                        | Action::RenameChecked
                        | Action::SaveRotation
                        | Action::Export
                        | Action::Quit
                )
            });
            assert!(!does, "{key}: {action:?}");
        }
    }
}

#[cfg(test)]
mod editor_group_tests {
    use super::*;

    /// Task #94 regression (owner-caught): `SkipNext` shipped without an
    /// EDITOR_GROUPS row, so the Shortcuts editor never showed it. The table is
    /// deliberately curated, but every action carrying a DEFAULT chord must be
    /// visible in the editor — otherwise its binding exists and can conflict
    /// with user rebinds while being invisible and uneditable.
    #[test]
    fn every_action_with_a_default_chord_is_editable() {
        let defaults = Keymap::defaults();
        let editable: Vec<Action> = EDITOR_GROUPS
            .iter()
            .flat_map(|(_, actions)| actions.iter().copied())
            .collect();
        for action in Action::ALL {
            if !defaults.bindings_for(*action).is_empty() {
                assert!(
                    editable.contains(action),
                    "{} has a default binding but no Shortcuts-editor row",
                    action.id()
                );
            }
        }
    }
}
