//! **Models that are downloaded when somebody asks** (tasks #305 and #307): speech engines and what tells speakers
//! apart. A [`ModelSet`] names its files, with their sizes and checksums and a pinned revision, and a [`Fetch`] gets
//! what's missing on a thread of its own.
//!
//! Nothing is downloaded without being asked for, and nothing is written outside the folder that's given. A file has
//! `.part` at its end until its checksum is right, so what's there under its own name can be used. One that breaks
//! off goes on from there the next time.

use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::describe::transport::Cancellable;

/// So long without a byte, and it's given up.
const SILENCE: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub struct ModelFile {
    /// In the set's folder, and after the set's address. Always with `/`.
    pub path: &'static str,
    pub size: u64,
    /// In hexadecimal, small letters.
    pub sha256: &'static str,
    /// It's downloaded packed, and unpacked here.
    pub packed: Option<Packed>,
}

/// A file as `gzip -9n` makes it, beside the plain one's address with `.gz` at the end. For our own server: code is a
/// third of its size then.
#[derive(Debug, Clone, Copy)]
pub struct Packed {
    pub size: u64,
    pub sha256: &'static str,
}

impl ModelFile {
    /// What's downloaded: its size and checksum.
    fn travels(&self) -> (u64, &'static str) {
        let packed = self.packed.map(|p| (p.size, p.sha256));
        packed.unwrap_or((self.size, self.sha256))
    }
}

#[derive(Debug)]
pub struct ModelSet {
    /// In the models folder. Empty: directly in there.
    pub folder: &'static str,
    /// Where the files are, up to their paths, with the revision: `https://huggingface.co/<repository>/resolve/<commit>`.
    pub address: &'static str,
    pub files: &'static [ModelFile],
}

impl ModelSet {
    /// How much is downloaded for it.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.travels().0).sum()
    }

    /// How much room it takes when it's here.
    pub fn size_on_disk(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The folder its files are in, with the models folder given.
    pub fn dir(&self, models: &Path) -> PathBuf {
        match self.folder {
            "" => models.to_path_buf(),
            folder => models.join(folder),
        }
    }

    /// Which version this is: another one with any other file, size or checksum.
    pub fn print(&self) -> String {
        let mut sum = Sha256::new();
        for file in self.files {
            sum.update(format!(
                "{}/{} {} {}\n",
                self.folder, file.path, file.size, file.sha256
            ));
        }
        hex(sum)[..16].to_string()
    }

    /// Where it's from, for people.
    pub fn from(&self) -> &'static str {
        let host = self.address.split("://").nth(1).unwrap_or(self.address);
        match host.split('/').next().unwrap_or(host) {
            "huggingface.co" => "Hugging Face",
            host => host,
        }
    }

    /// Whether that's a reason that goes away by itself: no internet, or a busy server. Then it's worth trying again. A
    /// damaged file isn't, since all of it would be downloaded each time.
    pub(crate) fn will_pass(&self, why: &str) -> bool {
        let from = self.from();
        why == not_reached(from) || why == busy(from)
    }

    /// Read all of it, and say what's wrong with the first file that isn't right. For code, before each load.
    pub fn check(&self, root: &Path) -> Result<(), String> {
        let dir = self.dir(root);
        let go = AtomicBool::new(false);
        match (self.files.iter()).find(|f| !f.is_right(&dir.join(f.path), &go)) {
            Some(file) => Err(format!("{} is damaged or missing", file.path)),
            None => Ok(()),
        }
    }

    /// Whether all of it is there. The checksums were right when it was downloaded.
    pub fn is_here(&self, models: &Path) -> bool {
        let dir = self.dir(models);
        let here = |f: &ModelFile| size_of(&dir.join(f.path)) == Some(f.size);
        self.files.iter().all(here)
    }

    /// Delete its files, and what was begun of them. Folders of their own go too, when nothing else is in them.
    pub fn remove(&self, models: &Path) -> std::io::Result<()> {
        let dir = self.dir(models);
        for file in self.files {
            let path = dir.join(file.path);
            for path in [new(&path), part(&path), path] {
                match fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            // Up to the models folder, which stays.
            let folders = Path::new(file.path).ancestors().skip(1);
            for folder in folders.map(|f| dir.join(f)).filter(|f| f != models) {
                let _ = fs::remove_dir(folder); // only an empty one can be
            }
        }
        Ok(())
    }
}

