//! A few threads for work that may take a moment: PhotoKit's synchronous requests, its asynchronous
//! ones (starting one can stall on the system's photo service too), and turning pictures into our
//! pixels. The main thread and the decode pool never do any of it.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    closed: bool,
}

/// Jobs run in the order they came. The library fetcher only has a dozen requests out at a time, so
/// the line stays short.
pub struct Workers(Arc<(Mutex<Queue>, Condvar)>);

impl Workers {
    pub fn new(threads: usize) -> Self {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for _ in 0..threads {
            let shared = shared.clone();
            let _ = std::thread::Builder::new()
                .name("blaze-photos".into())
                .spawn(move || work(&shared));
        }
        Self(shared)
    }

    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        let (queue, ready) = &*self.0;
        let mut q = queue.lock().unwrap();
        if !q.closed {
            q.jobs.push_back(Box::new(job));
            ready.notify_one();
        }
    }
}

/// Closing the library drops what's still in line and lets the threads end by themselves. It never
/// waits for one: a request can be stuck in the system's photo service for good.
impl Drop for Workers {
    fn drop(&mut self) {
        let (queue, ready) = &*self.0;
        let mut q = queue.lock().unwrap();
        q.closed = true;
        q.jobs.clear();
        ready.notify_all();
    }
}

fn work(shared: &(Mutex<Queue>, Condvar)) {
    let (queue, ready) = shared;
    loop {
        let job = {
            let mut q = queue.lock().unwrap();
            loop {
                if let Some(job) = q.jobs.pop_front() {
                    break job;
                }
                if q.closed {
                    return;
                }
                q = ready.wait(q).unwrap();
            }
        };
        job();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    #[test]
    fn a_stuck_job_holds_up_neither_the_others_nor_closing() {
        let workers = Workers::new(3);
        let (stuck_tx, stuck_rx) = channel::<()>();
        workers.run(move || {
            let _ = stuck_rx.recv();
        });
        let (tx, rx) = channel();
        for i in 0..50 {
            let tx = tx.clone();
            workers.run(move || tx.send(i).unwrap());
        }
        let mut got: Vec<i32> = (0..50)
            .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        got.sort_unstable();
        assert_eq!(got, (0..50).collect::<Vec<_>>());
        let t = Instant::now();
        drop(workers);
        assert!(t.elapsed() < Duration::from_secs(1));
        drop(stuck_tx);
    }

    #[test]
    fn what_was_still_in_line_is_dropped_on_closing() {
        let workers = Workers::new(1);
        let (gate_tx, gate_rx) = channel::<()>();
        let (tx, rx) = channel();
        workers.run(move || {
            let _ = gate_rx.recv();
        });
        workers.run(move || tx.send(()).unwrap());
        drop(workers);
        drop(gate_tx);
        // Its sender is gone with it, and nothing was sent.
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err());
    }
}
