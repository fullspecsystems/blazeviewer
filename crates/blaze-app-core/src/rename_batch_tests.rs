use super::*;
use crate::rename_list::Left;
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicUsize;

/// Where the lists are, and where the files are.
struct Folder(PathBuf, PathBuf);

impl Folder {
    /// The files are in the temporary folder, or on the disk that `BLAZE_RENAME_TEST_DIR` names: all of these tests can be run on a
    /// memory card's file system, a case-sensitive one or a share that way. The lists stay where Blaze keeps them, on this disk.
    fn new() -> Folder {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let name = format!("blaze-batch-{}-{n}", std::process::id());
        let path = std::env::temp_dir().join(&name);
        let files = match std::env::var_os("BLAZE_RENAME_TEST_DIR") {
            Some(disk) => PathBuf::from(disk).join(&name),
            None => path.join("files"),
        };
        std::fs::create_dir_all(path.join("lists")).unwrap();
        std::fs::create_dir_all(&files).unwrap();
        Folder(path, files)
    }

    /// Everything there is, by its name, with what's in it.
    fn all(&self) -> BTreeMap<String, String> {
        fn go(root: &Path, at: &Path, all: &mut BTreeMap<String, String>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                // On a disk that keeps no attributes the Mac puts them into a hidden file beside each one, and takes it along by itself.
                if entry.file_name().to_string_lossy().starts_with("._") {
                    continue;
                }
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                match path.is_dir() {
                    true => {
                        all.insert(name + "/", String::new());
                        go(root, &path, all);
                    }
                    false => _ = all.insert(name, std::fs::read_to_string(&path).unwrap()),
                }
            }
        }
        let mut all = BTreeMap::new();
        go(&self.1, &self.1, &mut all);
        all
    }

    /// `(before, after, endings)`, and the file has its old name in it.
    fn units(&self, names: &[(String, String, &[&str])]) -> Vec<Unit> {
        let at = self.1.clone();
        let unit = |(from, to, endings): &(String, String, &[&str])| Unit {
            leaves: from.to_lowercase(),
            takes: to.to_lowercase(),
            files: endings
                .iter()
                .map(|e| Move {
                    from: at.join(format!("{from}{e}")),
                    to: at.join(format!("{to}{e}")),
                })
                .collect(),
            counts: endings.len(),
        };
        names.iter().map(unit).collect()
    }

    fn make(&self, units: &[Unit]) {
        for m in units.iter().flat_map(|u| &u.files) {
            std::fs::write(&m.from, m.from.file_name().unwrap().to_str().unwrap()).unwrap();
        }
    }

    fn lists(&self) -> usize {
        std::fs::read_dir(self.0.join("lists")).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        let _ = std::fs::remove_dir_all(&self.1);
    }
}

/// Fails at these renames, counted from 0, or goes away for good at one.
#[derive(Default)]
struct Bad {
    n: usize,
    fails: Vec<usize>,
    dies: Option<usize>,
}

impl Disk for Bad {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let n = self.n;
        self.n += 1;
        if self.dies == Some(n) {
            // Without the words that a panic prints.
            std::panic::resume_unwind(Box::new("the power is gone"));
        }
        match self.fails.contains(&n) {
            true => Err(io::ErrorKind::PermissionDenied.into()),
            false => Real.rename(from, to),
        }
    }
}

fn go(disk: &mut dyn Disk, units: &[Unit], answer: impl FnMut(Question) -> Answer) -> Outcome {
    let mut answer = answer;
    let mut last = 0;
    let stop = AtomicBool::new(false);
    let mut talk = Talk {
        asked: None,
        stop: &stop,
        progress: &mut |n| {
            assert!(n >= last, "it only ever grows");
            last = n;
        },
        ask: &mut answer,
    };
    run_on(disk, units, &mut talk, None)
}

fn never(q: Question) -> Answer {
    panic!("nobody should be asked: {q:?}")
}

fn names(folder: &Folder) -> String {
    let all = folder.all();
    let one = |(name, was): (&String, &String)| match name.ends_with('/') {
        true => name.clone(),
        false => format!("{name}={was}"),
    };
    all.iter().map(one).collect::<Vec<_>>().join(" ")
}

fn s(text: &str) -> String {
    text.into()
}

const ONE: &[&str] = &[".jpg"];
const PAIR: &[&str] = &[".heic", ".mov"];

fn back(units: &[Unit]) -> Vec<Unit> {
    units.iter().rev().map(Unit::back).collect()
}

#[test]
fn files_change_places_and_go_into_new_folders() {
    let f = Folder::new();
    let units = f.units(&[
        (s("a"), s("b"), ONE),
        (s("b"), s("a"), ONE),
        (s("c"), s("New/Deep/c"), PAIR),
        (s("d"), s("New/d"), ONE),
        (s("e"), s("E"), ONE),
    ]);
    f.make(&units);
    let before = f.all();
    let out = go(&mut Real, &units, never);
    assert_eq!(
        names(&f),
        "E.jpg=e.jpg New/ New/Deep/ New/Deep/c.heic=c.heic New/Deep/c.mov=c.mov New/d.jpg=d.jpg a.jpg=b.jpg b.jpg=a.jpg"
    );
    assert_eq!((out.count(), out.made.len(), out.skipped.len()), (6, 2, 0));
    let undone = go(&mut Real, &back(&out.renamed), never);
    remove_empty(&out.made);
    assert_eq!((f.all(), undone.count()), (before, 6));
}

/// One question, and those who waited for that name are skipped without another.
#[test]
fn a_file_that_cant_be_renamed_is_asked_about_once() {
    let f = Folder::new();
    let units = f.units(&[
        (s("a"), s("b"), ONE),
        (s("b"), s("c"), PAIR),
        (s("x"), s("New/y"), ONE),
    ]);
    f.make(&units);
    // b.heic goes and b.mov doesn't, so b.heic comes back. Then a.jpg can't be b, though its ending differs.
    let mut asked = Vec::new();
    let mut disk = Bad {
        fails: vec![1],
        ..Bad::default()
    };
    let out = go(&mut disk, &units, |q| {
        asked.push(q);
        Answer::Skip
    });
    assert_eq!(
        names(&f),
        "New/ New/y.jpg=x.jpg a.jpg=a.jpg b.heic=b.heic b.mov=b.mov"
    );
    let question = Question {
        name: s("b.heic"),
        why: s("You don't have permission to change it."),
        done: 0,
    };
    assert_eq!(asked, [question]);
    assert_eq!(
        out.skipped,
        [
            (s("b.heic"), s("You don't have permission to change it.")),
            (s("a.jpg"), s(STILL_THERE))
        ]
    );
}

/// The system only says that somebody mayn't, and they have locked it themselves (Fabio, 2026-12-31).
#[cfg(target_os = "macos")]
#[test]
fn a_locked_file_is_called_locked() {
    let f = Folder::new();
    let units = f.units(&[(s("a"), s("b"), ONE), (s("x"), s("y"), ONE)]);
    f.make(&units);
    let name = std::ffi::CString::new(f.1.join("a.jpg").to_str().unwrap()).unwrap();
    // SAFETY: the path ends in a zero, and it's a file of this test.
    let lock = |flags| unsafe { libc::chflags(name.as_ptr(), flags) };
    assert_eq!(lock(libc::UF_IMMUTABLE as _), 0);
    let mut asked = Vec::new();
    let out = go(&mut Real, &units, |q| {
        asked.push(q.why);
        Answer::Skip
    });
    lock(0);
    assert_eq!(asked, [s("It's locked in Finder.")]);
    assert_eq!(out.skipped, [(s("a.jpg"), s("It's locked in Finder."))]);
    assert_eq!(names(&f), "a.jpg=a.jpg y.jpg=x.jpg");
}

