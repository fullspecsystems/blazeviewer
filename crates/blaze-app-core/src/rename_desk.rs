//! While the dialog for renaming many files is open (task #369): a thread that knows the files, reads what a pattern asks for, looks which names are
//! taken, and has a row for each file ready at any time. Whoever draws it never waits, neither for a drive nor for ten thousand names.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blaze_pattern::{composed, Rules};

use crate::file_stamp::Asked;
use crate::quick_sort::{companions_at, SidecarCandidate};
use crate::rename_batch::{Move, Unit};
use crate::rename_fields::{read, Reading, Wanted};
use crate::rename_many::{new_names, stem_ids, together, Extras, File, Row, Taken, Unread, Way};
use crate::rename_words::{Counts, Kinds};

/// What the clock here is ahead of UTC at some time, in seconds.
pub type Offset = Arc<dyn Fn(i64) -> i64 + Send + Sync>;
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// How it looks right now. Cheap to clone.
#[derive(Clone, Default)]
pub struct Plan {
    /// What the files were when these names were made for them.
    pub(crate) asked: Asked,
    /// Which question it answers, counted by [`Desk::ask`].
    pub answers: u64,
    /// The names as they are, and where the files are.
    pub names: Arc<Vec<String>>,
    pub paths: Arc<Vec<PathBuf>>,
    pub rows: Arc<Vec<Row>>,
    /// The numbers of those with a mark.
    pub marked: Arc<Vec<usize>>,
    pub counts: Counts,
    /// The folder they're in, or how many.
    pub place: String,
    /// What was typed makes no sense yet, and why. The rows are the last ones that did.
    pub trouble: Option<String>,
    /// So many files are still being read.
    pub reading: usize,
    /// What the first file has for each field, as an example.
    pub example: Arc<HashMap<&'static str, String>>,
    pub kinds: Kinds,
    /// What to do, once nobody is still reading.
    pub units: Arc<Vec<Unit>>,
    pub folders: bool,
}

pub struct Desk {
    /// Dropping it ends the thread.
    tell: Sender<(u64, Way, Extras)>,
    asked: u64,
    plan: Arc<Mutex<(u64, Plan)>>,
}

impl Desk {
    /// For these files and folders, in the order they're listed. Nothing in one of the folders is among the files.
    pub fn open(
        files: Vec<PathBuf>,
        folders: Vec<PathBuf>,
        alone: bool,
        offset: Offset,
        wake: Wake,
    ) -> std::io::Result<Desk> {
        Self::start(files, folders, alone, offset, wake, None)
    }

    /// The same once more, after something has happened to them: what isn't there any more is left out. Its plans count on from this number.
    pub fn again(
        files: Vec<PathBuf>,
        folders: Vec<PathBuf>,
        alone: bool,
        offset: Offset,
        after: u64,
    ) -> std::io::Result<Desk> {
        Self::start(files, folders, alone, offset, Arc::new(|| {}), Some(after))
    }

    fn start(
        files: Vec<PathBuf>,
        folders: Vec<PathBuf>,
        alone: bool,
        offset: Offset,
        wake: Wake,
        after: Option<u64>,
    ) -> std::io::Result<Desk> {
        let (tell, hear) = channel();
        // Which files they are is known at once: the title, and what somebody can choose for them.
        let mut known = Known::new(files, folders);
        known.alone = alone;
        let plan = Arc::new(Mutex::new((after.unwrap_or(0) + 1, known.plan())));
        let shared = plan.clone();
        let work = move || {
            if after.is_some() {
                known.leave_out_whats_gone();
            }
            let mut planner = Planner::new(known, offset);
            let publish = |plan: Plan| {
                let mut shared = shared.lock().unwrap_or_else(|e| e.into_inner());
                *shared = (shared.0 + 1, plan);
                drop(shared);
                wake();
            };
            publish(planner.plan.clone());
            // The list of fields has an example beside each. That's one file, and there's nothing to see before it.
            planner.read_the_first();
            publish(planner.plan.clone());
            planner.work(&hear, &publish);
        };
        std::thread::Builder::new()
            .name("rename-desk".into())
            .spawn(work)?;
        Ok(Desk {
            tell,
            asked: 0,
            plan,
        })
    }

    /// Somebody has typed or chosen something.
    pub fn ask(&mut self, way: Way, extras: impl Into<Extras>) {
        self.asked += 1;
        let _ = self.tell.send((self.asked, way, extras.into()));
    }

