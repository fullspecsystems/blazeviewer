//! **Large parts that are downloaded when somebody wants them** (task #308): models, and code that few people need.
//! They keep themselves up to date. What a component consists of is compiled into the app, with sizes and checksums, so
//! each Blaze knows by itself what fits it. A newer list that we have signed can take its place
//! ([`parts_list`](crate::parts_list)). It's asked for once a day, and only while there's a component. It counts from
//! the next start on, so nothing changes under a feature that's using one.
//!
//! What somebody asked for is in a small record beside the components (`installed.json`). Once after every start it's
//! compared with what's compiled in. What another version of Blaze left there is replaced right away, without asking
//! again, and what was begun goes on. **Nothing else is downloaded unasked:** somebody who deletes the files by hand
//! has them deleted.
//!
//! A component is ready when all its files are right, and those of what it needs. Until then a feature must not touch
//! them. Code is checked again before each load ([`ModelSet::check`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::path::{Component as Step, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model_files::{hex, new, part, read_up_to, small, Fetch, ModelSet};
use crate::parts_list::{self, List};

/// The first pictures go before it.
const AFTER_START: Duration = Duration::from_secs(3);
/// How often a download is looked at.
const LOOK: Duration = Duration::from_millis(200);
/// How long it's said why a download failed.
pub(crate) const SAID: Duration = Duration::from_secs(12);
/// What couldn't be reached is tried again after this, and then after twice as long each time.
const AGAIN: Duration = Duration::from_secs(5 * 60);
/// So many times twice as long: more than five hours.
const LONGEST: u32 = 6;
/// The list is asked for this long after the start, and then once a day.
const LIST_AFTER: Duration = Duration::from_secs(30);
const LIST_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Where a component goes, and how it's treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Models. In [`models_dir`](crate::models_dir).
    Data,
    /// A library that's loaded, in [`components_dir`](crate::components_dir). Its folder has its version in the name, since
    /// one that's in use can't be replaced everywhere. With the number of the interface that the app asks it for: another
    /// version with the same number works with this Blaze, too.
    Code(u32),
}

#[derive(Debug)]
pub struct Component {
    /// Never changes, whatever version it is: it's in the record.
    pub id: &'static str,
    pub kind: Kind,
    pub set: ModelSet,
    /// Others that it doesn't work without, by id. They come and go with it.
    pub needs: &'static [&'static str],
}

/// What these consist of by now, for whoever has the compiled-in ones at hand. The same answer until Blaze ends, and
/// everybody gets the same one, whoever asks first. Give all that share a folder together.
pub fn current(known: &[&'static Component]) -> Vec<&'static Component> {
    let listed = || {
        let (lists, roots) = (Lists::ours()?, Roots::own()?);
        let (list, _) = lists.at_start(&roots)?;
        Some(list.applied(known))
    };
    listed().unwrap_or_else(|| known.to_vec())
}

impl Component {
    fn root(&self) -> &'static str {
        match self.kind {
            Kind::Data => "models",
            Kind::Code(_) => "components",
        }
    }

    /// Its files, as the record has them.
    fn files(&self) -> BTreeSet<String> {
        let folder = match self.set.folder {
            "" => self.root().to_string(),
            folder => format!("{}/{folder}", self.root()),
        };
        let files = self.set.files.iter();
        files.map(|f| format!("{folder}/{}", f.path)).collect()
    }
}

/// The folders that components are in.
#[derive(Debug, Clone)]
pub struct Roots {
    pub models: PathBuf,
    pub components: PathBuf,
}

impl Kind {
    pub fn is_code(self) -> bool {
        matches!(self, Kind::Code(_))
    }
}

impl Roots {
    /// This user's.
    pub fn own() -> Option<Roots> {
        Some(Roots {
            models: crate::models_dir()?,
            components: crate::components_dir()?,
        })
    }

    /// The record of what's there.
    fn record(&self) -> PathBuf {
        self.components.join("installed.json")
    }

    /// The signed list, as it came.
    fn list(&self) -> PathBuf {
        self.components.join("parts.txt")
    }

    fn read(&self) -> Option<Record> {
        serde_json::from_slice(&std::fs::read(self.record()).ok()?).ok()
    }

    /// There's a record, and it can't be read: what it said has to be found again from the files.
    fn record_is_broken(&self) -> bool {
        let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
        match std::fs::read(self.record()) {
            Ok(bytes) => serde_json::from_slice::<Record>(&bytes).is_err(),
            Err(e) => !gone(&e),
        }
    }

    fn of(&self, kind: Kind) -> &Path {
        match kind {
            Kind::Data => &self.models,
            Kind::Code(_) => &self.components,
        }
    }

    /// A file in the record. Nothing else than a path below one of the two is accepted.
    fn path(&self, file: &str) -> Option<PathBuf> {
        let (root, path) = file.split_once('/')?;
        let root = match root {
            "models" => &self.models,
            "components" => &self.components,
            _ => return None,
        };
        let path = Path::new(path);
        let plain = path.components().all(|s| matches!(s, Step::Normal(_)));
        (plain && path.components().next().is_some()).then(|| root.join(path))
    }

    /// Delete a file, what was begun of it, and folders that are empty then. False: it's in use, or can't be deleted.
    fn delete(&self, file: &str) -> bool {
        let Some(path) = self.path(file) else {
            return true;
        };
        let gone = |path: &Path| match std::fs::remove_file(path) {
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            Ok(()) => true,
        };
        if !gone(&new(&path)) | !gone(&part(&path)) | !gone(&path) {
            return false;
        }
        for folder in path.ancestors().skip(1) {
            if folder == self.models || folder == self.components {
                break;
            }
            if std::fs::remove_dir(folder).is_err() {
                break; // there's something in it
            }
        }
        true
    }
}

/// One component in the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// Which version: [`ModelSet::print`].
    print: String,
    /// Somebody wanted it. Otherwise it's there because another one needs it.
    asked: bool,
    /// All of it has arrived.
    done: bool,
    files: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    components: BTreeMap<String, Entry>,
    /// Files nobody needs that couldn't be deleted yet.
    left: BTreeSet<String>,
    /// The newest signed list there has been. An older one doesn't count any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    list: Option<Newest>,
    /// The day our server was last asked for one, in days since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    asked_on: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Newest {
    number: u64,
    /// Its checksum: there's only one list with that number.
    sha256: String,
}

impl Newest {
    /// Whether a list may take the place of what there has been: a newer one, or the same again.
    fn gives_way_to(&self, new: &Newest) -> bool {
        new.number > self.number || new == self
    }
}

impl Record {
    /// It has seen this list.
    fn saw(&mut self, new: &Newest) {
        if self.list.as_ref().is_none_or(|n| n.number < new.number) {
            self.list = Some(new.clone());
        }
    }

    /// Delete what an entry had, except for what another one has too.
    fn drop_files(&mut self, files: BTreeSet<String>, roots: &Roots) {
        let used = |f: &String| self.components.values().any(|e| e.files.contains(f));
        let unused: Vec<String> = files.into_iter().filter(|f| !used(f)).collect();
        self.left
            .extend(unused.into_iter().filter(|f| !roots.delete(f)));
    }

    fn remove(&mut self, id: &str, roots: &Roots) {
        if let Some(entry) = self.components.remove(id) {
            self.drop_files(entry.files, roots);
        }
    }
}

/// The record on the disk and in memory. Downloads change it from their own threads.
struct Shelf {
    roots: Roots,
    /// Held from reading the file to writing it.
    disk: Mutex<()>,
    record: Mutex<Record>,
}

impl Shelf {
    fn record(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keep other copies of Blaze from changing anything until this is dropped. For a moment only, so one that doesn't let go
    /// isn't waited for: `Err`. Some disks know nothing of locks, and then it's as if there were no other Blaze.
    fn alone(&self) -> Result<Option<File>, String> {
        let lock = self.roots.components.join("lock");
        let mut options = File::options();
        let file = options.create(true).truncate(false).write(true).open(lock);
        let Ok(file) = file else {
            return Ok(None); // there's no folder yet, so nothing to keep from others either
        };
        for _ in 0..20 {
            if !matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
                return Ok(Some(file));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err("another Blaze doesn't let go of it".into())
    }

    /// Another Blaze may have changed it meanwhile, so it's read again first.
    fn change(&self, change: impl FnOnce(&mut Record)) -> std::io::Result<()> {
        let _disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        let _alone = self.alone();
        self.change_alone(change)
    }

    fn change_alone(&self, change: impl FnOnce(&mut Record)) -> std::io::Result<()> {
        // One that can't be read is made anew: what's there is found again.
        let old = self.roots.read();
        let mut record = old.clone().unwrap_or_default();
        change(&mut record);
        let changed = old.as_ref() != Some(&record);
        let empty = record == Record::default();
        *self.record() = record.clone();
        if !changed || (old.is_none() && empty) {
            return Ok(());
        }
        self.write(&self.roots.record(), &serde_json::to_vec_pretty(&record)?)
    }

    fn write(&self, file: &Path, what: &[u8]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.roots.components)?;
        let new = new(file);
        std::fs::write(&new, what)?;
        std::fs::rename(&new, file)
    }
}

/// Where signed lists come from, and whose they have to be.
#[derive(Clone)]
struct Lists {
    address: String,
    key: [u8; 32],
    /// The number of what's compiled in.
    built_in: u64,
    today: fn() -> u64,
    /// The one that counts until Blaze ends, once somebody has asked.
    at_start: Arc<OnceLock<Option<(List, Newest)>>>,
}

impl Lists {
    /// Ours, once there's a key.
    fn ours() -> Option<Lists> {
        use crate::parts_list::{ADDRESS, BUILT_IN, KEY};
        static OURS: LazyLock<Option<Lists>> = LazyLock::new(|| {
            KEY.map(|key| Lists {
                address: ADDRESS.into(),
                key,
                built_in: BUILT_IN,
                today: || {
                    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
                    since.map_or(0, |s| s.as_secs() / (24 * 60 * 60))
                },
                at_start: Arc::default(),
            })
        });
        OURS.clone()
    }