#[test]
fn every_answer_does_what_it_says() {
    let all = |answer: Answer, fails: Vec<usize>| {
        let f = Folder::new();
        let units = f.units(&["a", "b", "c", "d"].map(|n| (s(n), format!("{n}{n}"), ONE)));
        f.make(&units);
        let mut asked = 0;
        let mut disk = Bad {
            fails,
            ..Bad::default()
        };
        let out = go(&mut disk, &units, |_| {
            asked += 1;
            answer
        });
        let new = f.all().keys().filter(|n| n.len() > 5).count();
        assert_eq!(new, out.count());
        (asked, new, out.stopped)
    };
    assert_eq!(all(Answer::Skip, vec![0, 2]), (2, 2, false));
    assert_eq!(all(Answer::SkipAlike, vec![0, 2]), (1, 2, false));
    assert_eq!(all(Answer::Again, vec![0, 1]), (2, 4, false));
    assert_eq!(all(Answer::Stop, vec![2]), (1, 2, true));
}

/// Somebody else's file, a file in place of a folder, and one that's gone. None of it is lost or replaced.
#[test]
fn whats_in_the_way_stays() {
    let f = Folder::new();
    let units = f.units(&[
        (s("a"), s("there"), ONE),
        (s("b"), s("file/b"), ONE),
        (s("gone"), s("c"), ONE),
        (s("d"), s("e"), ONE),
    ]);
    f.make(&units);
    let at = f.1.clone();
    std::fs::write(at.join("there.jpg"), "mine").unwrap();
    std::fs::write(at.join("file"), "mine too").unwrap();
    std::fs::remove_file(at.join("gone.jpg")).unwrap();
    let mut why = Vec::new();
    go(&mut Real, &units, |q| {
        why.push(q.why);
        Answer::Skip
    });
    assert_eq!(
        names(&f),
        "a.jpg=a.jpg b.jpg=b.jpg e.jpg=d.jpg file=mine too there.jpg=mine"
    );
    assert_eq!(
        why,
        [
            "Something with that name is there already.",
            "A file is where its new folder should be.",
            "It isn't there anymore."
        ]
    );
}

/// When the drive goes in the middle of a pair and it can't be put back either, it ends there, and Undo knows where the file is.
#[test]
fn a_drive_that_goes_away_leaves_nothing_unknown() {
    let f = Folder::new();
    let units = f.units(&[
        (s("a"), s("x"), ONE),
        (s("b"), s("y"), PAIR),
        (s("c"), s("z"), ONE),
    ]);
    f.make(&units);
    let before = f.all();
    let mut disk = Bad {
        fails: (2..100).collect(),
        ..Bad::default()
    };
    let out = go(&mut disk, &units, never);
    assert!(out.stopped);
    assert_eq!(
        names(&f),
        "b.mov=b.mov c.jpg=c.jpg x.jpg=a.jpg y.heic=b.heic"
    );
    go(&mut Real, &back(&out.renamed), never);
    assert_eq!(f.all(), before);
}

#[test]
fn somebody_can_stop_it() {
    let f = Folder::new();
    let units = f.units(&["a", "b", "c"].map(|n| (s(n), format!("{n}{n}"), ONE)));
    f.make(&units);
    let stop = AtomicBool::new(false);
    let mut talk = Talk {
        asked: None,
        stop: &stop,
        progress: &mut |n| stop.store(n == 2, Ordering::Relaxed),
        ask: &mut never,
    };
    let out = run_on(&mut Real, &units, &mut talk, None);
    assert_eq!((out.count(), out.stopped), (2, true));
}

