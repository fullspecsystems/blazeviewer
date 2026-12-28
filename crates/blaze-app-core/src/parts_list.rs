//! **The signed list of downloadable parts** (task #308, `components-plan.md` §4a). What a component consists of is
//! compiled in. With this list on our server, a repaired one can reach people before the next Blaze does.
//!
//! The list is ours when its signature is right, and then it still can't do much. It can say which files a component that
//! this Blaze knows consists of, and where on two known servers they are. It can't add a component, change what one is
//! for, or bring code that wasn't made for this Blaze. Code has to carry our own signature besides, so whoever had only
//! the list's key couldn't bring any onto somebody's computer. On Linux nothing else vouches for code, so there it only
//! comes with a new Blaze.
//!
//! The first line of the file is the signature, in base64. The rest is the list, as JSON. `scripts/parts-list.sh` makes it.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use ring::signature::{UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};

use crate::components::{Component, Kind};
use crate::model_files::{Fetch, ModelFile, ModelSet, Packed};

/// Where the list is.
pub const ADDRESS: &str = "https://downloads.blazeviewer.app/components/parts.txt";

/// Who signs it: the public half of the key that the owner made on 2026-12-27, from `scripts/parts-list.sh public`. A Blaze
/// takes lists from nobody else, so another key here leaves out everybody who has this one. `None`: nobody is asked for a list.
pub const KEY: Option<[u8; 32]> = Some([
    171, 158, 150, 254, 135, 164, 217, 73, 191, 252, 29, 183, 104, 60, 156, 216, 129, 252, 224, 76,
    29, 35, 103, 125, 132, 70, 46, 113, 32, 23, 124, 30,
]);

/// The number of what's compiled in. A list with a higher one counts instead. It goes up with every release that changes a
/// component, and lists go on from there.
pub const BUILT_IN: u64 = 1;

/// The most a list may have.
pub const MOST: usize = 1 << 20;

/// Before the list when it's signed, so that nothing else that's ever signed with this key can pass for one.
const FOR: &[u8] = b"Blaze Viewer parts list 1\n";

/// Our own server, and the one with the models.
const SERVERS: [&str; 2] = [OURS, "https://huggingface.co/"];
const OURS: &str = "https://downloads.blazeviewer.app/components/";

/// What Blaze itself has beside the components, in any spelling.
const BLAZES: [&str; 3] = ["installed.json", "parts.txt", "lock"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct List {
    /// It only goes up.
    pub number: u64,
    pub parts: Vec<Part>,
}

/// What a component consists of on one kind of computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    /// See [`platform`]. Data can be for `any`.
    pub platform: String,
    /// Code: which of our interfaces it answers, see [`Kind::Code`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<u32>,
    pub folder: String,
    pub address: String,
    pub files: Vec<PartFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// It travels packed: that size and checksum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packed: Option<(u64, String)>,
}

/// This computer, as a list has it: `windows-x86_64`, `macos-aarch64`.
pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// What's signed.
pub fn signed_text(list: &[u8]) -> Vec<u8> {
    [FOR, list].concat()
}

/// Put a list and its signature together.
pub fn sealed(list: &[u8], signature: &[u8]) -> Vec<u8> {
    [STANDARD.encode(signature).as_bytes(), b"\n", list].concat()
}

/// The list in `file`, when it's from whoever has the key.
pub fn open(file: &[u8], key: &[u8; 32]) -> Result<List, String> {
    if file.len() > MOST {
        return Err("it's too large".into());
    }
    let line = file
        .iter()
        .position(|b| *b == b'\n')
        .ok_or("it's cut off")?;
    let (signature, list) = (&file[..line], &file[line + 1..]);
    let signature = STANDARD.decode(signature.trim_ascii_end());
    let signature = signature.map_err(|_| "it has no signature")?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&signed_text(list), &signature)
        .map_err(|_| "its signature is wrong")?;
    serde_json::from_slice(list).map_err(|e| format!("it can't be read: {e}"))
}