    /// What's in a file from the server or from the disk, if it's right.
    fn open(&self, file: &[u8]) -> Result<(List, Newest), String> {
        let list = parts_list::open(file, &self.key)?;
        let newest = Newest {
            number: list.number,
            sha256: hex(Sha256::new_with_prefix(file)),
        };
        Ok((list, newest))
    }

    /// The one that was kept, if it still counts. It's checked again, since anything may have happened to the file.
    fn kept(&self, roots: &Roots) -> Option<(List, Newest)> {
        // The record first, since it's written last. So another Blaze that's at it can't make this list look old.
        let last = roots.read().and_then(|r| r.list);
        let file = read_up_to(File::open(roots.list()).ok()?, parts_list::MOST).ok()??;
        match self.open(&file) {
            Ok((list, new)) => {
                let counts = last.is_none_or(|l| l.gives_way_to(&new));
                (new.number > self.built_in && counts).then_some((list, new))
            }
            Err(why) => {
                eprintln!("components: the list that was kept doesn't count: {why}");
                None
            }
        }
    }

    fn at_start(&self, roots: &Roots) -> Option<&(List, Newest)> {
        self.at_start.get_or_init(|| self.kept(roots)).as_ref()
    }

    /// Get the newest one, and keep it when it's right and newer. `Ok(false)`: there's nothing new.
    fn ask(&self, shelf: &Shelf, stop: &Arc<AtomicBool>) -> Result<bool, String> {
        // Another Blaze may have asked today, or have removed the last component.
        let today = (self.today)();
        let record = shelf.roots.read().unwrap_or_default();
        if record.components.is_empty() || record.asked_on == Some(today) {
            return Ok(false);
        }
        let file = small(&self.address, parts_list::MOST, stop)?;
        let _ = shelf.change(|r| r.asked_on = Some(today));
        let Some(file) = file else {
            return Ok(false);
        };
        let (_, new) = self.open(&file)?;
        if new.number <= self.built_in {
            return Ok(false);
        }
        let unsaved = |e: std::io::Error| format!("it can't be saved: {e}");
        // Nobody else changes anything between looking and writing. If Blaze ends between the two files, the list itself
        // still says how new it is.
        let _disk = shelf.disk.lock().unwrap_or_else(|e| e.into_inner());
        let _alone = shelf.alone()?;
        let kept = self.kept(&shelf.roots).map(|(_, kept)| kept);
        let seen = shelf.roots.read().and_then(|r| r.list);
        for last in seen.iter().chain(&kept) {
            if !last.gives_way_to(&new) {
                return Err(format!("{} came after {}", new.number, last.number));
            }
        }
        let is_new = kept.as_ref() != Some(&new);
        if is_new {
            shelf.write(&shelf.roots.list(), &file).map_err(unsaved)?;
        }
        shelf.change_alone(|r| r.saw(&new)).map_err(unsaved)?;
        Ok(is_new)
    }
}

/// A question for the list, on a thread of its own.
struct Asking {
    answer: Receiver<Result<bool, String>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A component that this Blaze knows.
struct Known {
    component: &'static Component,
    print: String,
}

impl Known {
    fn new(component: &'static Component) -> Known {
        Known {
            component,
            print: component.set.print(),
        }
    }

    fn entry(&self, asked: bool, done: bool) -> Entry {
        Entry {
            print: self.print.clone(),
            asked,
            done,
            files: self.component.files(),
        }
    }
}

/// How far a component is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// Nobody has asked for it.
    Missing,
    /// It's wanted, but this version isn't here and isn't on its way: there was no internet, for instance.
    Waiting,
    /// On its way, from 0 to 1.
    Fetching(f64),
    /// All of it is there and right.
    Ready,
}

/// Why it didn't come.
struct Trouble {
    why: String,
    at: Instant,
    /// It has been said for long enough, or nobody was waiting for it.
    old: bool,
    /// It goes away by itself, like having no internet.
    passes: bool,
    /// How often it went wrong before, since somebody asked.
    before: u32,
}

impl Trouble {
    /// When it's tried again.
    fn again(&self) -> Option<Instant> {
        let pause = AGAIN * 2u32.pow(self.before.min(LONGEST));
        self.passes.then(|| self.at + pause)
    }
}

#[derive(Default)]
pub struct Components {
    known: Arc<Vec<Known>>,
    shelf: Option<Arc<Shelf>>,
    /// When the record is compared with what's compiled in.
    look_at: Option<Instant>,
    looking: Option<Receiver<Looked>>,
    looked: bool,
    lists: Option<Lists>,
    /// Somebody doesn't want Blaze to look for updates.
    no_lists: bool,
    ask_at: Option<Instant>,
    asking: Option<Asking>,
    fetches: BTreeMap<&'static str, Fetch>,
    trouble: HashMap<&'static str, Trouble>,
    /// These couldn't be loaded, and every file was looked at again.
    checked: HashSet<&'static str>,
    version: u64,
}

impl Components {
    pub fn new(known: Vec<&'static Component>, roots: Roots) -> Components {
        let shelf = Shelf {
            roots,
            disk: Mutex::default(),
            record: Mutex::default(),
        };
        Components {
            known: Arc::new(known.into_iter().map(Known::new).collect()),
            shelf: Some(Arc::new(shelf)),
            lists: Lists::ours(),
            ..Components::default()
        }
    }

    fn known(&self, id: &str) -> Option<&Known> {
        self.known.iter().find(|k| k.component.id == id)
    }

    /// It, and what it needs.
    fn with_needs(&self, id: &str) -> Vec<&'static Component> {
        with_needs(&self.known, id)
    }

    /// Another number with every change of what [`state`](Self::state) and [`trouble`](Self::trouble) say, except for
    /// how far a download is.
    pub fn version(&self) -> u64 {
        self.version
    }

    fn is_ready(&self, id: &str) -> bool {
        let (Some(known), Some(shelf)) = (self.known(id), &self.shelf) else {
            return false;
        };
        let record = shelf.record();
        let entry = record.components.get(id);
        !self.fetches.contains_key(id) && entry.is_some_and(|e| e.done && e.print == known.print)
    }

    pub fn state(&self, id: &str) -> State {
        let all = self.with_needs(id);
        if !all.is_empty() && all.iter().all(|c| self.is_ready(c.id)) {
            return State::Ready;
        }
        let record = self.shelf.as_ref().map(|s| s.record());
        let recorded = record.is_some_and(|r| r.components.contains_key(id));
        if !recorded && !self.fetches.contains_key(id) {
            return State::Missing; // what it needs may come for another one
        }
        if !all.iter().any(|c| self.fetches.contains_key(c.id)) {
            return State::Waiting;
        }
        let part = |c: &&Component| match self.fetches.get(c.id) {
            Some(fetch) => fetch.progress() * c.set.size() as f64,
            None if self.is_ready(c.id) => c.set.size() as f64,
            None => 0.0,
        };
        let size: u64 = all.iter().map(|c| c.set.size()).sum();
        State::Fetching(all.iter().map(part).sum::<f64>() / size.max(1) as f64)
    }

    /// How much has to be downloaded for it: without what's there already.
    pub fn size(&self, id: &str) -> u64 {
        let all = self.with_needs(id).into_iter();
        let missing = all.filter(|c| !self.is_ready(c.id));
        missing.map(|c| c.set.size()).sum()
    }

    /// How much room it takes, with what it needs.
    pub fn size_on_disk(&self, id: &str) -> u64 {
        let all = self.with_needs(id).into_iter();
        all.map(|c| c.set.size_on_disk()).sum()
    }

    /// The folder its files are in.
    pub fn dir(&self, id: &str) -> Option<PathBuf> {
        let (known, shelf) = (self.known(id)?, self.shelf.as_ref()?);
        let root = shelf.roots.of(known.component.kind);
        Some(known.component.set.dir(root))
    }

