//! What a key means while Browse has the keys (task #260). The `AppCore` half is `app_core_impl/browse_keys.rs`.
//!
//! The arrows do the most useful thing where somebody is, "somewhat like what Finder does" (the owner, 2026-12-28): here
//! they move the focus from row to row. Return opens it, and the chords for a folder's parent, for Back and Forward and
//! for opening are Finder's on the Mac and Explorer's elsewhere. What's in the keymap is asked by its command, so
//! somebody's own keys work here as well.
//!
//! **Every other command is about the photo in the viewer, and nobody who looks at a row means that photo.** So only
//! those on a list get through that change neither the photo nor which one it is ([`leaves_the_photo_alone`]). A command
//! that's added to Blaze later isn't on it until somebody has thought about it.

use crate::action::Action;
use crate::blaze_key::BlazeKey;
use crate::browse::Layout;
use crate::contract::Modifiers;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Rows(isize),
    Lines(isize),
    Pages(isize),
    First,
    Last,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Meaning {
    /// So many rows on, or back.
    Move(isize),
    /// The row below in the grid, or above.
    Line(isize),
    /// A page on, or back.
    Page(isize),
    /// Show what's in the folder below its row, or hide it again.
    Unfold(bool),
    /// The first row, or the last.
    First,
    Last,
    Open,
    Up,
    Back,
    Forward,
    /// The same steps with Shift: what's on the way is selected, too.
    Reach(Step),
    /// Check what's selected, or take the checks away.
    Check,
    PickAll,
    PickNone,
    /// Show the selected folder or files in the viewer, or the listed folder.
    View,
    /// The selected files go to the Trash.
    Trash,
    /// Somebody types another name for the selected file or folder.
    Rename,
    /// The dialog with patterns and metadata, for what's selected.
    AdvancedRename,
    NewFolder,
    /// The selected files, for Paste.
    Copy,
    Cut,
    Paste {
        moving: bool,
    },
    Refresh,
    /// Larger pictures, or smaller ones.
    Larger,
    Smaller,
    /// Clear the filter. Without one it's the viewer's, which quits.
    Leave,
    /// It's the viewer's in any case.
    Viewer,
    /// It would do something to the photo in the viewer.
    AboutThePhoto,
    /// It has none here.
    Nothing,
}

