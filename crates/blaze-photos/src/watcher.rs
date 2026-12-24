//! Hearing from Photos what has changed (task #88): the half of [`crate::changes`] that needs
//! PhotoKit. Photos calls on a queue of its own, one change after the other.

use crate::changes::Lists;
use crate::kit::{listed, Shared};
use crate::workers::lock;
use blaze_source::library::CollectionId;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_photos::{
    PHAsset, PHChange, PHCollection, PHFetchResult, PHFetchResultChangeDetails, PHPhotoLibrary,
    PHPhotoLibraryChangeObserver,
};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// Safe to share between threads: Apple marks fetch results so (`NS_SWIFT_SENDABLE`).
type Photos = Shared<PHFetchResult<PHAsset>>;
type Albums = Shared<PHFetchResult<PHCollection>>;
/// By its id. `None` = the top.
type Folder = Option<Arc<str>>;

#[derive(Default)]
pub(crate) struct Watch {
    /// Held while Photos is asked for a list, and while a change is gone through. So a change is
    /// either in the list already or gets compared with it.
    turn: Mutex<()>,
    /// Never held for long: the main thread asks too.
    lists: Mutex<Lists<Photos>>,
    /// The albums and folders in each folder, as they were last listed.
    albums: Mutex<HashMap<Folder, Albums>>,
    albums_changed: AtomicU64,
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
                // Photos called this, and a panic may not go through its code.
                let note = AssertUnwindSafe(|| autoreleasepool(|_| watch.note(change)));
                let _ = catch_unwind(note);
            }
        }
    }
);

impl Watch {
    /// Have Photos tell us from now on. Only the first call does that. The later ones only change
    /// who's woken.
    pub fn start(me: &Arc<Self>, wake: Arc<dyn Fn() + Send + Sync>) {
        *lock(&me.wake) = Some(wake);
        let mut observer = lock(&me.observer);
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
        let observer = lock(&self.observer).take()?;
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
        lock(&self.lists).gone(of)
    }

    pub fn came(&self, of: &CollectionId) -> bool {
        lock(&self.lists).came(of)
    }

    pub fn albums_changed(&self) -> u64 {
        self.albums_changed.load(Ordering::Acquire)
    }

    /// Ask Photos what's in a folder with `fetch`, and watch it from there. The top comes first, so
    /// that a folder that's gone is forgotten.
    pub fn reading_folder(
        &self,
        of: Folder,
        fetch: impl FnOnce() -> Retained<PHFetchResult<PHCollection>>,
    ) -> Retained<PHFetchResult<PHCollection>> {
        let _turn = lock(&self.turn);
        let found = fetch();
        let mut albums = lock(&self.albums);
        if of.is_none() {
            albums.clear();
        }
        albums.insert(of, Shared(found.clone()));
        found
    }

    /// Ask Photos for the list of `of` with `fetch`, and watch it from there. Comes with the number
    /// for [`read`](Self::read).
    pub fn reading(
        &self,
        of: &CollectionId,
        fetch: impl FnOnce() -> Option<Retained<PHFetchResult<PHAsset>>>,
    ) -> Option<(u64, Arc<Photos>)> {
        let _turn = lock(&self.turn);
        let found = Arc::new(Shared(fetch()?));
        let number = lock(&self.lists).reading(of, found.clone());
        Some((number, found))
    }

    pub fn read(&self, number: u64, holds: impl Fn(&str) -> bool) {
        lock(&self.lists).read(number, holds);
    }

    fn note(&self, change: &PHChange) {
        let t = Instant::now();
        let turn = lock(&self.turn);
        let watched = lock(&self.lists).watched();
        let (mut news, mut albums) = (false, false);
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
            let own_order = matches!(of, CollectionId::Album(_) | CollectionId::Burst(_));
            let what = what_changed(&now.0, &details, own_order);
            // Then its number has changed, also for the ones that Photos counts by kind.
            albums |= what.came || !what.left.is_empty();
            let now = Arc::new(Shared(what.after));
            news |= lock(&self.lists).changed(&of, now, what.left, what.came);
        }
        for list in lock(&self.albums).values_mut() {
            // SAFETY: a list of albums and folders goes in, so those come out.
            let details = unsafe {
                change
                    .changeDetailsForFetchResult(list.0.cast_unchecked::<AnyObject>())
                    .map(|d| {
                        Retained::cast_unchecked::<PHFetchResultChangeDetails<PHCollection>>(d)
                    })
            };
            if let Some(details) = details {
                // SAFETY: a plain property read.
                *list = Shared(unsafe { details.fetchResultAfterChanges() });
                albums = true;
            }
        }
        if albums {
            self.albums_changed.fetch_add(1, Ordering::Release);
            news = true;
        }
        drop(turn);
        self.notices.fetch_add(1, Ordering::Relaxed);
        let took = t.elapsed().as_micros().try_into().unwrap_or(u64::MAX);
        self.slowest_us.fetch_max(took, Ordering::Relaxed);
        if news {
            self.changes.fetch_add(1, Ordering::Release);
            let wake = lock(&self.wake).clone();
            if let Some(wake) = wake {
                wake();
            }
        }
    }
}

struct Changed {
    after: Retained<PHFetchResult<PHAsset>>,
    left: Vec<Arc<str>>,
    came: bool,
}

/// `own_order`: someone can arrange it, so a photo that moves is news as well.
fn what_changed(
    before: &PHFetchResult<PHAsset>,
    d: &PHFetchResultChangeDetails<PHAsset>,
    own_order: bool,
) -> Changed {
    // SAFETY: plain property reads, of objects PhotoKit just gave us.
    unsafe {
        let id = |a: &PHAsset| Arc::<str>::from(a.localIdentifier().to_string());
        let after = d.fetchResultAfterChanges();
        if !d.hasIncrementalChanges() {
            // Too much at once to say what. Compare them ourselves.
            let after_all = listed(&after);
            let still = after_all.iter().filter(|a| !a.isHidden());
            let still: HashSet<_> = still.map(|a| id(a)).collect();
            let all = listed(before);
            let mut left: Vec<_> = all.iter().map(|a| id(a)).collect();
            let was = left.len();
            left.retain(|id| !still.contains(id));
            let came = still.len() > was - left.len() || own_order;
            return Changed { after, left, came };
        }
        let removed = d.removedObjects();
        let mut left: Vec<_> = removed.iter().map(|a| id(&a)).collect();
        // Apple: a hidden photo "may still be included" in an album.
        let changed = d.changedObjects();
        left.extend(changed.iter().filter(|a| a.isHidden()).map(|a| id(&a)));
        let inserted = d.insertedObjects();
        let came = inserted.iter().any(|a| !a.isHidden()) || (own_order && d.hasMoves());
        Changed { after, left, came }
    }
}