    /// Where it comes from, as people know it.
    pub fn from(&self, id: &str) -> &'static str {
        let known = self.known(id);
        known.map_or("", |k| k.component.set.from())
    }

    /// Why it didn't come, for a while.
    pub fn trouble(&self, id: &str, now: Instant) -> Option<&str> {
        let all = self.with_needs(id).into_iter();
        let mut all = all.filter_map(|c| self.trouble.get(c.id));
        let new = all.find(|t| !t.old && now < t.at + SAID)?;
        Some(&new.why)
    }

    /// Why it, or what it needs, didn't come, if that won't go away by itself (a full disk, a file the server doesn't
    /// have): it stays said, unlike [`Self::trouble`], since nothing will try again before the next start.
    pub fn lasting_trouble(&self, id: &str) -> Option<&str> {
        let all = self.with_needs(id).into_iter();
        let mut all = all.filter_map(|c| self.trouble.get(c.id));
        all.find(|t| !t.passes).map(|t| t.why.as_str())
    }

    /// Somebody wants it.
    pub fn get(&mut self, id: &'static str, now: Instant) {
        self.look_now(now);
        for component in self.with_needs(id) {
            self.trouble.remove(component.id);
            let asked = component.id == id;
            if self.is_ready(component.id) {
                if let (true, Some(shelf)) = (asked, &self.shelf) {
                    let _ = shelf.change(|r| {
                        if let Some(entry) = r.components.get_mut(id) {
                            entry.asked = true;
                        }
                    });
                }
            } else if !self.fetches.contains_key(component.id) {
                self.fetch(component, asked, now);
            }
        }
        self.version += 1;
    }

    /// A feature is waiting for it, so one that didn't come is tried again sooner than it would be by itself. One that
    /// nobody asked for stays where it is.
    pub fn wait_for(&mut self, id: &'static str, now: Instant) {
        self.look_now(now);
        let rests = |c: &'static Component| {
            let trouble = self.trouble.get(c.id);
            // All of a damaged one would be downloaded each time.
            trouble.is_some_and(|t| !t.passes || now < t.at + AGAIN)
        };
        if self.state(id) == State::Waiting && !self.with_needs(id).into_iter().any(rests) {
            self.get(id, now);
        }
    }

    /// It, and what nobody else needs, whether that's there already or on its way.
    fn only_for(&self, id: &str) -> Vec<&'static str> {
        let mut record = self.shelf.as_ref().map(|s| s.record().clone());
        let record = record.get_or_insert_default();
        record.components.remove(id);
        let all = self.with_needs(id).into_iter().map(|c| c.id);
        all.filter(|c| {
            let coming = self.fetches.keys().filter(|f| **f != *c && **f != id);
            let mut coming = coming.flat_map(|f| self.with_needs(f));
            *c == id || !(needed(&self.known, record, c) || coming.any(|n| n.id == *c))
        })
        .collect()
    }

    /// Call the download off. An update goes on after the next start.
    pub fn stop(&mut self, id: &str) {
        let ids = self.only_for(id);
        for id in &ids {
            self.fetches.remove(id);
            self.trouble.remove(id);
        }
        if let Some(shelf) = &self.shelf {
            // What has arrived stays until the next start, in case somebody changes their mind.
            let _ = shelf.change(|r| r.components.retain(|id, e| e.done || !ids.contains(&&**id)));
        }
        self.version += 1;
    }

    /// Call off this one download only, not what it needs: for a caller that knows better than the catalog what's still
    /// wanted (the speech models need the engine, which the catalog doesn't say; `model_list.rs`).
    pub fn stop_alone(&mut self, id: &str) {
        self.fetches.remove(id);
        self.trouble.remove(id);
        if let Some(shelf) = &self.shelf {
            let _ = shelf.change(|r| r.components.retain(|c, e| e.done || c != id));
        }
        self.version += 1;
    }

    /// Delete it, and what only it needed. Not while another one needs it.
    pub fn remove(&mut self, id: &'static str, now: Instant) {
        self.look_now(now);
        for id in self.only_for(id) {
            self.fetches.remove(id);
            self.trouble.remove(id);
        }
        if let Some(shelf) = self.shelf.clone() {
            let known = Arc::clone(&self.known);
            let done = shelf.change(|r| {
                // It goes now, or with the last one that needs it.
                if let Some(entry) = r.components.get_mut(id) {
                    entry.asked = false;
                }
                sweep(&known, r, &shelf.roots);
            });
            if let Err(e) = done {
                eprintln!("components: the record can't be written: {e}");
            }
        }
        self.version += 1;
    }

    /// It's there, but it can't be loaded. Every file is looked at, and what's damaged is downloaded again. Once, and then
    /// false: it's something else.
    pub fn check(&mut self, id: &'static str, now: Instant) -> bool {
        if !self.checked.insert(id) || self.state(id) != State::Ready {
            return false;
        }
        for component in self.with_needs(id) {
            let asked = component.id == id;
            self.fetch(component, asked, now);
        }
        self.version += 1;
        true
    }

    fn fetch(&mut self, component: &'static Component, asked: bool, now: Instant) {
        let (Some(shelf), Some(known)) = (self.shelf.clone(), self.known(component.id)) else {
            return;
        };
        let (begun, done) = (known.entry(asked, false), known.entry(asked, true));
        let root = shelf.roots.of(component.kind).to_path_buf();
        let around = move |get: &mut dyn FnMut() -> Result<(), String>, stop: &AtomicBool| {
            let id = component.id;
            let unsaved = |e: std::io::Error| format!("The download can't be saved: {e}");
            shelf
                .change(|r| match r.components.get_mut(id) {
                    // Until the new one is there, the record has the old one with its files. If files of the new one take
                    // their places, it isn't quite the old one any more, whatever comes of this.
                    Some(old) if old.done => {
                        let in_place = !old.files.is_disjoint(&begun.files);
                        if in_place && old.print != begun.print {
                            old.print.clear();
                        }
                    }
                    _ if stop.load(Ordering::Relaxed) => {}
                    old => {
                        let asked = asked || old.is_some_and(|e| e.asked);
                        r.components.insert(id.into(), Entry { asked, ..begun });
                    }
                })
                .map_err(unsaved)?;
            get()?;
            shelf
                .change(|r| {
                    let old = r.components.remove(id);
                    let asked = asked || old.as_ref().is_some_and(|e| e.asked);
                    // It may have been removed while it was in use, and be back now.
                    r.left.retain(|file| !done.files.contains(file));
                    r.components.insert(id.into(), Entry { asked, ..done });
                    if let Some(old) = old {
                        r.drop_files(old.files, &shelf.roots);
                    }
                })
                .map_err(unsaved)
        };
        let fetch = Fetch::start_with(&component.set, root, now, around);
        self.fetches.insert(component.id, fetch);
    }

    /// Whether it's known what's there. Until then everything seems to be missing.
    pub fn has_looked(&self) -> bool {
        self.looked
    }

    /// Compare what's there with what's compiled in, if that hasn't happened yet.
    pub fn look_now(&mut self, now: Instant) {
        if self.looked {
            return;
        }
        // One that's on its way does the same.
        let looked = match self.looking.take().map(|l| l.recv()) {
            Some(Ok(looked)) => looked,
            _ => match &self.shelf {
                Some(shelf) => look(&self.known, shelf, self.lists.as_ref()),
                None => return,
            },
        };
        self.update(looked, now);
    }

    fn update(&mut self, Looked { listed, stale }: Looked, now: Instant) {
        (self.looked, self.looking) = (true, None);
        self.ask_at = Some(now + LIST_AFTER);
        if let Some(listed) = listed {
            self.known = listed;
        }
        self.version += 1;
        for id in stale {
            if let Some(component) = self.known(id).map(|k| k.component) {
                self.fetch(component, false, now);
            }
        }
    }

    /// Returns when to look again.
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        if self.known.is_empty() {
            return None;
        }
        if !self.looked {
            let at = *self.look_at.get_or_insert(now + AFTER_START);
            if now < at {
                return Some(at);
            }
            if self.looking.is_none() {
                let (send, answer) = std::sync::mpsc::channel();
                let (known, shelf) = (Arc::clone(&self.known), self.shelf.clone()?);
                let lists = self.lists.clone();
                let there = std::thread::Builder::new().name("blaze-components".into());
                let there = there.spawn(move || send.send(look(&known, &shelf, lists.as_ref())));
                self.looking = there.is_ok().then_some(answer);
            }
            match self.looking.as_ref().map(|l| l.try_recv()) {
                Some(Ok(looked)) => self.update(looked, now),
                _ => return Some(now + LOOK),
            }
        }
        let ids: Vec<&'static str> = self.fetches.keys().copied().collect();
        for id in ids {
            let Some(result) = self.fetches.get_mut(id).and_then(|f| f.poll(now)) else {
                continue;
            };
            let passes = |why: &str| self.fetches[id].set.will_pass(why);
            let trouble = result.err().map(|why| {
                eprintln!("components: {id}: {why}");
                let last = self.trouble.get(id);
                Trouble {
                    passes: passes(&why),
                    why,
                    at: now,
                    // It's said to somebody who asked, not each time it's tried again.
                    old: last.is_some(),
                    before: last.map_or(0, |t| t.before + 1),
                }
            });
            match trouble {
                Some(trouble) => self.trouble.insert(id, trouble),
                None => self.trouble.remove(id),
            };
            self.fetches.remove(id);
            self.version += 1;
        }
        // What's wanted and couldn't be reached.
        let resting = |(id, t): (&&'static str, &Trouble)| {
            let at = t.again().filter(|_| !self.fetches.contains_key(id))?;
            Some((*id, at))
        };
        let resting: Vec<_> = self.trouble.iter().filter_map(resting).collect();
        for (id, _) in resting.iter().filter(|(_, at)| now >= *at) {
            if let Some(component) = self.known(id).map(|k| k.component) {
                self.fetch(component, false, now);
                self.version += 1;
            }
        }
        let again = resting.iter().map(|(_, at)| *at);
        let again = again.filter(|at| now < *at).min();
        // What's said about a failure goes away again.
        for trouble in self.trouble.values_mut().filter(|t| !t.old) {
            trouble.old = now >= trouble.at + SAID;
            self.version += u64::from(trouble.old);
        }
        let said = self.trouble.values().filter(|t| !t.old);
        let said = said.map(|t| t.at + SAID).min();
        let busy = (!self.fetches.is_empty()).then(|| now + LOOK);
        let list = self.ask_for_a_list(now);
        [busy, said, again, list].into_iter().flatten().min()
    }

    /// Whether Blaze may look for a newer list by itself, as it does for a newer Blaze.
    pub fn may_look_for_updates(&mut self, may: bool) {
        self.no_lists = !may;
        if !may {
            self.asking = None;
        }
    }

    /// Nobody waits for it, and nobody is told: what's there goes on working. Returns when to look again.
    fn ask_for_a_list(&mut self, now: Instant) -> Option<Instant> {
        let lists = self.lists.as_ref().filter(|_| !self.no_lists)?;
        let shelf = self.shelf.as_ref()?;
        if let Some(asking) = &self.asking {
            match asking.answer.try_recv() {
                Err(TryRecvError::Empty) => return Some(now + LOOK),
                Ok(Ok(true)) => eprintln!("components: there's a newer list, for the next start"),
                Ok(Err(why)) => eprintln!("components: no list: {why}"),
                Ok(Ok(false)) | Err(TryRecvError::Disconnected) => {}
            }
            self.asking = None;
        }
        if shelf.record().components.is_empty() {
            return None; // whoever has none isn't asked about
        }
        let at = *self.ask_at.get_or_insert(now + LIST_AFTER);
        if now < at {
            return Some(at);
        }
        self.ask_at = Some(now + LIST_EVERY);
        let (tell, answer) = std::sync::mpsc::channel();
        let stop = Arc::<AtomicBool>::default();
        let (lists, shelf, stopped) = (lists.clone(), Arc::clone(shelf), Arc::clone(&stop));
        let there = std::thread::Builder::new().name("blaze-parts-list".into());
        let begun = there.spawn(move || tell.send(lists.ask(&shelf, &stopped)));
        self.asking = begun.is_ok().then_some(Asking { answer, stop });
        Some(now + LOOK)
    }
}

