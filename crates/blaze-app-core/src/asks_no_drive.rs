//! **The window's thread never asks a drive anything**: one that has stopped answering, such as a server that's asleep or gone, would freeze the whole window (tasks #391
//! and #403). This test reads the code that runs there and knows each place where it asks for a file. A new one makes it fail.
//!
//! What to do then, best first:
//! 1. Ask on a thread and go on when the answer is there: `Asked` (file_stamp.rs) for which files they are, `SortWork` (quick_sort.rs) for whatever changes files,
//!    `tree_readers` for the rest.
//! 2. `AppCore::ask_within` for something small that somebody has asked for once. It waits a second at most.
//! 3. If it already runs on a thread, or never asks another drive, add it below, with the reason.

use std::path::Path;

/// What asks a drive.
const ASKS: [&str; 24] = [
    ".exists()",
    ".is_dir()",
    ".is_file()",
    ".metadata()",
    ".symlink_metadata()",
    ".canonicalize()",
    ".read_dir()",
    "Path::is_dir",
    "Path::is_file",
    "Path::exists",
    "fs::",
    "File::open",
    "File::create",
    "OpenOptions",
    "FileStamp::of",
    "FileStamp::changed",
    "FileStamp::is_",
    "live_photo_movie(",
    "will_recycle(",
    "in_a_photo_library(",
    "delete::restore(",
    "delete::recycle(",
    "undo::folder_is_there(",
    "decode_first(",
];

/// The places that may: the file, the function, and why.
const MAY: &[(&str, &str, &str)] = &[
    ("batch.rs", "batch_ended", "within ask_within"),
    ("export.rs", "export_cmd_with", "on a thread of its own"),
    ("export.rs", "save_panel_resolved", "within ask_within"),
    ("file_news.rs", "stamp_of", "on the tree's readers"),
    ("frame_capture.rs", "start_copy", "on a thread of its own"),
    ("open.rs", "is_there", "within ask_within"),
    ("other_card.rs", "look", "on the tree's readers"),
    ("still_there.rs", "missing", "on the tree's readers"),
    ("still_there.rs", "is_gone", "on the tree's readers"),
    (
        "still_there.rs",
        "look_for_the_file",
        "on the tree's readers",
    ),
    (
        "tree.rs",
        "show_folder_tree_mode",
        "only this computer's own drive",
    ),
];

/// The code of a file without its tests and comments, with the function each line is in.
fn lines(text: &str) -> Vec<(String, String)> {
    let mut all = Vec::new();
    let (mut within, mut skips_from) = (String::new(), None);
    let mut test = false;
    for line in text.lines() {
        let (code, depth) = (line.trim(), line.len() - line.trim_start().len());
        if let Some(from) = skips_from {
            // A module or function of the tests ends where it began.
            if depth == from && (code == "}" || code == "};") {
                skips_from = None;
            }
            continue;
        }
        if ["#[cfg(test)]", "#[cfg(all(test", "#[test]"]
            .iter()
            .any(|t| code.starts_with(t))
        {
            test = true;
            continue;
        }
        if code.starts_with("//") || code.is_empty() {
            continue;
        }
        if test && !code.starts_with("#[") {
            // What's marked may take several lines until it begins, or have no braces at all.
            if depth == 0 && code.contains("mod ") && code.ends_with('{') {
                break; // a file ends with its tests, and a text in them can look like the end of anything
            } else if code.ends_with('{') {
                (test, skips_from) = (false, Some(depth));
            } else if code.ends_with(';') || code.ends_with(',') && depth > 0 {
                test = false;
            }
            continue;
        }
        if test {
            continue;
        }
        let words = code.split_once("fn ").filter(|(before, _)| {
            let before = before.trim();
            before.is_empty() || before.starts_with("pub") || before == "unsafe"
        });
        if let Some((_, name)) = words {
            let end = name.find(|c: char| !c.is_alphanumeric() && c != '_');
            within = name[..end.unwrap_or(name.len())].to_string();
        }
        all.push((within.clone(), code.to_string()));
    }
    all
}

#[test]
fn the_window_asks_no_drive() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app_core_impl");
    let mut new = Vec::new();
    let mut used = std::collections::HashSet::new();
    let mut files = 0;
    for entry in std::fs::read_dir(here).unwrap().flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        if file.contains("test") || !file.ends_with(".rs") {
            continue;
        }
        files += 1;
        let text = std::fs::read_to_string(entry.path()).unwrap();
        for (function, code) in lines(&text) {
            if !ASKS.iter().any(|a| code.contains(a)) {
                continue;
            }
            match MAY.iter().position(|m| m.0 == file && m.1 == function) {
                Some(known) => _ = used.insert(known),
                None => new.push(format!("{file}, {function}: {code}")),
            }
        }
    }
    assert!(files > 40, "it looks in the right place");
    let old: Vec<_> = (0..MAY.len())
        .filter(|i| !used.contains(i))
        .map(|i| MAY[i])
        .collect();
    assert!(
        new.is_empty(),
        "these ask a drive on the window's thread (see the top of this file):\n{}",
        new.join("\n")
    );
    assert!(
        old.is_empty(),
        "these don't any more, so they can leave the list: {old:?}"
    );
}

#[test]
fn it_sees_code_and_not_tests() {
    let text = "fn a() {\n    // x.exists()\n    x.is_dir();\n}\n#[cfg(test)]\nfn b() {\n    y.exists();\n}\npub(super) fn c() {\n    z.exists();\n}\n#[cfg(test)]\nmod tests {\n    fn d() {\n        y.exists();\n    }\n}\n";
    let asks = lines(text)
        .into_iter()
        .filter(|l| ASKS.iter().any(|a| l.1.contains(a)));
    let found: Vec<_> = asks.map(|l| l.0).collect();
    assert_eq!(found, ["a", "c"]);
}