    /// The plan, and a number that grows with every new one.
    pub fn plan(&self) -> (u64, Plan) {
        self.plan.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Whether this plan is about what was typed last, and there's nothing more to come.
    pub fn is_settled(&self, plan: &Plan) -> bool {
        self.has_answered(plan) && plan.trouble.is_none()
    }

    /// The same, also when the answer is that it can't be done.
    pub fn has_answered(&self, plan: &Plan) -> bool {
        plan.answers == self.asked && (plan.reading == 0 || plan.trouble.is_some())
    }
}

/// What their paths say about the files, without asking any disk.
struct Known {
    paths: Vec<PathBuf>,
    files: Vec<File>,
    kinds: Kinds,
    folders: bool,
    /// Only these, and nothing that belongs to them: somebody sees that as well, and hasn't selected it.
    alone: bool,
}

impl Known {
    fn new(files: Vec<PathBuf>, folders: Vec<PathBuf>) -> Known {
        let count = files.len();
        let mut kinds = Kinds::default();
        files.iter().for_each(|path| kinds.add(path));
        let has_folders = !folders.is_empty();
        let paths: Vec<PathBuf> = files.into_iter().chain(folders).collect();
        let text =
            |part: Option<&std::ffi::OsStr>| composed(&part.unwrap_or_default().to_string_lossy());
        let file = |(n, path): (usize, &PathBuf)| {
            let folder = path.parent().unwrap_or(Path::new(""));
            let mut has = HashMap::new();
            has.insert("folder", text(folder.file_name()));
            has.insert("ending", text(path.extension()));
            has.retain(|_, v| !v.is_empty());
            File {
                folder: folder.to_string_lossy().into_owned(),
                name: text(path.file_name()),
                has,
                is_folder: n >= count,
                unread: None,
            }
        };
        Known {
            files: paths.iter().enumerate().map(file).collect(),
            paths,
            kinds,
            folders: has_folders,
            alone: false,
        }
    }

    fn leave_out_whats_gone(&mut self) {
        let gone = |p: &PathBuf| {
            let there = std::fs::symlink_metadata(p);
            there.is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        };
        let paths = std::mem::take(&mut self.paths).into_iter();
        let both = paths.zip(std::mem::take(&mut self.files));
        (self.paths, self.files) = both.filter(|(p, _)| !gone(p)).unzip();
        self.folders = self.files.iter().any(|f| f.is_folder);
    }

    fn plan(&self) -> Plan {
        let names = self.files.iter().map(|f| f.name.clone()).collect();
        let places: HashSet<&str> = self.files.iter().map(|f| f.folder.as_str()).collect();
        let first = self.files.first().and_then(|f| f.has.get("folder"));
        Plan {
            names: Arc::new(names),
            paths: Arc::new(self.paths.clone()),
            place: crate::rename_words::place(places.len(), first.map_or("", String::as_str)),
            kinds: self.kinds,
            folders: self.folders,
            ..Plan::default()
        }
    }
}

/// A folder's names, and whether each is a folder.
type Names = Vec<(String, bool)>;

struct Planner {
    paths: Vec<PathBuf>,
    files: Vec<File>,
    /// What goes along with each file, and isn't selected itself.
    along: Vec<Vec<SidecarCandidate>>,
    there: Taken,
    /// Folders that have been listed, as [`Taken::add`] has them.
    listed: HashMap<String, Names>,
    offset: Offset,
    /// What has been read, or is being read.
    have: Wanted,
    reading: Option<Reading>,
    way: Way,
    extras: Extras,
    plan: Plan,
}

fn list(folder: &Path) -> Names {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let one = |e: std::fs::DirEntry| {
        let is_folder = e.file_type().is_ok_and(|t| t.is_dir());
        (e.file_name().to_string_lossy().into_owned(), is_folder)
    };
    entries.map(one).collect()
}

impl Planner {
    fn new(known: Known, offset: Offset) -> Planner {
        let (plan, alone) = (known.plan(), known.alone);
        let mut planner = Planner {
            along: vec![Vec::new(); known.paths.len()],
            paths: known.paths,
            files: known.files,
            there: Taken::default(),
            listed: HashMap::new(),
            offset,
            have: Wanted::default(),
            reading: None,
            way: Way::Pattern(String::new()),
            extras: Extras::default(),
            plan,
        };
        planner.look_around(alone);
        planner.compute(0);
        planner
    }