fn size_of(path: &Path) -> Option<u64> {
    let file = fs::metadata(path).ok()?;
    file.is_file().then_some(file.len())
}

pub(crate) fn hex(sum: Sha256) -> String {
    sum.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl ModelFile {
    /// Whether this file is exactly that.
    fn is_right(&self, path: &Path, stop: &AtomicBool) -> bool {
        if size_of(path) != Some(self.size) {
            return false;
        }
        let Ok(mut file) = File::open(path) else {
            return false;
        };
        let (mut sum, mut some) = (Sha256::new(), vec![0; 1 << 20]);
        while !stop.load(Ordering::Relaxed) {
            match file.read(&mut some) {
                Ok(0) => return hex(sum) == self.sha256,
                Ok(n) => sum.update(&some[..n]),
                Err(_) => return false,
            }
        }
        false
    }
}

fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// What has arrived of a file.
pub(crate) fn part(path: &Path) -> PathBuf {
    with_end(path, ".part")
}

/// A packed one, while it's being unpacked.
pub(crate) fn new(path: &Path) -> PathBuf {
    with_end(path, ".new")
}

/// A download in progress. Dropping it stops it, and what has arrived stays for the next time.
pub struct Fetch {
    pub set: &'static ModelSet,
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<(), String>>,
    /// The last sign of life.
    heard: (u64, Instant),
}

impl Drop for Fetch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Fetch {
    pub fn start(set: &'static ModelSet, models: PathBuf, now: Instant) -> Fetch {
        Fetch::start_with(set, models, now, |get, _| get())
    }

    /// `around` runs on the download's thread, and downloads by calling what it's given. It's also told when it's stopped.
    pub(crate) fn start_with(
        set: &'static ModelSet,
        models: PathBuf,
        now: Instant,
        around: impl FnOnce(&mut dyn FnMut() -> Result<(), String>, &AtomicBool) -> Result<(), String>
            + Send
            + 'static,
    ) -> Fetch {
        let (send, result) = std::sync::mpsc::channel();
        let (done, stop) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (counted, stopped) = (Arc::clone(&done), Arc::clone(&stop));
        let spawned = std::thread::Builder::new()
            .name("blaze-model-files".into())
            .spawn(move || {
                let mut get = || get_all(set, &models, &counted, &stopped);
                let _ = send.send(around(&mut get, &stopped));
            });
        if let Err(e) = spawned {
            eprintln!("models: no thread for the download: {e}");
        }
        Fetch {
            set,
            done,
            stop,
            result,
            heard: (0, now),
        }
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f64 {
        self.done.load(Ordering::Relaxed) as f64 / self.set.size().max(1) as f64
    }

    /// What came of it, once: all of it is there, or a sentence that says why not.
    pub fn poll(&mut self, now: Instant) -> Option<Result<(), String>> {
        match self.result.try_recv() {
            Ok(result) => return Some(result),
            Err(TryRecvError::Disconnected) => return Some(Err(STOPPED.into())),
            Err(TryRecvError::Empty) => {}
        }
        let done = self.done.load(Ordering::Relaxed);
        if done != self.heard.0 {
            self.heard = (done, now);
        }
        if now.saturating_duration_since(self.heard.1) < SILENCE {
            return None;
        }
        self.stop.store(true, Ordering::Relaxed);
        Some(Err(not_reached(self.set.from())))
    }
}

const STOPPED: &str = "The download stopped";
const DAMAGED: &str = "The download was damaged. Try again";

fn not_reached(from: &str) -> String {
    format!("Can't reach {from}. Check your internet connection")
}

fn busy(from: &str) -> String {
    format!("{from} is busy. Try again in a few minutes")
}

/// Opens the file that's downloaded to. When another Blaze is at it, this one waits until that's done: true.
fn begin(part: &Path, stop: &AtomicBool, arrived: &dyn Fn(u64)) -> std::io::Result<(File, bool)> {
    let mut waited = false;
    loop {
        // Not for appending: Windows doesn't let such a file be emptied.
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(part)?;
        // Some disks know nothing of locks, and then it's as if there were no other Blaze.
        if !matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)) {
            return Ok((file, waited));
        }
        drop(file);
        waited = true;
        arrived(size_of(part).unwrap_or(0));
        std::thread::sleep(Duration::from_millis(200));
        if stop.load(Ordering::Relaxed) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
    }
}

