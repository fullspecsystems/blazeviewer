use super::*;
use crate::browse_folder::read_with;
use std::collections::BTreeSet;

/// Names and nothing else, as an archive has them.
struct Names(Vec<String>);

impl ItemSource for Names {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn name(&self, i: usize) -> &str {
        self.0.get(i).map_or("", String::as_str)
    }
    fn container(&self) -> Option<&Path> {
        Some(Path::new("/x/a.zip"))
    }
    fn size_hint(&self, i: usize) -> Option<u64> {
        Some(i as u64 + 100)
    }
    fn bytes(&self, i: usize) -> io::Result<Vec<u8>> {
        Ok(self.name(i).as_bytes().to_vec())
    }
}

/// An archive in which Blaze can show the `.jpg` files.
fn packed(names: &[&str]) -> Packed {
    let shown = names.iter().filter(|n| n.ends_with(".jpg"));
    let contents = names.iter().map(|n| Listed {
        name: n.to_string(),
        size: 7,
        encrypted: false,
    });
    Packed {
        at: "/x/a.zip".into(),
        whole: Arc::new(Names(shown.map(|n| n.to_string()).collect())),
        contents: contents.collect(),
        aside: Arc::default(),
    }
}

fn rows(l: &Listing) -> Vec<String> {
    let name = |e| {
        let name = l.name(e).rsplit('/').next().unwrap().to_string();
        match (l.folder(e).is_some(), l.is_other(e)) {
            (true, _) => format!("{name}/"),
            (_, true) => format!("({name})"),
            _ => name,
        }
    };
    (0..l.len()).map(name).collect()
}

