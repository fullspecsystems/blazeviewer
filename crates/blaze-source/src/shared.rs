//! **One unpacked copy for everyone who wants it at the same time.** A film in a ZIP is wanted by the reader of its
//! tracks, by whoever makes its picture and by the player, all within a moment, and it can be gigabytes.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, Weak};

type Slot = Arc<Mutex<Weak<Vec<u8>>>>;

/// The entries of an archive that somebody is using now. It keeps none of them alive.
#[derive(Default)]
pub(crate) struct Shared(Mutex<HashMap<usize, Slot>>);

impl Shared {
    /// The bytes of entry `i`: the copy that's there, or `read` makes one. Whoever comes while it's being unpacked
    /// waits for it. Other entries don't.
    pub fn get(
        &self,
        i: usize,
        read: impl FnOnce() -> io::Result<Vec<u8>>,
    ) -> io::Result<Arc<Vec<u8>>> {
        let slot = {
            let mut slots = self.0.lock().unwrap_or_else(|e| e.into_inner());
            slots.retain(|_, s| Arc::strong_count(s) > 1 || there(s).is_some());
            Arc::clone(slots.entry(i).or_default())
        };
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(bytes) = slot.upgrade() {
            return Ok(bytes);
        }
        let bytes = Arc::new(read()?);
        *slot = Arc::downgrade(&bytes);
        Ok(bytes)
    }
}

fn there(slot: &Slot) -> Option<Arc<Vec<u8>>> {
    slot.lock().unwrap_or_else(|e| e.into_inner()).upgrade()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    #[test]
    fn everyone_gets_the_same_copy_until_nobody_has_it() {
        let shared = Shared::default();
        let read = AtomicUsize::new(0);
        let get = || {
            shared.get(3, || {
                read.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(30));
                Ok(vec![7; 100])
            })
        };
        let start = Barrier::new(4);
        let copies: Vec<_> = std::thread::scope(|s| {
            let one = || {
                start.wait();
                get().unwrap()
            };
            let all: Vec<_> = (0..4).map(|_| s.spawn(one)).collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(copies.iter().all(|c| Arc::ptr_eq(c, &copies[0])));
        assert_eq!(read.load(Ordering::SeqCst), 1);
        drop(copies);
        assert_eq!(get().unwrap().len(), 100);
        assert_eq!(read.load(Ordering::SeqCst), 2, "it wasn't kept");
        shared.get(4, || Ok(Vec::new())).unwrap();
        shared.get(5, || Ok(Vec::new())).unwrap();
        assert_eq!(shared.0.lock().unwrap().len(), 1, "nor remembered");
    }

    #[test]
    fn a_big_one_doesnt_hold_up_another() {
        let shared = Shared::default();
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            let big = s.spawn(|| {
                shared.get(0, move || {
                    let other = wait.recv_timeout(std::time::Duration::from_secs(10));
                    other.map(|()| vec![1]).map_err(io::Error::other)
                })
            });
            while shared.0.lock().unwrap().is_empty() {
                std::thread::yield_now();
            }
            shared.get(1, || Ok(vec![2])).unwrap();
            done.send(()).unwrap();
            assert_eq!(*big.join().unwrap().unwrap(), [1]);
        });
    }

    #[test]
    fn what_failed_is_tried_again() {
        let shared = Shared::default();
        assert!(shared
            .get(0, || Err(io::ErrorKind::NotFound.into()))
            .is_err());
        assert_eq!(*shared.get(0, || Ok(vec![5])).unwrap(), [5]);
    }
}
