//! The threads that ask the disk something while somebody waits: a photo's details (task #312) and the folders of the
//! tree (task #313).
//!
//! A drive that has stopped answering can hold on to a thread for minutes, and nothing can call that off. So there are
//! only a few of them, and one that's stuck counts for as long as it's stuck, whoever has given up on it. One place gets
//! no more than some of them, and one is always left for this computer's own disk. Then a dead share can't keep a photo
//! that's right here waiting.

use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use blaze_source::ItemSource;

/// Where something is, going by its path and the system's list of shares. Asking about the path itself takes as long as a
/// dead share does. A folder that's really a link to a share counts as being here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The disk this computer started from.
    Here,
    /// Another one, or a share.
    Drive(Arc<Path>),
    /// No file at all, only a source of its own.
    Other(usize),
}

impl Place {
    pub fn of(path: &Path) -> Place {
        #[cfg(test)]
        if let Some(drive) = path.ancestors().find(|p| p.ends_with(TEST_DRIVE)) {
            return Place::Drive(drive.into());
        }
        let mut parts = path.components();
        if let Some(Component::Prefix(prefix)) = parts.next() {
            let drive = match prefix.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) if is_system_drive(d) => {
                    return Place::Here
                }
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => format!("{}:", d as char),
                Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => format!(
                    r"\\{}\{}",
                    server.to_string_lossy(),
                    share.to_string_lossy()
                ),
                _ => prefix.as_os_str().to_string_lossy().into_owned(),
            };
            return Place::Drive(PathBuf::from(drive.to_lowercase()).into());
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if let Some(share) = shares::over(path) {
            return Place::Drive(share);
        }
        let mut names = [""; 5];
        for (name, part) in names.iter_mut().zip(parts) {
            *name = part.as_os_str().to_str().unwrap_or("?");
        }
        // Where each system puts the drives and shares it finds.
        let depth = match names {
            [_, "", ..] => return Place::Here,
            ["Volumes" | "mnt" | "net", ..] => 2,
            ["media", _, drive, ..] if !drive.is_empty() => 3,
            ["run", "media", _, drive, _] if !drive.is_empty() => 4,
            ["run", "user", _, "gvfs", share] if !share.is_empty() => 5,
            _ => return Place::Here,
        };
        let drive: PathBuf = path.components().take(depth + 1).collect();
        Place::Drive(drive.into())
    }

    /// Where a folder is, for whoever lists what's in it. The Mac asks people whether an app may look into some folders, and
    /// until they answer, whoever has asked waits. So those count as drives of their own, or nothing else on this computer
    /// could be listed meanwhile.
    pub fn to_list(folder: &Path) -> Place {
        #[cfg(target_os = "macos")]
        if let Some(own) = std::env::var_os("HOME").and_then(|h| guarded(Path::new(&h), folder)) {
            return Place::Drive(own.into());
        }
        Place::of(folder)
    }

    /// Where an item is read from: its own file, or the archive it's in. One that's unpacked already is in RAM.
    pub fn of_item(source: &Arc<dyn ItemSource>, item: usize) -> Place {
        let packed = || source.container().filter(|_| !source.in_ram(item));
        match source.media_path(item).or_else(packed) {
            Some(file) => Place::of(file),
            None => Place::Other(Arc::as_ptr(source).cast::<()>() as usize),
        }
    }

    /// Whether an item is read from a share: somebody else's disk over the network. There a question
    /// can take a trip again a moment after it was answered, and may never come back, while another
    /// drive of this computer answers the second time from memory. So what must not wait at all
    /// leaves a share alone altogether (the Mac's icon in the title bar, task #345).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn item_is_on_a_share(source: &Arc<dyn ItemSource>, item: usize) -> bool {
        let packed = || source.container().filter(|_| !source.in_ram(item));
        let file = source.media_path(item).or_else(packed);
        file.is_some_and(Place::is_on_a_share)
    }

    /// Whether `path` is on a share, going by the system's list of them like [`Place::of`].
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn is_on_a_share(path: &Path) -> bool {
        #[cfg(test)]
        if path.ancestors().any(|p| p.ends_with(TEST_SHARE)) {
            return true;
        }
        shares::over(path).is_some()
    }
}

