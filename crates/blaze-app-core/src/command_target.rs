//! Which files a command is about, and what the menus say (task #414; the owner, 2026-12-31).
//!
//! **Current follows the viewer, Selected follows the list, Checked follows the person across folders.** An ordinary command, such as Rename, is about the photo in the
//! viewer or about the blue rows, whichever of the two has the keys. What's checked never changes that, and with no blue row there's nothing to do: no other files are
//! looked for. A command for the checked files says so in its name, also when it's one, and it's about the same ones wherever it's given.
//!
//! This is the only place that decides it. The hosts show these words, and the `AppCore` half (`app_core_impl/command_target.rs`) goes by the same facts when a command is
//! given. Nothing in here has an effect.

use crate::words::number;

/// What's said instead of doing anything while no row is blue.
pub const NOTHING_SELECTED: &str = "Nothing is selected in the file list";
pub const NOTHING_CHECKED: &str = "Nothing is checked";

/// The blue rows, while the list has the keys.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rows {
    pub selected: usize,
    /// How many files and folders on a disk that is for a command: what's in a selected folder goes along with it. None for pages of a PDF or photos in an archive.
    pub items: usize,
    pub folders: bool,
    /// How many of them are files, which can be checked, and whether all of those are.
    pub files: usize,
    pub checked: bool,
}

/// All that it depends on. Two moments with the same facts have the same menus.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Facts {
    /// `None`: the viewer has the keys.
    pub rows: Option<Rows>,
    /// The photo on screen is a file of its own, which can be renamed and deleted.
    pub file: bool,
    /// The checked files on disk, in whichever folders.
    pub checked: usize,
    /// Moving those to the Trash asks first.
    pub asks: bool,
    /// There's a photo on screen, which can be checked, and whether it is.
    pub photo: Option<bool>,
    /// Uncheck All by the photo: how many that is, and whether some are in folders that the viewer isn't in.
    pub unchecks: (usize, bool),
    /// The viewer has a photo library that can be changed: what Delete, Delete Immediately and Delete Checked are called there ("" where there's none), and how many of its
    /// photos are checked.
    pub library: Option<([&'static str; 3], usize)>,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileCommand {
    /// In the words of this system's menus. "": it isn't there.
    pub title: String,
    pub enabled: bool,
}

/// The File menu's commands that change files.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileCommands {
    pub rename: FileCommand,
    /// Not there with several rows, for which Rename is the same.
    pub advanced_rename: FileCommand,
    pub rename_checked: FileCommand,
    pub trash: FileCommand,
    /// For good. Only for the photo on screen: nobody deletes rows or checked files like that.
    pub delete: FileCommand,
    pub trash_checked: FileCommand,
    /// In the Edit menu: Deselect All for the blue rows, and Uncheck All by the photo.
    pub none: FileCommand,
    /// Check or Uncheck, whichever it would do: the photo, or the files among the blue rows.
    pub check: FileCommand,
}

struct Words {
    trash: &'static str,
    delete: &'static str,
    bin: &'static str,
}

const WORDS: Words = if cfg!(target_os = "macos") {
    Words {
        trash: "Move to Trash",
        delete: "Delete Immediately…",
        bin: crate::batch::TRASH,
    }
} else {
    Words {
        trash: "Delete",
        delete: "Delete Permanently",
        bin: crate::batch::TRASH,
    }
};

/// "12 Checked Files", and without a number when there are none.
pub fn checked_files(count: usize) -> String {
    match count {
        0 => "Checked Files".into(),
        1 => "1 Checked File".into(),
        n => format!("{} Checked Files", number(n)),
    }
}

/// "Move 12 Checked Files to Trash", without the dots of a menu.
pub fn trash_checked(count: usize) -> String {
    format!("Move {} to {}", checked_files(count), WORDS.bin)
}

