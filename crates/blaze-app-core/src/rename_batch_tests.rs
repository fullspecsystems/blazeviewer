use super::*;
use crate::rename_list::Left;
use proptest::prelude::*;
use std::collections::BTreeMap;
use std::sync::atomic::AtomicUsize;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Folder {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("blaze-batch-{}-{n}", std::process::id()));
        std::fs::create_dir_all(path.join("lists")).unwrap();
        std::fs::create_dir_all(path.join("files")).unwrap();
        Folder(path)
    }

    /// Everything there is, by its name, with what's in it.
    fn all(&self) -> BTreeMap<String, String> {
        fn go(root: &Path, at: &Path, all: &mut BTreeMap<String, String>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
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
        go(&self.0.join("files"), &self.0.join("files"), &mut all);
        all
    }

    /// `(before, after, endings)`, and the file has its old name in it.
    fn units(&self, names: &[(String, String, &[&str])]) -> Vec<Unit> {
        let at = self.0.join("files");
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
        stop: &stop,
        progress: &mut |n| {
            assert!(n > last || n == last, "it only ever grows");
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
    let at = f.0.join("files");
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
            "Something with the new name is there already.",
            "A file is where its new folder should be.",
            "It isn't there any more."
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
    let list = List::begin(&lists, &units).unwrap();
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
    assert_eq!(f.lists(), 1);
    // Without a place for the list, nobody begins.
    assert!(List::begin(&lists.join("renaming-1-1.list"), &units).is_err());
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
    let root = f.0.join("files");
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
        let mut list = List::begin(&lists, &units).unwrap();
        let stop = AtomicBool::new(false);
        let mut disk = Bad {
            dies: Some(dies),
            ..Bad::default()
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut talk = Talk {
                stop: &stop,
                progress: &mut |_| {},
                ask: &mut never,
            };
            run_on(&mut disk, &units, &mut talk, Some(&mut list))
        }));
        drop(list);
        let left = Left::find(&lists).remove(0);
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
    fn a_crash_can_be_undone_or_finished(case in case(), dies in 0..30usize, lines in 0..14usize, finish in any::<bool>()) {
        let f = Folder::new();
        let units = f.units(&case.names);
        f.make(&units);
        let before = f.all();
        let lists = f.0.join("lists");
        let mut list = List::begin(&lists, &units).unwrap();
        let stop = AtomicBool::new(false);
        let mut disk = Bad { dies: Some(dies), ..Bad::default() };
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut talk = Talk { stop: &stop, progress: &mut |_| {}, ask: &mut never };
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
        let kept: String = text.split_inclusive('\n').take(1 + lines).collect();
        std::fs::write(&path, kept).unwrap();

        let mut left = Left::find(&lists);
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