/// The folder around `path` that the Mac guards by itself, or that belongs to a cloud drive. Music and Movies have the libraries of Apple's Music and TV. macOS 27
/// once asked about "Apple Music" when Next Folder had listed Movies, and nothing else under these two had been touched (Fabio, 2026-12-30).
pub(crate) fn guarded(home: &Path, path: &Path) -> Option<PathBuf> {
    let inside = path.strip_prefix(home).ok()?;
    let mut parts = inside
        .components()
        .map(|c| c.as_os_str().to_str().unwrap_or(""));
    let depth = match (parts.next()?, parts.next(), parts.next()) {
        ("Desktop" | "Documents" | "Downloads" | "Movies" | "Music", ..) => 1,
        ("Library", Some("Mobile Documents"), _) => 2,
        ("Library", Some("CloudStorage"), Some(_)) => 3,
        _ => return None,
    };
    Some(home.join(inside.components().take(depth).collect::<PathBuf>()))
}

fn is_system_drive(letter: u8) -> bool {
    static SYSTEM: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    let system = SYSTEM.get_or_init(|| {
        let system = std::env::var_os("SystemDrive");
        let first = system.and_then(|d| d.to_str().and_then(|d| d.bytes().next()));
        first.unwrap_or(b'C')
    });
    letter.eq_ignore_ascii_case(system)
}

/// Shares can be anywhere, such as `/srv/photos`. The system has a list of them, which it gives without asking any.
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod shares {
    use super::*;
    use std::time::{Duration, Instant};

    /// How long the list is good for.
    pub(super) const FRESH: Duration = Duration::from_secs(5);

    type Known = Option<(Instant, Vec<Arc<Path>>)>;

    pub(super) fn known() -> MutexGuard<'static, Known> {
        static KNOWN: Mutex<Known> = Mutex::new(None);
        KNOWN.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ask for the list if it's older than that. It takes about 0.1 ms, and nobody waits for it meanwhile.
    pub(super) fn refresh(most: Duration) {
        let old = known().as_mut().is_none_or(|(at, _)| {
            let old = at.elapsed() > most;
            if old {
                *at = Instant::now(); // it's ours to do now, and nobody else's
            }
            old
        });
        if old {
            let list = listed();
            *known() = Some((Instant::now(), list));
        }
    }

    /// The share that `path` is on, going by the last list.
    pub(super) fn over(path: &Path) -> Option<Arc<Path>> {
        if known().is_none() {
            refresh(FRESH); // nobody has asked yet
        }
        innermost(&known().as_ref()?.1, path)
    }

    pub(super) fn innermost(shares: &[Arc<Path>], path: &Path) -> Option<Arc<Path>> {
        let over = shares.iter().filter(|s| path.starts_with(s));
        over.max_by_key(|s| s.as_os_str().len()).cloned()
    }

    #[cfg(target_os = "macos")]
    fn listed() -> Vec<Arc<Path>> {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: with no buffer it only counts.
        let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        let mut all: Vec<libc::statfs> = Vec::with_capacity(count.max(0) as usize + 4);
        let size = all.capacity() * std::mem::size_of::<libc::statfs>();
        // SAFETY: it writes no more than `size` bytes, and says how many of them it has filled in.
        unsafe {
            let filled = libc::getfsstat(all.as_mut_ptr(), size as libc::c_int, libc::MNT_NOWAIT);
            all.set_len((filled.max(0) as usize).min(all.capacity()));
        }
        let shares = all
            .iter()
            .filter(|s| s.f_flags & libc::MNT_LOCAL as u32 == 0);
        let at = shares.map(|s| {
            // SAFETY: the system ends the name with a zero.
            let name = unsafe { std::ffi::CStr::from_ptr(s.f_mntonname.as_ptr()) };
            Path::new(std::ffi::OsStr::from_bytes(name.to_bytes())).into()
        });
        at.filter(|at: &Arc<Path>| at.parent().is_some()).collect()
    }

    #[cfg(target_os = "linux")]
    fn listed() -> Vec<Arc<Path>> {
        std::fs::read("/proc/self/mounts").map_or_else(|_| Vec::new(), |list| of_linux(&list))
    }

    /// One line for each: what's there, where, its kind, and more. Odd characters are written as `\040`.
    #[cfg(any(target_os = "linux", test))]
    pub(super) fn of_linux(list: &[u8]) -> Vec<Arc<Path>> {
        use std::os::unix::ffi::OsStrExt;
        const KINDS: [&[u8]; 9] = [
            b"nfs", b"nfs4", b"cifs", b"smb3", b"smbfs", b"9p", b"ceph", b"afs", b"davfs",
        ];
        let share = |line: &[u8]| {
            let mut parts = line.split(|&b| b == b' ');
            let (at, kind) = (parts.nth(1)?, parts.next()?);
            // This one has a folder for each share, and those have a rule of their own.
            let several = kind == b"fuse.gvfsd-fuse" || kind == b"fuse.portal";
            let away = KINDS.contains(&kind) || (kind.starts_with(b"fuse.") && !several);
            if !away || at == b"/" {
                return None;
            }
            let (mut name, mut rest) = (Vec::new(), at);
            while let Some((&b, after)) = rest.split_first() {
                let code = after.get(..3).filter(|_| b == b'\\');
                let code =
                    code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 8).ok());
                name.push(code.unwrap_or(b));
                rest = if code.is_some() { &after[3..] } else { after };
            }
            Some(Path::new(std::ffi::OsStr::from_bytes(&name)).into())
        };
        list.split(|&b| b == b'\n').filter_map(share).collect()
    }
}