/// Only Hugging Face sends a download on to another server, which it does for every large file. Ours has no reason to, and
/// what begins as `https` stays that.
fn agent(stop: &Arc<AtomicBool>, address: &str, most: Option<Duration>) -> ureq::Agent {
    let sends_on = address.starts_with("https://huggingface.co/");
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_global(most)
        .http_status_as_error(false)
        .https_only(address.starts_with("https://"))
        .max_redirects(if sends_on { 10 } else { 0 })
        .user_agent("BlazeViewer")
        .build();
    ureq::Agent::with_parts(
        config,
        Cancellable(Arc::clone(stop)),
        ureq::unversioned::resolver::DefaultResolver::default(),
    )
}

/// A small file, all at once: no more than `most` bytes, within a minute. `None`: the server has none.
pub(crate) fn small(
    address: &str,
    most: usize,
    stop: &Arc<AtomicBool>,
) -> Result<Option<Vec<u8>>, String> {
    let web = agent(stop, address, Some(Duration::from_secs(60)));
    let mut answer = web.get(address).call().map_err(|e| e.to_string())?;
    match answer.status().as_u16() {
        200 => {}
        404 => return Ok(None),
        status => return Err(format!("the server says {status}")),
    }
    let all = read_up_to(answer.body_mut().as_reader(), most).map_err(|e| e.to_string())?;
    all.map(Some).ok_or_else(|| "it's too large".into())
}

/// All of it, or `None` when it's more than that.
pub(crate) fn read_up_to(from: impl Read, most: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut all = Vec::new();
    from.take(most as u64 + 1).read_to_end(&mut all)?;
    Ok((all.len() <= most).then_some(all))
}

fn get_all(
    set: &ModelSet,
    models: &Path,
    done: &AtomicU64,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    let web = agent(stop, set.address, None);
    let dir = set.dir(models);
    let mut before = 0;
    for file in set.files {
        let path = dir.join(file.path);
        // One with the right size may be damaged, or from another version.
        if !file.is_right(&path, stop) {
            get(&web, set, file, &path, stop, &|n| {
                done.store(before + n, Ordering::Relaxed);
            })
            .map_err(|why| match stop.load(Ordering::Relaxed) {
                true => STOPPED.to_string(),
                false => why,
            })?;
        }
        before += file.travels().0;
        done.store(before, Ordering::Relaxed);
    }
    Ok(())
}