/// Nobody else can read the list, it's gone when it has ended, and another Blaze leaves one alone that's at work.
#[test]
fn the_list_is_there_only_while_its_needed() {
    let f = Folder::new();
    let units = f.units(&[(s("a"), s("New/b"), ONE)]);
    f.make(&units);
    let lists = f.0.join("lists");
    let list = List::begin(&lists, &units, None).unwrap();
    assert_eq!(f.lists(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = std::fs::read_dir(&lists)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert!(Left::find(&lists).is_empty(), "it's at work");
    list.end();
    assert_eq!(f.lists(), 0);
    // Half a list was never begun with. Something that isn't one is nobody's business.
    std::fs::write(lists.join("renaming-1-0.list"), "{\"what\":\"Blaze is ren").unwrap();
    std::fs::write(lists.join("renaming-1-1.list"), "a letter\nto somebody\n").unwrap();
    assert!(Left::find(&lists).is_empty());
    assert_eq!(f.lists(), 2, "somebody may be about to write it");
    let minute = std::time::SystemTime::now() - std::time::Duration::from_secs(61);
    for file in std::fs::read_dir(&lists).unwrap().flatten() {
        let file = std::fs::File::options().write(true).open(file.path());
        file.unwrap().set_modified(minute).unwrap();
    }
    assert!(Left::find(&lists).is_empty());
    assert_eq!(f.lists(), 1);
    // Without a place for the list, nobody begins.
    assert!(List::begin(&lists.join("renaming-1-1.list"), &units, None).is_err());
}

#[derive(Debug, Clone)]
struct Case {
    names: Vec<(String, String, &'static [&'static str])>,
}

fn case() -> impl Strategy<Value = Case> {
    let new = Just((0..16usize).collect::<Vec<_>>()).prop_shuffle();
    (
        new,
        1..12usize,
        prop::collection::vec(any::<(bool, bool)>(), 16),
    )
        .prop_map(|(new, count, more)| {
            let name = |i: usize| {
                let folder = if more[new[i]].0 && new[i] % 3 == 0 {
                    "New/In/"
                } else {
                    ""
                };
                (
                    format!("f{i}"),
                    format!("{folder}f{}", new[i]),
                    if more[i].1 { PAIR } else { ONE },
                )
            };
            Case {
                // A file that keeps its name isn't in a plan.
                names: (0..count)
                    .map(name)
                    .filter(|(from, to, _)| from != to)
                    .collect(),
            }
        })
}

/// Every file is under its old or its new name, with its companion, and none is lost.
fn is_whole(f: &Folder, units: &[Unit]) -> Result<(), TestCaseError> {
    let all = f.all();
    let root = f.1.clone();
    let mut files = 0;
    for unit in units {
        let at = |path: &Path, was: &Path| {
            let name = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            all.get(&name)
                .is_some_and(|text| text.as_str() == was.file_name().unwrap())
        };
        let new = unit.files.iter().filter(|m| at(&m.to, &m.from)).count();
        let old = unit.files.iter().filter(|m| at(&m.from, &m.from)).count();
        prop_assert!(
            new == unit.files.len() || old == unit.files.len(),
            "{unit:?}: {all:?}"
        );
        files += unit.files.len();
    }
    prop_assert_eq!(all.keys().filter(|n| !n.ends_with('/')).count(), files);
    Ok(())
}

/// Blaze ends between a photo and its film, on their way aside.
#[test]
fn a_crash_in_the_middle_of_a_pair() {
    for dies in 0..6 {
        let f = Folder::new();
        let units = f.units(&[(s("f1"), s("f2"), PAIR), (s("f2"), s("f1"), PAIR)]);
        f.make(&units);
        let lists = f.0.join("lists");
        let mut list = List::begin(&lists, &units, None).unwrap();
        let stop = AtomicBool::new(false);
        let mut disk = Bad {
            dies: Some(dies),
            ..Bad::default()
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut talk = Talk {
                asked: None,
                stop: &stop,
                progress: &mut |_| {},
                ask: &mut never,
            };
            run_on(&mut disk, &units, &mut talk, Some(&mut list))
        }));
        drop(list);
        let left = left_in(&lists).remove(0);
        go(&mut Real, &left.waiting, |q| {
            panic!("{dies}: {q:?}\n{:#?}\n{}", left.waiting, names(&f))
        });
        assert_eq!(
            names(&f),
            "f1.heic=f2.heic f1.mov=f2.mov f2.heic=f1.heic f2.mov=f1.mov",
            "{dies}"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// Whatever fails and whatever somebody answers.
    #[test]
    fn nothing_is_lost_and_undo_brings_all_of_it_back(
        case in case(),
        fails in prop::collection::vec(0..30usize, 0..6),
        answers in prop::collection::vec(prop::sample::select(vec![Answer::Skip, Answer::SkipAlike, Answer::Again, Answer::Stop]), 1..8),
    ) {
        let f = Folder::new();
        let units = f.units(&case.names);
        f.make(&units);
        let before = f.all();
        let mut n = 0;
        // One that fails can fail on its way back, too. That's another test's.
        let mut disk = Bad { fails: fails.iter().map(|n| n * 5).collect(), ..Bad::default() };
        let out = go(&mut disk, &units, |_| {
            n += 1;
            answers[n % answers.len()]
        });
        let stuck = out.renamed.iter().any(|u| u.counts == 0);
        if !stuck {
            is_whole(&f, &units)?;
            let done: usize = out.renamed.iter().map(|u| u.files.len()).sum();
            prop_assert!(out.stopped || done + out.skipped.len() >= units.len());
        }
        go(&mut Real, &back(&out.renamed), never);
        remove_empty(&out.made);
        prop_assert_eq!(f.all(), before);
    }

    /// Blaze ends at any point, or the power goes and takes the last lines with it. Afterwards all can be put back, and all can be finished.
    #[test]
    fn a_crash_can_be_undone_or_finished(case in case(), dies in 0..30usize, lines in 0..40usize, finish in any::<bool>(), told_apart in any::<bool>()) {
        let f = Folder::new();
        let units = f.units(&case.names);
        f.make(&units);
        let before = f.all();
        let lists = f.0.join("lists");
        let mut list = List::begin(&lists, &units, None).unwrap();
        let stop = AtomicBool::new(false);
        let mut disk = Bad { dies: Some(dies), ..Bad::default() };
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut talk = Talk { asked: None, stop: &stop, progress: &mut |_| {}, ask: &mut never };
            run_on(&mut disk, &units, &mut talk, Some(&mut list))
        }));
        if ended.is_ok() {
            is_whole(&f, &units)?;
            list.end();
            prop_assert_eq!(f.lists(), 0);
            return Ok(());
        }
        drop(list);
        let path = std::fs::read_dir(&lists).unwrap().next().unwrap().unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        // The power takes the last notes, or nobody can tell which file is which. Not both: then two that have just changed places look like
        // two that haven't.
        if told_apart {
            let kept: String = text.split_inclusive('\n').take(1 + lines).collect();
            std::fs::write(&path, kept).unwrap();
        } else {
            forget_which(&lists);
        }

        let mut left = left_in(&lists);
        prop_assert_eq!(left.len(), 1);
        let left = left.remove(0);
        let selected: usize = units.iter().map(|u| u.counts).sum();
        prop_assert_eq!(left.renamed.iter().chain(&left.waiting).map(|u| u.counts).sum::<usize>(), selected);
        if finish {
            go(&mut Real, &left.waiting, never);
            for m in units.iter().flat_map(|u| &u.files) {
                prop_assert_eq!(&std::fs::read_to_string(&m.to).unwrap(), m.from.file_name().unwrap().to_str().unwrap());
            }
            is_whole(&f, &units)?;
        } else {
            go(&mut Real, &back(&left.renamed), never);
            remove_empty(&left.made);
            prop_assert_eq!(f.all(), before);
        }
        left.end();
        prop_assert_eq!(f.lists(), 0);
    }
}

// ── What Fabio found while trying to break it (2026-12-29) ──

/// The list as it is where nobody can tell which file is which, as on a share for files written a moment ago, whose time the Mac reads
/// differently the second time, or for a file that another program has changed meanwhile. Then the notes and the names have to do.
fn forget_which(lists: &Path) {
    let path = std::fs::read_dir(lists).unwrap().next().unwrap().unwrap();
    let text = std::fs::read_to_string(path.path()).unwrap();
    let (head, notes) = text.split_once('\n').unwrap();
    let mut head: serde_json::Value = serde_json::from_str(head).unwrap();
    for file in head["which"].as_array_mut().unwrap() {
        file.as_array_mut().unwrap().fill(serde_json::Value::Null);
    }
    std::fs::write(path.path(), format!("{head}\n{notes}")).unwrap();
}

/// Rename until the disk dies. What's there then, in words, and what the next Blaze makes of it.
fn die_after(
    f: &Folder,
    units: &[Unit],
    dies: usize,
    undoes: Option<&[PathBuf]>,
    told_apart: bool,
) -> Option<(String, Left)> {
    let lists = f.0.join("lists");
    let mut list = List::begin(&lists, units, undoes).unwrap();
    let stop = AtomicBool::new(false);
    let mut disk = Bad {
        dies: Some(dies),
        ..Bad::default()
    };
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut talk = Talk {
            asked: None,
            stop: &stop,
            progress: &mut |_| {},
            ask: &mut never,
        };
        run_on(&mut disk, units, &mut talk, Some(&mut list))
    }));
    if ended.is_ok() {
        list.end();
        return None;
    }
    drop(list);
    if !told_apart {
        forget_which(&lists);
    }
    Some((names(f), left_in(&lists).remove(0)))
}

/// Files change places, and Blaze ends after the first has gone aside and the second has taken its name. The old name is taken again, so a
/// look at that name alone says that nothing has happened yet (Fabio, 2026-12-29). Neither their time nor anything else tells them apart.
#[test]
fn a_crash_in_a_circle_of_files_that_cant_be_told_apart() {
    let two = [(s("f1"), s("f2"), ONE), (s("f2"), s("f1"), ONE)];
    let pairs = [(s("f1"), s("f2"), PAIR), (s("f2"), s("f1"), ONE)];
    let three = [
        (s("f0"), s("New/f0"), ONE),
        (s("f1"), s("f2"), ONE),
        (s("f2"), s("f3"), PAIR),
        (s("f3"), s("f1"), PAIR),
        (s("f4"), s("f5"), ONE),
    ];
    let long_ago = std::time::UNIX_EPOCH - std::time::Duration::from_secs(86_400 * 365);
    for (which, (dies, finish)) in [&two[..], &pairs[..], &three[..]]
        .into_iter()
        .flat_map(|c| (0..12).flat_map(move |d| [(c, (d, true)), (c, (d, false))]))
    {
        for told_apart in [false, true] {
            let f = Folder::new();
            let units = f.units(which);
            f.make(&units);
            for m in units.iter().flat_map(|u| &u.files) {
                let file = std::fs::File::options().write(true).open(&m.from);
                file.unwrap().set_modified(long_ago).unwrap();
            }
            let before = f.all();
            let Some((state, left)) = die_after(&f, &units, dies, None, told_apart) else {
                continue;
            };
            let why = format!("after {dies} renames, {told_apart}: {state}");
            let no = |q| panic!("{why}: {q:?}");
            if finish {
                go(&mut Real, &left.waiting, no);
                for m in units.iter().flat_map(|u| &u.files) {
                    let was = std::fs::read_to_string(&m.to).unwrap();
                    assert_eq!(was, m.from.file_name().unwrap().to_str().unwrap(), "{why}");
                }
            } else {
                go(&mut Real, &back(&left.renamed), no);
                remove_empty(&left.made);
                assert_eq!(f.all(), before, "{why}");
            }
            left.end();
        }
    }
}