#[test]
fn a_folder_in_an_archive_looks_like_one_on_a_disk() {
    let p = packed(&[
        "b.jpg",
        "Trip 10/x.jpg",
        "Trip 2/Rome/a.jpg",
        "Trip 2/c.jpg",
        "a.txt",
        "Fonts/x.ttf",
        "Trip 2/notes.txt",
    ]);
    let list = |folder: &str, others| p.list(Path::new(folder), others);
    let top = list("/x/a.zip", false).unwrap();
    assert_eq!(rows(&top), ["Fonts/", "Trip 2/", "Trip 10/", "b.jpg"]);
    assert_eq!(top.left_out, 1);
    assert_eq!(top.folders[1].at(), p.path_of("Trip 2"));
    // How much somebody would see in each: "Trip 2" has a photo, a folder and a text.
    let counts = |l: &Listing| {
        l.folders
            .iter()
            .map(|f| f.count.unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(counts(&top), [0, 2, 1]);
    let all = list("/x/a.zip", true).unwrap();
    assert_eq!(counts(&all), [1, 3, 1]);
    assert_eq!(
        rows(&all),
        ["Fonts/", "Trip 2/", "Trip 10/", "(a.txt)", "b.jpg"]
    );
    assert_eq!(all.left_out, 0);
    let trip = p.list(&p.path_of("Trip 2"), false).unwrap();
    assert_eq!(rows(&trip), ["Rome/", "c.jpg"]);
    // It's the file that the viewer has: the same id, the same bytes, and no path that a command could change.
    let id = |s: &dyn ItemSource, i| crate::app_core_impl::compare::item_id(s, i);
    let own = trip
        .packed
        .as_ref()
        .unwrap()
        .number_in(&p.whole, 0)
        .unwrap();
    assert_eq!(trip.id(1), id(p.whole.as_ref(), own));
    assert_eq!(trip.files.bytes(0).unwrap(), b"Trip 2/c.jpg");
    assert_eq!((trip.files.path(0), trip.path(1)), (None, None));
    // Sizes are known, and a file that can't be shown has nothing else.
    assert_eq!(all.files.size_hint(0), Some(7));
    assert!(all.files.bytes(0).is_err());
    assert_eq!(rows(&list("/x/a.zip/Fonts", false).unwrap()), [""; 0]);
    for none in ["/x/a.zip/Trip", "/x/a.zip/Trip 2/Rom", "/x", "/x/b.zip"] {
        assert!(list(none, true).is_none(), "{none}");
    }
}

/// Names that try to lead somewhere else, or nowhere.
#[test]
fn odd_names_stay_in_the_archive() {
    let p = packed(&[
        "a/./b.jpg",
        "../../c.jpg",
        "/d.jpg",
        "a//e.jpg",
        "a/../f.jpg",
    ]);
    let top = p.list(&p.at, true).unwrap();
    assert_eq!(rows(&top), ["a/", "c.jpg", "d.jpg"]);
    assert_eq!(top.folders[0].at(), Path::new("/x/a.zip/a"));
    let a = p.list(top.folders[0].at(), true).unwrap();
    assert_eq!(rows(&a), ["b.jpg", "e.jpg", "f.jpg"]);
    assert_eq!(p.path_of("../../c.jpg"), Path::new("/x/a.zip/c.jpg"));
}

/// Old backups kept the drive's letter. On Windows, joining `C:` to a path leads to the drive itself, so the browser stood in a real folder, and could change it (Armin, 2026-12-31).
#[test]
fn a_drive_letter_in_an_archive_is_a_folder_in_it() {
    let names = [
        "C:/one.jpg",
        "C:/Users/two.jpg",
        "C:three/x.jpg",
        "D:",
        "a\\b/y.jpg",
        "\\\\server\\share/z.jpg",
    ];
    let p = packed(&names);
    let top = p.list(&p.at, true).unwrap();
    assert_eq!(
        rows(&top),
        ["\\\\server\\share/", "a\\b/", "C:/", "C:three/", "(D:)"]
    );
    for folder in top.folders.iter() {
        assert_eq!(folder.at().parent(), Some(&*p.at), "{}", folder.name);
        assert_eq!(folder.on_disk(), None);
        assert_eq!(shown_name(folder.at()), folder.name);
        assert_eq!(p.name_of(folder.at()).as_deref(), Some(&*folder.name));
    }
    let c = p.path_of("C:/Users/two.jpg");
    assert!(c.starts_with(&p.at));
    assert_eq!(p.name_of(c.parent().unwrap()).unwrap(), "C:/Users");
    assert_eq!(
        rows(&p.list(c.parent().unwrap(), true).unwrap()),
        ["two.jpg"]
    );
    assert!(shown_path(c.parent().unwrap()).ends_with("Users"));
    assert!(shown_path(&c).contains("C:") && !shown_path(&c).contains('\u{F03A}'));
    // And so it does in an archive, if it was there from the start.
    let real = ["12\u{F03A}30/a.jpg", "12:30/b.jpg", "\u{F07F}/c.jpg"];
    let p2 = packed(&real);
    for name in real {
        let folder = p2.path_of(name).parent().unwrap().to_path_buf();
        let (dir, file) = name.split_once('/').unwrap();
        assert_eq!(rows(&p2.list(&folder, true).unwrap()), [file], "{dir:?}");
        assert!(shown_path(&folder).ends_with(dir));
        assert_eq!(p2.typed(&p2.text_of(&folder).unwrap()), Some(folder));
    }
    // On a disk the sign belongs to the name.
    assert!(shown_path(Path::new("/a/b\u{F03A}")).ends_with('\u{F03A}'));
    // What isn't in there isn't a folder either.
    assert!(p.list(Path::new("C:/Users"), true).is_none());
}

/// The triangles: folders that are open in the list, woven into one.
#[test]
fn folders_open_in_the_list() {
    let p = packed(&["T/R/a.jpg", "T/b.jpg", "T/n.txt", "c.jpg"]);
    let open = BTreeSet::from([p.path_of("T"), p.path_of("T/R")]);
    let read = |f: &Path| p.list(f, true).ok_or(crate::browse_folder::Trouble::Gone);
    let mut parts = Default::default();
    let all = read_with(&p.at, &open, &mut parts, read).ok().unwrap();
    assert_eq!(
        rows(&all),
        ["T/", "R/", "c.jpg", "b.jpg", "(n.txt)", "a.jpg"]
    );
    let depth: Vec<_> = (0..all.len()).map(|e| all.depth(e)).collect();
    assert_eq!(depth, [0, 1, 0, 1, 1, 2]);
    let name = |i| String::from_utf8(all.files.bytes(i).unwrap()).unwrap();
    assert_eq!(
        [name(0), name(1), name(3)],
        ["c.jpg", "T/b.jpg", "T/R/a.jpg"]
    );
}

proptest::proptest! {
    /// Whatever an archive has in it: each file is in exactly one folder, and all folders together have all of them.
    #[test]
    fn every_file_is_in_one_folder(
        names in proptest::collection::hash_set("([aC.:é\\\\\u{F03A}\u{F05C}\u{F07F}]{1,2}/){0,3}[a-c]{1,2}\\.(jpg|txt)", 0..30)
    ) {
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let p = packed(&names);
        let (mut found, mut left) = (Vec::new(), vec![p.at.clone()]);
        while let Some(folder) = left.pop() {
            let list = p.list(&folder, true);
            proptest::prop_assert!(list.is_some() || names.is_empty() || folder != p.at);
            let Some(list) = list else { continue };
            for f in list.folders.iter() {
                proptest::prop_assert_eq!(f.at().parent(), Some(&*folder), "it leads out of there");
                left.push(f.at().to_path_buf());
            }
            let mut names: Vec<String> = list.folders.iter().map(|f| f.name.clone()).collect();
            names.sort();
            proptest::prop_assert_eq!(p.folders_in(&folder), names);
            for f in list.folders.iter() {
                let inside = p.list(f.at(), true).unwrap();
                proptest::prop_assert_eq!(f.count, Some(inside.len()), "{}", f.name);
            }
            for i in 0..list.files.len() {
                let name = list.files.name(i).to_string();
                let path = p.path_of(&name);
                proptest::prop_assert_eq!(path.parent(), Some(&*folder));
                found.push(name);
            }
        }
        found.sort();
        let mut all: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        all.sort();
        proptest::prop_assert_eq!(found, all);
    }
}