/// Whoever is on a worker does this before a job, so that [`Place::of`] knows without asking.
pub(crate) fn look_for_shares() {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    shares::refresh(shares::FRESH);
}

/// The same before something is opened, on whatever thread that is: the share can have been connected a moment ago, and the
/// system tells without asking it.
pub(crate) fn look_for_new_shares() {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    shares::refresh(std::time::Duration::ZERO);
}

/// A path on another drive, for tests. No such drive is there, so whoever asks hears that at once.
#[cfg(test)]
pub(crate) fn elsewhere(name: &str) -> PathBuf {
    let drive = if cfg!(windows) {
        r"Q:\"
    } else {
        "/Volumes/Blaze Test Share"
    };
    let path = Path::new(drive).join(name);
    assert_ne!(Place::of(&path), Place::Here);
    path
}

/// A folder with this name counts as another drive in tests.
#[cfg(test)]
const TEST_DRIVE: &str = "Blaze Test Drive";

/// And one with this name as a share, for [`Place::is_on_a_share`].
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
const TEST_SHARE: &str = "Blaze Test Share Folder";

/// Another drive that does answer, with these files on it. It's gone when the first one is dropped.
#[cfg(test)]
pub(crate) fn drive_with(files: &[&str]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let drive = dir.path().join(TEST_DRIVE);
    let paths: Vec<PathBuf> = files.iter().map(|f| drive.join(f)).collect();
    for path in &paths {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        assert_eq!(Place::of(path), Place::Drive(drive.as_path().into()));
    }
    (dir, paths)
}

type Job = Box<dyn FnOnce() + Send>;

struct Waiting {
    place: Place,
    /// Nobody wants it any more.
    off: Arc<AtomicBool>,
    job: Job,
}

#[derive(Default)]
struct Queue {
    waiting: Vec<Waiting>,
    /// Where each thread is reading, whether or not it will ever come back.
    running: Vec<Place>,
}

impl Queue {
    fn has_room(&self, place: &Place) -> bool {
        let there = self.running.iter().filter(|p| *p == place).count();
        let away = self.running.iter().filter(|p| **p != Place::Here).count();
        self.running.len() < Readers::MOST
            && there < Readers::IN_ONE_PLACE
            && (*place == Place::Here || away < Readers::MOST - 1)
    }

    /// The newest job there's room for. It's what somebody is looking at.
    fn next(&mut self) -> Option<Waiting> {
        self.waiting.retain(|w| !w.off.load(Ordering::Relaxed));
        let at = (self.waiting.iter()).rposition(|w| self.has_room(&w.place))?;
        let next = self.waiting.remove(at);
        self.running.push(next.place.clone());
        Some(next)
    }

