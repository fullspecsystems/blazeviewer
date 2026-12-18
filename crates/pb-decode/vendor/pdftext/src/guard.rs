//! A meter on the thread reading a document (Blaze patch).
//!
//! Blaze reads hostile files, and a page's own budget ([`crate::Limits`]) only starts once the
//! document is open and the page found. [`metered`] covers everything a read does: opening,
//! finding the page, fonts and CMaps, every stream decoded, every object parsed. Code that
//! allocates in proportion to its input charges the meter first ([`charge`]); once a charge is
//! refused, or the read is cancelled or out of time, every later one is refused too, the parser
//! unwinds with empty results, and [`metered`] reports why. A thread with no meter is never
//! refused, so the crate behaves as before outside Blaze's worker.
//!
//! [`Deeper`] bounds the few recursive paths (an object whose length is another object, an object
//! stream inside another), whether or not a meter is installed: those overflow the stack, which no
//! `catch_unwind` can catch.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::page::Stop;

/// What one metered read may spend.
#[derive(Debug, Clone, Default)]
pub struct Budget {
    /// Bytes allocated in proportion to the input: decoded streams, copied stream data, parsed
    /// objects (counted at a fixed cost each), font tables, maps and glyphs.
    pub bytes: u64,
    /// Steps: tokens, objects, operators, glyphs, table lookups.
    pub work: u64,
    /// The longest the read may take.
    pub time: Option<Duration>,
    /// Read as the document is; set it to stop.
    pub cancel: Option<Arc<AtomicBool>>,
}

/// What a read spent, and why it stopped if it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Spent {
    /// Bytes charged and not given back when the read ended (what it still held, plus what it made
    /// and dropped without a refund: the meter errs high).
    pub bytes: u64,
    /// The most bytes charged at once during the read: what the budget was tested against.
    pub peak: u64,
    /// Steps charged.
    pub work: u64,
    /// Why the read stopped, if it did.
    pub stop: Option<Stop>,
}

struct Meter {
    bytes: u64,
    work: u64,
    spent_bytes: u64,
    peak_bytes: u64,
    spent_work: u64,
    deadline: Option<Instant>,
    cancel: Option<Arc<AtomicBool>>,
    tick: u32,
    stop: Option<Stop>,
}

impl Meter {
    fn charge(&mut self, bytes: u64, work: u64) -> bool {
        if self.stop.is_some() {
            return false;
        }
        if self.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
            self.stop = Some(Stop::Cancelled);
            return false;
        }
        // The clock every 32 charges: a step between two charges can be slow (copying a large
        // dictionary), so a coarser check let a five-second deadline run on for much longer.
        self.tick = self.tick.wrapping_add(1);
        if self.tick.is_multiple_of(32) && self.deadline.is_some_and(|d| Instant::now() >= d) {
            self.stop = Some(Stop::Budget);
            return false;
        }
        if bytes > self.bytes || work > self.work {
            self.stop = Some(Stop::Budget);
            return false;
        }
        self.bytes -= bytes;
        self.work -= work;
        self.spent_bytes += bytes;
        self.peak_bytes = self.peak_bytes.max(self.spent_bytes);
        self.spent_work += work;
        true
    }
}

