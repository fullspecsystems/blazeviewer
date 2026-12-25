//! What kind of internet connection the Mac is on. Photos holds back its own downloads on a slow or
//! a metered one, but not those an app asks for, so Blaze has to look for itself.

use blaze_app_core::library_fetch::Connection;
use block2::{Block, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};

type Wake = Arc<dyn Fn() + Send + Sync>;

#[link(name = "Network", kind = "framework")]
extern "C" {
    /// Returns an object we own.
    fn nw_path_monitor_create() -> *mut AnyObject;
    fn nw_path_monitor_set_queue(monitor: NonNull<AnyObject>, queue: NonNull<AnyObject>);
    fn nw_path_monitor_set_update_handler(
        monitor: NonNull<AnyObject>,
        handler: &Block<dyn Fn(NonNull<AnyObject>)>,
    );
    fn nw_path_monitor_start(monitor: NonNull<AnyObject>);
    fn nw_path_monitor_cancel(monitor: NonNull<AnyObject>);
    fn nw_path_get_status(path: NonNull<AnyObject>) -> i32;
    fn nw_path_is_constrained(path: NonNull<AnyObject>) -> bool;
    fn nw_path_is_expensive(path: NonNull<AnyObject>) -> bool;
    fn dispatch_get_global_queue(identifier: isize, flags: usize) -> *mut AnyObject;
}

/// `nw_path_status_unsatisfied`: no way to the internet.
const UNSATISFIED: i32 = 2;

/// Follows the connection for as long as it's kept.
pub(crate) struct Watching {
    /// `None` until the system has said something.
    now: Arc<Mutex<Option<Connection>>>,
    wake: Arc<Mutex<Option<Wake>>>,
    monitor: Option<Retained<AnyObject>>,
}

// SAFETY: a path monitor may be used from any thread. After `start`, only cancelling and releasing it
// are left to do.
unsafe impl Send for Watching {}
unsafe impl Sync for Watching {}

impl Watching {
    pub(crate) fn start() -> Self {
        let now = Arc::new(Mutex::new(None));
        let wake: Arc<Mutex<Option<Wake>>> = Arc::default();
        let (seen, waker) = (now.clone(), wake.clone());
        let handler = RcBlock::new(move |path: NonNull<AnyObject>| {
            // SAFETY: the path is valid for as long as this call lasts.
            let (offline, low_data, metered) = unsafe {
                (
                    nw_path_get_status(path) == UNSATISFIED,
                    nw_path_is_constrained(path),
                    nw_path_is_expensive(path),
                )
            };
            let is = Some(match offline {
                true => Connection::Offline,
                false => rate(low_data, metered),
            });
            if std::mem::replace(&mut *seen.lock().unwrap(), is) != is {
                let wake = waker.lock().unwrap().clone();
                if let Some(wake) = wake {
                    wake();
                }
            }
        });
        // SAFETY: `create` hands over an object we own, or nothing. The global queue lives as long as
        // the process. The monitor copies the handler, whose contents may go to any thread. The queue
        // and the handler are set before `start`, as the header asks.
        let monitor = unsafe {
            let monitor = Retained::from_raw(nw_path_monitor_create());
            let queue = NonNull::new(dispatch_get_global_queue(0, 0));
            if let (Some(monitor), Some(queue)) = (&monitor, queue) {
                let monitor = NonNull::from(&**monitor);
                nw_path_monitor_set_queue(monitor, queue);
                nw_path_monitor_set_update_handler(monitor, &handler);
                nw_path_monitor_start(monitor);
            }
            monitor
        };
        Self { now, wake, monitor }
    }

    pub(crate) fn now(&self) -> Connection {
        self.now.lock().unwrap().unwrap_or_default()
    }

    /// Call `wake` when the connection has changed.
    pub(crate) fn wake_with(&self, wake: Wake) {
        *self.wake.lock().unwrap() = Some(wake);
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        *self.wake.lock().unwrap() = None;
        if let Some(monitor) = &self.monitor {
            // SAFETY: ours, and started. A handler that still runs has its own hold on what it uses.
            unsafe { nw_path_monitor_cancel(NonNull::from(&**monitor)) };
        }
    }
}

fn rate(low_data: bool, metered: bool) -> Connection {
    match (low_data, metered) {
        (true, _) => Connection::LowData,
        (false, true) => Connection::Metered,
        (false, false) => Connection::Free,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Weak;
    use std::time::{Duration, Instant};

    #[test]
    fn low_data_mode_counts_for_more_than_a_metered_connection() {
        assert_eq!(rate(true, true), Connection::LowData);
        assert_eq!(rate(true, false), Connection::LowData);
        assert_eq!(rate(false, true), Connection::Metered);
        assert_eq!(rate(false, false), Connection::Free);
    }

    /// The real thing, whatever connection this Mac has: it starts, answers and lets go.
    #[test]
    fn it_can_be_started_and_stopped_any_time() {
        for answered in [false, false, true] {
            let watching = Watching::start();
            watching.wake_with(Arc::new(|| {}));
            let started = Instant::now();
            while answered && watching.now.lock().unwrap().is_none() {
                assert!(started.elapsed() < Duration::from_secs(5), "no answer");
                std::thread::sleep(Duration::from_millis(5));
            }
            let state: Weak<_> = Arc::downgrade(&watching.now);
            drop(watching);
            let started = Instant::now();
            while state.strong_count() > 0 {
                assert!(started.elapsed() < Duration::from_secs(5), "it's kept");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}