    /// What else is in their folders, and what of it belongs to them.
    fn look_around(&mut self, alone: bool) {
        let mut of_folder: HashMap<&Path, Vec<usize>> = HashMap::new();
        for (n, path) in self.paths.iter().enumerate() {
            of_folder
                .entry(path.parent().unwrap_or(Path::new("")))
                .or_default()
                .push(n);
        }
        for (folder, files) in of_folder {
            let names = list(folder);
            let selected: HashSet<&str> = files
                .iter()
                .filter_map(|&n| self.paths[n].file_name()?.to_str())
                .collect();
            // Only those that begin like it can belong to a file. Asking about each pair of ten thousand would take minutes.
            let begins = |name: &str| {
                name.split('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            };
            let mut alike: HashMap<String, Vec<String>> = HashMap::new();
            for (name, _) in names.iter().filter(|(_, is_folder)| !is_folder) {
                alike.entry(begins(name)).or_default().push(name.clone());
            }
            let mut goes: HashSet<String> = HashSet::new();
            for &n in files
                .iter()
                .filter(|&&n| !alone && !self.files[n].is_folder)
            {
                let Some(name) = self.paths[n].file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Some(near) = alike.get(&begins(name)).filter(|near| near.len() > 1) else {
                    continue;
                };
                let own = companions_at(Some(folder), name, near).into_iter();
                let own = own
                    .filter(|c| !selected.contains(c.name.as_str()) && goes.insert(c.name.clone()));
                self.along[n] = own.collect();
            }
            let text = folder.to_string_lossy().into_owned();
            for (name, is_folder) in &names {
                if !selected.contains(name.as_str()) && !goes.contains(name) {
                    self.there.add(&text, name, *is_folder);
                }
            }
            self.listed.insert(text, names);
        }
        let along = self.along.iter().enumerate().flat_map(|(n, along)| {
            let folder = self.paths[n].parent().unwrap_or(Path::new(""));
            along.iter().map(|c| folder.join(&c.name))
        });
        let all = self.paths.iter().cloned().chain(along).collect();
        self.plan.asked = Asked::about(all, false, None);
    }

    fn read_the_first(&mut self) {
        let everything = Wanted {
            changed: true,
            inside: true,
            sound: true,
        };
        let stop = std::sync::atomic::AtomicBool::new(false);
        let first = self
            .paths
            .first()
            .map(|p| read(p, everything, &*self.offset, &stop));
        let mut example = first.map(|f| f.has).unwrap_or_default();
        if let Some(file) = self.files.first() {
            example.insert("name", file.stem().into());
            example.insert("counter", "1".into());
        }
        self.plan.example = Arc::new(example);
    }

    fn work(&mut self, hear: &Receiver<(u64, Way, Extras)>, publish: &dyn Fn(Plan)) {
        // How long to let new files gather before all rows are made again: rather longer than that takes. With many files the host has a long
        // list to lay out each time, too, and nobody reads ten thousand names sixteen times a second. Whoever types is answered at once.
        let least = Duration::from_millis(if self.files.len() > 500 { 300 } else { 60 });
        let mut patience = least;
        loop {
            let mut asked = match self.reading {
                None => match hear.recv() {
                    Ok(asked) => Some(asked),
                    Err(_) => return,
                },
                Some(_) => match hear.recv_timeout(patience) {
                    Ok(asked) => Some(asked),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            // Only the last of what somebody has typed meanwhile.
            asked = hear.try_iter().last().or(asked);
            let news = self.take_what_was_read();
            let answers = match asked {
                Some((n, way, extras)) => {
                    (self.way, self.extras) = (way, extras);
                    self.read_for_the_way();
                    n
                }
                None if news => self.plan.answers,
                None => continue,
            };
            let clock = Instant::now();
            self.compute(answers);
            patience = least.max(clock.elapsed() * 3);
            publish(self.plan.clone());
        }
    }

    fn read_for_the_way(&mut self) {
        let wanted = Wanted::of(&self.way.fields());
        if self.have.covers(wanted) {
            return;
        }
        self.have = self.have.and(wanted);
        // The old one is called off.
        self.reading = None;
        let started = Reading::start(
            self.paths.clone(),
            self.have,
            self.offset.clone(),
            Arc::new(|| {}),
        );
        let unread = match &started {
            Ok(_) => Unread::Reading,
            Err(_) => Unread::Failed,
        };
        self.reading = started.ok();
        self.files.iter_mut().for_each(|f| f.unread = Some(unread));
    }

    /// Whether there was anything.
    fn take_what_was_read(&mut self) -> bool {
        let Some(reading) = &mut self.reading else {
            return false;
        };
        let news = reading.take();
        let some = !news.is_empty();
        for (n, file) in news {
            self.files[n].has = file.has;
            self.files[n].unread = file.unread;
        }
        if reading.left() == 0 {
            self.reading = None;
        }
        some
    }

    fn compute(&mut self, answers: u64) {
        self.plan.answers = answers;
        self.plan.reading = self.reading.as_ref().map_or(0, Reading::left);
        let make = |p: &Planner| new_names(&p.files, &p.way, p.extras, Rules::here(), &p.there);
        let rows = match make(self) {
            Ok(rows) if self.look_where_they_go(&rows) => make(self),
            rows => rows,
        };
        match rows {
            Err(trouble) => self.plan.trouble = Some(trouble),
            Ok(rows) => {
                self.plan.trouble = None;
                let marked = (0..rows.len()).filter(|&n| rows[n].mark.is_some());
                self.plan.marked = Arc::new(marked.collect());
                self.plan.counts = Counts::of(
                    &rows,
                    |n| rows[n].changes(&self.files[n]),
                    self.new_folders(&rows),
                );
                self.plan.units = Arc::new(match self.reading {
                    None => self.units(&rows),
                    Some(_) => Vec::new(),
                });
                self.plan.rows = Arc::new(rows);
            }
        }
    }

    /// Folders that are there already have names in them that are taken. Whether there was one that nobody had looked into.
    fn look_where_they_go(&mut self, rows: &[Row]) -> bool {
        let mut some = false;
        for (row, (file, path)) in rows.iter().zip(self.files.iter().zip(&self.paths)) {
            let (mut text, mut folder) = (
                file.folder.clone(),
                path.parent().unwrap_or(Path::new("")).to_path_buf(),
            );
            for part in &row.folders {
                // A folder that isn't in the one above it has nothing in it.
                let same = composed(part).to_lowercase();
                let above = self
                    .listed
                    .get(&text)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                if !above
                    .iter()
                    .any(|(n, is_folder)| *is_folder && composed(n).to_lowercase() == same)
                {
                    break;
                }
                text = format!("{text}/{part}");
                folder.push(part);
                if !self.listed.contains_key(&text) {
                    let names = list(&folder);
                    for (name, is_folder) in &names {
                        self.there.add(&text, name, *is_folder);
                    }
                    some |= !names.is_empty();
                    self.listed.insert(text.clone(), names);
                }
            }
        }
        some
    }

    fn new_folders(&self, rows: &[Row]) -> usize {
        let mut new: HashSet<String> = HashSet::new();
        for (row, file) in rows.iter().zip(&self.files) {
            let mut text = file.folder.clone();
            for part in &row.folders {
                text = format!("{text}/{part}");
                if !self.listed.contains_key(&text) {
                    new.insert(composed(&text).to_lowercase());
                }
            }
        }
        new.len()
    }

    /// What to do for these rows: what belongs together, and what else goes along with it.
    fn units(&self, rows: &[Row]) -> Vec<Unit> {
        let mut units = Vec::new();
        for group in together(&self.files) {
            let goes: Vec<usize> = group
                .into_iter()
                .filter(|&n| rows[n].changes(&self.files[n]))
                .collect();
            let Some(&first) = goes.first() else {
                continue;
            };
            let (leaves, takes) = stem_ids(&self.files[first], &rows[first]);
            let mut files = Vec::new();
            for &n in &goes {
                let from = self.paths[n].parent().unwrap_or(Path::new(""));
                let to = rows[n]
                    .folders
                    .iter()
                    .fold(from.to_path_buf(), |at, part| at.join(part));
                files.push(Move {
                    from: self.paths[n].clone(),
                    to: to.join(&rows[n].name),
                });
            }
            for &n in &goes {
                let from = self.paths[n].parent().unwrap_or(Path::new(""));
                let to = rows[n]
                    .folders
                    .iter()
                    .fold(from.to_path_buf(), |at, part| at.join(part));
                let along = self.along[n].iter().map(|c| Move {
                    from: from.join(&c.name),
                    to: to.join(c.renamed_for(&rows[n].name)),
                });
                files.extend(along);
            }
            units.push(Unit {
                leaves,
                takes,
                files,
                counts: goes.len(),
            });
        }
        units
    }
}

#[cfg(test)]
#[path = "rename_desk_tests.rs"]
mod tests;
