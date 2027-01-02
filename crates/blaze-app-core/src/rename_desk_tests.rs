use super::*;
use crate::rename_many::Duplicates;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Folder(PathBuf);

impl Folder {
    fn new(names: &[&str]) -> Folder {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("blaze-desk-{}-{n}", std::process::id()));
        let folder = Folder(path);
        for name in names {
            let at = folder.0.join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            match name.ends_with('/') {
                true => std::fs::create_dir_all(at).unwrap(),
                false => std::fs::write(at, name).unwrap(),
            }
        }
        folder
    }

    fn open(&self, files: &[&str], folders: &[&str]) -> Desk {
        let at = |names: &[&str]| names.iter().map(|n| self.0.join(n)).collect();
        Desk::open(
            at(files),
            at(folders),
            Default::default(),
            Arc::new(|_| 0),
            Arc::new(|| {}),
        )
        .unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn settled(desk: &Desk) -> Plan {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, plan) = desk.plan();
        if desk.is_settled(&plan) || plan.trouble.is_some() && plan.answers == desk.asked {
            return plan;
        }
        assert!(Instant::now() < until, "it never gets there");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn pattern(text: &str) -> Way {
    Way::Pattern(text.into())
}

fn text(find: &str, with: &str) -> Way {
    Way::Replace {
        find: find.into(),
        with: with.into(),
        regex: false,
        capitals: false,
    }
}

fn names(plan: &Plan) -> Vec<String> {
    let one = |r: &Row| {
        [&r.folders[..], std::slice::from_ref(&r.name)]
            .concat()
            .join("/")
    };
    plan.rows.iter().map(one).collect()
}

/// Every single file that gets a new name, without the folder all of them are in.
fn moves(folder: &Folder, plan: &Plan) -> Vec<String> {
    let short = |p: &Path| {
        p.strip_prefix(&folder.0)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    let files = plan.units.iter().flat_map(|u| &u.files);
    files
        .map(|m| format!("{} > {}", short(&m.from), short(&m.to)))
        .collect()
}

#[test]
fn what_belongs_to_a_file_goes_along() {
    let folder = Folder::new(&[
        "IMG_1.HEIC",
        "IMG_1.MOV",
        "IMG_1.xmp",
        "IMG_12.xmp",
        "IMG_2.jpg",
        "IMG_2.jpg.xmp",
        "IMG_2.txt",
        "other.png",
    ]);
    let mut desk = folder.open(&["IMG_1.HEIC", "IMG_2.jpg"], &[]);
    desk.ask(text("IMG_*", "New/Iceland *"), Duplicates::Number);
    let plan = settled(&desk);
    assert_eq!(names(&plan), ["New/Iceland 1.HEIC", "New/Iceland 2.jpg"]);
    assert_eq!(
        plan.counts.summary(false),
        "2 files get new names, in 1 new folder."
    );
    let mut moves = moves(&folder, &plan);
    moves.sort();
    assert_eq!(
        moves,
        [
            "IMG_1.HEIC > New/Iceland 1.HEIC",
            "IMG_1.MOV > New/Iceland 1.MOV",
            "IMG_1.xmp > New/Iceland 1.xmp",
            "IMG_2.jpg > New/Iceland 2.jpg",
            "IMG_2.jpg.xmp > New/Iceland 2.jpg.xmp",
            "IMG_2.txt > New/Iceland 2.txt",
        ]
    );
    assert_eq!(
        plan.units.iter().map(|u| u.counts).collect::<Vec<_>>(),
        [1, 1]
    );
    // Selected as well, it's in the plan once.
    let mut desk = folder.open(&["IMG_1.HEIC", "IMG_1.MOV"], &[]);
    desk.ask(text("IMG_1", "x"), Duplicates::Number);
    let plan = settled(&desk);
    assert_eq!(
        (
            plan.units.len(),
            plan.units[0].files.len(),
            plan.units[0].counts
        ),
        (1, 3, 2)
    );
}

/// Names in a folder that's there already are taken, too, and that folder isn't a new one.
#[test]
fn it_looks_where_the_files_go() {
    let folder = Folder::new(&["a.jpg", "b.jpg", "Trip/x.png", "Trip/In/y.jpg", "x.gif"]);
    let mut desk = folder.open(&["a.jpg", "b.jpg"], &[]);
    desk.ask(pattern("Trip/x"), Duplicates::Number);
    let plan = settled(&desk);
    assert_eq!(names(&plan), ["Trip/x 2.jpg", "Trip/x 3.jpg"]);
    assert_eq!(plan.counts.new_folders, 0);
    desk.ask(pattern("Trip/In/y"), Duplicates::Skip);
    assert_eq!(names(&settled(&desk)), ["a.jpg", "b.jpg"]);
    desk.ask(pattern("x"), Duplicates::Number);
    assert_eq!(names(&settled(&desk)), ["x 2.jpg", "x 3.jpg"]);
    desk.ask(pattern("Trip/New/%name%"), Duplicates::Number);
    let plan = settled(&desk);
    assert_eq!(
        (names(&plan), plan.counts.new_folders),
        (vec!["Trip/New/a.jpg".into(), "Trip/New/b.jpg".into()], 1)
    );
}

/// The dialog comes up with its title and the right presets, before anybody has looked at a disk.
#[test]
fn what_the_paths_say_is_known_at_once() {
    let at = |names: &[&str]| {
        names
            .iter()
            .map(|n| Path::new("/nowhere/Trip").join(n))
            .collect()
    };
    let (files, folders) = (at(&["a.jpg", "b.txt"]), at(&["c"]));
    let desk = Desk::open(
        files,
        folders,
        Default::default(),
        Arc::new(|_| 0),
        Arc::new(|| {}),
    )
    .unwrap();
    let (version, plan) = desk.plan();
    assert!(version > 0 && plan.kinds.photos && !plan.kinds.songs && plan.folders);
    assert_eq!(
        (plan.names.len(), plan.place.as_str()),
        (3, "in \u{201c}Trip\u{201d}")
    );
}

/// While somebody is in the middle of a word, the list stays as it was.
#[test]
fn half_a_pattern_changes_nothing() {
    let folder = Folder::new(&["a.jpg", "b/"]);
    let mut desk = folder.open(&["a.jpg"], &["b"]);
    desk.ask(pattern("x %name%"), Duplicates::Number);
    let before = settled(&desk);
    assert_eq!(names(&before), ["x a.jpg", "x b"]);
    desk.ask(pattern("x %name%["), Duplicates::Number);
    let plan = settled(&desk);
    assert_eq!(plan.trouble.as_deref(), Some("There's a [ without its ]."));
    assert_eq!(names(&plan), names(&before));
    assert!(!desk.is_settled(&plan) && plan.folders);
}

#[test]
fn it_reads_what_the_pattern_asks_for() {
    let folder = Folder::new(&["a.jpg", "b.jpg", "c.jpg"]);
    let mut desk = folder.open(&["a.jpg", "b.jpg"], &[]);
    desk.ask(pattern("%name%"), Duplicates::Number);
    settled(&desk);
    desk.ask(pattern("%date modified% %name%"), Duplicates::Number);
    let plan = settled(&desk);
    let today = plan.example["date modified"].clone();
    assert_eq!(
        names(&plan),
        [format!("{today} a.jpg"), format!("{today} b.jpg")]
    );
    assert_eq!(
        (
            plan.example["name"].as_str(),
            plan.example["ending"].as_str()
        ),
        ("a", "jpg")
    );
    // There's no date in them. That's known once they've been read, and not before.
    desk.ask(pattern("%date%"), Duplicates::Number);
    let plan = settled(&desk);
    let words: Vec<String> = plan
        .rows
        .iter()
        .map(|r| r.mark.as_ref().unwrap().word())
        .collect();
    assert_eq!(words, ["No date", "No date"]);
    assert_eq!(
        (plan.counts.marked, plan.counts.renamed, plan.units.len()),
        (2, 0, 0)
    );
}

/// Ten thousand photos, each with its film and settings, while somebody types.
#[test]
fn many_files_dont_keep_anybody_waiting() {
    let all: Vec<String> = (0..3000)
        .flat_map(|n| ["jpg", "mov", "xmp"].map(|e| format!("IMG_{n}.{e}")))
        .collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let folder = Folder::new(&all);
    let photos: Vec<&str> = all.iter().step_by(3).copied().collect();
    let clock = Instant::now();
    let mut desk = folder.open(&photos, &[]);
    let opened = clock.elapsed();
    for n in 1..20 {
        desk.ask(
            text("IMG_*", &format!("{}*", "x".repeat(n))),
            Duplicates::Number,
        );
    }
    let plan = settled(&desk);
    println!("opened in {opened:?}, all in {:?}", clock.elapsed());
    assert!(opened < Duration::from_millis(100), "{opened:?}");
    assert_eq!(names(&plan)[2999], format!("{}2999.jpg", "x".repeat(19)));
    assert_eq!(moves(&folder, &plan).len(), 9000);
}

/// A piece of scene art and a film of the same name are two things (task #173): renaming the
/// piece leaves the film its name.
#[test]
fn renaming_scene_art_leaves_a_film_of_its_name_alone() {
    let folder = Folder::new(&[
        "intro.ans",
        "intro.mov",
        "intro.ans.xmp",
        "logo.xb",
        "logo.qt",
    ]);
    let mut desk = folder.open(&["intro.ans", "logo.xb"], &[]);
    desk.ask(text("o", "0"), Duplicates::Number);
    let plan = settled(&desk);
    let mut moves = moves(&folder, &plan);
    moves.sort();
    assert_eq!(
        moves,
        [
            "intro.ans > intr0.ans",
            "intro.ans.xmp > intr0.ans.xmp",
            "logo.xb > l0g0.xb",
        ]
    );
}