type Sites = std::collections::HashMap<(&'static str, u32), u64>;

thread_local! {
    static METER: RefCell<Option<Meter>> = const { RefCell::new(None) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    static TRACING: Cell<bool> = const { Cell::new(false) };
    static SITES: RefCell<Sites> = RefCell::new(Sites::new());
}

/// Charge `bytes` and `work` to this thread's meter. `false` means stop: the read is over budget,
/// out of time or cancelled. Always `true` on a thread with no meter.
#[track_caller]
pub(crate) fn charge(bytes: u64, work: u64) -> bool {
    if TRACING.with(Cell::get) {
        let at = std::panic::Location::caller();
        SITES.with(|s| *s.borrow_mut().entry((at.file(), at.line())).or_default() += bytes);
    }
    METER.with(|m| m.borrow_mut().as_mut().is_none_or(|m| m.charge(bytes, work)))
}

/// A tuning aid: from now on, this thread's charges are added up by the line that made them.
/// [`traced`] returns them, largest first. Dev only.
pub fn trace() {
    TRACING.with(|t| t.set(true));
    SITES.with(|s| s.borrow_mut().clear());
}

/// The bytes charged at each line since [`trace`], largest first; tracing stops.
pub fn traced() -> Vec<(String, u64)> {
    TRACING.with(|t| t.set(false));
    let mut v: Vec<(String, u64)> = SITES.with(|s| s.borrow_mut().drain().map(|((f, l), b)| (format!("{f}:{l}"), b)).collect());
    v.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    v
}

/// Give back `bytes` charged earlier and since freed: the meter tracks what is held, so a value
/// made and dropped many times (a form's resources, each time the form is drawn) isn't charged as
/// if all its copies were kept. Never more than was charged.
pub(crate) fn refund(bytes: u64) {
    METER.with(|m| {
        if let Some(m) = m.borrow_mut().as_mut() {
            let back = bytes.min(m.spent_bytes);
            m.bytes += back;
            m.spent_bytes -= back;
        }
    });
}

/// The bytes charged and not yet given back on this thread's meter: measured before and after
/// making something, the difference is what to give back when it goes. 0 with no meter.
pub(crate) fn held() -> u64 {
    METER.with(|m| m.borrow().as_ref().map_or(0, |m| m.spent_bytes))
}

/// [`charge`] for a count of items of `size` bytes each, saturating.
#[track_caller]
pub(crate) fn charge_items(count: usize, size: u64) -> bool {
    let count = count as u64;
    charge(count.saturating_mul(size), count)
}

/// Whether this thread has a meter: a read Blaze bounds.
pub(crate) fn active() -> bool {
    METER.with(|m| m.borrow().is_some())
}

/// Whether this thread's read has been stopped. Never on a thread with no meter.
pub(crate) fn stopped() -> bool {
    METER.with(|m| m.borrow().as_ref().is_some_and(|m| m.stop.is_some()))
}

/// The most bytes a decoder may produce before the meter refuses them: what is left, capped by
/// `cap`. `cap` on a thread with no meter.
pub(crate) fn bytes_left(cap: usize) -> usize {
    METER.with(|m| match m.borrow().as_ref() {
        Some(m) if m.stop.is_some() => 0,
        Some(m) => usize::try_from(m.bytes).unwrap_or(usize::MAX).min(cap),
        None => cap,
    })
}

/// Run `read` with `budget` on this thread. A meter already installed (a nested call) is kept and
/// charged instead, so the outer budget still bounds everything.
pub fn metered<T>(budget: Budget, read: impl FnOnce() -> T) -> (T, Spent) {
    struct Uninstall(bool);
    impl Drop for Uninstall {
        fn drop(&mut self) {
            if self.0 {
                METER.with(|m| *m.borrow_mut() = None);
            }
        }
    }
    let install = METER.with(|m| {
        let mut m = m.borrow_mut();
        if m.is_some() {
            return false;
        }
        *m = Some(Meter {
            bytes: budget.bytes,
            work: budget.work,
            spent_bytes: 0,
            peak_bytes: 0,
            spent_work: 0,
            deadline: budget.time.map(|t| Instant::now() + t),
            cancel: budget.cancel,
            tick: 0,
            stop: None,
        });
        true
    });
    let uninstall = Uninstall(install);
    let value = read();
    let spent = METER.with(|m| {
        m.borrow()
            .as_ref()
            .map(|m| Spent { bytes: m.spent_bytes, peak: m.peak_bytes, work: m.spent_work, stop: m.stop })
            .unwrap_or_default()
    });
    drop(uninstall);
    (value, spent)
}

/// One level of a recursive path, released on drop. See [`Deeper::enter`].
pub(crate) struct Deeper(());

impl Deeper {
    /// `None` once this thread is already `max` levels down.
    pub(crate) fn enter(max: u32) -> Option<Self> {
        DEPTH.with(|d| {
            let now = d.get();
            (now < max).then(|| {
                d.set(now + 1);
                Deeper(())
            })
        })
    }
}

impl Drop for Deeper {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_refuses_once_and_then_always() {
        let budget = Budget { bytes: 100, work: 10, ..Budget::default() };
        let ((a, b, c), spent) = metered(budget, || (charge(60, 1), charge(60, 1), charge(1, 1)));
        assert!(a && !b && !c);
        assert_eq!(spent, Spent { bytes: 60, peak: 60, work: 1, stop: Some(Stop::Budget) });
        assert!(charge(u64::MAX, u64::MAX), "no meter once it's uninstalled");
    }

    #[test]
    fn a_refund_lowers_what_is_held_but_not_the_peak() {
        let budget = Budget { bytes: 100, work: 10, ..Budget::default() };
        let (ok, spent) = metered(budget, || {
            let a = charge(80, 1);
            refund(80);
            // Room again for what was given back, never more than was charged.
            refund(1_000);
            let b = charge(90, 1);
            a && b
        });
        assert!(ok);
        assert_eq!((spent.bytes, spent.peak), (90, 90));
        let budget = Budget { bytes: 100, work: 10, ..Budget::default() };
        let (_, spent) = metered(budget, || {
            charge(80, 1);
            refund(70);
        });
        assert_eq!((spent.bytes, spent.peak), (10, 80));
    }

    #[test]
    fn cancelling_stops_the_next_charge() {
        let cancel = Arc::new(AtomicBool::new(false));
        let budget = Budget { bytes: u64::MAX, work: u64::MAX, cancel: Some(cancel.clone()), ..Budget::default() };
        let (_, spent) = metered(budget, || {
            assert!(charge(1, 1));
            cancel.store(true, Ordering::Relaxed);
            assert!(!charge(1, 1));
            assert_eq!(bytes_left(10), 0);
        });
        assert_eq!(spent.stop, Some(Stop::Cancelled));
    }

    #[test]
    fn depth_is_bounded_and_released() {
        let a = Deeper::enter(2).unwrap();
        let b = Deeper::enter(2).unwrap();
        assert!(Deeper::enter(2).is_none());
        drop(b);
        assert!(Deeper::enter(2).is_some());
        drop(a);
    }
}
