//! Read a settings file one value at a time (the text half of [`crate::settings`]).
//!
//! A value this version doesn't know, such as one written by a newer version, costs only that
//! setting. So does a typo on one line. Everything else in the file still counts, above all the
//! Quick Sort folders and the pinned folder that keeps folder history off.

use toml::{Table, Value};

use crate::settings::Settings;

/// What a settings file says.
pub(crate) struct Read {
    pub settings: Settings,
    /// The file's own values, without the ones that couldn't be used.
    pub table: Table,
    /// Dotted paths of the values that couldn't be used.
    pub unusable: Vec<String>,
}

/// `None` when the text isn't TOML at all.
pub(crate) fn read(text: &str) -> Option<Read> {
    let table: Table = toml::from_str(text).ok()?;
    let mut unusable = Vec::new();
    let fits = |t: Table| t.try_into::<Settings>().is_ok();
    let table = usable(table, "", &fits, &mut unusable);
    Some(Read {
        settings: table.clone().try_into().ok()?,
        table,
        unusable,
    })
}

/// [`read`] for a damaged file: skip the lines that aren't TOML by themselves. Settings are one
/// line each, so a typo costs that line. A Quick Sort folder that no longer says Move or Copy
/// is emptied: it may have lost the line that said Copy, and Move is the default. When the lost
/// line started a section, which folder is which number is anyone's guess, so all are emptied.
pub(crate) fn salvage(text: &str) -> Option<Read> {
    let reads = |l: &&str| toml::from_str::<Table>(l).is_ok();
    let (lines, lost): (Vec<&str>, Vec<&str>) = text.lines().partition(reads);
    let mut table: Table = toml::from_str(&lines.join("\n")).ok()?;
    let header = |l: &&str| ["[[", "]]", "quick_sort"].iter().any(|h| l.contains(h));
    let slot = |t: &Table| t.contains_key("folder") || t.contains_key("mode");
    // A slot whose header is gone leaves its folder in whatever came before it.
    let stray = slot(&table)
        || table.iter().any(|(key, value)| match value {
            Value::Table(t) => slot(t),
            Value::Array(a) if key != "quick_sort" => {
                a.iter().filter_map(Value::as_table).any(slot)
            }
            _ => false,
        });
    if stray
        || lost
            .iter()
            .any(|l| header(l) || l.trim_start().starts_with('['))
    {
        table.remove("quick_sort");
    }
    if let Some(Value::Array(slots)) = table.get_mut("quick_sort") {
        for slot in slots.iter_mut().filter_map(Value::as_table_mut) {
            if !slot.contains_key("mode") {
                slot.clear();
            }
        }
    }
    read(&toml::to_string(&table).ok()?)
}