/// What a key press means. `action` is what the keymap says it is, `mac` whether Finder's chords count or Explorer's.
pub fn of_key(
    key: BlazeKey,
    mods: Modifiers,
    action: Option<Action>,
    layout: Layout,
    mac: bool,
) -> Meaning {
    use BlazeKey::*;
    let plain = mods == Modifiers::NONE;
    // ⌘ on the Mac and Alt elsewhere, and nothing else.
    let chord = match mac {
        true => {
            mods == Modifiers {
                logo: true,
                ..Modifiers::NONE
            }
        }
        false => {
            mods == Modifiers {
                alt: true,
                ..Modifiers::NONE
            }
        }
    };
    let grid = layout == Layout::Grid;
    // As in Finder. Without ⌘, or Ctrl elsewhere, they zoom the photo like everywhere in Blaze.
    let sizes = match mac {
        true => mods.logo && !mods.ctrl && !mods.alt,
        false => mods.ctrl && !mods.logo && !mods.alt,
    };
    // Command-Return is Export's by the photo. Nobody exports from in here (the owner, 2026-12-29).
    let command = match mac {
        true => chord,
        false => {
            mods == Modifiers {
                ctrl: true,
                ..Modifiers::NONE
            }
        }
    };
    let shift = mods
        == Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
    match key {
        Enter | NumpadEnter if command => Meaning::View,
        KeyV if command => Meaning::Paste { moving: false },
        // Finder's Move Item Here. It has no Cut.
        KeyV if mac && mods.logo && mods.alt && !mods.ctrl && !mods.shift => {
            Meaning::Paste { moving: true }
        }
        KeyX if command && !mac => Meaning::Cut,
        // Finder's, and Explorer's (the owner, 2026-12-29).
        KeyN if mods.shift && !mods.alt && mods.logo == mac && mods.ctrl != mac => {
            Meaning::NewFolder
        }
        // Beside F2, which is the keymap's: one without Fn on the Mac (the owner, 2026-12-29).
        Enter | NumpadEnter if shift && mac => Meaning::Rename,
        ArrowUp if shift && grid => Meaning::Reach(Step::Lines(-1)),
        ArrowDown if shift && grid => Meaning::Reach(Step::Lines(1)),
        ArrowLeft if shift && grid => Meaning::Reach(Step::Rows(-1)),
        ArrowRight if shift && grid => Meaning::Reach(Step::Rows(1)),
        ArrowUp if shift => Meaning::Reach(Step::Rows(-1)),
        ArrowDown if shift => Meaning::Reach(Step::Rows(1)),
        PageUp if shift => Meaning::Reach(Step::Pages(-1)),
        PageDown if shift => Meaning::Reach(Step::Pages(1)),
        Home if shift => Meaning::Reach(Step::First),
        End if shift => Meaning::Reach(Step::Last),
        // With Shift as well: that's how a + is typed on many keyboards.
        Equal | NumpadAdd if sizes => Meaning::Larger,
        Minus | NumpadSubtract if sizes && !mods.shift => Meaning::Smaller,
        ArrowUp | ArrowDown if plain => {
            let by = if key == ArrowUp { -1 } else { 1 };
            if grid {
                Meaning::Line(by)
            } else {
                Meaning::Move(by)
            }
        }
        ArrowLeft if plain && grid => Meaning::Move(-1),
        ArrowRight if plain && grid => Meaning::Move(1),
        ArrowLeft if plain => Meaning::Unfold(false),
        ArrowRight if plain => Meaning::Unfold(true),
        ArrowUp if chord => Meaning::Up,
        ArrowDown if chord => Meaning::Open,
        BracketLeft if chord && mac => Meaning::Back,
        BracketRight if chord && mac => Meaning::Forward,
        ArrowLeft if chord && !mac => Meaning::Back,
        ArrowRight if chord && !mac => Meaning::Forward,
        // With anything else held, too: an arrow that goes to another photo from in here would surprise everybody.
        ArrowUp | ArrowDown | ArrowLeft | ArrowRight => Meaning::Nothing,
        PageUp if plain => Meaning::Page(-1),
        PageDown if plain => Meaning::Page(1),
        Home if plain => Meaning::First,
        End if plain => Meaning::Last,
        Enter | NumpadEnter if plain => Meaning::Open,
        Escape if plain => Meaning::Leave,
        // It turns what's on screen, and only there until somebody saves it. The keys stay here. A button for it beside the photo hands them over, as every other
        // one does, so this isn't in `leaves_the_photo_alone`.
        _ if (mods.logo || mods.ctrl)
            && matches!(action, Some(Action::RotateCw | Action::RotateCcw)) =>
        {
            Meaning::Viewer
        }
        _ => action.map_or(Meaning::Nothing, of_command),
    }
}

/// What a command means, whether it comes from a key or from the menu bar.
pub fn of_command(action: Action) -> Meaning {
    match action {
        Action::OpenParent => Meaning::Up,
        Action::ToggleSelected => Meaning::Check,
        Action::SelectAll => Meaning::PickAll,
        Action::DeselectAll => Meaning::PickNone,
        Action::Refresh => Meaning::Refresh,
        Action::Delete => Meaning::Trash,
        Action::Rename => Meaning::Rename,
        Action::AdvancedRename => Meaning::AdvancedRename,
        Action::Copy => Meaning::Copy,
        // The keys to go through photos. Here they'd leave somebody with another photo than they had.
        Action::Next | Action::Prev | Action::Random | Action::RandomPrev | Action::SkipNext => {
            Meaning::Nothing
        }
        Action::PanLeft | Action::PanRight | Action::PanUp | Action::PanDown => Meaning::Nothing,
        a if leaves_the_photo_alone(a) => Meaning::Viewer,
        _ => Meaning::AboutThePhoto,
    }
}

/// The commands that do something to the file itself, or put it somewhere.
pub(crate) fn changes_the_file(action: Action) -> bool {
    use Action::*;
    matches!(
        action,
        Delete
            | DeletePermanent
            | Rename
            | AdvancedRename
            | SaveRotation
            | AddToAlbum
            | RemoveFromAlbum
            | ToggleFavorite
            | ToggleSelected
            | QuickSort(_)
    )
}