fn get(
    web: &ureq::Agent,
    set: &ModelSet,
    file: &ModelFile,
    path: &Path,
    stop: &AtomicBool,
    arrived: &dyn Fn(u64),
) -> Result<(), String> {
    let end = if file.packed.is_some() { ".gz" } else { "" };
    let address = format!("{}/{}{end}", set.address, file.path);
    let (size, sha256) = file.travels();
    let from_where = set.from();
    let disk = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::StorageFull => "There isn't enough space on the disk".to_string(),
        _ => format!("The download can't be saved: {e}"),
    };
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(disk)?;
    }
    let part = part(path);
    let (mut to, waited) = begin(&part, stop, arrived).map_err(disk)?;
    if waited && file.is_right(path, stop) {
        drop(to);
        return fs::remove_file(&part).map_err(disk);
    }
    // What's there from the last time counts, unless it can't be right.
    let mut sum = Sha256::new();
    let mut have = to.metadata().map_err(disk)?.len();
    let empty = |to: &mut File| to.set_len(0).and_then(|()| to.rewind()).map_err(disk);
    if have > size {
        empty(&mut to)?;
        have = 0;
    }
    if have > 0 {
        // Reading it leads to its end, where the rest goes.
        std::io::copy(&mut to, &mut sum).map_err(disk)?;
        arrived(have);
    }
    if have < size {
        let mut ask = web.get(&address);
        if have > 0 {
            ask = ask.header("Range", format!("bytes={have}-"));
        }
        if have > 0 || file.packed.is_some() {
            // Exactly these bytes, not packed on the way.
            ask = ask.header("Accept-Encoding", "identity");
        }
        let mut answer = ask.call().map_err(|e| {
            eprintln!("models: {address}: {e}");
            not_reached(from_where)
        })?;
        match answer.status().as_u16() {
            206 if have > 0 => {}
            // All of it, whatever was asked for.
            200 => {
                empty(&mut to)?;
                (sum, have) = (Sha256::new(), 0);
            }
            429 | 502 | 503 | 504 => return Err(busy(from_where)),
            status => {
                return Err(format!(
                    "{from_where} didn't send the download (error {status})"
                ))
            }
        }
        let mut from = answer.body_mut().as_reader();
        let mut some = vec![0; 1 << 16];
        while have < size {
            let n = from.read(&mut some).unwrap_or(0);
            if n == 0 {
                return Err(not_reached(from_where)); // it broke off, and goes on from here the next time
            }
            to.write_all(&some[..n]).map_err(disk)?;
            sum.update(&some[..n]);
            have += n as u64;
            arrived(have.min(size));
        }
    }
    to.sync_all().map_err(disk)?;
    let right = have == size && hex(sum) == sha256;
    if right && file.packed.is_some() {
        // Another Blaze keeps out until it's there under its name.
        let new = new(path);
        to.rewind().map_err(disk)?;
        let unpacked = unpack(&to, &new, file.size).map_err(disk);
        let right = unpacked.is_ok() && file.is_right(&new, stop);
        let placed = match right {
            true => fs::rename(&new, path).map_err(disk),
            false => fs::remove_file(&new).map_err(disk),
        };
        drop(to);
        // What was asked for is here, or it can't become right. Only for want of room it's worth keeping.
        if unpacked.is_ok() {
            fs::remove_file(&part).map_err(disk)?;
        }
        unpacked.and(placed)?;
        return if right { Ok(()) } else { Err(DAMAGED.into()) };
    }
    drop(to);
    if !right {
        fs::remove_file(&part).map_err(disk)?;
        return Err(DAMAGED.into());
    }
    fs::rename(&part, path).map_err(disk)
}

