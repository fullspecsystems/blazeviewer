//! A few threads for work that may take a moment: PhotoKit's synchronous requests, its asynchronous
//! ones (starting one can stall on the system's photo service too), and turning pictures into our
//! pixels. The main thread and the decode pool never do any of it.
//!
//! Work that can get stuck for different reasons goes to different [`Workers`], or one kind would
//! hold up the others.

use objc2::rc::autoreleasepool;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

type Job = Box<dyn FnOnce() + Send>;

/// What happens to the jobs still in line when the library closes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OnClose {
    Drop,
    /// For telling PhotoKit to stop: a download nobody told would go on.
    Finish,
}

#[derive(Default)]
struct Queue {
    /// Each with the token of the request it's for.
    jobs: VecDeque<(u64, Job)>,
    closed: bool,
}

/// Jobs run in the order they came. [`forget`](Self::forget) keeps the line as short as the list of
/// requests that are out.
pub struct Workers {
    shared: Arc<(Mutex<Queue>, Condvar)>,
    on_close: OnClose,
}

/// A job never runs with the lock held, so there's nothing half done behind a poisoned one.
pub(crate) fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Workers {
    pub fn new(threads: usize, on_close: OnClose) -> Self {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for _ in 0..threads {
            let shared = shared.clone();
            let _ = std::thread::Builder::new()
                .name("blaze-photos".into())
                .spawn(move || work(&shared));
        }
        Self { shared, on_close }
    }

    pub fn run(&self, token: u64, job: impl FnOnce() + Send + 'static) {
        let (queue, ready) = &*self.shared;
        lock(queue).jobs.push_back((token, Box::new(job)));
        ready.notify_one();
    }

    /// How many jobs are still in line.
    pub fn waiting(&self) -> usize {
        lock(&self.shared.0).jobs.len()
    }

    /// Take what's still in line for a request out of it.
    pub fn forget(&self, token: u64) {
        let (queue, _) = &*self.shared;
        // Dropped after the lock is let go: a job can own the last piece of something large.
        let _gone: VecDeque<_> = {
            let mut q = lock(queue);
            let jobs = std::mem::take(&mut q.jobs);
            let (gone, stay) = jobs.into_iter().partition(|(t, _)| *t == token);
            q.jobs = stay;
            gone
        };
    }
}

/// Closing the library lets the threads end by themselves. It never waits for one: a request can be
/// stuck in the system's photo service for good.
impl Drop for Workers {
    fn drop(&mut self) {
        let (queue, ready) = &*self.shared;
        let mut q = lock(queue);
        q.closed = true;
        let _gone = match self.on_close {
            OnClose::Drop => std::mem::take(&mut q.jobs),
            OnClose::Finish => VecDeque::new(),
        };
        drop(q);
        ready.notify_all();
    }
}

fn work(shared: &(Mutex<Queue>, Condvar)) {
    let (queue, ready) = shared;
    loop {
        let job = {
            let mut q = lock(queue);
            loop {
                if let Some((_, job)) = q.jobs.pop_front() {
                    break job;
                }
                if q.closed {
                    return;
                }
                q = ready.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
        };
        // A Rust thread has no autorelease pool of its own. And one bad picture may cost its own
        // request, which the fetcher gives up on, but not the thread.
        let _ = catch_unwind(AssertUnwindSafe(|| autoreleasepool(|_| job())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver};
    use std::time::{Duration, Instant};

    const SOON: Duration = Duration::from_secs(5);

    /// One worker, kept busy until the sender goes.
    fn busy(on_close: OnClose) -> (Workers, std::sync::mpsc::Sender<()>) {
        let workers = Workers::new(1, on_close);
        let (gate, wait) = channel::<()>();
        let (started, has_started) = channel();
        workers.run(0, move || {
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        has_started.recv_timeout(SOON).unwrap();
        (workers, gate)
    }

    fn reports(workers: &Workers, tokens: &[u64]) -> Receiver<u64> {
        let (tx, rx) = channel();
        for &t in tokens {
            let tx = tx.clone();
            workers.run(t, move || tx.send(t).unwrap());
        }
        rx
    }

    #[test]
    fn a_stuck_job_holds_up_neither_the_others_nor_closing() {
        let workers = Workers::new(3, OnClose::Drop);
        let (stuck, wait) = channel::<()>();
        workers.run(0, move || {
            let _ = wait.recv();
        });
        let all: Vec<u64> = (1..50).collect();
        let rx = reports(&workers, &all);
        let mut got: Vec<u64> = all.iter().map(|_| rx.recv_timeout(SOON).unwrap()).collect();
        got.sort_unstable();
        assert_eq!(got, all);
        let t = Instant::now();
        drop(workers);
        assert!(t.elapsed() < Duration::from_secs(1));
        drop(stuck);
    }

    #[test]
    fn what_was_still_in_line_is_dropped_on_closing() {
        let (workers, gate) = busy(OnClose::Drop);
        let rx = reports(&workers, &[1]);
        drop(workers);
        drop(gate);
        // Its sender is gone with it, and nothing was sent.
        assert!(rx.recv_timeout(SOON).is_err());
    }

    #[test]
    fn telling_photos_to_stop_still_happens_after_closing() {
        let (workers, gate) = busy(OnClose::Finish);
        let rx = reports(&workers, &[1, 2]);
        drop(workers);
        drop(gate);
        assert_eq!(rx.recv_timeout(SOON), Ok(1));
        assert_eq!(rx.recv_timeout(SOON), Ok(2));
        assert!(rx.recv_timeout(SOON).is_err(), "and then the thread ends");
    }

    #[test]
    fn a_cancelled_request_leaves_the_line() {
        let (workers, gate) = busy(OnClose::Drop);
        let rx = reports(&workers, &[1, 2, 1, 3]);
        assert_eq!(workers.waiting(), 4);
        workers.forget(1);
        assert_eq!(workers.waiting(), 2);
        drop(gate);
        assert_eq!(rx.recv_timeout(SOON), Ok(2));
        assert_eq!(rx.recv_timeout(SOON), Ok(3));
    }

    #[test]
    fn a_job_that_panics_doesnt_take_its_thread_along() {
        let workers = Workers::new(1, OnClose::Drop);
        workers.run(0, || std::panic::resume_unwind(Box::new("a bad picture")));
        let rx = reports(&workers, &[1]);
        assert_eq!(rx.recv_timeout(SOON), Ok(1));
    }
}