/// The commands that change neither the photo in the viewer, nor its file, nor which one it is.
pub(crate) fn leaves_the_photo_alone(action: Action) -> bool {
    use Action::*;
    matches!(
        action,
        // What's playing.
        PlayPause
            | FrameNext
            | FramePrev
            | ChapterPrev
            | ChapterNext
            | SpeedSlower
            | SpeedFaster
            | SpeedNormal
            | MuteLiveAudio
            | ToggleSubtitles
            | SubtitleCycle
            | AudioNext
            | AudioPrev
            // What was thrown away before, from wherever.
            | DeleteTrashed
            // They name the checked files, so they're about those wherever somebody is (task #414).
            | RenameChecked
            | DeleteSelected
            // How it's looked at.
            | ZoomIn
            | ZoomOut
            | ScaleFit
            | ScaleFill
            | ScaleOriginal
            | ToggleOriginal
            | Fullscreen
            // Panels and windows.
            | Info
            | FullExif
            | Help
            | Browse
            | BrowseGrid
            | BrowseList
            | GoToFolder
            | ConnectToServer
            | FolderTree
            | ShowSelected
            | Thumbnails
            | TogglePanels
            | ShowTranscript
            | ToggleToolbar
            | Settings
            | Documentation
            | About
            | Quit
            // What somebody opens by name, and what's listed.
            | OpenFile
            | OpenFolder
            | OpenLibrary
            | ShowArchives
            | ShowAudio
            | ShowSource
            | CancelScan
            // The last thing done to a file, whichever it was.
            | Undo
    )
}

