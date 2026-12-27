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

/// Where something is, going by its path alone. Asking the system about a dead share takes as long as the share does. A
/// folder that's really a link to a share counts as being here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// The disk this computer started from.
    Here,
    /// Another one, or a share.
    Drive(PathBuf),
    /// No file at all, only a source of its own.
    Other(usize),
}

impl Place {
    pub fn of(path: &Path) -> Place {
        let mut parts = path.components();
        if let Some(Component::Prefix(prefix)) = parts.next() {
            return match prefix.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) if is_system_drive(d) => Place::Here,
                _ => Place::Drive(PathBuf::from(prefix.as_os_str().to_ascii_lowercase())),
            };
        }
        let names: Vec<&str> = parts
            .map(|c| c.as_os_str().to_str().unwrap_or(""))
            .collect();
        // Where each system puts the drives and shares it finds.
        let depth = match names[..] {
            ["Volumes" | "mnt" | "net", _, ..] => 2,
            ["media", _, _, ..] => 3,
            ["run", "media", _, _, ..] => 4,
            ["run", "user", _, "gvfs", _, ..] => 5,
            _ => return Place::Here,
        };
        Place::Drive(path.components().take(depth + 1).collect())
    }

    /// Where an item is read from: its own file, or the archive it's in.
    pub fn of_item(source: &Arc<dyn ItemSource>, item: usize) -> Place {
        match source.media_path(item).or_else(|| source.container()) {
            Some(file) => Place::of(file),
            None => Place::Other(Arc::as_ptr(source).cast::<()>() as usize),
        }
    }
}

fn is_system_drive(letter: u8) -> bool {
    let system = std::env::var_os("SystemDrive");
    let first = system.and_then(|d| d.to_str().and_then(|d| d.bytes().next()));
    letter.eq_ignore_ascii_case(&first.unwrap_or(b'C'))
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
        self.start(Waiting { place, off, job });
        true
    }

    fn start(&self, first: Waiting) {
        let (readers, place) = (self.clone(), first.place.clone());
        let thread = std::thread::Builder::new().name("reader".into());
        if thread.spawn(move || readers.work(first)).is_err() {
            // The job is gone, and whoever waits for it hears that.
            self.queue().done(&place);
        }
    }

    fn work(&self, mut now: Waiting) {
        loop {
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
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;

    fn drive(name: &str) -> Place {
        Place::Drive(name.into())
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
}