    fn done(&mut self, place: &Place) {
        if let Some(at) = self.running.iter().position(|p| p == place) {
            self.running.swap_remove(at);
        }
    }
}

/// A few threads, and what waits for one.
#[derive(Clone, Default)]
pub struct Readers(Arc<Mutex<Queue>>);

impl Readers {
    /// The most threads at once, with those that are stuck.
    pub const MOST: usize = 4;
    /// The most of them for one drive, share or source.
    pub const IN_ONE_PLACE: usize = 2;

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Run `job` on one of the threads, as soon as there's one for this place. It's dropped instead if `off` says so by
    /// then. A job that has begun has to look at `off` by itself.
    pub fn run(&self, place: Place, off: Arc<AtomicBool>, job: impl FnOnce() + Send + 'static) {
        let mut queue = self.queue();
        let job = Box::new(job);
        queue.waiting.push(Waiting { place, off, job });
        let first = queue.next();
        drop(queue);
        if let Some(first) = first {
            self.start(first);
        }
    }

    /// Run `job` if there's a thread for this place right now. `false`: there's none, and the job is gone. For somebody who
    /// has many of them and knows best which one is next.
    pub fn run_now(&self, place: Place, job: impl FnOnce() + Send + 'static) -> bool {
        let mut queue = self.queue();
        if !queue.has_room(&place) {
            return false;
        }
        queue.running.push(place.clone());
        drop(queue);
        let (off, job) = (Default::default(), Box::new(job));
        self.start(Waiting { place, off, job })
    }