/// The row to go to in a grid of `columns`, `by` lines from `row`. It stays in its column, and where there's no line
/// it stays altogether. The last line may be shorter.
pub fn line_from(row: usize, by: isize, columns: usize, rows: usize) -> usize {
    let columns = columns.max(1);
    let (line, last) = (row / columns, rows.saturating_sub(1) / columns);
    match line.checked_add_signed(by) {
        Some(to) if to <= last => (to * columns + row % columns).min(rows.saturating_sub(1)),
        _ => row,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;

    fn with(name: &str) -> Modifiers {
        Modifiers {
            ctrl: name == "ctrl",
            shift: name == "shift",
            alt: name == "alt",
            logo: name == "logo",
        }
    }

    #[test]
    fn arrows_go_through_a_list_and_a_grid() {
        use BlazeKey::*;
        let list = |key| of_key(key, NONE, None, Layout::List, true);
        assert_eq!(
            (list(ArrowUp), list(ArrowDown)),
            (Meaning::Move(-1), Meaning::Move(1))
        );
        assert_eq!(
            (list(ArrowLeft), list(ArrowRight)),
            (Meaning::Unfold(false), Meaning::Unfold(true))
        );
        let grid = |key| of_key(key, NONE, None, Layout::Grid, true);
        assert_eq!(
            (grid(ArrowUp), grid(ArrowDown)),
            (Meaning::Line(-1), Meaning::Line(1))
        );
        assert_eq!(
            (grid(ArrowLeft), grid(ArrowRight)),
            (Meaning::Move(-1), Meaning::Move(1))
        );
    }

    /// A grid of 4 with 10 rows: 0-3, 4-7, 8-9.
    #[test]
    fn a_line_in_a_grid_keeps_its_column() {
        let from = |row, by| line_from(row, by, 4, 10);
        assert_eq!((from(1, 1), from(5, 1), from(5, -1)), (5, 9, 1));
        assert_eq!((from(2, -1), from(9, 1)), (2, 9), "no line there");
        assert_eq!(from(7, 1), 9, "the last line is shorter");
        assert_eq!((line_from(0, 1, 0, 3), line_from(0, 1, 4, 0)), (1, 0));
    }

    /// ⌘= and ⌘− change the pictures here (the owner, 2026-12-29). By themselves the same keys zoom the photo.
    #[test]
    fn the_size_has_the_keys_of_the_systems_file_browser() {
        use BlazeKey::*;
        let shift_and = |m: Modifiers| Modifiers { shift: true, ..m };
        for (mac, ours, others) in [(true, "logo", "ctrl"), (false, "ctrl", "logo")] {
            for layout in [Layout::List, Layout::Grid] {
                let of = |key, mods| of_key(key, mods, Some(Action::ZoomIn), layout, mac);
                let ours = with(ours);
                assert_eq!(of(Equal, ours), Meaning::Larger);
                assert_eq!(of(Equal, shift_and(ours)), Meaning::Larger);
                assert_eq!(of(NumpadAdd, ours), Meaning::Larger);
                assert_eq!(of(Minus, ours), Meaning::Smaller);
                assert_eq!(of(NumpadSubtract, ours), Meaning::Smaller);
                for mods in [NONE, with("shift"), with("alt"), with(others)] {
                    assert_eq!(of(Equal, mods), Meaning::Viewer);
                    assert_eq!(of(Minus, mods), Meaning::Viewer);
                }
            }
        }
    }

    /// The chords people know from the file manager of their system.
    #[test]
    fn folders_go_by_the_systems_own_chords() {
        use BlazeKey::*;
        let mac = |key| of_key(key, with("logo"), None, Layout::List, true);
        assert_eq!((mac(ArrowUp), mac(ArrowDown)), (Meaning::Up, Meaning::Open));
        assert_eq!(
            (mac(BracketLeft), mac(BracketRight)),
            (Meaning::Back, Meaning::Forward)
        );
        let pc = |key| of_key(key, with("alt"), None, Layout::List, false);
        assert_eq!((pc(ArrowUp), pc(ArrowDown)), (Meaning::Up, Meaning::Open));
        assert_eq!(
            (pc(ArrowLeft), pc(ArrowRight)),
            (Meaning::Back, Meaning::Forward)
        );
        for mods in ["ctrl", "alt"] {
            for key in [ArrowUp, ArrowDown, ArrowLeft, ArrowRight] {
                let next = Some(Action::NextFolder);
                assert_eq!(
                    of_key(key, with(mods), next, Layout::Grid, true),
                    Meaning::Nothing
                );
            }
        }
    }

    #[test]
    fn shift_selects_what_is_on_the_way() {
        use BlazeKey::*;
        let of = |key, layout| of_key(key, with("shift"), None, layout, true);
        for (key, list, grid) in [
            (ArrowDown, Meaning::Reach(Step::Rows(1)), Step::Lines(1)),
            (ArrowUp, Meaning::Reach(Step::Rows(-1)), Step::Lines(-1)),
            (ArrowRight, Meaning::Nothing, Step::Rows(1)),
            (ArrowLeft, Meaning::Nothing, Step::Rows(-1)),
            (End, Meaning::Reach(Step::Last), Step::Last),
            (PageUp, Meaning::Reach(Step::Pages(-1)), Step::Pages(-1)),
        ] {
            assert_eq!(of(key, Layout::List), list);
            assert_eq!(of(key, Layout::Grid), Meaning::Reach(grid));
        }
        let view = |mods, mac| of_key(Enter, with(mods), Some(Action::Export), Layout::List, mac);
        assert_eq!(
            (view("logo", true), view("ctrl", false)),
            (Meaning::View, Meaning::View)
        );
        assert_ne!(view("ctrl", true), Meaning::View);
        // Rename: Shift-Return on the Mac, and everywhere the keymap's F2, or what somebody has instead.
        let name = |key, mods, mac| {
            let chord = with(mods).chord_with(key);
            let action = crate::keymap::Keymap::defaults().action_for(&chord);
            of_key(key, with(mods), action, Layout::List, mac) == Meaning::Rename
        };
        assert!(name(F2, "", true) && name(F2, "", false) && name(Enter, "shift", true));
        assert!(!name(Enter, "shift", false) && !name(Enter, "", true) && !name(F2, "alt", true));
    }

    /// Whatever gets through to the viewer is written down here once more, by its name. So a command that's added to
    /// Blaze can't come through by accident, and one that changes the photo can't be put on the list by mistake.
    #[test]
    fn only_what_leaves_the_photo_alone_gets_through() {
        let through = Action::ALL
            .iter()
            .filter(|&&a| of_command(a) == Meaning::Viewer);
        for action in through {
            let name = format!("{action:?}");
            let bad = [
                "Delete",
                "Rotate",
                "Save",
                "Export",
                "QuickSort",
                "Album",
                "Favorite",
                "Copy",
                "Describe",
                "Ask",
                "Reveal",
                "Next",
                "Prev",
                "Random",
                "Slideshow",
                "PlayFolder",
                "Recursive",
                "Compare",
                "GoTo",
                "Rename",
            ];
            let playing = [
                "FrameNext",
                "FramePrev",
                "ChapterNext",
                "ChapterPrev",
                "AudioNext",
                "AudioPrev",
                // This is where Browse goes. The others are about the viewer.
                "GoToFolder",
                // And this is about what's in the Trash already.
                "DeleteTrashed",
                // They name the checked files, wherever they're given.
                "DeleteSelected",
                "RenameChecked",
            ];
            assert!(
                playing.contains(&&*name) || !bad.iter().any(|b| name.contains(b)),
                "{name}"
            );
        }
        assert_eq!(of_command(Action::DeletePermanent), Meaning::AboutThePhoto);
        assert_eq!(of_command(Action::DeleteSelected), Meaning::Viewer);
        assert_eq!(of_command(Action::Delete), Meaning::Trash);
        assert_eq!(of_command(Action::Rename), Meaning::Rename);
        assert_eq!(of_command(Action::AdvancedRename), Meaning::AdvancedRename);
        assert_eq!(of_command(Action::QuickSort(0)), Meaning::AboutThePhoto);
    }
}