/// The one on our server, for whoever makes the next one or a release. `None`: there's none, or no key yet.
pub fn on_server() -> Result<Option<List>, String> {
    let Some(key) = KEY else { return Ok(None) };
    let file = crate::model_files::small(ADDRESS, MOST, &Default::default())?;
    file.map(|file| open(&file, &key)).transpose()
}

impl List {
    /// What this list makes of the components in `known`, in the same order. What isn't for this Blaze stays as it is, and
    /// so does everything in a folder that more than one of them use, unless the list has all of it in one folder again.
    pub fn applied(&self, known: &[&'static Component]) -> Vec<&'static Component> {
        self.applied_on(known, &platform(), cfg!(target_os = "linux"))
    }

    fn applied_on(
        &self,
        known: &[&'static Component],
        here: &str,
        linux: bool,
    ) -> Vec<&'static Component> {
        let mut new: BTreeMap<&str, &'static Component> = BTreeMap::new();
        for part in &self.parts {
            let Some(old) = known.iter().find(|c| c.id == part.id) else {
                continue;
            };
            let fits = match old.kind {
                Kind::Data => ["any", here].contains(&&*part.platform),
                Kind::Code(number) => {
                    !linux && part.platform == here && part.interface == Some(number)
                }
            };
            if !fits {
                continue;
            }
            match part.sound().and_then(|()| part.goes_with(old)) {
                Ok(()) => {
                    new.insert(old.id, part.instead_of(old));
                }
                Err(why) => eprintln!("components: the list's {} is left out: {why}", part.id),
            }
        }
        // A backend is loaded from the folder of its engine, so they move together or not at all.
        let folder = |c: &'static Component| new.get(c.id).map_or(c.set.folder, |n| n.set.folder);
        let apart = |c: &'static Component| {
            let mut others = known.iter().filter(|o| o.set.folder == c.set.folder);
            !c.set.folder.is_empty() && others.any(|o| folder(o) != folder(c))
        };
        let pick = |c: &&'static Component| match new.get(c.id) {
            Some(new) if !apart(c) => *new,
            _ => *c,
        };
        let all: Vec<&'static Component> = known.iter().map(pick).collect();
        // A file with two contents would never be right for both.
        match clash(all.iter().map(|c| (c.kind.is_code(), &c.set))) {
            Some(file) => {
                eprintln!("components: the list has {file} twice, so nothing of it counts");
                known.to_vec()
            }
            None => all,
        }
    }

    /// Everything that's wrong with it, for whoever signs it.
    pub fn faults(&self) -> Vec<String> {
        let mut faults = Vec::new();
        let mut seen = BTreeSet::new();
        if self.number <= BUILT_IN {
            faults.push(format!("its number has to be higher than {BUILT_IN}"));
        }
        for part in &self.parts {
            if !seen.insert(part.whose()) {
                faults.push(format!("{} is there twice", part.name()));
            }
            if let Err(why) = part.sound() {
                faults.push(format!("{}: {why}", part.name()));
            }
        }
        // For one Blaze at a time, since only that has them side by side.
        let blazes: BTreeSet<_> = self
            .parts
            .iter()
            .map(|p| (&p.platform, p.interface))
            .collect();
        for (platform, interface) in blazes {
            let theirs = |p: &&Part| p.platform == *platform && p.interface == interface;
            let sets: Vec<ModelSet> = self.parts.iter().filter(theirs).map(Part::set).collect();
            if let Some(file) = clash(sets.iter().map(|s| (interface.is_some(), s))) {
                faults.push(format!("{file} is there twice for {platform}"));
            }
        }
        faults
    }

