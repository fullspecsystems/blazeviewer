//! **Large parts that are downloaded when somebody wants them** (task #308): models, and code that few people need.
//! They keep themselves up to date. There's no list on a server: what a component consists of is compiled into the
//! app, with sizes and checksums, so each Blaze knows by itself what fits it.
//!
//! What somebody asked for is in a small record beside the components (`installed.json`). Once after every start it's
//! compared with what's compiled in. What another version of Blaze left there is replaced right away, without asking
//! again, and what was begun goes on. **Nothing else is downloaded unasked:** somebody who deletes the files by hand
//! has them deleted.
//!
//! A component is ready when all its files are right, and those of what it needs. Until then a feature must not touch
//! them. Code is checked again before each load ([`ModelSet::check`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Component as Step, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::model_files::{new, part, Fetch, ModelSet};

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

/// Where a component goes, and how it's treated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Models. In [`models_dir`](crate::models_dir).
    Data,
    /// A library that's loaded, in [`components_dir`](crate::components_dir). Its folder has its version in the name, since
    /// one that's in use can't be replaced everywhere.
    Code,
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

impl Component {
    fn root(&self) -> &'static str {
        match self.kind {
            Kind::Data => "models",
            Kind::Code => "components",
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

impl Roots {
    /// This user's.
    pub fn own() -> Option<Roots> {
        Some(Roots {
            models: crate::models_dir()?,
            components: crate::components_dir()?,
        })
    }

    fn of(&self, kind: Kind) -> &Path {
        match kind {
            Kind::Data => &self.models,
            Kind::Code => &self.components,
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
}

impl Record {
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
    fn file(&self) -> PathBuf {
        self.roots.components.join("installed.json")
    }

    fn record(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Another Blaze may have changed it meanwhile, so it's read again first.
    fn change(&self, change: impl FnOnce(&mut Record)) -> std::io::Result<()> {
        let _disk = self.disk.lock().unwrap_or_else(|e| e.into_inner());
        let file = self.file();
        // One that can't be read is made anew: what's there is found again.
        let old = std::fs::read(&file).ok();
        let old = old.and_then(|b| serde_json::from_slice::<Record>(&b).ok());
        let mut record = old.clone().unwrap_or_default();
        change(&mut record);
        let changed = old.as_ref() != Some(&record);
        let empty = record == Record::default();
        *self.record() = record.clone();
        if !changed || (old.is_none() && empty) {
            return Ok(());
        }
        std::fs::create_dir_all(&self.roots.components)?;
        let new = file.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(&record)?)?;
        std::fs::rename(&new, &file)
    }
}

/// A component that this Blaze knows.
struct Known {
    component: &'static Component,
    print: String,
}

impl Known {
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
    looking: Option<Receiver<Vec<&'static str>>>,
    looked: bool,
    fetches: BTreeMap<&'static str, Fetch>,
    trouble: HashMap<&'static str, Trouble>,
    /// These couldn't be loaded, and every file was looked at again.
    checked: HashSet<&'static str>,
    version: u64,
}

impl Components {
    pub fn new(known: Vec<&'static Component>, roots: Roots) -> Components {
        let with_print = |component: &'static Component| Known {
            component,
            print: component.set.print(),
        };
        let shelf = Shelf {
            roots,
            disk: Mutex::default(),
            record: Mutex::default(),
        };
        Components {
            known: Arc::new(known.into_iter().map(with_print).collect()),
            shelf: Some(Arc::new(shelf)),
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
            trouble.is_some_and(|t| now < t.at + AGAIN)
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
                .change(|r| match r.components.get(id) {
                    // Until the new one is there, the record has the old one with its files.
                    Some(old) if old.done => {}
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
        let stale = match self.looking.take().map(|l| l.recv()) {
            Some(Ok(stale)) => stale,
            _ => match &self.shelf {
                Some(shelf) => look(&self.known, shelf),
                None => return,
            },
        };
        self.update(stale, now);
    }

    fn update(&mut self, stale: Vec<&'static str>, now: Instant) {
        (self.looked, self.looking) = (true, None);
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
                let there = std::thread::Builder::new().name("blaze-components".into());
                let there = there.spawn(move || send.send(look(&known, &shelf)));
                self.looking = there.is_ok().then_some(answer);
            }
            match self.looking.as_ref().map(|l| l.try_recv()) {
                Some(Ok(stale)) => self.update(stale, now),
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
        [busy, said, again].into_iter().flatten().min()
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

/// Compare what's there with what's compiled in, and tidy up. Returns what has to be downloaded.
fn look(known: &[Known], shelf: &Shelf) -> Vec<&'static str> {
    let mut stale = Vec::new();
    let roots = &shelf.roots;
    let there = |file: &String| roots.path(file).is_some_and(|p| p.is_file());
    let looked = shelf.change(|record| {
        record.left.retain(|file| !roots.delete(file));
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
            let mut c = Components::new(known.to_vec(), roots(&self.0));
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
            left: BTreeSet::new(),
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
        let engine = component("engine", Kind::Code, part("engine-1", &["a.dll"]), &[]);
        let card = component("card", Kind::Code, part("card-1", &["b.dll"]), &["engine"]);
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
        let engine = component("engine", Kind::Code, part(slow, "engine-1", "a.dll"), &[]);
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
}