/// `table` without the values that `fits` refuses, noting where they were.
fn usable(
    table: Table,
    path: &str,
    fits: &dyn Fn(Table) -> bool,
    unusable: &mut Vec<String>,
) -> Table {
    if fits(table.clone()) {
        return table; // the usual case
    }
    let mut kept = Table::new();
    for (key, value) in table {
        let here = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        let holds = |v: Value| fits(Table::from_iter([(key.clone(), v)]));
        if holds(value.clone()) {
            kept.insert(key, value);
            continue;
        }
        match value {
            Value::Table(inner) => {
                let inner = usable(inner, &here, &|t| holds(Value::Table(t)), unusable);
                if holds(Value::Table(inner.clone())) {
                    kept.insert(key, Value::Table(inner));
                }
            }
            // Quick Sort's folders: their order is their number, so an unusable one is emptied
            // rather than dropped. Half a folder's settings could sort files the wrong way.
            Value::Array(items) => {
                let empty = Value::Table(Table::new());
                let one = |v: &Value| holds(Value::Array(vec![v.clone()]));
                let items = items
                    .into_iter()
                    .map(|v| if one(&v) { v } else { empty.clone() });
                let items = Value::Array(items.collect());
                if holds(items.clone()) {
                    kept.insert(key, items);
                }
                unusable.push(here);
            }
            _ => unusable.push(here),
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const FILE: &str = r#"# mine
start_speed = 12.0
describe_backend = "from_a_newer_version"
picker_dir = "/Pinned"
future_key = 1
fullscreen = "yes"

[subtitle_style]
size_pct = "huge"

[[quick_sort]]
folder = "/Keepers"
mode = "copy"

[[quick_sort]]
folder = "/Shared"
mode = "link"

[[quick_sort]]
folder = "/Rejects"
"#;

    #[test]
    fn a_value_it_cannot_use_costs_only_itself() {
        let r = read(FILE).unwrap();
        assert_eq!(r.settings.picker_dir, Some(PathBuf::from("/Pinned")));
        assert_eq!(r.settings.start_speed, 12.0);
        assert_eq!(r.settings.fullscreen, Settings::default().fullscreen);
        let folders: Vec<_> = r.settings.quick_sort.iter().map(|s| &s.folder).collect();
        let folder = |f: &str| Some(PathBuf::from(f));
        assert_eq!(folders, [&folder("/Keepers"), &None, &folder("/Rejects")]);
        let mut unusable = r.unusable;
        unusable.sort();
        assert_eq!(
            unusable,
            [
                "describe_backend",
                "fullscreen",
                "quick_sort",
                "subtitle_style.size_pct"
            ]
        );
    }

    #[test]
    fn a_typo_costs_only_its_line() {
        let damaged = FILE.replace("start_speed = 12.0", "start_speed = = 12.0");
        assert!(read(&damaged).is_none());
        let r = salvage(&damaged).unwrap();
        assert_eq!(r.settings.picker_dir, Some(PathBuf::from("/Pinned")));
        assert_eq!(r.settings.start_speed, Settings::default().start_speed);
        assert_eq!(r.settings.quick_sort.len(), 3);
        assert_eq!(salvage("\u{1}\u{2}").unwrap().settings, Settings::default());
    }

    /// Move is what a folder does when the file doesn't say, so losing the line that says Copy
    /// must not leave a working key that removes the originals.
    #[test]
    fn a_folder_whose_mode_was_lost_does_nothing() {
        let folders = |text: &str| {
            let slots = salvage(text).unwrap().settings.quick_sort;
            slots.into_iter().map(|s| s.folder).collect::<Vec<_>>()
        };
        let one = "[[quick_sort]]\nfolder = \"/Keepers\"\nmode = \"copy\"\n";
        for lost in ["mode = = \"copy\"", "mode = \"co", "mo"] {
            let text = one.replace("mode = \"copy\"", lost);
            assert_eq!(folders(&text), [None], "{lost}");
        }
        // A damaged header would make the second folder the first.
        let second = one.replace("Keepers", "Rejects").replace("copy", "move");
        for header in [
            "[[quick_sort]",
            "[quick_sort]]",
            "  [[quick",
            "quick_sort]]",
            "x[[quick_sort]]",
            "quick",
            "a = = 1\n[[quick-sort]]", // readable, but not a header we know
        ] {
            let text = one.replace("[[quick_sort]]", header);
            let kept = folders(&format!("{text}\n{second}"));
            assert!(kept.iter().all(Option::is_none), "{header}: {kept:?}");
        }
        // Even when the damaged one was empty, and left nothing behind.
        let empty_first = format!("x[[quick_sort]]\n{second}");
        assert!(folders(&empty_first).iter().all(Option::is_none));
        let two = format!("start_speed = = 1\n{one}\n{}", one.replace("Keepers", "B"));
        assert_eq!(
            folders(&two),
            [Some("/Keepers".into()), Some(PathBuf::from("/B"))]
        );
        // A file that reads cleanly still means Move when it doesn't say.
        let short = "[[quick_sort]]\nfolder = \"/Rejects\"\n";
        let slots = read(short).unwrap().settings.quick_sort;
        assert_eq!(slots[0].folder, Some(PathBuf::from("/Rejects")));
    }

    #[test]
    fn a_good_file_has_nothing_unusable() {
        let text = toml::to_string_pretty(&Settings::default()).unwrap();
        let r = read(&text).unwrap();
        assert_eq!((r.settings, r.unusable), (Settings::default(), vec![]));
        assert!(read("").unwrap().unusable.is_empty());
    }
}