    /// What's wrong with it as the next one after `last`, for whoever signs it. A list says everything, so what isn't in it
    /// any more goes back to what's compiled in. That may be meant (`takes_back`).
    pub fn faults_after(&self, last: &List, takes_back: bool) -> Vec<String> {
        let mut faults = Vec::new();
        if self.number <= last.number {
            faults.push(format!("its number has to be higher than {}", last.number));
        }
        for old in &last.parts {
            let at_home = |p: &&Part| p.address == old.address;
            let same = |p: &Part| {
                old.files
                    .iter()
                    .all(|f| p.files.iter().all(|n| n.path != f.path || n == f))
            };
            if let Some(new) = self.parts.iter().filter(at_home).find(|p| !same(p)) {
                let why = "has other files at the same address";
                faults.push(format!("{} {why}", new.name()));
            }
            if !takes_back && !self.parts.iter().any(|p| p.whose() == old.whose()) {
                let why = "isn't there any more, so it would go back to what's compiled in";
                faults.push(format!("{} {why}", old.name()));
            }
        }
        // An engine and its graphics-card part come from one build, and an installed Blaze refuses one without the other.
        let place = |p: &Part| (p.platform.clone(), p.interface, p.folder.clone());
        for old in last.parts.iter().filter(|p| p.interface.is_some()) {
            let beside = |p: &&Part| p.whose() != old.whose() && place(p) == place(old);
            let of = |l: &Part| self.parts.iter().find(|p| p.whose() == l.whose());
            let apart = |p: &&Part| match (of(p), of(old)) {
                (Some(a), Some(b)) => a.folder != b.folder,
                _ => false,
            };
            if let Some(other) = last.parts.iter().filter(beside).find(apart) {
                faults.push(format!("{} has to come with {}", old.name(), other.name()));
            }
        }
        faults
    }
}

/// A file that two components would put different things into, or that's in the place of another one's folder.
fn clash<'a>(sets: impl Iterator<Item = (bool, &'a ModelSet)>) -> Option<String> {
    let mut all: BTreeMap<(bool, String), (&str, &str)> = BTreeMap::new();
    for (code, set) in sets {
        for file in set.files {
            let path = format!("{}/{}", set.folder, file.path).to_lowercase();
            let path = path.trim_start_matches('/').to_string();
            let this = (file.sha256, file.path);
            if all
                .insert((code, path.clone()), this)
                .is_some_and(|other| other != this)
            {
                return Some(path);
            }
        }
    }
    let is_folder = |(code, path): &&(bool, String)| {
        let mut above = path
            .match_indices('/')
            .map(|(i, _)| (*code, path[..i].to_string()));
        above.any(|f| all.contains_key(&f))
    };
    all.keys().find(is_folder).map(|(_, path)| path.clone())
}

impl Part {
    /// There's one of these in a list.
    fn whose(&self) -> (&str, &str, Option<u32>) {
        (&self.id, &self.platform, self.interface)
    }

    fn name(&self) -> String {
        let interface = self.interface.map(|i| format!(" with interface {i}"));
        format!(
            "{} for {}{}",
            self.id,
            self.platform,
            interface.unwrap_or_default()
        )
    }