pub fn file_commands(facts: &Facts) -> FileCommands {
    let command = |title: &str, enabled| FileCommand {
        title: title.into(),
        enabled: enabled && !title.is_empty(),
    };
    let checked = facts.checked > 0;
    // By the photo a small dialog asks for the name, so that has the dots. In the list the row has the field.
    let (rename, advanced) = match facts.rows {
        Some(rows) if rows.selected > 1 => {
            let words = crate::rename_words::rename(rows.items.max(2), rows.folders);
            (command(&format!("{words}…"), rows.items > 0), "")
        }
        Some(rows) => (command("Rename", rows.items > 0), "Advanced Rename…"),
        None => (command("Rename…", facts.file), "Advanced Rename…"),
    };
    let names_checked = format!("Rename {}…", checked_files(facts.checked));
    let none = match (facts.rows, facts.unchecks) {
        (Some(rows), _) => command("Deselect All", rows.selected > 0),
        // It says how far it reaches, as somebody may not think of those in other folders any more.
        (None, (1, true)) => command("Uncheck 1 File", true),
        (None, (n, true)) => command(&format!("Uncheck All {} Files", number(n)), true),
        (None, (n, false)) => command("Uncheck All", n > 0),
    };
    let check = match facts.rows {
        Some(rows) => {
            let verb = if rows.checked { "Uncheck" } else { "Check" };
            let several = format!("{verb} {} Files", number(rows.files));
            command(if rows.files > 1 { &several } else { verb }, rows.files > 0)
        }
        None => {
            let verb = if facts.photo == Some(true) {
                "Uncheck"
            } else {
                "Check"
            };
            command(verb, facts.photo.is_some())
        }
    };
    let mut all = FileCommands {
        check,
        advanced_rename: command(advanced, rename.enabled),
        rename,
        rename_checked: command(&names_checked, checked),
        trash: command(WORDS.trash, facts.file),
        delete: command(WORDS.delete, facts.file),
        trash_checked: command(
            &(trash_checked(facts.checked) + if facts.asks { "…" } else { "" }),
            checked,
        ),
        none,
    };
    match (facts.rows, facts.library) {
        (Some(rows), _) => {
            all.trash.enabled = rows.items > 0;
            all.delete.enabled = false;
        }
        // They're never grey there: a grey item swallows its key without a word, and the photo may only be on its way.
        (None, Some(([first, all_of_it, those], count))) => {
            all.trash = command(first, true);
            all.delete = command(all_of_it, true);
            all.trash_checked = command(those, count > 0);
        }
        (None, None) => {}
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(c: &FileCommands) -> [&FileCommand; 6] {
        [
            &c.rename,
            &c.advanced_rename,
            &c.trash,
            &c.delete,
            &c.rename_checked,
            &c.trash_checked,
        ]
    }

    #[test]
    fn a_check_changes_no_ordinary_command() {
        let rows = |selected, items, folders| {
            Some(Rows {
                selected,
                items,
                folders,
                ..Default::default()
            })
        };
        for rows in [None, rows(0, 0, false), rows(1, 1, false), rows(3, 2, true)] {
            for file in [false, true] {
                let with = |checked| {
                    let facts = Facts {
                        rows,
                        file,
                        checked,
                        asks: checked > 1,
                        ..Default::default()
                    };
                    file_commands(&facts)
                };
                for checked in [1, 2, 12, 12_000] {
                    assert_eq!(
                        all(&with(checked))[..4],
                        all(&with(0))[..4],
                        "{rows:?} {checked}"
                    );
                    assert!(
                        with(checked).rename_checked.enabled && with(checked).trash_checked.enabled
                    );
                }
                assert!(!with(0).rename_checked.enabled && !with(0).trash_checked.enabled);
            }
        }
    }

    #[test]
    fn the_words() {
        let facts = Facts {
            file: true,
            checked: 12,
            asks: true,
            ..Default::default()
        };
        let says = file_commands(&facts);
        assert_eq!(says.rename.title, "Rename…");
        assert_eq!(says.rename_checked.title, "Rename 12 Checked Files…");
        assert_eq!(
            says.trash_checked.title,
            format!("Move 12 Checked Files to {}…", crate::batch::TRASH)
        );
        let one = file_commands(&Facts {
            checked: 1,
            asks: false,
            ..facts
        });
        assert_eq!(one.rename_checked.title, "Rename 1 Checked File…");
        assert_eq!(
            one.trash_checked.title,
            format!("Move 1 Checked File to {}", crate::batch::TRASH)
        );
        let none = file_commands(&Facts {
            checked: 0,
            ..facts
        });
        assert_eq!(
            (
                none.rename_checked.title.as_str(),
                none.rename_checked.enabled
            ),
            ("Rename Checked Files…", false)
        );
        let several = Rows {
            selected: 3,
            items: 3,
            folders: false,
            ..Default::default()
        };
        let several = file_commands(&Facts {
            rows: Some(several),
            ..facts
        });
        assert_eq!(several.rename.title, "Rename 3 Files…");
        assert_eq!(several.advanced_rename, FileCommand::default());
        assert!(several.trash.enabled && !several.delete.enabled);
        assert_eq!(several.none.title, "Deselect All");
        let check = |rows, photo| {
            let check = file_commands(&Facts {
                rows,
                photo,
                ..facts
            })
            .check;
            (check.title, check.enabled)
        };
        let rows = |files, checked| {
            Some(Rows {
                selected: 8,
                items: 8,
                files,
                checked,
                ..Default::default()
            })
        };
        assert_eq!(check(rows(8, false), None), ("Check 8 Files".into(), true));
        assert_eq!(check(rows(8, true), None), ("Uncheck 8 Files".into(), true));
        assert_eq!(check(rows(1, true), None), ("Uncheck".into(), true));
        assert_eq!(
            check(rows(0, false), Some(true)),
            ("Check".into(), false),
            "only folders"
        );
        assert_eq!(check(None, Some(true)), ("Uncheck".into(), true));
        assert_eq!(check(None, None), ("Check".into(), false));
        let none = |unchecks| {
            let none = file_commands(&Facts { unchecks, ..facts }).none;
            (none.title, none.enabled)
        };
        assert_eq!(none((0, false)), ("Uncheck All".into(), false));
        assert_eq!(none((3, false)), ("Uncheck All".into(), true));
        assert_eq!(none((12, true)), ("Uncheck All 12 Files".into(), true));
        assert_eq!(none((1, true)), ("Uncheck 1 File".into(), true));
    }

    /// In the list of a library's place they're about files again, and never about what's checked in the library.
    #[test]
    fn a_library_has_its_own_words() {
        let library = Some((
            [
                "Remove from Album",
                "Delete from Library…",
                "Delete Checked from Library…",
            ],
            2,
        ));
        let says = file_commands(&Facts {
            library,
            ..Default::default()
        });
        assert_eq!(
            (says.trash.title.as_str(), says.trash.enabled),
            ("Remove from Album", true)
        );
        assert!(says.trash_checked.enabled && !says.rename_checked.enabled);
        let rows = Some(Rows {
            selected: 1,
            items: 1,
            folders: false,
            ..Default::default()
        });
        let says = file_commands(&Facts {
            library,
            rows,
            ..Default::default()
        });
        assert_eq!(says.trash.title, WORDS.trash);
        assert!(!says.trash_checked.enabled);
    }
}