/// A name that only changes its capitals is the same one for many disks, before and after. The folder knows how it's written.
#[test]
fn a_crash_among_names_that_only_change_their_capitals() {
    for dies in 0..3 {
        for told_apart in [false, true] {
            let f = Folder::new();
            let units =
                f.units(&["a", "b", "c"].map(|n| (format!("img_{n}"), format!("IMG_{n}"), ONE)));
            f.make(&units);
            let (_, left) = die_after(&f, &units, dies, None, told_apart).unwrap();
            let count = |u: &[Unit]| u.iter().map(|u| u.counts).sum::<usize>();
            assert_eq!(
                (count(&left.renamed), count(&left.waiting)),
                (dies, 3 - dies)
            );
            go(&mut Real, &back(&left.renamed), never);
            let all = f.all().into_keys().collect::<Vec<_>>();
            assert_eq!(all, ["img_a.jpg", "img_b.jpg", "img_c.jpg"], "{dies}");
            left.end();
        }
    }
}

/// An Undo is interrupted. The old names are still the ones that the files had before all of it.
#[test]
fn a_crash_in_an_undo_can_be_undone_or_finished() {
    for (dies, finish) in (0..5).flat_map(|d| [(d, true), (d, false)]) {
        let f = Folder::new();
        let units = f.units(&[
            (s("f1"), s("f2"), ONE),
            (s("f2"), s("f1"), ONE),
            (s("f3"), s("New/f3"), ONE),
        ]);
        f.make(&units);
        let before = f.all();
        let out = go(&mut Real, &units, never);
        let after = f.all();
        let undo: Vec<Unit> = out.renamed.iter().rev().map(Unit::back).collect();
        let Some((state, left)) = die_after(&f, &undo, dies, Some(&out.made), false) else {
            assert_eq!(dies, 4);
            continue;
        };
        if finish {
            go(&mut Real, &left.waiting, never);
            assert_eq!(f.all(), after, "{dies}: {state}");
        } else {
            go(&mut Real, &back(&left.renamed), never);
            remove_empty(&left.made);
            assert_eq!(f.all(), before, "{dies}: {state}");
        }
        left.end();
    }
}

/// Two Blazes at once. One begins a renaming while the other starts and looks for lists that a crash has left. The list is made
/// empty, then locked, then written. A Blaze that looks in between finds a list that's unlocked and has nothing in it, takes it for
/// one that never began, and deletes it. The first Blaze then renames with no list on the disk, and a crash leaves nothing to go by.
#[test]
fn a_second_blaze_leaves_a_list_alone_that_is_just_being_made() {
    let f = Folder::new();
    let units = f.units(&[(s("f1"), s("f2"), ONE)]);
    f.make(&units);
    let lists = f.0.join("lists");
    let over = AtomicBool::new(false);
    let lost = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                drop(Left::find(&lists));
            }
        });
        let mut lost = 0;
        for _ in 0..3_000 {
            let list = List::begin(&lists, &units, None).unwrap();
            lost += usize::from(f.lists() != 1);
            list.end();
        }
        over.store(true, Ordering::Relaxed);
        lost
    });
    assert_eq!(
        lost, 0,
        "lists that were gone from the disk right after they were written, of 3,000"
    );
}