    /// Ask something small and wait for the answer, but no longer than `most`. `None`: it hasn't come.
    pub fn answer_within<T: Send + 'static>(
        &self,
        place: Place,
        most: std::time::Duration,
        ask: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        self.run(place, Arc::clone(&off), move || {
            let _ = tell.send(ask());
        });
        let answer = answer.recv_timeout(most).ok();
        off.store(true, Ordering::Relaxed);
        answer
    }

    /// `false`: the system has no thread to give.
    fn start(&self, first: Waiting) -> bool {
        let (readers, place) = (self.clone(), first.place.clone());
        let thread = std::thread::Builder::new().name("reader".into());
        let begun = thread.spawn(move || readers.work(first)).is_ok();
        if !begun {
            // The job is gone, and whoever waits for it hears that.
            self.queue().done(&place);
        }
        begun
    }

    fn work(&self, mut now: Waiting) {
        loop {
            look_for_shares();
            // One that trips over a broken file never answers, which is an answer, too.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(now.job));
            let mut queue = self.queue();
            queue.done(&now.place);
            match queue.next() {
                Some(next) => now = next,
                None => return,
            }
        }
    }

    /// How many threads there are now.
    #[cfg(test)]
    pub(crate) fn threads(&self) -> usize {
        self.queue().running.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_the_mac_asks_about_holds_up_no_other() {
        let home = Path::new("/Users/me");
        // As paths, not as text: Windows writes them with other slashes.
        let guards = |path: &str| guarded(home, Path::new(path));
        for (path, own) in [
            ("/Users/me/Desktop", Some("/Users/me/Desktop")),
            ("/Users/me/Documents/2025/May", Some("/Users/me/Documents")),
            ("/Users/me/Downloads/", Some("/Users/me/Downloads")),
            ("/Users/me/Movies", Some("/Users/me/Movies")),
            ("/Users/me/Music/Album/CD 1", Some("/Users/me/Music")),
            (
                "/Users/me/Library/Mobile Documents/x/y",
                Some("/Users/me/Library/Mobile Documents"),
            ),
            (
                "/Users/me/Library/CloudStorage/Box/a",
                Some("/Users/me/Library/CloudStorage/Box"),
            ),
            ("/Users/me/Library/CloudStorage", None),
            ("/Users/me/Library", None),
            ("/Users/me/Pictures/Desktop", None),
            ("/Users/me", None),
            ("/Users/you/Desktop", None),
        ] {
            assert_eq!(guards(path), own.map(PathBuf::from), "{path}");
        }
        // Two that wait there leave room for the rest of this computer.
        let readers = Readers::default();
        let (open, gate) = channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        let desktop = Place::Drive(Path::new("/Users/me/Desktop").into());
        for _ in 0..2 {
            let gate = gate.clone();
            assert!(readers.run_now(desktop.clone(), move || _ = gate.lock().unwrap().recv()));
        }
        assert!(!readers.run_now(desktop, || {}));
        let answer = readers.answer_within(Place::Here, Duration::from_secs(5), || 7);
        assert_eq!(answer, Some(7));
        drop(open);
    }
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;

    #[test]
    fn a_small_question_isnt_waited_for_forever() {
        let (readers, dead) = (Readers::default(), drive("/Volumes/dead"));
        let ask = |ask: Box<dyn FnOnce() -> u8 + Send>, most| {
            readers.answer_within(dead.clone(), Duration::from_millis(most), ask)
        };
        assert_eq!(ask(Box::new(|| 7), 5_000), Some(7));
        let (go, gate) = channel::<()>();
        let stuck = Box::new(move || gate.recv().map_or(1, |()| 2));
        assert_eq!(ask(stuck, 20), None);
        assert_eq!(readers.threads(), 1, "it counts until it's back");
        drop(go);
    }

    fn drive(name: &str) -> Place {
        Place::Drive(Path::new(name).into())
    }

    /// Jobs that wait until they're told to go on.
    struct Bench {
        readers: Readers,
        began: (Sender<usize>, Receiver<usize>),
        gates: Vec<Sender<()>>,
        offs: Vec<Arc<AtomicBool>>,
    }

    impl Bench {
        fn new() -> Self {
            Bench {
                readers: Readers::default(),
                began: channel(),
                gates: Vec::new(),
                offs: Vec::new(),
            }
        }

        /// Number of the job.
        fn job(&mut self, place: Place) -> usize {
            let (n, began) = (self.gates.len(), self.began.0.clone());
            let ((gate, wait), off) = (channel::<()>(), Arc::new(AtomicBool::new(false)));
            self.readers.run(place, Arc::clone(&off), move || {
                let _ = began.send(n);
                let _ = wait.recv();
            });
            self.gates.push(gate);
            self.offs.push(off);
            n
        }

        fn begins(&self) -> Option<usize> {
            self.began.1.recv_timeout(Duration::from_secs(5)).ok()
        }

        /// The next two, which begin on two threads, so in any order.
        fn two_begin(&self) -> [Option<usize>; 2] {
            let mut two = [self.begins(), self.begins()];
            two.sort();
            two
        }

        /// Nobody new. The queue decides that at once, so there's nothing to wait for.
        fn nobody_begins(&self) -> bool {
            self.began
                .1
                .recv_timeout(Duration::from_millis(30))
                .is_err()
        }

        fn finish(&self, job: usize) {
            let _ = self.gates[job].send(());
        }
    }

    /// Three reads of a share that doesn't answer took all three threads there were, and the next photo, on the
    /// computer's own disk, waited for as long as the share did.
    #[test]
    fn a_dead_share_leaves_room_for_everybody_else() {
        let mut bench = Bench::new();
        for _ in 0..10 {
            bench.job(drive("/Volumes/dead"));
        }
        assert_eq!(bench.two_begin(), [Some(0), Some(1)]);
        assert!(bench.nobody_begins(), "no more than two there");
        let stick = bench.job(drive("/Volumes/stick"));
        assert_eq!(bench.begins(), Some(stick));
        // Two dead shares at once, and still one is left for the disk that's here.
        bench.job(drive("/Volumes/stick"));
        assert!(bench.nobody_begins());
        let here = bench.job(Place::Here);
        assert_eq!(bench.begins(), Some(here));
        assert_eq!(bench.readers.threads(), Readers::MOST);
        bench.job(Place::Here);
        assert!(bench.nobody_begins(), "that's all of them");
    }

    #[test]
    fn the_newest_goes_first_and_whats_off_never_begins() {
        let mut bench = Bench::new();
        let jobs: Vec<_> = (0..5).map(|_| bench.job(drive("/mnt/slow"))).collect();
        assert_eq!(bench.two_begin(), [Some(0), Some(1)]);
        bench.offs[4].store(true, Ordering::Relaxed);
        // One that nobody wants any more still counts while it's stuck.
        bench.offs[0].store(true, Ordering::Relaxed);
        assert!(bench.nobody_begins());
        bench.finish(jobs[1]);
        assert_eq!(bench.begins(), Some(3));
        bench.finish(jobs[3]);
        assert_eq!(bench.begins(), Some(2));
        bench.finish(jobs[2]);
        bench.finish(jobs[0]);
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while bench.readers.threads() > 0 && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(bench.readers.threads(), 0, "and then they're gone");
    }

    /// However somebody writes it, a drive or share is the same one.
    #[cfg(windows)]
    #[test]
    fn a_windows_drive_has_several_spellings() {
        for (one, other) in [
            (r"Q:\a\b.jpg", r"\\?\q:\c.jpg"),
            (r"\\NAS\Photos\a.jpg", r"\\?\UNC\nas\photos\b\c.jpg"),
        ] {
            assert_eq!(Place::of(Path::new(one)), Place::of(Path::new(other)));
            assert_ne!(Place::of(Path::new(one)), Place::Here);
        }
        assert_eq!(
            Place::of(Path::new(r"\\?\C:\a")),
            Place::of(Path::new(r"c:\b"))
        );
    }

    /// A share is told from another drive of this computer: the first can stop answering at any
    /// moment, the second answers from memory once it has answered (task #345).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_share_is_told_from_another_drive() {
        let share = Path::new("/somewhere").join(TEST_SHARE).join("a.jpg");
        assert!(Place::is_on_a_share(&share));
        let dir = tempfile::tempdir().unwrap();
        let drive = dir.path().join(TEST_DRIVE).join("a.jpg");
        assert_ne!(Place::of(&drive), Place::Here);
        assert!(!Place::is_on_a_share(&drive));
        assert!(!Place::is_on_a_share(dir.path()));
    }

    /// Codex's finding: a share can be anywhere, and `/srv/photos` counted as this computer's own disk.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_share_is_one_wherever_it_is() {
        let list = b"/dev/sda1 / ext4 rw 0 0\nproc /proc proc rw 0 0\n\
            nas:/p /srv/photos nfs4 rw 0 0\n//nas/b /home/me/My\\040share cifs rw 0 0\n\
            me@nas: /srv/photos/more fuse.sshfs rw 0 0\n/dev/sdb1 /data fuseblk rw 0 0\n\
            nas:/root / nfs rw 0 0\nbroken\n\
            gvfsd-fuse /run/user/1000/gvfs fuse.gvfsd-fuse rw 0 0\n";
        let known = shares::of_linux(list);
        let over = |path: &str| {
            let share = shares::innermost(&known, Path::new(path));
            share.map(|s| s.to_str().unwrap().to_string())
        };
        assert_eq!(over("/srv/photos/a.jpg").as_deref(), Some("/srv/photos"));
        let inner = "/srv/photos/more";
        assert_eq!(over("/srv/photos/more/a.jpg").as_deref(), Some(inner));
        let odd = "/home/me/My share";
        assert_eq!(over("/home/me/My share/a/b.jpg").as_deref(), Some(odd));
        let desktops = "/run/user/1000/gvfs/smb-share:server=nas,share=p/a.jpg";
        for here in [
            "/srv/photosynthesis/a",
            "/data/a",
            "/a",
            "/home/me/a",
            desktops,
        ] {
            assert_eq!(over(here), None, "{here}");
        }
        // And this computer's list can be read, whatever is in it.
        look_for_shares();
        assert_eq!(shares::over(Path::new("/")), None);
    }

    /// An archive that's unpacked in RAM has nothing to do with the share it came from, and one that isn't has.
    #[test]
    fn an_archives_items_are_where_they_are_read_from() {
        struct Packed(bool);
        impl ItemSource for Packed {
            fn len(&self) -> usize {
                1
            }
            fn name(&self, _: usize) -> &str {
                "a.jpg"
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                unreachable!()
            }
            fn container(&self) -> Option<&Path> {
                Some(Path::new("/mnt/nas/book.rar"))
            }
            fn in_ram(&self, _: usize) -> bool {
                self.0
            }
        }
        let place = |in_ram| Place::of_item(&(Arc::new(Packed(in_ram)) as Arc<dyn ItemSource>), 0);
        #[cfg(not(windows))]
        assert_eq!(place(false), drive("/mnt/nas"));
        assert!(matches!(place(true), Place::Other(_)));
    }

    /// The folder tree has its own list of what's next, and asks again.
    #[test]
    fn a_job_that_has_to_begin_now_or_never() {
        let mut bench = Bench::new();
        let (first, _) = (bench.job(drive("/mnt/slow")), bench.job(drive("/mnt/slow")));
        assert_eq!(bench.two_begin(), [Some(0), Some(1)]);
        let (ran, runs) = channel();
        let try_it = |place: Place| {
            let ran = ran.clone();
            bench.readers.run_now(place, move || {
                let _ = ran.send(());
            })
        };
        assert!(!try_it(drive("/mnt/slow")));
        assert!(try_it(Place::Here), "there's room elsewhere");
        assert!(runs.recv_timeout(Duration::from_secs(5)).is_ok());
        bench.finish(first);
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !try_it(drive("/mnt/slow")) && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(runs.recv_timeout(Duration::from_secs(5)).is_ok());
        assert!(
            runs.try_recv().is_err(),
            "the one that was turned away never ran"
        );
    }

    #[test]
    fn a_job_that_panics_gives_its_thread_back() {
        let (readers, ran) = (Readers::default(), Arc::new(AtomicUsize::new(0)));
        for _ in 0..20 {
            let ran = Arc::clone(&ran);
            readers.run(Place::Here, Default::default(), move || {
                ran.fetch_add(1, Ordering::SeqCst);
                std::panic::resume_unwind(Box::new("a broken file"));
            });
        }
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while readers.threads() > 0 && std::time::Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!((ran.load(Ordering::SeqCst), readers.threads()), (20, 0));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_says_where_it_is() {
        let of = |p: &str| Place::of(Path::new(p));
        assert_eq!(of("/Users/me/a.jpg"), Place::Here);
        assert_eq!(of("/Volumes/NAS/b/a.jpg"), drive("/Volumes/NAS"));
        assert_eq!(of("/mnt/nas/a.jpg"), of("/mnt/nas/c/d.jpg"));
        assert_ne!(of("/Volumes/NAS/a.jpg"), of("/Volumes/Stick/a.jpg"));
        assert_eq!(
            of("/run/media/me/Stick/a.jpg"),
            drive("/run/media/me/Stick")
        );
        assert_eq!(of("/media/me/Stick/a.jpg"), drive("/media/me/Stick"));
        assert_eq!(
            of("/run/user/1000/gvfs/smb-share:server=nas/a.jpg"),
            drive("/run/user/1000/gvfs/smb-share:server=nas")
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_path_says_where_it_is() {
        let of = |p: &str| Place::of(Path::new(p));
        let system = std::env::var("SystemDrive").unwrap_or("C:".into());
        assert_eq!(of(&format!(r"{system}\Users\me\a.jpg")), Place::Here);
        assert_eq!(of(r"\\nas\photos\a.jpg"), of(r"\\NAS\Photos\b\c.jpg"));
        assert_ne!(of(r"\\nas\photos\a.jpg"), of(r"\\nas\films\a.jpg"));
        assert_ne!(of(r"Q:\a.jpg"), Place::Here);
        assert_ne!(of(r"Q:\a.jpg"), of(r"R:\a.jpg"));
    }

    /// A share that was connected a moment ago is one at once, for whoever opens something from it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_list_of_shares_is_new_when_something_is_opened() {
        look_for_shares();
        let before = shares::known().as_ref().unwrap().0;
        look_for_new_shares();
        assert!(shares::known().as_ref().unwrap().0 > before);
    }
}