fn with_needs(known: &[Known], id: &str) -> Vec<&'static Component> {
    let find = |id: &str| known.iter().find(|k| k.component.id == id);
    let mut all: Vec<&'static Component> = find(id).map(|k| k.component).into_iter().collect();
    let mut at = 0;
    while let Some(component) = all.get(at) {
        for need in component.needs {
            match find(need).map(|k| k.component) {
                Some(c) if all.iter().all(|a| a.id != c.id) => all.push(c),
                _ => {}
            }
        }
        at += 1;
    }
    all
}

/// Whether another one that somebody asked for needs it.
fn needed(known: &[Known], record: &Record, id: &str) -> bool {
    let asked = record.components.iter().filter(|(_, e)| e.asked);
    let others = asked.filter(|(other, _)| *other != id);
    let mut needs = others.flat_map(|(other, _)| with_needs(known, other));
    needs.any(|c| c.id == id)
}

/// Remove what's only there for others that are gone. One that this Blaze doesn't know may be a newer one's.
fn sweep(known: &[Known], record: &mut Record, roots: &Roots) {
    for k in known {
        let id = k.component.id;
        let idle = record.components.get(id).is_some_and(|e| !e.asked);
        if idle && !needed(known, record, id) {
            record.remove(id, roots);
        }
    }
}

/// Whether some of its files have begun to arrive.
fn begun(component: &Component, roots: &Roots) -> bool {
    let paths = component.files().into_iter();
    let mut paths = paths.filter_map(|f| roots.path(&f));
    paths.any(|p| part(&p).is_file())
}

/// What there is.
struct Looked {
    /// A signed list says what components consist of, and not what's compiled in.
    listed: Option<Arc<Vec<Known>>>,
    /// What has to be downloaded.
    stale: Vec<&'static str>,
}

fn look(known: &[Known], shelf: &Shelf, lists: Option<&Lists>) -> Looked {
    let list = lists.and_then(|l| l.at_start(&shelf.roots));
    let listed = list.map(|(list, newest)| {
        // Blaze may have ended before that was written.
        let _ = shelf.change(|r| r.saw(newest));
        let compiled: Vec<_> = known.iter().map(|k| k.component).collect();
        let now = list.applied(&compiled).into_iter();
        Arc::new(now.map(Known::new).collect::<Vec<_>>())
    });
    let stale = compare(listed.as_ref().map_or(known, |l| l), shelf);
    Looked { listed, stale }
}