/// A real end, not a pretended one: this test starts itself again as another process, which renames a few hundred files, and kills it
/// (`kill -9`, or `TerminateProcess`) at a moment of its choosing. Then it looks at what's left, as Blaze does when it starts, and
/// finishes the renaming or puts the old names back. Every file has to be there once, under the name that was chosen.
///
/// It needs `BLAZE_RENAME_KILLS=N` for N rounds, since it takes a while. With `BLAZE_RENAME_TEST_DIR` the files are on that disk.
#[test]
fn a_killed_blaze_can_be_undone_or_finished() {
    // The other process: do what the list in its folder says, and say when it begins.
    if let Some(root) = std::env::var_os("BLAZE_RENAME_KILL_CHILD") {
        let root = PathBuf::from(root);
        let units: Vec<Unit> =
            serde_json::from_slice(&std::fs::read(root.join("units.json")).unwrap()).unwrap();
        let mut list = List::begin(&root.join("lists"), &units, None).unwrap();
        std::fs::write(root.join("begun"), "").unwrap();
        let stop = AtomicBool::new(false);
        let mut talk = Talk {
            asked: None,
            stop: &stop,
            progress: &mut |_| {},
            ask: &mut never,
        };
        run_on(&mut Real, &units, &mut talk, Some(&mut list));
        list.end();
        std::fs::write(root.join("ended"), "").unwrap();
        return;
    }
    let rounds: usize = match std::env::var("BLAZE_RENAME_KILLS") {
        Ok(n) => n.parse().unwrap(),
        Err(_) => return,
    };
    let me = std::env::current_exe().unwrap();
    let (mut died_inside, mut bad) = (0, Vec::new());
    for round in 0..rounds {
        let f = Folder::new();
        // 240 files: chains, circles of two and three, pairs, and some into new folders.
        let mut names: Vec<(String, String, &[&str])> = Vec::new();
        for i in (0..240).step_by(6) {
            let n = |k: usize| format!("f{:03}", i + k);
            let pair: &[&str] = if i % 12 == 0 { PAIR } else { ONE };
            names.push((n(0), n(1), pair)); // a circle of two
            names.push((n(1), n(0), pair));
            names.push((n(2), n(3), ONE)); // a circle of three
            names.push((n(3), n(4), ONE));
            names.push((n(4), n(2), ONE));
            names.push((n(5), format!("New/In{}/{}", i % 5, n(5)), pair)); // into a new folder
        }
        let units = f.units(&names);
        f.make(&units);
        let before = f.all();
        std::fs::write(f.0.join("units.json"), serde_json::to_vec(&units).unwrap()).unwrap();
        let mut child = std::process::Command::new(&me)
            .args([
                "--exact",
                "rename_batch::tests::a_killed_blaze_can_be_undone_or_finished",
                "--nocapture",
            ])
            .env("BLAZE_RENAME_KILL_CHILD", &f.0)
            .env_remove("BLAZE_RENAME_KILLS")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        while !f.0.join("begun").exists() && child.try_wait().unwrap().is_none() {
            std::thread::yield_now();
        }
        // Somewhere in the middle: each round a little later.
        let wait = std::time::Duration::from_micros(150 * (round as u64 % 97));
        let until = std::time::Instant::now() + wait;
        while std::time::Instant::now() < until {
            std::hint::spin_loop();
        }
        let _ = child.kill();
        let _ = child.wait();
        let ended = f.0.join("ended").exists();
        let state = names_of(&f);
        let lists = f.0.join("lists");
        let mut left = left_in(&lists);
        let finish = round % 2 == 0;
        let mut trouble: Vec<String> = Vec::new();
        if left.len() > 1 {
            trouble.push(format!("{} lists", left.len()));
        }
        match left.pop() {
            Some(left) => {
                died_inside += 1;
                let mut asked = Vec::new();
                let todo = if finish {
                    left.waiting.clone()
                } else {
                    back(&left.renamed)
                };
                go(&mut Real, &todo, |q| {
                    asked.push(q);
                    Answer::Skip
                });
                if !asked.is_empty() {
                    trouble.push(format!("asked {:?}", asked.first()));
                }
                if !finish {
                    remove_empty(&left.made);
                }
                left.end();
            }
            // It ended before the list was there, or after everything was done.
            None if ended => {}
            None => {
                let renamed = f.all() != before;
                if renamed {
                    trouble.push("files have new names and there's no list".into());
                }
            }
        }
        let after = f.all();
        let whole = || -> Result<(), TestCaseError> { is_whole(&f, &units) };
        if let Err(e) = whole() {
            trouble.push(format!("not whole: {e}"));
        }
        let all_new = units.iter().flat_map(|u| &u.files).all(|m| {
            std::fs::read_to_string(&m.to)
                .is_ok_and(|t| t.as_str() == m.from.file_name().unwrap().to_str().unwrap())
        });
        let done = !ended && left.is_empty();
        if done && finish && !all_new {
            trouble.push("Finish Renaming left some undone".into());
        }
        if done && !finish && after != before && !trouble.iter().any(|t| t.contains("no list")) {
            trouble.push("Put Old Names Back left some".into());
        }
        if f.lists() != 0 {
            trouble.push(format!("{} lists are left", f.lists()));
        }
        if !trouble.is_empty() {
            bad.push(format!(
                "round {round} (killed after {wait:?}, {}): {}\n      it was: {}",
                if finish { "finish" } else { "back" },
                trouble.join("; "),
                &state[..state.len().min(400)]
            ));
        }
    }
    eprintln!(
        "{rounds} rounds, {died_inside} died with a list on the disk, {} went wrong",
        bad.len()
    );
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The names there are, for a message: only those that aren't as they began.
fn names_of(f: &Folder) -> String {
    let all = f.all();
    let odd = all.iter().filter(|(name, was)| {
        !name.ends_with('/') && name.rsplit('/').next() != Some(was.as_str())
    });
    odd.map(|(name, was)| format!("{name}={was}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// For disks that something is done to from outside, between making the files and renaming them: made read-only, filled up, or pulled
/// out in the middle. `BLAZE_RENAME_PHASE=make` makes the files in `BLAZE_RENAME_TEST_DIR/phases` and writes the plan beside the lists
/// in `BLAZE_RENAME_PHASE_ROOT`. `run` renames, skipping whatever fails, and writes down what it did. `undo` takes that back, and
/// `check` says whether every file is there once, under its old or its new name, and `same` whether all is as it began.
#[test]
fn a_disk_that_something_happens_to() {
    let Ok(phase) = std::env::var("BLAZE_RENAME_PHASE") else {
        return;
    };
    let root = PathBuf::from(std::env::var_os("BLAZE_RENAME_PHASE_ROOT").unwrap());
    let files = PathBuf::from(std::env::var_os("BLAZE_RENAME_TEST_DIR").unwrap()).join("phases");
    let f = std::mem::ManuallyDrop::new(Folder(root.clone(), files.clone()));
    let read = |name: &str| std::fs::read(root.join(name)).unwrap();
    match phase.as_str() {
        "make" => {
            std::fs::create_dir_all(root.join("lists")).unwrap();
            std::fs::create_dir_all(&files).unwrap();
            let mut names: Vec<(String, String, &[&str])> = Vec::new();
            for i in (0..120).step_by(6) {
                let n = |k: usize| format!("f{:03}", i + k);
                let pair: &[&str] = if i % 12 == 0 { PAIR } else { ONE };
                names.push((n(0), n(1), pair));
                names.push((n(1), n(0), pair));
                names.push((n(2), n(3), ONE));
                names.push((n(3), n(4), ONE));
                names.push((n(4), n(2), ONE));
                names.push((n(5), format!("New/In{}/{}", i % 5, n(5)), pair));
            }
            let units = f.units(&names);
            f.make(&units);
            std::fs::write(root.join("units.json"), serde_json::to_vec(&units).unwrap()).unwrap();
            std::fs::write(
                root.join("before.json"),
                serde_json::to_vec(&f.all()).unwrap(),
            )
            .unwrap();
        }
        "run" => {
            let units: Vec<Unit> = serde_json::from_slice(&read("units.json")).unwrap();
            let slow = std::env::var("BLAZE_RENAME_SLOW_MS")
                .ok()
                .and_then(|ms| ms.parse::<u64>().ok());
            let mut list = List::begin(&root.join("lists"), &units, None).unwrap();
            let stop = AtomicBool::new(false);
            let mut whys: BTreeMap<String, usize> = BTreeMap::new();
            let mut talk = Talk {
                asked: None,
                stop: &stop,
                progress: &mut |_| {
                    if let Some(ms) = slow {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                    }
                },
                ask: &mut |q| {
                    if whys.len() < 2 && !whys.contains_key(&q.why) {
                        eprintln!(
                            "ASKED {} {:?}; its folder is there: {}",
                            q.name,
                            q.why,
                            files.exists()
                        );
                    }
                    *whys.entry(q.why).or_default() += 1;
                    Answer::Skip
                },
            };
            let out = run_on(&mut Real, &units, &mut talk, Some(&mut list));
            list.end();
            std::fs::write(
                root.join("renamed.json"),
                serde_json::to_vec(&out.renamed).unwrap(),
            )
            .unwrap();
            std::fs::write(
                root.join("made.json"),
                serde_json::to_vec(&out.made).unwrap(),
            )
            .unwrap();
            let stuck = out.renamed.iter().filter(|u| u.counts == 0).count();
            eprintln!(
                "RUN renamed {} units, skipped {}, stopped {}, stuck {stuck}, asked about {whys:?}, lists left {}",
                out.renamed.len() - stuck,
                out.skipped.len(),
                out.stopped,
                f.lists()
            );
        }
        "undo" => {
            let renamed: Vec<Unit> = serde_json::from_slice(&read("renamed.json")).unwrap();
            let made: Vec<PathBuf> = serde_json::from_slice(&read("made.json")).unwrap();
            let mut whys: BTreeMap<String, usize> = BTreeMap::new();
            go(&mut Real, &back(&renamed), |q| {
                *whys.entry(q.why).or_default() += 1;
                Answer::Skip
            });
            remove_empty(&made);
            eprintln!("UNDO asked about {whys:?}");
        }
        "check" | "same" => {
            let units: Vec<Unit> = serde_json::from_slice(&read("units.json")).unwrap();
            let whole = is_whole(&f, &units);
            let before: BTreeMap<String, String> =
                serde_json::from_slice(&read("before.json")).unwrap();
            let now = f.all();
            let files = now.keys().filter(|n| !n.ends_with('/')).count();
            let odd: Vec<&String> = now
                .keys()
                .filter(|n| n.contains("Blaze is renaming"))
                .collect();
            eprintln!(
                "CHECK {files} files of {}, whole: {}, as it began: {}, in-between names: {}",
                before.keys().filter(|n| !n.ends_with('/')).count(),
                whole.is_ok(),
                now == before,
                odd.len()
            );
            if let Err(e) = &whole {
                eprintln!(
                    "CHECK not whole: {}",
                    &e.to_string()[..e.to_string().len().min(600)]
                );
            }
            assert!(phase == "check" || now == before, "not as it began");
        }
        other => panic!("no phase {other}"),
    }
}

/// A disk that's pulled out can say that a rename failed which went through all the same. Seen with FAT32 (a disk image detached by
/// force in the middle, `a_disk_that_something_happens_to`): the first file of a pair went aside, the disk answered "Device not
/// configured", and when the disk was back the file had its in-between name. Nothing knew: it wasn't among the renamed, no list was
/// kept, and Undo left it there.
struct Lies {
    n: usize,
    at: usize,
}

impl Disk for Lies {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let n = self.n;
        self.n += 1;
        Real.rename(from, to)?;
        match n == self.at {
            // ENXIO, as the Mac said it.
            true => Err(io::Error::from_raw_os_error(6)),
            false => Ok(()),
        }
    }
}

#[test]
fn a_rename_that_went_through_and_said_it_didnt() {
    for at in 0..6 {
        let f = Folder::new();
        let units = f.units(&[(s("f1"), s("f2"), PAIR), (s("f2"), s("f1"), PAIR)]);
        f.make(&units);
        let before = names(&f);
        let out = go(&mut Lies { n: 0, at }, &units, |_| Answer::Skip);
        let after = names(&f);
        // Whatever came of it, what was done is known, so that it can be taken back.
        go(&mut Real, &back(&out.renamed), |_| Answer::Skip);
        assert_eq!(
            names(&f),
            before,
            "rename {at} went through and said it didn't. It was left as: {after}"
        );
    }
}

/// What a Blaze that has ended left behind. Another test may start a program at this moment, which has every open file of this one until it really runs, the
/// locks among them, and then the list seems to be in use for an instant.
fn left_in(lists: &Path) -> Vec<Left> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let left = Left::find(lists);
        if !left.is_empty() || std::time::Instant::now() > end {
            return left;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// The disk has gone in the middle of a rename, so nobody can see what came of it: here its folder has another name meanwhile.
struct Gone {
    n: usize,
    at: usize,
    does_it: bool,
    files: PathBuf,
}

impl Disk for Gone {
    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        let n = self.n;
        self.n += 1;
        if n < self.at {
            return Real.rename(from, to);
        }
        if n == self.at {
            if self.does_it {
                Real.rename(from, to)?;
            }
            std::fs::rename(&self.files, self.files.with_extension("away")).unwrap();
        }
        Err(io::Error::from_raw_os_error(6))
    }
}

/// When it's back, Undo puts everything where it was, and so does the next Blaze with the list, which is kept for that.
#[test]
fn a_disk_that_goes_away_in_the_middle_of_a_rename() {
    for (at, does_it, undo) in (0..6).flat_map(|at| {
        [(true, true), (true, false), (false, true), (false, false)].map(|(d, u)| (at, d, u))
    }) {
        let f = Folder::new();
        let units = f.units(&[
            (s("f0"), s("f9"), ONE),
            (s("f1"), s("f2"), PAIR),
            (s("f2"), s("f1"), ONE),
        ]);
        f.make(&units);
        let before = f.all();
        let lists = f.0.join("lists");
        let mut list = List::begin(&lists, &units, None).unwrap();
        let mut disk = Gone {
            n: 0,
            at,
            does_it,
            files: f.1.clone(),
        };
        let stop = AtomicBool::new(false);
        let mut talk = Talk {
            asked: None,
            stop: &stop,
            progress: &mut |_| {},
            ask: &mut never,
        };
        let out = run_on(&mut disk, &units, &mut talk, Some(&mut list));
        drop(list);
        std::fs::rename(f.1.with_extension("away"), &f.1).unwrap();
        let state = format!("{at}, {does_it}, {undo}: {}", names(&f));
        assert!(out.stopped, "{state}");
        assert_eq!(out.renamed.last().unwrap().counts, 0, "{state}");
        if undo {
            go(&mut Real, &back(&out.renamed), |q| panic!("{state}: {q:?}"));
        } else {
            let left = left_in(&lists).remove(0);
            go(&mut Real, &back(&left.renamed), |q| {
                panic!("{state}: {q:?}")
            });
        }
        assert_eq!(f.all(), before, "{state}");
    }
}

/// On a disk that tells capitals apart, `IMG.jpg` and `img.jpg` are two files, and the plan's names (`leaves`, `takes`) are the same
/// for both, since they're made as most disks compare them. Whatever the order makes of that, no file is replaced or lost, and each
/// one is at its old or its new name. Needs such a disk in `BLAZE_RENAME_TEST_DIR`; elsewhere the two names are one file.
#[test]
fn names_that_differ_only_in_capitals() {
    let f = Folder::new();
    std::fs::write(f.1.join("probe.txt"), "p").unwrap();
    if f.1.join("PROBE.txt").exists() {
        return; // capitals don't count here
    }
    std::fs::remove_file(f.1.join("probe.txt")).unwrap();
    let cases: &[&[(&str, &str)]] = &[
        // Both go elsewhere.
        &[("a", "b"), ("A", "c")],
        // One takes the other's place, which the other leaves.
        &[("a", "x"), ("A", "a")],
        // They change places.
        &[("a", "A"), ("A", "a")],
        // One becomes the other's spelling while the other stays: its name is taken.
        &[("a", "A")],
        // A third takes a name that only one of them leaves.
        &[("a", "y"), ("z", "A")],
        &[("z", "a"), ("A", "y")],
    ];
    for case in cases {
        for name in ["a", "A", "z"] {
            std::fs::write(f.1.join(format!("{name}.jpg")), format!("{name}.jpg")).unwrap();
        }
        let names: Vec<(String, String, &[&str])> = case
            .iter()
            .map(|(from, to)| (s(from), s(to), ONE))
            .collect();
        let units = f.units(&names);
        let mut asked = Vec::new();
        let out = go(&mut Real, &units, |q| {
            asked.push(q.why);
            Answer::Skip
        });
        let all = f.all();
        // Each of the three is there once, with what was in it.
        let mut was: Vec<&str> = all.values().map(String::as_str).collect();
        was.sort_unstable();
        assert_eq!(was, ["A.jpg", "a.jpg", "z.jpg"], "{case:?}: {all:?}");
        // And whoever is said to be renamed is.
        for unit in &out.renamed {
            for m in &unit.files {
                let text = std::fs::read_to_string(&m.to).unwrap_or_default();
                assert_eq!(
                    text,
                    m.from.file_name().unwrap().to_str().unwrap(),
                    "{case:?}: {all:?}"
                );
            }
        }
        // Nobody is left out without a word: renamed or skipped.
        assert_eq!(
            out.renamed.len() + out.skipped.len(),
            units.len(),
            "{case:?}: {out:?} {asked:?}"
        );
        eprintln!(
            "CAPITALS {case:?}: {:?}  asked {asked:?}",
            all.iter()
                .map(|(n, w)| format!("{n}={w}"))
                .collect::<Vec<_>>()
        );
        for name in all.keys() {
            std::fs::remove_file(f.1.join(name)).unwrap();
        }
    }
}

/// Two at once want the same free name: two Blazes, or Blaze and another program. Where the disk has a rename that refuses, one of
/// them is refused. Where it hasn't (a memory card's file system, a share: the Mac says "not supported" there for a free name), Blaze
/// looks and then renames, and in between the other one can take the name. Then one file replaces the other, which is gone.
/// `BLAZE_RENAME_RACES=N` tries it N times on the disk in `BLAZE_RENAME_TEST_DIR` and counts.
#[test]
fn two_at_once_want_the_same_name() {
    let rounds: usize = match std::env::var("BLAZE_RENAME_RACES") {
        Ok(n) => n.parse().unwrap(),
        Err(_) => return,
    };
    let f = Folder::new();
    let (one, two, to) = (
        f.1.join("one.jpg"),
        f.1.join("two.jpg"),
        f.1.join("wanted.jpg"),
    );
    let mut lost = 0;
    for _ in 0..rounds {
        std::fs::write(&one, "one").unwrap();
        std::fs::write(&two, "two").unwrap();
        let start = std::sync::Barrier::new(2);
        let (first, second) = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                start.wait();
                crate::rename::rename_no_replace(&one, &to)
            });
            let b = scope.spawn(|| {
                start.wait();
                crate::rename::rename_no_replace(&two, &to)
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        // Both said yes: two files went to one name, and there's one file.
        if first.is_ok() && second.is_ok() {
            lost += 1;
        }
        for path in [&one, &two, &to] {
            let _ = std::fs::remove_file(path);
        }
    }
    eprintln!("RACES {lost} of {rounds} times both were told yes, and one file was gone");
    assert_eq!(lost, 0, "of {rounds}");
}

/// The folder is gone before anybody's turn: one question, and not one for every file.
#[test]
fn a_folder_that_is_gone_is_asked_about_once() {
    let f = Folder::new();
    let units = f.units(&["a", "b", "c"].map(|n| (s(n), format!("{n}{n}"), ONE)));
    f.make(&units);
    let away = f.1.with_extension("away");
    std::fs::rename(&f.1, &away).unwrap();
    let mut asked = Vec::new();
    let out = go(&mut Real, &units, |q| {
        asked.push(q.why);
        Answer::Skip
    });
    assert!(!f.1.exists(), "nobody makes a folder where a drive was");
    std::fs::rename(&away, &f.1).unwrap();
    assert_eq!(asked, [FOLDER_GONE]);
    assert_eq!((out.count(), out.skipped.len()), (0, 3));
}

/// Links. A link that's renamed is renamed itself, and what it points to stays. A link at the new name is in the way like any file,
/// also one that points nowhere. And a new folder that's there already as a link to another folder is followed: the file ends up in
/// that other folder, outside the one it's about, and Undo brings it back.
#[cfg(unix)]
#[test]
fn links() {
    use std::os::unix::fs::symlink;
    let f = Folder::new();
    let at = f.1.clone();
    // On the same disk as the files: to another disk nothing is renamed, link or not.
    let outside = f.1.with_extension("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("real.jpg"), "real").unwrap();
    symlink(outside.join("real.jpg"), at.join("link.jpg")).unwrap();
    symlink(at.join("nowhere"), at.join("taken.jpg")).unwrap();
    symlink(&outside, at.join("Elsewhere")).unwrap();
    std::fs::write(at.join("a.jpg"), "a.jpg").unwrap();
    std::fs::write(at.join("b.jpg"), "b.jpg").unwrap();
    let units = f.units(&[
        (s("link"), s("moved"), ONE),
        (s("a"), s("taken"), ONE),
        (s("b"), s("Elsewhere/b"), ONE),
    ]);
    let mut asked = Vec::new();
    let out = go(&mut Real, &units, |q| {
        asked.push((q.name, q.why));
        Answer::Skip
    });
    // The link has its new name and still points to the file, which is where it was.
    assert!(std::fs::symlink_metadata(at.join("moved.jpg"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        std::fs::read_to_string(at.join("moved.jpg")).unwrap(),
        "real"
    );
    assert_eq!(
        std::fs::read_to_string(outside.join("real.jpg")).unwrap(),
        "real"
    );
    // The link to nowhere keeps its name, and the file that wanted it keeps its own.
    assert_eq!(
        asked,
        [(s("a.jpg"), s("Something with that name is there already."))]
    );
    assert!(std::fs::symlink_metadata(at.join("taken.jpg"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(std::fs::read_to_string(at.join("a.jpg")).unwrap(), "a.jpg");
    // Through the link, out of the folder it's about.
    assert_eq!(
        std::fs::read_to_string(outside.join("b.jpg")).unwrap(),
        "b.jpg"
    );
    assert!(out.made.is_empty(), "the folder was there, as a link");
    // And back.
    go(&mut Real, &back(&out.renamed), never);
    remove_empty(&out.made);
    assert_eq!(std::fs::read_to_string(at.join("b.jpg")).unwrap(), "b.jpg");
    assert!(std::fs::symlink_metadata(at.join("link.jpg"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(std::fs::symlink_metadata(at.join("Elsewhere"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!outside.join("b.jpg").exists());
    std::fs::remove_dir_all(&outside).unwrap();
}

/// What Blaze does at its start with what a renaming has left, once: the newest list that's half done is answered, with the thread
/// the app uses, and its questions are skipped. Lists with nothing to choose are ended. `false`: there was none to answer.
fn answer_what_is_left(lists: &Path, put_back: bool, begun: Option<&Path>) -> bool {
    use crate::rename_work::{Job, News, Renaming};
    // Older ones are looked at again afterwards.
    let (first, _) = Left::to_ask_about(lists);
    let Some(left) = first else {
        return false;
    };
    let job = match put_back {
        true => Job {
            asked: None,
            units: left.renamed.iter().rev().map(Unit::back).collect(),
            undoes: Some(left.made.clone()),
            lists: Some(lists.to_path_buf()),
            left: Some(left),
        },
        false => Job {
            asked: None,
            units: left.waiting.clone(),
            undoes: None,
            lists: Some(lists.to_path_buf()),
            left: Some(left),
        },
    };
    if let Some(begun) = begun {
        std::fs::write(begun, "").unwrap();
    }
    let mut renaming = Renaming::start(job).unwrap();
    loop {
        match renaming.poll() {
            Some(News::Question(_)) => renaming.answer(Answer::Skip),
            Some(News::End(_)) => return true,
            None => std::thread::yield_now(),
        }
    }
}

/// Two real ends in a row: a Blaze is killed while it renames, the next one is killed while it puts the old names back or finishes,
/// and the third answers whatever lists there are until none is left. Then every file is there once, all of them have their old
/// names or all of them their new ones, none has a name in between, and no list is left. `BLAZE_RENAME_KILLS2=N` for N rounds.
#[test]
fn a_blaze_killed_twice_can_be_undone_or_finished() {
    let role = std::env::var("BLAZE_RENAME_KILL2_ROLE").ok();
    if let (Some(role), Some(root)) = (&role, std::env::var_os("BLAZE_RENAME_KILL2_ROOT")) {
        let root = PathBuf::from(root);
        let lists = root.join("lists");
        match role.as_str() {
            "rename" => {
                use crate::rename_work::{Job, News, Renaming};
                let units: Vec<Unit> =
                    serde_json::from_slice(&std::fs::read(root.join("units.json")).unwrap())
                        .unwrap();
                let job = Job {
                    asked: None,
                    units,
                    undoes: None,
                    lists: Some(lists),
                    left: None,
                };
                std::fs::write(root.join("begun1"), "").unwrap();
                let mut renaming = Renaming::start(job).unwrap();
                loop {
                    match renaming.poll() {
                        Some(News::Question(_)) => renaming.answer(Answer::Skip),
                        Some(News::End(_)) => break,
                        None => std::thread::yield_now(),
                    }
                }
            }
            back_or_finish => {
                answer_what_is_left(&lists, back_or_finish == "back", Some(&root.join("begun2")));
            }
        }
        return;
    }
    let rounds: usize = match std::env::var("BLAZE_RENAME_KILLS2") {
        Ok(n) => n.parse().unwrap(),
        Err(_) => return,
    };
    let me = std::env::current_exe().unwrap();
    let (mut twice, mut bad) = (0, Vec::new());
    for round in 0..rounds {
        let f = Folder::new();
        let mut names: Vec<(String, String, &[&str])> = Vec::new();
        for i in (0..240).step_by(6) {
            let n = |k: usize| format!("f{:03}", i + k);
            let pair: &[&str] = if i % 12 == 0 { PAIR } else { ONE };
            names.push((n(0), n(1), pair));
            names.push((n(1), n(0), pair));
            names.push((n(2), n(3), ONE));
            names.push((n(3), n(4), ONE));
            names.push((n(4), n(2), ONE));
            names.push((n(5), format!("New/In{}/{}", i % 5, n(5)), pair));
        }
        let units = f.units(&names);
        f.make(&units);
        let before = f.all();
        std::fs::write(f.0.join("units.json"), serde_json::to_vec(&units).unwrap()).unwrap();
        let lists = f.0.join("lists");
        // The second Blaze's answer, and the third's answers: all four pairs in turn.
        let (second_back, third_back) = (round % 2 == 0, round / 2 % 2 == 0);
        let kill = |role: &str, begun: &str, micros: u64| {
            let mut child = std::process::Command::new(&me)
                .args([
                    "--exact",
                    "rename_batch::tests::a_blaze_killed_twice_can_be_undone_or_finished",
                    "--nocapture",
                ])
                .env("BLAZE_RENAME_KILL2_ROLE", role)
                .env("BLAZE_RENAME_KILL2_ROOT", &f.0)
                .env_remove("BLAZE_RENAME_KILLS2")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            while !f.0.join(begun).exists() && child.try_wait().unwrap().is_none() {
                std::thread::yield_now();
            }
            let until = std::time::Instant::now() + std::time::Duration::from_micros(micros);
            while std::time::Instant::now() < until {
                std::hint::spin_loop();
            }
            let _ = child.kill();
            let _ = child.wait();
        };
        kill("rename", "begun1", 2_000 + 300 * (round as u64 % 61));
        let after_first = std::fs::read_dir(&lists).unwrap().count();
        kill(
            if second_back { "back" } else { "finish" },
            "begun2",
            1_000 + 700 * (round as u64 % 43),
        );
        let after_second = std::fs::read_dir(&lists).unwrap().count();
        twice += usize::from(after_second > 1);
        let state = names_of(&f);
        // The third Blaze, which nobody kills.
        let mut answers = 0;
        while answer_what_is_left(&lists, third_back, None) {
            answers += 1;
            if answers > 6 {
                break;
            }
        }
        let mut trouble: Vec<String> = Vec::new();
        if answers > 6 {
            trouble.push("it never comes to an end".into());
        }
        if let Err(e) = is_whole(&f, &units) {
            trouble.push(format!(
                "not whole: {}",
                &e.to_string()[..e.to_string().len().min(300)]
            ));
        }
        let now = f.all();
        if now.keys().any(|n| n.contains("Blaze is renaming")) {
            trouble.push("a name in between is left".into());
        }
        let all_new = units.iter().flat_map(|u| &u.files).all(|m| {
            std::fs::read_to_string(&m.to)
                .is_ok_and(|t| t.as_str() == m.from.file_name().unwrap().to_str().unwrap())
        });
        let files_as_before = now
            .iter()
            .filter(|(n, _)| !n.ends_with('/'))
            .eq(before.iter().filter(|(n, _)| !n.ends_with('/')));
        if files_as_before && now != before {
            trouble.push(
                "every file has its old name, and empty folders that were made for them are left"
                    .into(),
            );
        } else if now != before && !all_new {
            trouble.push("some have their old names and some their new ones".into());
        }
        // A list whose first line was never finished stays for a minute, in case another Blaze is just writing it. Any other is gone.
        let begun =
            |e: &std::fs::DirEntry| std::fs::read(e.path()).is_ok_and(|text| text.contains(&b'\n'));
        let left_over = std::fs::read_dir(&lists)
            .unwrap()
            .flatten()
            .filter(begun)
            .count();
        if left_over != 0 {
            trouble.push(format!("{left_over} lists are left"));
        }
        if !trouble.is_empty() {
            bad.push(format!(
                "round {round} (second: {}, third: {}, lists after the kills: {after_first} and {after_second}, answers: {answers}): {}\\n      before the third: {}",
                if second_back { "back" } else { "finish" },
                if third_back { "back" } else { "finish" },
                trouble.join("; "),
                &state[..state.len().min(300)]
            ));
        }
    }
    eprintln!(
        "{rounds} rounds, {twice} with two lists on the disk after the second kill, {} went wrong",
        bad.len()
    );
    assert!(bad.is_empty(), "{}", bad.join("\\n"));
}

/// Blaze goes while files get their names, and nobody waits for the rest. The Undo goes with it, so the list stays and the next start asks (Fabio,
/// 2026-12-29: 2,532 of 10,000 had new names, and nothing knew). Somebody who only stops it still has the Undo, and needs no list.
#[test]
fn what_quitting_leaves_half_done_is_asked_about() {
    use crate::rename_work::{Job, News, Renaming};
    for quits in [true, false] {
        let f = Folder::new();
        let units = f.units(&["a", "b", "c"].map(|n| (s(n), format!("{n}{n}"), ONE)));
        f.make(&units);
        let before = f.all();
        // It asks about the second one, so it's in the middle for certain.
        std::fs::remove_file(&units[1].files[0].from).unwrap();
        let lists = f.0.join("lists");
        let job = Job {
            asked: None,
            units: units.clone(),
            undoes: None,
            lists: Some(lists.clone()),
            left: None,
        };
        let mut renaming = Renaming::start(job).unwrap();
        while !matches!(renaming.poll(), Some(News::Question(_))) {
            std::thread::yield_now();
        }
        let out = if quits {
            let end = renaming.end_now(std::time::Duration::from_secs(10));
            end.unwrap().unwrap()
        } else {
            renaming.stop();
            renaming.answer(Answer::Skip);
            loop {
                match renaming.poll() {
                    Some(News::End(end)) => break end.unwrap(),
                    _ => std::thread::yield_now(),
                }
            }
        };
        assert!(out.stopped);
        assert_eq!(names(&f), "aa.jpg=a.jpg c.jpg=c.jpg");
        assert_eq!(f.lists(), usize::from(quits));
        // The worker says that it's done a moment before it lets go of its list. On a busy computer that was too late for this test.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut left = Left::to_ask_about(&lists).0;
        while quits && left.is_none() && std::time::Instant::now() < until {
            std::thread::yield_now();
            left = Left::to_ask_about(&lists).0;
        }
        assert_eq!(left.is_some(), quits);
        if let Some(left) = left {
            go(&mut Real, &back(&left.renamed), never);
            left.end();
            let mut after = f.all();
            after.insert(s("b.jpg"), s("b.jpg"));
            assert_eq!(after, before);
        }
    }
}