/// No more than a byte over `size`, which is enough to see that it's wrong.
fn unpack(packed: &File, to: &Path, size: u64) -> std::io::Result<()> {
    let mut from = flate2::read::GzDecoder::new(packed).take(size + 1);
    let mut to = File::create(to)?;
    std::io::copy(&mut from, &mut to)?;
    to.sync_all()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Mutex;

    const BIG: usize = 300_000;

    /// `why`, said about the little server.
    fn about(why: &str, set: &ModelSet) -> String {
        why.replace("{}", set.from())
    }
    const NOT_REACHED: &str = "Can't reach {}. Check your internet connection";
    const BUSY: &str = "{} is busy. Try again in a few minutes";

    fn content(path: &str) -> Vec<u8> {
        let long = if path.contains("big") { BIG } else { 10 };
        let first = path.len() as u8;
        (0..long).map(|i| (i % 251) as u8 ^ first).collect()
    }

    fn gzip(plain: &[u8]) -> Vec<u8> {
        let mut to = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        to.write_all(plain).unwrap();
        to.finish().unwrap()
    }

    fn sum(of: &[u8]) -> &'static str {
        hex(Sha256::new_with_prefix(of)).leak()
    }

    /// The same files, but they travel packed.
    fn packed(set: &ModelSet) -> &'static ModelSet {
        let pack = |f: &ModelFile| {
            let gz = gzip(&content(f.path));
            let packed = Packed {
                size: gz.len() as u64,
                sha256: sum(&gz),
            };
            ModelFile {
                packed: Some(packed),
                ..*f
            }
        };
        let files: Vec<ModelFile> = set.files.iter().map(pack).collect();
        Box::leak(Box::new(ModelSet {
            folder: set.folder,
            address: set.address,
            files: files.leak(),
        }))
    }

    /// What the server does with a request, given which one it is.
    #[derive(Clone, Copy, PartialEq)]
    pub enum Does {
        Well,
        /// Breaks off halfway, the first time.
        BreaksOff,
        /// Sends something else.
        Lies,
        Status(u16),
        /// Knows nothing of parts.
        SendsAll,
        /// Says nothing at all.
        Sleeps,
    }

    /// A little server, and what it was asked for.
    pub fn server(does: Does) -> (&'static str, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/repo/resolve/abc", listener.local_addr().unwrap());
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = Arc::clone(&asked);
        std::thread::spawn(move || {
            for (number, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let first = lines.next().unwrap().unwrap();
                let path = first.split(' ').nth(1).unwrap().to_string();
                let mut from = 0;
                for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                    if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
                        from = range.trim_end_matches('-').parse().unwrap();
                    }
                }
                log.lock().unwrap().push(format!("{path} {from}"));
                let name = path.rsplit("abc/").next().unwrap();
                let mut all = match name.strip_suffix(".gz") {
                    Some(plain) => gzip(&content(plain)),
                    None => content(name),
                };
                match does {
                    Does::Lies => all[0] ^= 1,
                    Does::Sleeps => std::thread::sleep(Duration::from_secs(5)),
                    Does::SendsAll => from = 0,
                    Does::Status(status) => {
                        let _ = write!(stream, "HTTP/1.1 {status} No\r\nLocation: /repo/resolve/abc/big\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                    _ => {}
                }
                let status = if from > 0 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let rest = &all[from..];
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    rest.len()
                );
                let much = match does {
                    Does::BreaksOff if number == 0 => rest.len() / 2,
                    _ => rest.len(),
                };
                let _ = stream.write_all(&rest[..much]);
            }
        });
        (address.leak(), asked)
    }

    pub fn set(address: &'static str, paths: &[&'static str]) -> &'static ModelSet {
        let file = |path: &&'static str| {
            let content = content(path);
            ModelFile {
                path,
                size: content.len() as u64,
                sha256: sum(&content),
                packed: None,
            }
        };
        let files: Vec<ModelFile> = paths.iter().map(file).collect();
        Box::leak(Box::new(ModelSet {
            folder: "voices",
            address,
            files: files.leak(),
        }))
    }

    pub fn models(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("blaze-models-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn wait(set: &'static ModelSet, dir: &Path) -> Result<(), String> {
        let mut fetch = Fetch::start(set, dir.to_path_buf(), Instant::now());
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(result) = fetch.poll(Instant::now()) {
                assert!(result.is_err() || fetch.progress() == 1.0);
                return result;
            }
            assert!(Instant::now() < end, "it never ended");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Every file that's under `dir`.
    fn there(dir: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                match entry.path() {
                    path if path.is_dir() => folders.push(path),
                    path => {
                        let path = path.strip_prefix(dir).unwrap().to_string_lossy();
                        found.push(path.replace('\\', "/"));
                    }
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn our_server_cant_send_us_on() {
        let (address, asked) = server(Does::Status(302));
        let small = |address: &str| small(address, 10, &Arc::default());
        let why = small(&format!("{address}/a")).unwrap_err();
        assert_eq!(why, "the server says 302");
        let dir = models("sent-on");
        assert!(wait(set(address, &["a.bin"]), &dir).is_err());
        assert_eq!(asked.lock().unwrap().len(), 2, "nobody went there");
        let _ = fs::remove_dir_all(&dir);
        // One that's missing, one that fits, and one that's too long.
        let gone = server(Does::Status(404)).0;
        assert_eq!(small(&format!("{gone}/a")), Ok(None));
        let well = server(Does::Well).0;
        assert_eq!(small(&format!("{well}/a")), Ok(Some(content("a"))));
        assert!(small(&format!("{well}/big")).is_err());
    }

    /// A small file can unpack to one that fills the disk.
    #[test]
    fn unpacking_stops_at_the_size_it_should_have() {
        let dir = models("bomb");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.gz"), gzip(&vec![0; 5_000_000])).unwrap();
        let packed = File::open(dir.join("a.gz")).unwrap();
        unpack(&packed, &dir.join("a"), 100).unwrap();
        assert_eq!(size_of(&dir.join("a")), Some(101));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_of_it_comes_and_goes() {
        let (address, asked) = server(Does::Well);
        let set = set(address, &["a.net/big.bin", "a.net/deep/small", "b.json"]);
        let dir = models("well");
        assert!(!set.is_here(&dir));
        assert_eq!(wait(set, &dir), Ok(()));
        assert!(set.is_here(&dir));
        let files = [
            "voices/a.net/big.bin",
            "voices/a.net/deep/small",
            "voices/b.json",
        ];
        assert_eq!(there(&dir), files);
        assert_eq!(
            fs::read(dir.join(files[0])).unwrap(),
            content("a.net/big.bin")
        );
        assert_eq!(
            asked.lock().unwrap()[0],
            "/repo/resolve/abc/a.net/big.bin 0"
        );
        // Only what's missing is asked for again.
        fs::remove_file(dir.join(files[2])).unwrap();
        assert!(!set.is_here(&dir));
        assert_eq!(wait(set, &dir), Ok(()));
        assert_eq!(asked.lock().unwrap().len(), 4);
        // Somebody else's file stays, and so does the models folder.
        fs::write(dir.join("voices/mine.txt"), "x").unwrap();
        set.remove(&dir).unwrap();
        assert_eq!(there(&dir), ["voices/mine.txt"]);
        assert!(!dir.join("voices/a.net").exists());
        fs::remove_file(dir.join("voices/mine.txt")).unwrap();
        set.remove(&dir).unwrap();
        assert!(dir.exists() && !dir.join("voices").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_broke_off_goes_on_from_there() {
        for (does, then) in [(Does::BreaksOff, BIG / 2), (Does::SendsAll, 0)] {
            let (address, asked) = server(does);
            let set = set(address, &["big.bin"]);
            let dir = models("broken");
            if does == Does::BreaksOff {
                assert_eq!(wait(set, &dir).unwrap_err(), about(NOT_REACHED, set));
            } else {
                // This one doesn't know how to go on, so it's all of it once more.
                fs::create_dir_all(dir.join("voices")).unwrap();
                fs::write(dir.join("voices/big.bin.part"), &content("big.bin")[..1000]).unwrap();
            }
            assert_eq!(there(&dir), ["voices/big.bin.part"]);
            assert!(!set.is_here(&dir));
            assert_eq!(wait(set, &dir), Ok(()));
            assert_eq!(
                fs::read(dir.join("voices/big.bin")).unwrap(),
                content("big.bin")
            );
            if does == Does::BreaksOff {
                let last = asked.lock().unwrap().last().unwrap().clone();
                assert_eq!(last, format!("/repo/resolve/abc/big.bin {then}"));
            }
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn whats_wrong_is_never_kept() {
        for (does, why, left) in [
            (Does::Lies, DAMAGED, &[][..]),
            (Does::Status(429), BUSY, &["voices/big.bin.part"][..]),
            (
                Does::Status(404),
                "{} didn't send the download (error 404)",
                &["voices/big.bin.part"],
            ),
        ] {
            let (address, _) = server(does);
            let dir = models("wrong");
            let set = set(address, &["big.bin"]);
            assert_eq!(wait(set, &dir).unwrap_err(), about(why, set));
            assert_eq!(there(&dir), left, "{why}");
            let _ = fs::remove_dir_all(&dir);
        }
        // A longer file than it can be, and one that was damaged on the disk.
        for old in [vec![0; BIG + 5], vec![0; BIG]] {
            let (address, _) = server(Does::Well);
            let (set, dir) = (set(address, &["big.bin"]), models("old"));
            fs::create_dir_all(dir.join("voices")).unwrap();
            fs::write(dir.join("voices/big.bin.part"), &old).unwrap();
            if old.len() == BIG {
                assert_eq!(wait(set, &dir).unwrap_err(), DAMAGED);
            }
            assert_eq!(wait(set, &dir), Ok(()));
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_packed_one_is_unpacked_here() {
        let (address, asked) = server(Does::Well);
        let plain = set(address, &["big.bin", "b.json"]);
        let (packed, dir) = (packed(plain), models("packed"));
        assert!(packed.size() < plain.size() / 3, "that's what's said");
        assert_eq!(packed.size_on_disk(), plain.size());
        assert_eq!(packed.print(), plain.print(), "the same version");
        assert_eq!(wait(packed, &dir), Ok(()));
        assert_eq!(there(&dir), ["voices/b.json", "voices/big.bin"]);
        assert!(plain.is_here(&dir) && plain.check(&dir).is_ok());
        let first = asked.lock().unwrap()[0].clone();
        assert_eq!(first, "/repo/resolve/abc/big.bin.gz 0");
        fs::remove_dir_all(&dir).unwrap();
        // It breaks off, and goes on in the packed one.
        let (address, asked) = server(Does::BreaksOff);
        let packed = self::packed(set(address, &["big.bin"]));
        assert_eq!(wait(packed, &dir).unwrap_err(), about(NOT_REACHED, packed));
        assert_eq!(there(&dir), ["voices/big.bin.part"]);
        assert_eq!(wait(packed, &dir), Ok(()));
        let half = packed.size() / 2;
        let last = asked.lock().unwrap().last().unwrap().clone();
        assert_eq!(last, format!("/repo/resolve/abc/big.bin.gz {half}"));
        packed.remove(&dir).unwrap();
        assert!(there(&dir).is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The packed one is what it should be, and something else is in it.
    #[test]
    fn whats_unpacked_has_to_be_right_too() {
        let (address, _) = server(Does::Well);
        let packed = packed(set(address, &["big.bin"]));
        let file = ModelFile {
            sha256: sum(b"another"),
            ..packed.files[0]
        };
        let wrong = Box::leak(Box::new(ModelSet {
            folder: "voices",
            address,
            files: vec![file].leak(),
        }));
        let dir = models("wrong-inside");
        assert_eq!(wait(wrong, &dir).unwrap_err(), DAMAGED);
        assert!(there(&dir).is_empty(), "{:?}", there(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Two copies of Blaze want the same thing at the same time.
    #[test]
    fn a_second_blaze_waits_for_the_first() {
        let (address, asked) = server(Does::Well);
        let (set, dir) = (set(address, &["big.bin"]), models("two"));
        fs::create_dir_all(dir.join("voices")).unwrap();
        let path = dir.join("voices/big.bin");
        let (first, waited) = begin(&part(&path), &AtomicBool::new(false), &|_| ()).unwrap();
        assert!(!waited);
        let mut second = Fetch::start(set, dir.clone(), Instant::now());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(second.poll(Instant::now()), None);
        assert_eq!(asked.lock().unwrap().len(), 0, "it leaves the file alone");
        // The first one is done.
        fs::write(&path, content("big.bin")).unwrap();
        fs::remove_file(part(&path)).unwrap();
        drop(first);
        let end = Instant::now() + Duration::from_secs(20);
        let result = loop {
            if let Some(result) = second.poll(Instant::now()) {
                break result;
            }
            assert!(Instant::now() < end, "it never ended");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(result, Ok(()));
        assert_eq!(there(&dir), ["voices/big.bin"]);
        assert_eq!(asked.lock().unwrap().len(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_can_be_stopped_and_doesnt_wait_forever() {
        let (address, _) = server(Does::Sleeps);
        let (set, dir) = (set(address, &["big.bin"]), models("slow"));
        let start = Instant::now();
        let mut fetch = Fetch::start(set, dir.clone(), start);
        assert_eq!(fetch.poll(start + SILENCE / 2), None);
        let late = fetch.poll(start + SILENCE);
        assert_eq!(late, Some(Err(about(NOT_REACHED, set))));
        // The thread has heard of it, long before the server says anything.
        let end = Instant::now() + Duration::from_secs(3);
        while Arc::strong_count(&fetch.stop) > 1 {
            assert!(Instant::now() < end, "it goes on");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
