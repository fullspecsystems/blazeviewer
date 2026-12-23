//! Hearing from Photos what has changed (task #88): the half of [`crate::changes`] that needs
//! PhotoKit. Photos calls on a queue of its own, one change after the other.

use crate::changes::Lists;
use crate::kit::{listed, Shared};
use blaze_source::library::CollectionId;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_photos::{
    PHAsset, PHChange, PHFetchResult, PHFetchResultChangeDetails, PHPhotoLibrary,
    PHPhotoLibraryChangeObserver,
};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// Safe to share between threads: Apple marks fetch results so (`NS_SWIFT_SENDABLE`).
type Photos = Shared<PHFetchResult<PHAsset>>;

#[derive(Default)]
pub(crate) struct Watch {
    /// Held while Photos is asked for a list, and while a change is gone through. So a change is
    /// either in the list already or gets compared with it.
    turn: Mutex<()>,
    /// Never held for long: the main thread asks too.
    lists: Mutex<Lists<Photos>>,
    changes: AtomicU64,
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    observer: Mutex<Option<Shared<Observer>>>,
    notices: AtomicU64,
    slowest_us: AtomicU64,
}

define_class!(
    // SAFETY: `NSObject` asks nothing of its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "BlazePhotosObserver"]
    #[ivars = Weak<Watch>]
    struct Observer;

    unsafe impl NSObjectProtocol for Observer {}

    unsafe impl PHPhotoLibraryChangeObserver for Observer {
        #[unsafe(method(photoLibraryDidChange:))]
        unsafe fn photo_library_did_change(&self, change: &PHChange) {
            if let Some(watch) = self.ivars().upgrade() {
                autoreleasepool(|_| watch.note(change));
            }
        }
    }
);

impl Watch {
    /// Have Photos tell us from now on. Only the first call does that. The later ones only change
    /// who's woken.
    pub fn start(me: &Arc<Self>, wake: Arc<dyn Fn() + Send + Sync>) {
        *me.wake.lock().unwrap() = Some(wake);
        let mut observer = me.observer.lock().unwrap();
        if observer.is_some() {
            return;
        }
        let new = Observer::alloc().set_ivars(Arc::downgrade(me));
        // SAFETY: `init` of `NSObject`, then a call that takes any observer. It isn't kept alive by
        // Photos, so we hold it until `stop` has run.
        unsafe {
            let new: Retained<Observer> = msg_send![super(new), init];
            PHPhotoLibrary::sharedPhotoLibrary()
                .registerChangeObserver(ProtocolObject::from_ref(&*new));
            *observer = Some(Shared(new));
        }
    }

    /// What it takes to stop. To be run by someone who can wait.
    pub fn stop(&self) -> Option<impl FnOnce() + Send + 'static> {
        let observer = self.observer.lock().unwrap().take()?;
        Some(move || {
            let observer = observer;
            // SAFETY: the observer that was registered, still alive.
            unsafe {
                PHPhotoLibrary::sharedPhotoLibrary()
                    .unregisterChangeObserver(ProtocolObject::from_ref(&*observer.0));
            }
        })
    }

    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }

    pub fn notices(&self) -> (u64, Duration) {
        let slowest = self.slowest_us.load(Ordering::Relaxed);
        (
            self.notices.load(Ordering::Relaxed),
            Duration::from_micros(slowest),
        )
    }

    pub fn gone(&self, of: &CollectionId) -> Vec<Arc<str>> {
        self.lists.lock().unwrap().gone(of)
    }

    /// Ask Photos for the list of `of` with `fetch`, and watch it from there.
    pub fn reading(
        &self,
        of: &CollectionId,
        fetch: impl FnOnce() -> Option<Retained<PHFetchResult<PHAsset>>>,
    ) -> Option<Arc<Photos>> {
        let _turn = self.turn.lock().unwrap();
        let found = Arc::new(Shared(fetch()?));
        self.lists.lock().unwrap().reading(of, found.clone());
        Some(found)
    }

    pub fn read(&self, of: &CollectionId, holds: impl Fn(&str) -> bool) {
        self.lists.lock().unwrap().read(of, holds);
    }

    fn note(&self, change: &PHChange) {
        let t = Instant::now();
        let turn = self.turn.lock().unwrap();
        let watched = self.lists.lock().unwrap().watched();
        let mut news = false;
        for (of, now) in watched {
            // SAFETY: a list of photos goes in, so photos come out.
            let details = unsafe {
                change
                    .changeDetailsForFetchResult(now.0.cast_unchecked::<AnyObject>())
                    .map(|d| Retained::cast_unchecked::<PHFetchResultChangeDetails<PHAsset>>(d))
            };
            let Some(details) = details else {
                continue; // nothing about this one
            };
            let (after, left) = what_left(&now.0, &details);
            let mut lists = self.lists.lock().unwrap();
            news |= lists.changed(&of, Arc::new(Shared(after)), left);
        }
        drop(turn);
        self.notices.fetch_add(1, Ordering::Relaxed);
        let took = t.elapsed().as_micros().try_into().unwrap_or(u64::MAX);
        self.slowest_us.fetch_max(took, Ordering::Relaxed);
        if news {
            self.changes.fetch_add(1, Ordering::Release);
            let wake = self.wake.lock().unwrap().clone();
            if let Some(wake) = wake {
                wake();
            }
        }
    }
}

type Left = (Retained<PHFetchResult<PHAsset>>, Vec<Arc<str>>);

fn what_left(before: &PHFetchResult<PHAsset>, d: &PHFetchResultChangeDetails<PHAsset>) -> Left {
    // SAFETY: plain property reads, of objects PhotoKit just gave us.
    unsafe {
        let id = |a: &PHAsset| Arc::<str>::from(a.localIdentifier().to_string());
        let after = d.fetchResultAfterChanges();
        if !d.hasIncrementalChanges() {
            // Too much at once to say what. Compare them ourselves.
            let still: HashSet<_> = listed(&after).iter().map(|a| id(a)).collect();
            let all = listed(before);
            let mut left: Vec<_> = all.iter().map(|a| id(a)).collect();
            left.retain(|id| !still.contains(id));
            return (after, left);
        }
        let removed = d.removedObjects();
        let mut left: Vec<_> = removed.iter().map(|a| id(&a)).collect();
        // Apple: a hidden photo "may still be included" in an album.
        let changed = d.changedObjects();
        left.extend(changed.iter().filter(|a| a.isHidden()).map(|a| id(&a)));
        (after, left)
    }
}