    /// Download it into `folder` as Blaze would, and check it. A list that names a file with the wrong checksum would make
    /// every Blaze download it for nothing.
    pub fn try_out(&self, folder: &std::path::Path) -> Result<(), String> {
        let set: &'static ModelSet = Box::leak(Box::new(self.set()));
        let mut fetch = Fetch::start(set, folder.to_path_buf(), Instant::now());
        loop {
            if let Some(result) = fetch.poll(Instant::now()) {
                return result.map_err(|why| format!("{}: {why}", self.name()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether its files can only go where files of a component go, and come from where they come from.
    fn sound(&self) -> Result<(), String> {
        let servers = match self.interface {
            Some(_) => &SERVERS[..1],
            None => &SERVERS[..],
        };
        // A little server in a test.
        let test = cfg!(test).then_some("http://127.0.0.1:");
        let mut servers = servers.iter().copied().chain(test);
        let path = servers.find_map(|s| self.address.strip_prefix(s));
        if !path.is_some_and(is_plain) {
            return Err(format!("{} isn't one of our addresses", self.address));
        }
        // Each build of ours has an address of its own. With a folder of its own, too, it never gets mixed with another one,
        // and never takes the place of one that's in use.
        let folder = match self.interface {
            Some(_) => {
                self.address.rsplit('/').next() == Some(&self.folder) && !is_blazes(&self.folder)
            }
            None => self.folder.is_empty() || is_plain(&self.folder),
        };
        if !folder {
            return Err(format!("\"{}\" can't be its folder", self.folder));
        }
        if self.files.is_empty() || self.files.len() > 500 {
            return Err("it has no files, or too many".into());
        }
        let mut seen = BTreeSet::new();
        for file in &self.files {
            let (size, sum) = file
                .packed
                .as_ref()
                .map_or((1, None), |(s, c)| (*s, Some(c)));
            let sums = [Some(&file.sha256), sum].into_iter().flatten();
            let is_sum = |s: &String| {
                s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            };
            let sizes = 1..=(16 << 30);
            if !is_plain(&file.path) || !seen.insert(file.path.to_lowercase()) {
                return Err(format!("\"{}\" can't be a file's name", file.path));
            }
            if !sizes.contains(&file.size)
                || !sizes.contains(&size)
                || !sums.into_iter().all(is_sum)
            {
                return Err(format!("{} has no right size or checksum", file.path));
            }
        }
        Ok(())
    }

    /// The app finds a model by the names that are compiled in. A build that took the place of the compiled-in one would pass
    /// for the one that goes with what else is there.
    fn goes_with(&self, old: &Component) -> Result<(), String> {
        let new: BTreeSet<&str> = self.files.iter().map(|f| &*f.path).collect();
        let had: BTreeSet<&str> = old.set.files.iter().map(|f| f.path).collect();
        let same = self.folder == old.set.folder && new == had;
        let as_it_was = |f: &PartFile| {
            let mut had = old.set.files.iter();
            had.any(|h| h.path == f.path && h.sha256 == f.sha256)
        };
        match old.kind {
            Kind::Data if !same => Err("its files have other names".into()),
            Kind::Code(_) if self.folder == old.set.folder && !self.files.iter().all(as_it_was) => {
                Err("another build needs another folder".into())
            }
            _ => Ok(()),
        }
    }

    /// Its files. They stay for as long as Blaze runs, like what's compiled in. That's once or twice for each start.
    fn set(&self) -> ModelSet {
        let keep = |s: &str| -> &'static str { s.to_string().leak() };
        let file = |f: &PartFile| ModelFile {
            path: keep(&f.path),
            size: f.size,
            sha256: keep(&f.sha256),
            packed: f.packed.as_ref().map(|(size, sha256)| Packed {
                size: *size,
                sha256: keep(sha256),
            }),
        };
        let files: Vec<ModelFile> = self.files.iter().map(file).collect();
        ModelSet {
            folder: keep(&self.folder),
            address: keep(&self.address),
            files: files.leak(),
        }
    }

    fn instead_of(&self, old: &'static Component) -> &'static Component {
        Box::leak(Box::new(Component {
            id: old.id,
            kind: old.kind,
            needs: old.needs,
            set: self.set(),
        }))
    }
}

fn is_blazes(word: &str) -> bool {
    BLAZES.contains(&&*word.to_lowercase())
}

/// A path that stays where it's put, on every system: words of letters, digits, `.`, `_` and `-`, with `/` between them. The
/// two endings are for files that are on their way.
fn is_plain(path: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    let word = |w: &str| {
        !w.is_empty()
            && w.bytes().all(plain)
            && !w.starts_with('.')
            && !w.ends_with('.')
            && ![".new", ".part"]
                .iter()
                .any(|e| w.to_lowercase().ends_with(e))
    };
    path.len() < 200 && path.split('/').all(word)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::components::tests::component;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    /// A key for tests, always the same one.
    fn pair(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    pub fn key() -> [u8; 32] {
        pair(7).public_key().as_ref().try_into().unwrap()
    }

    fn sign(json: &[u8], by: &Ed25519KeyPair) -> Vec<u8> {
        sealed(json, by.sign(&signed_text(json)).as_ref())
    }

    /// A list as it's on the server.
    pub fn file(list: &List) -> Vec<u8> {
        sign(&serde_json::to_vec(list).unwrap(), &pair(7))
    }

    pub fn part(id: &str, folder: &str, address: &str, paths: &[&str]) -> Part {
        let file = |path: &&str| PartFile {
            path: path.to_string(),
            size: 10,
            sha256: "ab".repeat(32),
            packed: None,
        };
        Part {
            id: id.into(),
            platform: "any".into(),
            interface: None,
            folder: folder.into(),
            address: address.into(),
            files: paths.iter().map(file).collect(),
        }
    }

    const HERE: &str = "windows-x86_64";

    fn code(id: &str, folder: &str, interface: u32) -> Part {
        Part {
            platform: HERE.into(),
            interface: Some(interface),
            ..part(id, folder, &format!("{OURS}{folder}"), &["it.dll"])
        }
    }

    /// Compiled in: a component with files in `folder`.
    fn known(id: &'static str, kind: Kind, folder: &'static str) -> &'static Component {
        let files = vec![ModelFile {
            path: "it.dll",
            size: 5,
            sha256: "00",
            packed: None,
        }];
        let set = Box::leak(Box::new(ModelSet {
            folder,
            address: "https://downloads.blazeviewer.app/components/old",
            files: files.leak(),
        }));
        component(id, kind, set, &[])
    }

    fn list(parts: Vec<Part>) -> List {
        List {
            number: BUILT_IN + 1,
            parts,
        }
    }

    fn folders(list: &List, known: &[&'static Component]) -> Vec<&'static str> {
        let new = list.applied_on(known, HERE, false);
        new.iter().map(|c| c.set.folder).collect()
    }

    #[test]
    fn only_a_list_from_us_opens() {
        let list = list(vec![code("engine", "engine-2", 1)]);
        let good = file(&list);
        assert_eq!(open(&good, &key()), Ok(list.clone()));
        let refused = |file: &[u8]| open(file, &key()).unwrap_err();
        // Somebody else's, and ours with one digit changed anywhere.
        let json = serde_json::to_vec(&list).unwrap();
        assert_eq!(refused(&sign(&json, &pair(8))), "its signature is wrong");
        for at in (0..good.len()).step_by(7) {
            let mut bad = good.clone();
            bad[at] ^= 1;
            refused(&bad);
        }
        // Signed with our key, but not as a list.
        let other = sealed(&json, pair(7).sign(&json).as_ref());
        assert_eq!(refused(&other), "its signature is wrong");
        for cut in [0, 10, 88, 89, good.len() - 1] {
            refused(&good[..cut]);
        }
        let long = [good, vec![b' '; MOST]].concat();
        assert_eq!(refused(&long), "it's too large");
    }

    #[test]
    fn code_comes_only_for_this_blaze_on_this_kind_of_computer() {
        let engine = [known("engine", Kind::Code(1), "engine-1")];
        let new = |part: Part| folders(&list(vec![part]), &engine)[0];
        assert_eq!(new(code("engine", "engine-2", 1)), "engine-2");
        assert_eq!(new(code("engine", "engine-2", 2)), "engine-1", "interface");
        assert_eq!(new(code("other", "engine-2", 1)), "engine-1", "unknown");
        for platform in ["windows-aarch64", "any", ""] {
            let mut part = code("engine", "engine-2", 1);
            part.platform = platform.into();
            assert_eq!(new(part), "engine-1", "{platform}");
        }
        let mut data = code("engine", "engine-2", 1);
        data.interface = None;
        assert_eq!(new(data), "engine-1", "it doesn't say that it's code");
        // Our server only, since the models' one isn't ours.
        let mut away = code("engine", "engine-2", 1);
        away.address = "https://huggingface.co/somebody/engine".into();
        assert_eq!(new(away), "engine-1");
        // And on Linux there's nobody else who vouches for it.
        let all = list(vec![code("engine", "engine-2", 1)]);
        let linux = all.applied_on(&engine, HERE, true);
        assert_eq!(linux[0].set.folder, "engine-1");
    }

    #[test]
    fn a_model_keeps_the_names_the_app_knows() {
        let models = [known("model", Kind::Data, "voices")];
        let hub = "https://huggingface.co/a/b/resolve/abc";
        let new = |part: Part| {
            list(vec![part]).applied_on(&models, HERE, true)[0]
                .set
                .address
        };
        let good = part("model", "voices", hub, &["it.dll"]);
        assert_eq!(new(good.clone()), hub, "from another place, on Linux too");
        let old = models[0].set.address;
        assert_eq!(new(part("model", "voices", hub, &["that.dll"])), old);
        assert_eq!(new(part("model", "voices", hub, &["it.dll", "b"])), old);
        assert_eq!(new(part("model", "other", hub, &["it.dll"])), old);
    }

    #[test]
    fn what_shares_a_folder_moves_together_or_not_at_all() {
        let all = [
            known("engine", Kind::Code(1), "engine-1"),
            known("card", Kind::Code(1), "engine-1"),
            known("more", Kind::Code(1), "more-1"),
        ];
        let new = |parts| folders(&list(parts), &all);
        let more = code("more", "more-2", 1);
        let alone = vec![code("engine", "engine-2", 1), more.clone()];
        assert_eq!(new(alone), ["engine-1", "engine-1", "more-2"]);
        let mut card = code("card", "engine-2", 1);
        let both = vec![code("engine", "engine-2", 1), card.clone()];
        assert_eq!(new(both), ["engine-2", "engine-2", "more-1"]);
        card.interface = Some(2);
        let one_fits = vec![code("engine", "engine-2", 1), card];
        assert_eq!(new(one_fits), ["engine-1", "engine-1", "more-1"]);
    }

    #[test]
    fn a_part_can_only_go_where_parts_go() {
        let fault = |change: &dyn Fn(&mut Part)| {
            let mut part = code("engine", "engine-2", 1);
            change(&mut part);
            let list = list(vec![part]);
            let engine = [known("engine", Kind::Code(1), "engine-1")];
            assert_eq!(folders(&list, &engine), ["engine-1"]);
            assert!(!list.faults().is_empty());
        };
        for path in [
            "", "/a", "../a", "a/../b", "a//b", "a/", ".hidden", "C:a", "a\\b", "a b", "a.", "ä",
            "a.new", "a.Part/b",
        ] {
            fault(&|p| p.files[0].path = path.into());
            fault(&|p| p.folder = path.into());
        }
        // Blaze's own files, a folder two builds would share, and one that's in use already.
        for folder in ["parts.txt", "Installed.json", "lock", "parts.txt.new"] {
            fault(&|p| (p.folder, p.address) = (folder.into(), format!("{OURS}{folder}")));
        }
        fault(&|p| p.folder = "engine-1".into());
        // The compiled-in one's folder is only for what's compiled in.
        let engine = known("engine", Kind::Code(1), "engine-1");
        let there = list(vec![code("engine", "engine-1", 1)]);
        let new = there.applied_on(&[engine], HERE, false);
        assert_eq!(new[0].set.address, engine.set.address);
        for address in [
            "http://downloads.blazeviewer.app/components/a",
            "https://downloads.blazeviewer.app/components/../win",
            "https://downloads.blazeviewer.app.example.com/components/a",
            "https://downloads.blazeviewer.app/win/a",
            "https://example.com/a",
            "",
        ] {
            fault(&|p| p.address = address.into());
        }
        fault(&|p| p.files.clear());
        fault(&|p| p.files[0].size = 0);
        fault(&|p| p.files[0].sha256 = "AB".repeat(32));
        fault(&|p| p.files[0].packed = Some((0, "ab".repeat(32))));
        fault(&|p| p.files[0].packed = Some((5, "ab".into())));
        fault(&|p| {
            let mut twin = p.files[0].clone();
            twin.path = twin.path.to_uppercase();
            p.files.push(twin);
        });
    }

    /// Two parts would put their own thing in the same place, and one of them would always be damaged.
    #[test]
    fn two_parts_never_want_different_things_in_one_place() {
        let all = [
            known("engine", Kind::Code(1), "engine-1"),
            known("card", Kind::Code(1), "engine-1"),
        ];
        let (engine, mut card) = (code("engine", "engine-2", 1), code("card", "engine-2", 1));
        let new = |card: &Part| {
            let list = list(vec![engine.clone(), card.clone()]);
            (folders(&list, &all)[0], list.faults().len())
        };
        assert_eq!(new(&card), ("engine-2", 0), "the same file");
        card.files[0].sha256 = "cd".repeat(32);
        assert_eq!(new(&card), ("engine-1", 1));
        card.files[0].path = "IT.dll".into();
        assert_eq!(new(&card), ("engine-1", 1), "the same on Windows and a Mac");
        card.files[0].sha256 = engine.files[0].sha256.clone();
        assert_eq!(new(&card), ("engine-1", 1), "one would delete the other's");
        card.files[0].path = "it.dll/a".into();
        assert_eq!(new(&card), ("engine-1", 1), "a file and a folder");
        card.files[0].path = "card.dll".into();
        assert_eq!(new(&card), ("engine-2", 0));
    }

    #[test]
    fn a_list_can_serve_two_blazes_at_once() {
        let list = list(vec![code("engine", "for-1", 1), code("engine", "for-2", 2)]);
        assert!(list.faults().is_empty());
        for (interface, folder) in [(1, "for-1"), (2, "for-2"), (3, "old")] {
            let engine = [known("engine", Kind::Code(interface), "old")];
            assert_eq!(folders(&list, &engine), [folder]);
        }
    }

    #[test]
    fn whoever_signs_hears_what_the_next_list_would_undo() {
        let last = list(vec![code("engine", "for-1", 1), code("engine", "for-2", 2)]);
        let mut next = last.clone();
        assert_eq!(next.faults_after(&last, false).len(), 1, "the same number");
        next.number += 1;
        assert!(next.faults_after(&last, false).is_empty());
        next.parts[0].files[0].sha256 = "cd".repeat(32);
        assert_eq!(next.faults_after(&last, false).len(), 1, "another file");
        next.parts.remove(0);
        assert_eq!(next.faults_after(&last, false).len(), 1, "forgotten");
        assert!(next.faults_after(&last, true).is_empty(), "meant");
        // The engine has a new build, and its graphics-card part was left as it was.
        let last = list(vec![code("engine", "a", 1), code("card", "a", 1)]);
        let mut next = list(vec![code("engine", "b", 1), code("card", "a", 1)]);
        next.number = last.number + 1;
        assert!(!next.faults_after(&last, false).is_empty());
        next.parts[1] = code("card", "b", 1);
        assert!(next.faults_after(&last, false).is_empty());
    }

    #[test]
    fn whoever_signs_hears_when_a_download_isnt_right() {
        use crate::model_files::tests::{models, server, Does};
        let dir = models("try-out");
        let part = |does| part("engine", "voices", server(does).0, &["a.bin"]);
        let good = crate::model_files::tests::set(part(Does::Well).address.leak(), &["a.bin"]);
        let with_sum = |mut p: Part| {
            p.files[0].sha256 = good.files[0].sha256.into();
            p
        };
        assert_eq!(with_sum(part(Does::Well)).try_out(&dir), Ok(()));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(part(Does::Well).try_out(&dir).is_err(), "another checksum");
        assert!(with_sum(part(Does::Status(404))).try_out(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn whoever_signs_hears_what_is_wrong() {
        let engine = || code("engine", "engine-2", 1);
        assert!(list(vec![engine()]).faults().is_empty());
        assert_eq!(list(vec![engine(), engine()]).faults().len(), 1, "twice");
        let mut old = list(vec![]);
        old.number = BUILT_IN;
        assert_eq!(old.faults().len(), 1);
    }
}
