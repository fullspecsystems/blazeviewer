//! Opening the Mac's Photos library (task #88): asking for access, and handing the library to the
//! core. The pictures and albums are `blaze-photos`' job.
//!
//! macOS asks its question only after someone chose Open Photos Library, never on the way to
//! something else.

use blaze_app_core::background::OpId;
use blaze_photos::Access;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

/// Gets the window's attention from any thread: pictures and albums come on PhotoKit's threads, and
/// the frame pump may be asleep.
#[derive(Default)]
pub(crate) struct Waker {
    /// The host's `extern "C" fn()`, 0 before there is one.
    call: AtomicUsize,
    /// It has been called, and the pump hasn't come round yet.
    asked: AtomicBool,
}

impl Waker {
    pub(crate) fn set(&self, call: usize) {
        self.call.store(call, Ordering::Release);
        self.asked.store(false, Ordering::Release);
    }

    pub(crate) fn wake(&self) {
        let call = self.call.load(Ordering::Acquire);
        if call == 0 || self.asked.swap(true, Ordering::AcqRel) {
            return;
        }
        // SAFETY: only `set` stores a number here, and the host passes a plain C function that
        // lives as long as the app and may be called from any thread.
        let call: extern "C" fn() = unsafe { std::mem::transmute(call) };
        call();
    }

    /// The pump is running: whatever comes from now on has to wake it again.
    pub(crate) fn heard(&self) {
        self.asked.store(false, Ordering::Release);
    }
}

/// What to do when someone wants to see their library.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Open,
    /// The system's question is up. The answer comes later.
    Wait,
    /// Tell them where to allow it. The name of the host's dialog.
    Explain(&'static str),
}

/// The system's question, while nobody has answered it.
#[derive(Default)]
pub(crate) struct Asking {
    answer: Option<Receiver<Access>>,
    /// What was opened last when someone asked for their library.
    after: Option<OpId>,
}

impl Asking {
    pub(crate) fn start(&mut self, waker: &Arc<Waker>, latest: OpId) -> Next {
        self.after = Some(latest);
        self.next(access(), |answer| {
            let waker = waker.clone();
            ask(move |access| {
                let _ = answer.send(access);
                waker.wake();
            });
        })
    }

    fn next(&mut self, now: Access, ask: impl FnOnce(std::sync::mpsc::Sender<Access>)) -> Next {
        match now {
            Access::Allowed => Next::Open,
            Access::Denied => Next::Explain("photos_denied"),
            Access::Restricted => Next::Explain("photos_restricted"),
            Access::NotAsked => {
                if self.answer.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.answer = Some(rx);
                    ask(tx);
                }
                Next::Wait
            }
        }
    }

    /// The answer, once. It counts for nothing when something else was opened while the question
    /// was up: whatever someone opened last is what they get.
    pub(crate) fn poll(&mut self, latest: OpId) -> Option<Access> {
        let answer = match self.answer.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Ok(access) => Some(access),
            Err(TryRecvError::Disconnected) => None,
        };
        self.answer = None;
        answer.filter(|_| self.after == Some(latest))
    }
}

/// Tests never touch the Photos library of whoever runs them.
#[cfg(test)]
fn access() -> Access {
    Access::Denied
}
#[cfg(test)]
fn ask(_: impl Fn(Access) + Send + 'static) {}
#[cfg(not(test))]
use blaze_photos::{access, ask_for_access as ask};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static CALLS: AtomicU32 = AtomicU32::new(0);
    extern "C" fn called() {
        CALLS.fetch_add(1, Ordering::Relaxed);
    }

    #[test]
    fn a_burst_of_pictures_wakes_the_window_once() {
        let calls = || CALLS.load(Ordering::Relaxed);
        let w = Waker::default();
        w.wake(); // nobody to call yet
        w.set(called as extern "C" fn() as usize);
        for _ in 0..5 {
            w.wake();
        }
        assert_eq!(calls(), 1);
        w.heard();
        w.wake();
        assert_eq!(calls(), 2);
    }

    #[test]
    fn it_asks_once_and_hears_the_answer_once() {
        let mut ops = blaze_app_core::background::BackgroundOps::new();
        let now = ops.latest();
        let mut asking = Asking {
            after: Some(now),
            ..Default::default()
        };
        let mut sent = None;
        assert_eq!(
            asking.next(Access::NotAsked, |tx| sent = Some(tx)),
            Next::Wait
        );
        let again = asking.next(Access::NotAsked, |_| panic!("the question is already up"));
        assert_eq!((again, asking.poll(now)), (Next::Wait, None));
        sent.unwrap().send(Access::Allowed).unwrap();
        assert_eq!(
            (asking.poll(now), asking.poll(now)),
            (Some(Access::Allowed), None)
        );
        let explain = Next::Explain("photos_denied");
        assert_eq!(asking.next(Access::Denied, |_| panic!()), explain);
        assert_eq!(asking.next(Access::Allowed, |_| panic!()), Next::Open);
        // The system went away without an answer: the next click asks again.
        asking.next(Access::NotAsked, drop);
        assert_eq!(asking.poll(now), None);
        let mut asked = false;
        asking.next(Access::NotAsked, |_| asked = true);
        assert!(asked);
        // Something else was opened while the question was up.
        let mut sent = None;
        asking.answer = None;
        asking.next(Access::NotAsked, |tx| sent = Some(tx));
        let folder = blaze_app_core::background::OpKind::DirScan;
        ops.begin(folder, std::time::Instant::now());
        sent.unwrap().send(Access::Allowed).unwrap();
        assert_eq!(asking.poll(ops.latest()), None);
        assert!(asking.answer.is_none(), "answered all the same");
    }
}