/// Compare what's there with what it should be, and tidy up. Returns what has to be downloaded.
fn compare(known: &[Known], shelf: &Shelf) -> Vec<&'static str> {
    let mut stale = Vec::new();
    let roots = &shelf.roots;
    let there = |file: &String| roots.path(file).is_some_and(|p| p.is_file());
    // Without the record, a download that was begun looks like one that was called off.
    let broken = roots.record_is_broken();
    let looked = shelf.change(|record| {
        // What nobody needs goes now. One that a component has again isn't left over any more.
        let ids = known.iter().map(|k| k.component);
        let ours = ids.filter(|c| record.components.contains_key(c.id));
        let ours: BTreeSet<String> = ours.flat_map(|c| c.files()).collect();
        record
            .left
            .retain(|file| !ours.contains(file) && !roots.delete(file));
        for k in known {
            let id = k.component.id;
            let here = k.component.set.is_here(roots.of(k.component.kind));
            match record.components.get(id) {
                // The record is lost, or somebody put the files there.
                None if here => {
                    let of_others = |o: &&Known| o.component.needs.contains(&id);
                    let asked = !known.iter().any(|o| of_others(&o));
                    record.components.insert(id.into(), k.entry(asked, true));
                }
                // Begun, and the record that said so was lost: it goes on.
                None if broken && begun(k.component, roots) => {
                    record.components.insert(id.into(), k.entry(true, false));
                }
                // Called off, and nobody came back to it.
                None => {
                    for path in k.component.files().iter().filter_map(|f| roots.path(f)) {
                        let _ = std::fs::remove_file(part(&path));
                        let _ = std::fs::remove_file(new(&path));
                    }
                }
                // Somebody has deleted it.
                Some(e) if e.done && !e.files.iter().all(there) => {
                    record.components.remove(id);
                }
                Some(_) => {}
            }
        }
        sweep(known, record, roots);
        // What's wanted now, with what this version needs for it.
        let wanted: Vec<String> = record.components.keys().cloned().collect();
        for component in wanted.iter().flat_map(|id| with_needs(known, id)) {
            let Some(k) = known.iter().find(|k| k.component.id == component.id) else {
                continue;
            };
            let entry = record.components.get(component.id);
            let right = entry.is_some_and(|e| e.done && e.print == k.print)
                && component.set.is_here(roots.of(component.kind));
            if !right && !stale.contains(&component.id) {
                stale.push(component.id);
            }
        }
    });
    if let Err(e) = looked {
        eprintln!("components: the record can't be written: {e}");
    }
    stale
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model_files::tests::{models, server, set, Does};
    use std::fs;

    pub fn component(
        id: &'static str,
        kind: Kind,
        set: &'static ModelSet,
        needs: &'static [&'static str],
    ) -> &'static Component {
        let ModelSet {
            folder,
            address,
            files,
        } = *set;
        let set = ModelSet {
            folder,
            address,
            files,
        };
        Box::leak(Box::new(Component {
            id,
            kind,
            set,
            needs,
        }))
    }

    pub fn roots(dir: &Path) -> Roots {
        Roots {
            models: dir.join("models"),
            components: dir.join("components"),
        }
    }

    /// A folder that's gone afterwards.
    struct Room(PathBuf);

    impl Drop for Room {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Room {
        fn new(name: &str) -> Room {
            Room(models(&format!("components-{name}")))
        }

        /// Blaze has started, with these compiled in, and has looked.
        fn start(&self, known: &[&'static Component]) -> Components {
            self.start_with(known, None)
        }

        fn start_with(&self, known: &[&'static Component], lists: Option<Lists>) -> Components {
            let mut c = Components::new(known.to_vec(), roots(&self.0));
            c.lists = lists;
            let now = Instant::now();
            let first = c.tick(now).expect("it looks later");
            assert_eq!(first, now + AFTER_START);
            assert!(!c.looked);
            let end = Instant::now() + Duration::from_secs(20);
            while !c.looked {
                assert!(Instant::now() < end, "it never looked");
                c.tick(first);
                std::thread::sleep(Duration::from_millis(1));
            }
            c
        }

        fn has(&self, file: &str) -> bool {
            self.0.join(file).is_file()
        }

        fn record(&self) -> Record {
            let file = fs::read(self.0.join("components/installed.json"));
            file.map_or_else(
                |_| Record::default(),
                |b| serde_json::from_slice(&b).unwrap(),
            )
        }
    }

    /// Until nothing is on its way.
    fn wait(c: &mut Components) {
        let end = Instant::now() + Duration::from_secs(20);
        while !c.fetches.is_empty() {
            assert!(Instant::now() < end, "it never ended");
            let again = c.tick(Instant::now()).is_some();
            assert!(again || c.fetches.is_empty(), "nobody would look again");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn asked(log: &Arc<Mutex<Vec<String>>>) -> usize {
        log.lock().unwrap().len()
    }

    /// The same component with other files: what a later Blaze has.
    fn voices(address: &'static str, files: &[&'static str]) -> &'static Component {
        component("voices", Kind::Data, set(address, files), &[])
    }

    #[test]
    fn nothing_comes_without_being_asked_for() {
        let (room, (address, log)) = (Room::new("quiet"), server(Does::Well));
        let known = [voices(address, &["big.bin", "b.json"])];
        let mut c = room.start(&known);
        assert_eq!(c.state("voices"), State::Missing);
        assert_eq!(c.size("voices"), known[0].set.size());
        c.wait_for("voices", Instant::now());
        assert_eq!((c.state("voices"), asked(&log)), (State::Missing, 0));
        assert!(!room.0.exists(), "not even a folder");
        assert_eq!(c.tick(Instant::now()), None, "it sleeps");
        // Now somebody does.
        c.get("voices", Instant::now());
        assert!(matches!(c.state("voices"), State::Fetching(_)));
        wait(&mut c);
        assert_eq!((c.state("voices"), c.size("voices")), (State::Ready, 0));
        assert_eq!(c.dir("voices"), Some(room.0.join("models/voices")));
        // It's there after the next start, too.
        let c = room.start(&known);
        assert_eq!((c.state("voices"), asked(&log)), (State::Ready, 2));
        assert!(Components::default().tick(Instant::now()).is_none());
    }

    /// The owner: "automatically detect an update is needed and download it as soon as an update installs".
    #[test]
    fn another_blaze_gets_what_fits_it_by_itself() {
        let (room, (address, log)) = (Room::new("update"), server(Does::Well));
        let mut c = room.start(&[voices(address, &["big.bin", "old"])]);
        c.get("voices", Instant::now());
        wait(&mut c);
        // The next version has one file in common with it.
        let new = [voices(address, &["big.bin", "new"])];
        let mut c = room.start(&new);
        assert!(
            matches!(c.state("voices"), State::Fetching(_)),
            "nobody was asked"
        );
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Ready);
        assert_eq!(asked(&log), 3, "what's the same stays");
        assert!(room.has("models/voices/new") && !room.has("models/voices/old"));
        assert!(room.record().components["voices"].asked);
        // And back to the old one.
        let mut c = room.start(&[voices(address, &["big.bin", "old"])]);
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Ready);
        assert!(!room.has("models/voices/new") && room.has("models/voices/old"));
    }

    /// The same name and size, and other content.
    #[test]
    fn a_new_file_in_an_old_ones_place_is_noticed() {
        let (room, (address, _)) = (Room::new("same"), server(Does::Well));
        let new = voices(address, &["b.json"]);
        let mut old = new.set.files[0].sha256.to_string();
        old.replace_range(..1, if old.starts_with('0') { "1" } else { "0" });
        fs::create_dir_all(room.0.join("models/voices")).unwrap();
        fs::write(room.0.join("models/voices/b.json"), [7; 10]).unwrap();
        let entry = Entry {
            print: "another".into(),
            asked: true,
            done: true,
            files: new.files(),
        };
        let record = Record {
            components: [("voices".to_string(), entry)].into(),
            ..Record::default()
        };
        fs::create_dir_all(room.0.join("components")).unwrap();
        let json = serde_json::to_vec(&record).unwrap();
        fs::write(room.0.join("components/installed.json"), json).unwrap();
        let mut c = room.start(&[new]);
        assert_ne!(c.state("voices"), State::Ready);
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Ready);
        assert_eq!(new.set.check(&room.0.join("models")), Ok(()));
    }

    #[test]
    fn offline_it_waits_and_tries_again_when_its_wanted() {
        let (room, (address, _)) = (Room::new("offline"), server(Does::Well));
        let mut c = room.start(&[voices(address, &["old"])]);
        c.get("voices", Instant::now());
        wait(&mut c);
        // The update finds nobody there.
        let gone = voices(server(Does::Status(503)).0, &["new"]);
        let mut c = room.start(&[gone]);
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Waiting, "never the old one");
        assert!(room.has("models/voices/old"), "until the new one is there");
        let now = Instant::now();
        assert!(c.trouble("voices", now).unwrap().contains("is busy"));
        assert!(c.tick(now).is_some_and(|at| at > now), "that goes away");
        assert_eq!(c.trouble("voices", now + SAID), None);
        assert!(c.tick(now + SAID).is_some_and(|at| at > now + AGAIN / 2));
        // The feature is used, now and in a while.
        c.wait_for("voices", now + AGAIN / 2);
        assert_eq!(c.state("voices"), State::Waiting);
        c.wait_for("voices", now + AGAIN);
        assert!(matches!(c.state("voices"), State::Fetching(_)));
        wait(&mut c);
        // The next start does it, once there is internet.
        let mut c = room.start(&[voices(address, &["new"])]);
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Ready);
        assert!(!room.has("models/voices/old"));
    }

    /// Nobody has to come back for it. But a server that's down isn't asked all the time, and nothing is
    /// downloaded over and over.
    #[test]
    fn what_couldnt_be_reached_is_tried_again_by_itself() {
        let room = Room::new("again");
        let (address, log) = server(Does::Status(503));
        let mut c = room.start(&[voices(address, &["b.json"])]);
        c.get("voices", Instant::now());
        wait(&mut c);
        let mut now = Instant::now();
        assert!(c.trouble("voices", now).is_some());
        for pause in [1, 2, 4, 8, 16, 32, 64, 64] {
            let tries = asked(&log);
            c.tick(now + SAID);
            let at = c.tick(now + SAID).expect("it would never try again");
            assert!(at > now + AGAIN * pause - SAID, "too soon: {pause}");
            assert!(at < now + AGAIN * pause + SAID, "too late: {pause}");
            assert_eq!(c.state("voices"), State::Waiting);
            c.tick(at);
            assert!(matches!(c.state("voices"), State::Fetching(_)));
            // Its thread needs real time, and the clock stays there.
            let end = Instant::now() + Duration::from_secs(20);
            while !c.fetches.is_empty() {
                assert!(Instant::now() < end, "it never ended");
                c.tick(at);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(asked(&log), tries + 1);
            assert_eq!(c.trouble("voices", at), None, "it was said once");
            now = at;
        }
        // Called off, it's over.
        c.stop("voices");
        assert_eq!(c.tick(now + AGAIN * 1000), None);
        // A damaged one is downloaded once.
        let (address, log) = server(Does::Lies);
        let mut c = room.start(&[voices(address, &["b.json"])]);
        c.get("voices", Instant::now());
        wait(&mut c);
        assert_eq!(c.tick(Instant::now() + AGAIN * 1000), None);
        assert_eq!(asked(&log), 1);
    }

    #[test]
    fn whoever_quits_or_calls_it_off_finds_it_as_they_left_it() {
        let (room, (address, _)) = (Room::new("quit"), server(Does::BreaksOff));
        let known = [voices(address, &["big.bin"])];
        // Quit in the middle: it goes on after the next start.
        let mut c = room.start(&known);
        c.get("voices", Instant::now());
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Waiting);
        assert!(room.has("models/voices/big.bin.part"));
        drop(c);
        let mut c = room.start(&known);
        wait(&mut c);
        assert_eq!(c.state("voices"), State::Ready);
        c.remove("voices", Instant::now());
        // Called off: nothing comes, and nothing is left.
        let known = [voices(server(Does::BreaksOff).0, &["big.bin"])];
        let mut c = room.start(&known);
        c.get("voices", Instant::now());
        let end = Instant::now() + Duration::from_secs(20);
        while !room.has("models/voices/big.bin.part") {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(1));
        }
        c.stop("voices");
        assert_eq!(c.state("voices"), State::Missing);
        drop(c);
        std::thread::sleep(Duration::from_millis(100)); // its thread has heard of it
        let mut c = room.start(&known);
        assert_eq!(c.state("voices"), State::Missing);
        assert!(!room.has("models/voices/big.bin.part"));
        // At the very moment it begins.
        for _ in 0..30 {
            c.get("voices", Instant::now());
            c.stop("voices");
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(room.record().components.is_empty(), "it would come back");
    }

    #[test]
    fn deleting_it_by_hand_is_deleting_it() {
        let (room, (address, log)) = (Room::new("by-hand"), server(Does::Well));
        let mut c = room.start(&[voices(address, &["b.json", "c.json"])]);
        c.get("voices", Instant::now());
        wait(&mut c);
        fs::remove_dir_all(room.0.join("models/voices")).unwrap();
        // Even when an update comes at the same time.
        let c = room.start(&[voices(address, &["b.json", "d.json"])]);
        assert_eq!((c.state("voices"), asked(&log)), (State::Missing, 2));
        assert!(room.record().components.is_empty());
    }

    #[test]
    fn what_it_needs_comes_and_goes_with_it() {
        let (room, (address, log)) = (Room::new("needs"), server(Does::Well));
        let part = |folder, files| {
            let ModelSet { address, files, .. } = *set(address, files);
            let own = ModelSet {
                folder,
                address,
                files,
            };
            &*Box::leak(Box::new(own))
        };
        let engine = component("engine", Kind::Code(1), part("engine-1", &["a.dll"]), &[]);
        let card = component(
            "card",
            Kind::Code(1),
            part("card-1", &["b.dll"]),
            &["engine"],
        );
        let small = component("small", Kind::Data, part("", &["small.bin"]), &["engine"]);
        let large = component("large", Kind::Data, part("", &["big.bin"]), &["card"]);
        let known = [large, small, card, engine];
        let mut c = room.start(&known);
        assert_eq!(
            c.size("large"),
            [large, card, engine]
                .iter()
                .map(|c| c.set.size())
                .sum::<u64>()
        );
        c.get("small", Instant::now());
        c.get("large", Instant::now());
        wait(&mut c);
        assert_eq!(asked(&log), 4, "the engine once");
        assert_eq!(c.state("large"), State::Ready);
        assert_eq!(c.dir("small"), Some(room.0.join("models")));
        assert!(room.has("components/engine-1/a.dll"));
        // The engine is needed as long as one of them is there.
        c.remove("engine", Instant::now());
        assert_eq!(c.state("engine"), State::Ready);
        fs::write(room.0.join("models/mine.bin"), "x").unwrap();
        c.remove("large", Instant::now());
        assert_eq!(c.state("large"), State::Missing);
        assert!(!room.has("models/big.bin") && !room.0.join("components/card-1").exists());
        assert_eq!(
            (c.state("small"), c.state("engine")),
            (State::Ready, State::Ready)
        );
        c.remove("small", Instant::now());
        assert!(!room.0.join("components/engine-1").exists());
        assert!(room.has("models/mine.bin"), "somebody else's");
        // A later version needs one more.
        c.get("small", Instant::now());
        wait(&mut c);
        let more = component(
            "small",
            Kind::Data,
            part("", &["small.bin"]),
            &["engine", "card"],
        );
        let mut c = room.start(&[more, card, engine]);
        wait(&mut c);
        assert_eq!(
            (c.state("small"), c.state("card")),
            (State::Ready, State::Ready)
        );
        assert!(!room.record().components["card"].asked);
        // And the one after that doesn't.
        let c = room.start(&[small, card, engine]);
        assert_eq!(
            (c.state("small"), c.state("card")),
            (State::Ready, State::Missing)
        );
        assert!(!room.has("components/card-1/b.dll"));
    }

    /// Somebody gets two models that need the same engine, and calls one of them off.
    #[test]
    fn what_another_one_needs_goes_on() {
        let (room, (slow, _)) = (Room::new("shared"), server(Does::Sleeps));
        let (address, _) = server(Does::Well);
        let part = |address, folder, file| {
            let files = set(address, &[file]).files;
            let set = ModelSet {
                folder,
                address,
                files,
            };
            &*Box::leak(Box::new(set))
        };
        let engine = component(
            "engine",
            Kind::Code(1),
            part(slow, "engine-1", "a.dll"),
            &[],
        );
        let one = component("one", Kind::Data, part(slow, "", "one.bin"), &["engine"]);
        let two = component("two", Kind::Data, part(address, "", "two.bin"), &["engine"]);
        for remove in [false, true] {
            let mut c = room.start(&[one, two, engine]);
            c.get("one", Instant::now());
            c.get("two", Instant::now());
            match remove {
                true => c.remove("one", Instant::now()),
                false => c.stop("one"),
            }
            assert_eq!(c.state("one"), State::Missing);
            assert!(c.fetches.contains_key("engine"), "two needs it");
            // Also when two itself has come.
            let end = Instant::now() + Duration::from_secs(4);
            while c.fetches.contains_key("two") {
                assert!(Instant::now() < end);
                c.tick(Instant::now());
                std::thread::sleep(Duration::from_millis(1));
            }
            c.get("one", Instant::now());
            c.stop("one");
            assert!(c.fetches.contains_key("engine"), "two needs it still");
            // And with the last one it goes.
            c.stop("two");
            assert!(!c.fetches.contains_key("engine"));
            c.remove("two", Instant::now());
            assert!(room.record().components.is_empty());
        }
    }

    #[test]
    fn a_damaged_one_is_mended_once() {
        let (room, (address, log)) = (Room::new("damaged"), server(Does::Well));
        let known = [voices(address, &["big.bin", "b.json"])];
        let mut c = room.start(&known);
        c.get("voices", Instant::now());
        wait(&mut c);
        let file = room.0.join("models/voices/b.json");
        fs::write(&file, [0; 10]).unwrap();
        let wrong = known[0].set.check(&room.0.join("models"));
        assert_eq!(wrong, Err("b.json is damaged or missing".into()));
        assert!(c.check("voices", Instant::now()));
        assert_ne!(c.state("voices"), State::Ready, "nobody loads it meanwhile");
        wait(&mut c);
        assert_eq!((c.state("voices"), asked(&log)), (State::Ready, 3));
        assert_eq!(known[0].set.check(&room.0.join("models")), Ok(()));
        assert!(
            !c.check("voices", Instant::now()),
            "then it's something else"
        );
    }

    #[test]
    fn a_lost_record_is_made_anew() {
        let (room, (address, log)) = (Room::new("lost"), server(Does::Well));
        let known = [voices(address, &["b.json"])];
        let mut c = room.start(&known);
        c.get("voices", Instant::now());
        wait(&mut c);
        for broken in [None, Some("{ not json")] {
            let file = room.0.join("components/installed.json");
            match broken {
                None => fs::remove_file(&file).unwrap(),
                Some(text) => fs::write(&file, text).unwrap(),
            }
            let c = room.start(&known);
            assert_eq!((c.state("voices"), asked(&log)), (State::Ready, 1));
            assert!(room.record().components["voices"].asked);
        }
    }

    /// A record that can't be read: what's there is found again, the engine with the model that needs it, and a download
    /// that was begun goes on (0.11.1 review).
    #[test]
    fn a_broken_record_keeps_the_engine_and_what_was_begun() {
        let (room, (address, _)) = (Room::new("broken"), server(Does::Well));
        let part = |folder, files| {
            let ModelSet { address, files, .. } = *set(address, files);
            &*Box::leak(Box::new(ModelSet {
                folder,
                address,
                files,
            }))
        };
        let engine = component("engine", Kind::Code(1), part("engine-1", &["a.dll"]), &[]);
        let small = component("small", Kind::Data, part("", &["small.bin"]), &["engine"]);
        let gone = server(Does::Status(503)).0;
        let begun = ModelSet {
            address: gone,
            ..*part("", &["b.json"])
        };
        let begun = component("begun", Kind::Data, Box::leak(Box::new(begun)), &[]);
        let known = [small, engine, begun];
        let mut c = room.start(&known);
        c.get("small", Instant::now());
        c.get("begun", Instant::now());
        wait(&mut c);
        assert_eq!(c.state("small"), State::Ready);
        assert_eq!(c.state("begun"), State::Waiting);
        fs::write(room.0.join("components/installed.json"), "{ not json").unwrap();
        let mut c = room.start(&known);
        wait(&mut c);
        assert_eq!(
            (c.state("small"), c.state("engine")),
            (State::Ready, State::Ready)
        );
        assert!(room.has("components/engine-1/a.dll"));
        assert_ne!(c.state("begun"), State::Missing, "it was asked for");
    }

    /// The record is only a file that anyone could change.
    #[test]
    fn the_record_cant_have_other_files_deleted() {
        let room = Room::new("paths");
        let roots = roots(&room.0);
        for bad in [
            "models/../../x",
            "models//etc/x",
            "models/",
            "models",
            "/etc/x",
            "elsewhere/x",
            "components/./x",
        ] {
            let path = roots.path(bad);
            let inside = |p: &PathBuf| {
                let below = p.starts_with(&roots.models) || p.starts_with(&roots.components);
                below && !p.to_string_lossy().contains("..")
            };
            assert!(path.as_ref().is_none_or(inside), "{bad}: {path:?}");
        }
        assert_eq!(
            roots.path("models/a/b"),
            Some(roots.models.join("a").join("b"))
        );
    }

    // The signed list (components-plan.md §4a).

    use crate::parts_list::tests::{file as signed, key, part as listed};
    use std::io::{BufRead, BufReader, Write};

    /// A server with a list that can be changed, and how often somebody asked.
    #[derive(Clone)]
    struct Lister {
        address: String,
        file: Arc<Mutex<Vec<u8>>>,
        asked: Arc<Mutex<u32>>,
    }

    impl Lister {
        fn new() -> Lister {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let lister = Lister {
                address: format!("http://{}/parts.txt", listener.local_addr().unwrap()),
                file: Arc::default(),
                asked: Arc::default(),
            };
            let it = lister.clone();
            std::thread::spawn(move || {
                for mut stream in listener.incoming().map_while(Result::ok) {
                    let lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let _ = lines
                        .map_while(Result::ok)
                        .take_while(|l| !l.is_empty())
                        .count();
                    *it.asked.lock().unwrap() += 1;
                    let file = it.file.lock().unwrap().clone();
                    let long = file.len();
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {long}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(&[head.as_bytes(), &file].concat());
                }
            });
            lister
        }

        fn has(&self, number: u64, parts: Vec<parts_list::Part>) {
            *self.file.lock().unwrap() = signed(&List { number, parts });
        }

        /// As it's compiled in, with that number.
        fn lists(&self, built_in: u64) -> Option<Lists> {
            static DAY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            Some(Lists {
                address: self.address.clone(),
                key: key(),
                built_in,
                today: || DAY.fetch_add(1, Ordering::Relaxed), // a day goes by each time
                at_start: Arc::default(),
            })
        }

        fn asked(&self) -> u32 {
            *self.asked.lock().unwrap()
        }

        /// It's time to ask again, until there's an answer. Returns how long until the next time.
        fn answers(&self, c: &mut Components) -> Option<Duration> {
            let later = Instant::now() + LIST_AFTER * 2;
            let before = self.asked();
            c.ask_at = c.ask_at.map(|at| at.min(later));
            c.tick(later);
            until_answered(c, later);
            assert_eq!(self.asked(), before + 1);
            c.tick(later).map(|at| at - later)
        }
    }

    fn until_answered(c: &mut Components, later: Instant) {
        let end = Instant::now() + Duration::from_secs(20);
        while c.asking.is_some() {
            assert!(Instant::now() < end, "it never answered");
            std::thread::sleep(Duration::from_millis(1));
            c.tick(later);
        }
    }

    /// A model's file as the test server has it, for a list.
    fn as_listed(set: &ModelSet, id: &str) -> parts_list::Part {
        let mut part = listed(id, set.folder, set.address, &[]);
        let file = |f: &crate::model_files::ModelFile| parts_list::PartFile {
            path: f.path.into(),
            size: f.size,
            sha256: f.sha256.into(),
            packed: None,
        };
        part.files = set.files.iter().map(file).collect();
        part
    }

    /// Where a model was is nobody any more. The list says where it is now, and an installed Blaze finds it.
    #[test]
    fn a_list_helps_an_installed_blaze() {
        let (room, lister) = (Room::new("moved"), Lister::new());
        let (gone, (here, log)) = (server(Does::Status(404)).0, server(Does::Well));
        let known = [
            component("moved-1", Kind::Data, set(gone, &["a.bin"]), &[]),
            component("moved-2", Kind::Data, set(here, &["b.bin"]), &[]),
        ];
        lister.has(2, vec![as_listed(set(here, &["a.bin"]), "moved-1")]);
        let mut c = room.start_with(&known, lister.lists(1));
        c.get("moved-1", Instant::now());
        wait(&mut c);
        assert_eq!(c.state("moved-1"), State::Waiting);
        // Something else is there, so the list is asked for.
        c.get("moved-2", Instant::now());
        wait(&mut c);
        lister.answers(&mut c);
        c.get("moved-1", Instant::now());
        wait(&mut c);
        assert_ne!(c.state("moved-1"), State::Ready, "from the next start on");
        let mut c = room.start_with(&known, lister.lists(1));
        c.get("moved-1", Instant::now());
        wait(&mut c);
        assert_eq!(c.state("moved-1"), State::Ready);
        assert_eq!((asked(&log), lister.asked()), (2, 1));
    }

    /// The speech engine is repaired between two releases. Not on Linux, where code only comes with a new Blaze.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_repaired_engine_comes_by_itself_and_goes_again() {
        let (room, lister, (address, _)) = (Room::new("list"), Lister::new(), server(Does::Well));
        let folder = |folder: &'static str, file: &'static str| {
            let ModelSet { address, files, .. } = *set(address, &[file]);
            ModelSet {
                folder,
                address,
                files,
            }
        };
        let old: &'static ModelSet = Box::leak(Box::new(folder("engine-1", "a.dll")));
        let known = [component("listed-engine", Kind::Code(3), old, &[])];
        let repaired = |interface| {
            let mut part = as_listed(set(address, &["engine-2/b.dll"]), "listed-engine");
            part.files[0].path = "b.dll".into();
            part.folder = "engine-2".into();
            part.address += "/engine-2";
            part.platform = parts_list::platform();
            part.interface = Some(interface);
            part
        };
        let start = |built_in| {
            let mut c = room.start_with(&known, lister.lists(built_in));
            wait(&mut c);
            c
        };
        let dir = |name: &str| Some(room.0.join("components").join(name));
        let mut c = start(1);
        c.get("listed-engine", Instant::now());
        wait(&mut c);
        // For another Blaze.
        lister.has(4, vec![repaired(2)]);
        lister.answers(&mut c);
        assert_eq!(start(1).dir("listed-engine"), dir("engine-1"));
        // For this one. It may be in use, so it stays until the next start.
        lister.has(5, vec![repaired(3)]);
        lister.answers(&mut c);
        assert_eq!(c.dir("listed-engine"), dir("engine-1"));
        assert_eq!(c.state("listed-engine"), State::Ready);
        let mut c = start(1);
        assert_eq!(c.state("listed-engine"), State::Ready);
        assert_eq!(c.dir("listed-engine"), dir("engine-2"));
        assert!(room.has("components/engine-2/b.dll") && !room.has("components/engine-1/a.dll"));
        // Somebody hands out the list from before, with our signature.
        lister.has(4, vec![]);
        lister.answers(&mut c);
        assert_eq!(room.record().list.unwrap().number, 5);
        assert_eq!(start(1).dir("listed-engine"), dir("engine-2"));
        // A Blaze that's newer than the list.
        assert_eq!(start(5).dir("listed-engine"), dir("engine-1"));
        // The repair was worse. A newer list takes it back.
        let mut c = start(1);
        assert_eq!(c.dir("listed-engine"), dir("engine-2"));
        lister.has(6, vec![]);
        lister.answers(&mut c);
        let c = start(1);
        assert_eq!(c.dir("listed-engine"), dir("engine-1"));
        assert_eq!(c.state("listed-engine"), State::Ready);
        assert!(!room.has("components/engine-2/b.dll"));
    }

    #[test]
    fn a_list_that_isnt_right_changes_nothing() {
        let (room, lister, (here, _)) = (Room::new("wrong"), Lister::new(), server(Does::Well));
        let known = [component("kept", Kind::Data, set(here, &["a.bin"]), &[])];
        let away = as_listed(set(server(Does::Well).0, &["a.bin"]), "kept");
        let mut c = room.start_with(&known, lister.lists(1));
        c.get("kept", Instant::now());
        wait(&mut c);
        // Nothing there yet, and then somebody else's.
        lister.answers(&mut c);
        lister.has(7, vec![away]);
        lister.file.lock().unwrap()[3] ^= 1;
        lister.answers(&mut c);
        assert!(!room.has("components/parts.txt"));
        lister.file.lock().unwrap()[3] ^= 1;
        lister.answers(&mut c);
        assert!(room.has("components/parts.txt"));
        // It's changed on the disk afterwards.
        let kept = room.0.join("components/parts.txt");
        let mut bytes = fs::read(&kept).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&kept, &bytes).unwrap();
        let mut c = room.start_with(&known, lister.lists(1));
        let place = |c: &Components| c.known("kept").unwrap().component.set.address;
        assert_eq!(place(&c), here);
        assert_eq!(c.state("kept"), State::Ready);
        // The same one comes again, since what's there doesn't count.
        lister.answers(&mut c);
        assert_ne!(place(&room.start_with(&known, lister.lists(1))), here);
    }

    #[test]
    fn a_list_is_asked_for_once_a_day_and_only_for_somebody_with_a_component() {
        let (room, lister, (here, _)) = (Room::new("daily"), Lister::new(), server(Does::Well));
        let known = [component("daily", Kind::Data, set(here, &["a.bin"]), &[])];
        let mut c = room.start_with(&known, lister.lists(1));
        let later = Instant::now() + LIST_AFTER * 2;
        assert_eq!(c.tick(later), None, "it sleeps");
        c.get("daily", Instant::now());
        wait(&mut c);
        // Whoever doesn't want updates isn't asked about either.
        c.may_look_for_updates(false);
        assert_eq!(c.tick(later), None);
        c.may_look_for_updates(true);
        lister.has(1, vec![]);
        assert_eq!(lister.answers(&mut c), Some(LIST_EVERY));
        assert!(!room.has("components/parts.txt"), "it says nothing new");
        // Blaze is opened many times on one day.
        for _ in 0..3 {
            let mut lists = lister.lists(1).unwrap();
            lists.today = || 7_000_000;
            let mut c = room.start_with(&known, Some(lists));
            c.tick(later);
            until_answered(&mut c, later);
        }
        assert_eq!(lister.asked(), 2);
        // Another Blaze has removed the last component meanwhile.
        room.start(&known).remove("daily", Instant::now());
        c.ask_at = Some(later);
        c.tick(later);
        until_answered(&mut c, later);
        assert_eq!(lister.asked(), 2);
        c.look_now(later);
        // Without a key nobody asks.
        let mut c = room.start(&known);
        c.get("daily", Instant::now());
        wait(&mut c);
        assert_eq!((c.tick(later), lister.asked()), (None, 2));
        assert_eq!(Lists::ours().is_some(), parts_list::KEY.is_some());
    }

    /// Somebody hands out lists that were right once, and tries every moment for it.
    #[test]
    fn an_older_list_never_comes_back() {
        let (room, lister, (here, _)) = (Room::new("older"), Lister::new(), server(Does::Well));
        let known = [component("older", Kind::Data, set(here, &["a.bin"]), &[])];
        let mut c = room.start_with(&known, lister.lists(1));
        c.get("older", Instant::now());
        wait(&mut c);
        lister.has(5, vec![]);
        lister.answers(&mut c);
        let kept = || {
            let lists = lister.lists(1).unwrap();
            lists.kept(&roots(&room.0)).map(|(l, _)| l.number)
        };
        // Two at once. The second one only knows of the fifth.
        let mut other = room.start_with(&known, lister.lists(1));
        lister.has(9, vec![]);
        lister.answers(&mut c);
        lister.has(6, vec![]);
        lister.answers(&mut other);
        assert_eq!(kept(), Some(9));
        // Blaze ended after it wrote the list, and before it wrote that down.
        let record = room.0.join("components/installed.json");
        let mut before = room.record();
        before.list.as_mut().unwrap().number = 5;
        fs::write(&record, serde_json::to_vec(&before).unwrap()).unwrap();
        lister.answers(&mut other);
        assert_eq!(kept(), Some(9));
        fs::write(&record, serde_json::to_vec(&before).unwrap()).unwrap();
        let mut c = room.start_with(&known, lister.lists(1));
        assert_eq!(room.record().list.unwrap().number, 9);
        // The file is gone, and only the record knows.
        fs::remove_file(room.0.join("components/parts.txt")).unwrap();
        lister.answers(&mut c);
        assert!(!room.has("components/parts.txt"));
        // Another list with the same number, which we should never have signed.
        lister.has(9, vec![listed("no", "a", "b", &["c"])]);
        lister.answers(&mut c);
        assert_eq!(kept(), None);
        lister.has(9, vec![]);
        lister.answers(&mut c);
        assert_eq!(kept(), Some(9));
    }

    /// Between looking and writing, another Blaze might put a newer one there.
    #[test]
    fn nobody_writes_a_list_while_another_blaze_is_at_it() {
        let (room, lister, (here, _)) = (Room::new("at-it"), Lister::new(), server(Does::Well));
        let known = [component("at-it", Kind::Data, set(here, &["a.bin"]), &[])];
        let mut c = room.start_with(&known, lister.lists(1));
        c.get("at-it", Instant::now());
        wait(&mut c);
        lister.has(5, vec![]);
        let other = File::create(room.0.join("components/lock")).unwrap();
        other.lock().unwrap();
        lister.answers(&mut c);
        assert!(!room.has("components/parts.txt"));
        drop(other);
        lister.answers(&mut c);
        assert!(room.has("components/parts.txt"));
    }

    /// The transcription may want the engine before anybody has looked, and a list may come while Blaze runs.
    #[test]
    fn everybody_gets_the_same_list_until_blaze_ends() {
        let (room, lister, (here, _)) = (Room::new("same-one"), Lister::new(), server(Does::Well));
        let known = [component("one", Kind::Data, set(here, &["a.bin"]), &[])];
        let lists = lister.lists(1).unwrap();
        let mut c = room.start_with(&known, Some(lists.clone()));
        c.get("one", Instant::now());
        wait(&mut c);
        lister.has(3, vec![]);
        lister.answers(&mut c);
        let place = roots(&room.0);
        assert_eq!(lists.at_start(&place), None, "as it was at the start");
        let next = lister.lists(1).unwrap();
        assert_eq!(next.at_start(&place).unwrap().1.number, 3);
        assert_eq!(current(&known)[0].set.address, here);
    }

    /// An update stopped halfway, and then it's taken back. The sizes are right, so only the record can know.
    #[test]
    fn half_an_update_is_never_taken_for_the_old_one() {
        let (room, (address, _)) = (Room::new("half"), server(Does::Well));
        let old = set(address, &["a.bin", "b.bin"]);
        let known = [component("half", Kind::Data, old, &[])];
        let mut c = room.start(&known);
        c.get("half", Instant::now());
        wait(&mut c);
        let next = set(address, &["x/a.bin", "x/b.bin"]);
        let file = |i: usize, sha256| crate::model_files::ModelFile {
            path: old.files[i].path,
            size: old.files[i].size,
            sha256,
            packed: None,
        };
        let files = vec![file(0, next.files[0].sha256), file(1, old.files[1].sha256)];
        let broken = Box::leak(Box::new(ModelSet {
            folder: old.folder,
            address: format!("{address}/x").leak(),
            files: files.leak(),
        }));
        // The second one was there already, so this one has to come and be wrong.
        fs::write(room.0.join("models/voices/b.bin"), [7; 10]).unwrap();
        let mut c = room.start(&[component("half", Kind::Data, broken, &[])]);
        wait(&mut c);
        assert_eq!(c.state("half"), State::Waiting);
        assert!(old.check(&room.0.join("models")).is_err());
        let mut c = room.start(&known);
        assert_ne!(c.state("half"), State::Ready);
        wait(&mut c);
        assert_eq!(c.state("half"), State::Ready);
        assert_eq!(old.check(&room.0.join("models")), Ok(()));
    }

    #[test]
    fn whats_wanted_again_isnt_left_over_any_more() {
        let (room, (address, _)) = (Room::new("wanted"), server(Does::Well));
        let known = [voices(address, &["b.json"])];
        let mut c = room.start(&known);
        c.get("voices", Instant::now());
        wait(&mut c);
        // It couldn't be deleted when another version came, since it was in use. Then that was taken back.
        let shelf = c.shelf.clone().unwrap();
        let left = |r: &mut Record| r.left.extend(known[0].files());
        shelf.change(left).unwrap();
        let mut c = room.start(&known);
        assert_eq!(c.state("voices"), State::Ready);
        assert!(room.has("models/voices/b.json") && room.record().left.is_empty());
        // Removed while it was in use, and fetched again before Blaze ended.
        c.remove("voices", Instant::now());
        c.shelf.as_ref().unwrap().change(left).unwrap();
        c.get("voices", Instant::now());
        wait(&mut c);
        assert!(room.record().left.is_empty());
    }

    #[test]
    fn a_damaged_one_isnt_downloaded_over_and_over() {
        let (room, (address, log)) = (Room::new("over"), server(Does::Lies));
        let mut c = room.start(&[voices(address, &["b.json"])]);
        c.get("voices", Instant::now());
        wait(&mut c);
        let once = asked(&log);
        for i in 1..5 {
            c.wait_for("voices", Instant::now() + AGAIN * i);
            wait(&mut c);
        }
        assert_eq!(asked(&log), once);
        c.get("voices", Instant::now());
        wait(&mut c);
        assert!(asked(&log) > once, "somebody wants to try again");
    }
}
