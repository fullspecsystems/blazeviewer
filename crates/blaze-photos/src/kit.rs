//! PhotoKit itself. Every rule here comes from Apple's headers or from measuring (task #88):
//!
//! - `requestImage` may answer on the calling thread before it returns, on the main thread later,
//!   more than once, or never. So nothing here counts on an answer, and a handler only hands on what
//!   it got.
//! - **Always the photo as edited** (`version = .current`). The other versions can bring back
//!   someone who was cropped out.
//! - No predicates, and no sort descriptor but `creationDate`: PhotoKit throws an Objective-C
//!   exception for the ones it doesn't know, and that ends the app.
//! - A size that isn't on the Mac fails, or comes back tiny. PhotoKit doesn't step down by itself.

use crate::connection::Watching;
use crate::watcher::Watch;
use crate::workers::{OnClose, Workers};
use crate::{extension_of, Access, MIDDLE_EDGE, QUICK_EDGE};
use blaze_app_core::bursts::BurstSizes;
use blaze_app_core::library_change::{Answer, Change, PhotoId, Reply};
use blaze_app_core::library_fetch::{
    Connection, DiskSpace, Event, Known, PhotoProvider, Reach, Sink, Want,
};
use blaze_app_core::library_view::{Opening, PhotoLibrary};
use blaze_decode::DecodedImage;
use blaze_source::library::{
    sort_by_date, Collection, CollectionId, HeldFile, LibraryItem, LibraryKind, LibraryOrder,
    MediaKind,
};
use block2::RcBlock;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{available, msg_send, sel};
use objc2_app_kit::NSImage;
use objc2_core_foundation::CGSize;
use objc2_core_graphics::CGImage;
use objc2_foundation::{
    NSArray, NSData, NSDate, NSDateFormatter, NSDateFormatterStyle, NSDictionary, NSError,
    NSNumber, NSSortDescriptor, NSString, NSTimeZone,
};
use objc2_image_io::CGImagePropertyOrientation;
use objc2_photos::{
    PHAccessLevel, PHAsset, PHAssetCollection, PHAssetCollectionSubtype, PHAssetCollectionType,
    PHAssetMediaSubtype, PHAssetMediaType, PHAssetPlaybackStyle, PHAssetResource,
    PHAssetResourceType, PHAuthorizationStatus, PHCollection, PHCollectionEditOperation,
    PHCollectionList, PHFetchOptions, PHFetchResult, PHImageContentMode, PHImageManager,
    PHImageRequestID, PHImageRequestOptions, PHImageRequestOptionsDeliveryMode,
    PHImageRequestOptionsResizeMode, PHImageRequestOptionsVersion, PHImageResultIsDegradedKey,
    PHPhotoLibrary,
};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

/// PhotoKit's synchronous requests, for pictures that are on this Mac. Measured: 8 threads get about
/// 6,000 small pictures a second, 16 hardly more. One of these can't be cancelled, so if the
/// system's photo service hangs, all 8 can be stuck. That stops the small pictures and nothing else.
const LOCAL_THREADS: usize = 8;
/// For starting a download. PhotoKit does the waiting for it.
const ASKING_THREADS: usize = 2;
/// What to look for on this Mac when a middle picture may not be downloaded.
const MIDDLE_HERE: &[f64] = &[MIDDLE_EDGE, 512.0, QUICK_EDGE];
/// Cancels in line. More means Photos doesn't even take those any more, and a download that nobody
/// could stop isn't started.
const MAX_STOPPING: usize = 8;
/// Only arithmetic: these never get stuck.
const CONVERT_THREADS: usize = 2;

struct Pools {
    local: Workers,
    asking: Workers,
    convert: Workers,
    stopping: Workers,
}

impl Pools {
    fn new() -> Self {
        Self {
            local: Workers::new(LOCAL_THREADS, OnClose::Drop),
            asking: Workers::new(ASKING_THREADS, OnClose::Drop),
            convert: Workers::new(CONVERT_THREADS, OnClose::Drop),
            stopping: Workers::new(1, OnClose::Finish),
        }
    }

    /// Have PhotoKit stop a request. Even telling it can stall, so that has a thread to itself.
    fn stop(&self, token: u64, number: PHImageRequestID) {
        self.stopping.run(token, move || stop(number));
    }
}

/// What PhotoKit says about access right now. Never brings up the system's question.
pub fn access() -> Access {
    // SAFETY: a class method without arguments that matter.
    as_access(unsafe {
        PHPhotoLibrary::authorizationStatusForAccessLevel(PHAccessLevel::ReadWrite)
    })
}

fn as_access(status: PHAuthorizationStatus) -> Access {
    match status {
        PHAuthorizationStatus::NotDetermined => Access::NotAsked,
        // `Limited` exists on iPhone only. There it means some of the photos.
        PHAuthorizationStatus::Authorized | PHAuthorizationStatus::Limited => Access::Allowed,
        PHAuthorizationStatus::Restricted => Access::Restricted,
        _ => Access::Denied,
    }
}

/// Bring up the system's question, if nobody has answered it yet. `done` hears the answer on
/// another thread. Reading needs "read and write": PhotoKit has nothing between that and adding.
pub fn ask_for_access(done: impl Fn(Access) + Send + 'static) {
    let answer = RcBlock::new(move |status| done(as_access(status)));
    // SAFETY: the block is copied by the call and may run on any thread, which `Send` allows.
    unsafe {
        PHPhotoLibrary::requestAuthorizationForAccessLevel_handler(
            PHAccessLevel::ReadWrite,
            &answer,
        );
    }
}

/// An Objective-C object that may cross threads. Only for what Apple marks as safe to share
/// (`NS_SWIFT_SENDABLE`: the asset and image manager classes) or hands over for good.
pub(crate) struct Shared<T: ?Sized>(pub Retained<T>);
// SAFETY: see above; every use below names its reason.
unsafe impl<T: ?Sized> Send for Shared<T> {}
unsafe impl<T: ?Sized> Sync for Shared<T> {}

/// A request that's out: PhotoKit's number for it, once there is one.
#[derive(Clone, Copy)]
enum Running {
    /// Still on its way to PhotoKit.
    Starting,
    Asked(PHImageRequestID),
}

#[derive(Default)]
struct State {
    /// The photos of the last two collections that were listed, so most requests needn't look theirs
    /// up again.
    assets: [HashMap<Arc<str>, Arc<Shared<PHAsset>>>; 2],
    running: HashMap<u64, Running>,
}

/// The Mac's Photos library, open for looking.
pub struct PhotosLibrary {
    pools: Arc<Pools>,
    state: Arc<Mutex<State>>,
    watch: Arc<Watch>,
    disk: Arc<Mutex<DiskSpace>>,
    connection: Watching,
    /// See [`count_exactly`](PhotosLibrary::count_exactly).
    exact: AtomicBool,
}

impl PhotosLibrary {
    /// Only when [`access`] is [`Access::Allowed`]. Otherwise PhotoKit shows an empty library, or
    /// asks its question.
    pub fn open() -> Option<Self> {
        (access() == Access::Allowed).then(|| Self {
            pools: Arc::new(Pools::new()),
            state: Arc::default(),
            watch: Arc::default(),
            disk: Arc::new(Mutex::new(crate::space::left())),
            connection: Watching::start(),
            exact: AtomicBool::new(false),
        })
    }

    /// From now on, count what's in each album. Photos' own number comes with the list and costs
    /// nothing, but it's an estimate. On a test library it was still wrong three seconds after a photo
    /// was added, so it's no use once we change albums.
    pub fn count_exactly(&self) {
        self.exact.store(true, Ordering::Relaxed);
    }

    /// How many changes Photos has told us about, and how long the slowest took to go through. For
    /// trying it out: a download may count as a change, and then this runs all the time.
    pub fn notices(&self) -> (u64, std::time::Duration) {
        self.watch.notices()
    }
}

impl Drop for PhotosLibrary {
    fn drop(&mut self) {
        // Like a cancel, it might stall, and it has to happen.
        if let Some(stop) = self.watch.stop() {
            self.pools.stopping.run(0, stop);
        }
    }
}

type Assets = HashMap<Arc<str>, Arc<Shared<PHAsset>>>;

impl PhotosLibrary {
    /// A burst's photos, beside those of the album it's in. Whoever comes back needs that one.
    fn keep_too(&self, assets: Assets) {
        self.state.lock().unwrap().assets[0].extend(assets);
    }

    /// Hold on to the photos of the album on screen, and of the one before.
    fn keep(&self, assets: Assets) {
        let mut s = self.state.lock().unwrap();
        s.assets.swap(0, 1);
        let old = std::mem::replace(&mut s.assets[0], assets);
        drop(s);
        // Letting go of a whole library takes a while, and the main thread uses that lock.
        drop(old);
    }
}

/// The clock of a time zone, by the system's own knowledge of when those changed. This computer's when
/// the system doesn't know the zone.
fn clock(zone: Option<&str>) -> Retained<NSTimeZone> {
    let known = zone.and_then(|z| NSTimeZone::timeZoneWithName(&NSString::from_str(z)));
    known.unwrap_or_else(NSTimeZone::localTimeZone)
}

/// PhotoKit's list of the photos in `which`. Without options it leaves out hidden photos, and all but
/// the chosen photo of a burst.
fn photos_in(
    which: &CollectionId,
    options: Option<&PHFetchOptions>,
) -> Option<Retained<PHFetchResult<PHAsset>>> {
    let album = match which {
        // SAFETY: a class method, with nil or options that are ours.
        CollectionId::All => return Some(unsafe { PHAsset::fetchAssetsWithOptions(options) }),
        CollectionId::Media(kind) => smart_album(subtype(*kind))?,
        CollectionId::Favorites => favorites()?,
        CollectionId::Album(id) => album(id)?,
        // `options` are for lists that aren't sorted yet, and this one is.
        CollectionId::Burst(id) => return burst(&photo(id)?.0),
        CollectionId::Folder(_) | CollectionId::Albums | CollectionId::MediaTypes => return None,
    };
    // SAFETY: as above, and a collection PhotoKit just gave us.
    Some(unsafe { PHAsset::fetchAssetsInAssetCollection_options(&album, options) })
}

/// Every photo that a list of ids or a burst names. Photos leaves out all but one of a burst otherwise.
pub(crate) fn also_in_bursts() -> Retained<PHFetchOptions> {
    // SAFETY: a new options object with one plain property.
    unsafe {
        let options = PHFetchOptions::new();
        options.setIncludeAllBurstAssets(true);
        options
    }
}

/// All photos of the burst that `photo` is from, as they were taken. Photos has them in no order, and
/// several share a second, which is all that [`LibraryItem`] knows.
pub(crate) fn burst(photo: &PHAsset) -> Option<Retained<PHFetchResult<PHAsset>>> {
    let options = also_in_bursts();
    let date = NSString::from_str("creationDate");
    let date = NSSortDescriptor::sortDescriptorWithKey_ascending(Some(&date), true);
    // SAFETY: a property read, a setter with a key that Apple's documentation lists, and a class method
    // with a burst's own name.
    unsafe {
        options.setSortDescriptors(Some(&NSArray::from_retained_slice(&[date])));
        let burst = photo.burstIdentifier()?;
        Some(PHAsset::fetchAssetsWithBurstIdentifier_options(
            &burst,
            Some(&options),
        ))
    }
}

/// What Blaze needs to know about each photo, and the photos by their ids.
fn described(photos: impl Iterator<Item = Retained<PHAsset>>) -> (Vec<LibraryItem>, Assets) {
    let mut assets = HashMap::new();
    let mut items = Vec::new();
    for asset in photos {
        // SAFETY: plain property reads.
        unsafe {
            if asset.isHidden() {
                continue;
            }
            let id: Arc<str> = asset.localIdentifier().to_string().into();
            items.push(LibraryItem {
                id: id.clone(),
                width: asset.pixelWidth().try_into().unwrap_or(0),
                height: asset.pixelHeight().try_into().unwrap_or(0),
                taken: asset
                    .creationDate()
                    .map(|d| d.timeIntervalSince1970().floor() as i64),
                kind: match asset.mediaType() {
                    PHAssetMediaType::Video => LibraryKind::Video {
                        seconds: asset.duration().round() as u32,
                    },
                    _ if asset
                        .mediaSubtypes()
                        .contains(PHAssetMediaSubtype::PhotoLive) =>
                    {
                        LibraryKind::LivePhoto
                    }
                    _ if asset.playbackStyle() == PHAssetPlaybackStyle::ImageAnimated => {
                        LibraryKind::Animated
                    }
                    _ => LibraryKind::Photo,
                },
                favorite: asset.isFavorite(),
                name: None,
            });
            assets.insert(id, Arc::new(Shared(asset)));
        }
    }
    (items, assets)
}

impl PhotoLibrary for PhotosLibrary {
    fn watch(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.connection.wake_with(wake.clone());
        Watch::start(&self.watch, wake);
    }

    fn changes(&self) -> u64 {
        self.watch.changes()
    }

    fn gone(&self, which: &CollectionId) -> Vec<Arc<str>> {
        self.watch.gone(which)
    }

    fn came(&self, which: &CollectionId) -> bool {
        self.watch.came(which)
    }

    fn albums_changed(&self) -> u64 {
        self.watch.albums_changed()
    }

    fn has_any(&self, photos: &[PhotoId]) -> bool {
        crate::edit::has_any(photos)
    }

    fn bursts(&self) -> BurstSizes {
        autoreleasepool(|_| {
            let album = CollectionId::Media(MediaKind::Bursts);
            let shown = photos_in(&album, None).map(|f| listed(&f));
            let size = |photo: Retained<PHAsset>| {
                // SAFETY: plain property reads.
                unsafe {
                    let all = burst(&photo).filter(|_| photo.representsBurst())?;
                    Some((photo.localIdentifier().to_string().into(), all.count()))
                }
            };
            shown.into_iter().flatten().filter_map(size).collect()
        })
    }

    fn can_change(&self) -> bool {
        crate::changes_offered()
    }

    fn may_be_turned(&self, id: &str) {
        let id = id.to_owned();
        std::thread::spawn(move || {
            autoreleasepool(|_| {
                if let Some(photo) = photo(&id) {
                    crate::turn::get_ready(&photo.0);
                }
            });
        });
    }

    fn change(&self, change: Change, reply: Reply) {
        if !crate::changes_offered() {
            return reply(Answer::NotAllowed);
        }
        self.count_exactly();
        // Rare enough for a thread of its own. One that PhotoKit keeps waiting stops nothing else.
        std::thread::spawn(move || crate::edit::change(&change, reply));
    }

    fn date_text(&self, taken: i64, zone: Option<&str>) -> Option<String> {
        let date = NSDate::dateWithTimeIntervalSince1970(taken as f64);
        let formatter = NSDateFormatter::new();
        formatter.setDateStyle(NSDateFormatterStyle::LongStyle);
        formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
        formatter.setTimeZone(Some(&clock(zone)));
        Some(formatter.stringFromDate(&date).to_string())
    }

    fn utc_offset(&self, at: i64, zone: Option<&str>) -> i64 {
        let date = NSDate::dateWithTimeIntervalSince1970(at as f64);
        clock(zone).secondsFromGMTForDate(&date) as i64
    }

    fn clock_code(&self, at: i64, zone: &str) -> Option<String> {
        let date = NSDate::dateWithTimeIntervalSince1970(at as f64);
        let code = clock(Some(zone)).abbreviationForDate(&date)?;
        Some(code.to_string())
    }

    /// Photos knows the names as well, but only has the coordinates for a Mac app.
    fn taken_at(&self, id: &str) -> Option<(f64, f64)> {
        let s = self.state.lock().unwrap();
        let photo = s.assets.iter().find_map(|a| a.get(id)).cloned()?;
        drop(s);
        // SAFETY: plain property reads.
        let at = unsafe { photo.0.location()?.coordinate() };
        Some((at.latitude, at.longitude))
    }

    /// Apple has no public way to ask this. Photos' own framework has one, which told the truth on macOS
    /// 27.2 (task #302), and a macOS without it says that nothing is shared. An app in the App Store
    /// couldn't use it.
    fn is_shared(&self, id: &str) -> bool {
        let s = self.state.lock().unwrap();
        let photo = s.assets.iter().find_map(|a| a.get(id)).cloned();
        drop(s);
        let Some(photo) = photo else {
            return false;
        };
        // SAFETY: the first is in NSObject's protocol. The second takes nothing and returns a BOOL, and is
        // only asked of an object that has it.
        unsafe {
            let known: bool =
                msg_send![&*photo.0, respondsToSelector: sel!(participatesInLibraryScope)];
            known && msg_send![&*photo.0, participatesInLibraryScope]
        }
    }

    /// In the order Photos shows them. Takes milliseconds, but asks the system's photo service.
    fn collections(&self, parent: Option<&CollectionId>) -> Vec<Collection> {
        // The estimate is as late for what someone does elsewhere.
        let exact = self.exact.load(Ordering::Relaxed) || self.watch.albums_changed() > 0;
        autoreleasepool(|_| match parent {
            None => {
                let plain = |id| Collection {
                    id,
                    title: String::new(),
                    count: None,
                    takes_photos: false,
                };
                let mut all = vec![plain(CollectionId::All), plain(CollectionId::Favorites)];
                // Watched from here on, also while there's none: the first can come from a phone.
                let own = self.watch.reading_folder(None, top);
                if !describe_all(&own, false).is_empty() {
                    all.push(plain(CollectionId::Albums));
                }
                // Last, so that Next Album goes through someone's own albums first.
                if MediaKind::ALL.into_iter().any(|kind| how_many(kind) > 0) {
                    all.push(plain(CollectionId::MediaTypes));
                }
                all
            }
            Some(CollectionId::Albums) => describe_all(&top(), exact),
            Some(CollectionId::Folder(id)) => {
                let Some(folder) = folder(id) else {
                    return Vec::new();
                };
                let inside = self.watch.reading_folder(Some(id.clone()), || {
                    // SAFETY: as above, with a folder PhotoKit just gave us.
                    unsafe { PHCollection::fetchCollectionsInCollectionList_options(&folder, None) }
                });
                describe_all(&inside, exact)
            }
            Some(CollectionId::MediaTypes) => MediaKind::ALL
                .into_iter()
                .map(|kind| Collection {
                    id: CollectionId::Media(kind),
                    title: String::new(),
                    count: Some(how_many(kind)),
                    takes_photos: false,
                })
                .filter(|c| c.count != Some(0)) // Photos doesn't list the empty ones either
                .collect(),
            Some(_) => Vec::new(),
        })
    }

    /// Photos sorts by the date and stops after `most`, which takes 3 ms for 100 photos of a large
    /// library. Listing all of it takes 300 to 650 ms (measured 2026-12-23). How many there are takes it 5,
    /// or 40 while it's busy, so it's asked for both at once.
    fn opening(&self, which: &CollectionId, order: LibraryOrder, most: usize) -> Option<Opening> {
        if matches!(which, CollectionId::Burst(_)) {
            return None; // it's short
        }
        let first = || {
            // SAFETY: setters, on options that are ours. `creationDate` is one of the keys Apple's
            // documentation lists; PhotoKit throws for any other.
            let options = unsafe {
                let options = PHFetchOptions::new();
                options.setFetchLimit(most);
                if which.goes_by_date() {
                    let date = NSSortDescriptor::sortDescriptorWithKey_ascending(
                        Some(&NSString::from_str("creationDate")),
                        false,
                    );
                    options.setSortDescriptors(Some(&NSArray::from_retained_slice(&[date])));
                }
                options
            };
            let found = photos_in(which, Some(&options))?;
            let (items, assets) = described(listed(&found).into_iter());
            self.keep(assets);
            Some(items)
        };
        // SAFETY: a plain property read.
        let all = || photos_in(which, None).map_or(0, |all| unsafe { all.count() });
        let start = Instant::now();
        let (items, total) = std::thread::scope(|s| {
            let total = s.spawn(|| autoreleasepool(|_| all()));
            let items = autoreleasepool(|_| first());
            let came = start.elapsed();
            let total = total.join().unwrap_or(0);
            if blaze_app_core::perf::env_enabled() {
                eprintln!(
                    "[perf] library: {}: the ones people see first after {} ms, how many there are {} ms later",
                    which.kind(),
                    came.as_millis(),
                    (start.elapsed() - came).as_millis()
                );
            }
            (items, total)
        });
        match which.goes_by_date() {
            true => Opening::newest_of(items?, total, order),
            false => Opening::first_of(items?, total),
        }
    }

    /// The photos and videos in `which`. A tenth of a second for a large library, and more when
    /// the service is busy.
    fn items(&self, which: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
        autoreleasepool(|_| {
            let start = Instant::now();
            let found = self.watch.reading(which, || photos_in(which, None));
            // SAFETY: a plain property read.
            let count = found.as_ref().map_or(0, |f| unsafe { f.1 .0.count() });
            let asked = start.elapsed();
            let photos = found.iter().flat_map(|f| listed(&f.1 .0));
            let (mut items, assets) = described(photos);
            if blaze_app_core::perf::env_enabled() {
                eprintln!(
                    "[perf] library: {}: Photos said how many ({count}) after {} ms, and listed them in {} ms",
                    which.kind(),
                    asked.as_millis(),
                    (start.elapsed() - asked).as_millis()
                );
            }
            if let Some((number, _)) = found {
                self.watch.read(number, |id| assets.contains_key(id));
            }
            // An album's own order is how someone arranged it.
            if which.goes_by_date() {
                sort_by_date(&mut items, order);
            }
            match which {
                CollectionId::Burst(_) => self.keep_too(assets),
                _ => self.keep(assets),
            }
            items
        })
    }
}

/// The kind of file a photo is as it's shown: its edited version if it has one. Photos knows without
/// the file.
#[allow(deprecated)] // what replaces it isn't in macOS 14
fn format(asset: &PHAsset) -> Option<Known> {
    use PHAssetResourceType as T;
    autoreleasepool(|_| {
        // SAFETY: plain reads of a list that is ours.
        unsafe {
            let all = PHAssetResource::assetResourcesForAsset(asset);
            let of = |kinds: [T; 2]| {
                kinds
                    .into_iter()
                    .find_map(|kind| all.iter().find(|r| r.r#type() == kind))
            };
            let kinds = match asset.mediaType() {
                PHAssetMediaType::Video => [T::FullSizeVideo, T::Video],
                _ => [T::FullSizePhoto, T::Photo],
            };
            let uti = of(kinds)?.uniformTypeIdentifier().to_string();
            let ext = extension_of(&uti).map(Arc::from);
            // Every edited version is called FullSizeRender. The original has the photo's name.
            let name = of([kinds[1], kinds[0]]).map(|r| r.originalFilename().to_string());
            Some(Known {
                ext: ext.or_else(|| system_extension(&uti))?,
                name: name.map(Arc::from),
            })
        }
    })
}

pub(crate) fn listed<T: objc2::Message>(r: &PHFetchResult<T>) -> Vec<Retained<T>> {
    // SAFETY: every index is below the count of a result that never changes.
    unsafe { (0..r.count()).map(|i| r.objectAtIndex(i)).collect() }
}

/// What people call an album or a folder.
pub(crate) fn title_of(c: &PHCollection) -> String {
    // SAFETY: a plain property read.
    unsafe { c.localizedTitle() }.map_or_else(String::new, |t| t.to_string())
}

/// An album or a folder. `None` for a kind we don't know: macOS returns some that aren't documented,
/// and leaving one out beats showing something odd.
fn describe(c: &PHCollection, exact: bool) -> Option<Collection> {
    // SAFETY: plain property reads.
    unsafe {
        let id: Arc<str> = c.localIdentifier().to_string().into();
        let title = title_of(c);
        if let Some(album) = c.downcast_ref::<PHAssetCollection>() {
            if album.assetCollectionType() != PHAssetCollectionType::Album {
                return None;
            }
            // `NSNotFound` when it would have to count.
            let count = match exact {
                true => PHAsset::fetchAssetsInAssetCollection_options(album, None).count(),
                false => album.estimatedAssetCount(),
            };
            return Some(Collection {
                id: CollectionId::Album(id),
                title,
                count: (count < isize::MAX as usize).then_some(count),
                takes_photos: album.canPerformEditOperation(PHCollectionEditOperation::AddContent)
                    && album.canPerformEditOperation(PHCollectionEditOperation::RemoveContent),
            });
        }
        c.downcast_ref::<PHCollectionList>()?;
        Some(Collection {
            id: CollectionId::Folder(id),
            title,
            count: None,
            takes_photos: false,
        })
    }
}

fn photo(id: &str) -> Option<Arc<Shared<PHAsset>>> {
    let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
    let options = also_in_bursts();
    // SAFETY: a class method with a list of strings.
    let r = unsafe { PHAsset::fetchAssetsWithLocalIdentifiers_options(&ids, Some(&options)) };
    let found = listed(&r).into_iter().next()?;
    Some(Arc::new(Shared(found)))
}

pub(crate) fn album(id: &str) -> Option<Retained<PHAssetCollection>> {
    let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
    // SAFETY: a class method with a list of strings.
    let r =
        unsafe { PHAssetCollection::fetchAssetCollectionsWithLocalIdentifiers_options(&ids, None) };
    listed(&r).into_iter().next()
}

fn folder(id: &str) -> Option<Retained<PHCollectionList>> {
    let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
    // SAFETY: as in `album`.
    let r =
        unsafe { PHCollectionList::fetchCollectionListsWithLocalIdentifiers_options(&ids, None) };
    listed(&r).into_iter().next()
}

/// The albums and folders someone has made, in their own order.
fn top() -> Retained<PHFetchResult<PHCollection>> {
    // SAFETY: a class method that takes nil options.
    unsafe { PHCollection::fetchTopLevelUserCollectionsWithOptions(None) }
}

fn describe_all(found: &PHFetchResult<PHCollection>, exact: bool) -> Vec<Collection> {
    let all = listed(found);
    all.iter().filter_map(|c| describe(c, exact)).collect()
}

fn favorites() -> Option<Retained<PHAssetCollection>> {
    smart_album(PHAssetCollectionSubtype::SmartAlbumFavorites)
}

fn smart_album(which: PHAssetCollectionSubtype) -> Option<Retained<PHAssetCollection>> {
    // Every other one is older than the oldest macOS that Blaze runs on.
    if which == PHAssetCollectionSubtype::SmartAlbumSpatial && !available!(macos = 15.0) {
        return None;
    }
    // SAFETY: a class method with constants that this macOS knows.
    let r = unsafe {
        PHAssetCollection::fetchAssetCollectionsWithType_subtype_options(
            PHAssetCollectionType::SmartAlbum,
            which,
            None,
        )
    };
    listed(&r).into_iter().next()
}

/// How many the library has. It has to be asked for each: the estimate that ordinary albums give is
/// missing here.
fn how_many(kind: MediaKind) -> usize {
    smart_album(subtype(kind)).map_or(0, |c| {
        // SAFETY: nil options, and a collection PhotoKit just gave us.
        unsafe { PHAsset::fetchAssetsInAssetCollection_options(&c, None).count() }
    })
}

fn subtype(kind: MediaKind) -> PHAssetCollectionSubtype {
    use PHAssetCollectionSubtype as S;
    match kind {
        MediaKind::Videos => S::SmartAlbumVideos,
        MediaKind::Selfies => S::SmartAlbumSelfPortraits,
        MediaKind::LivePhotos => S::SmartAlbumLivePhotos,
        MediaKind::Portrait => S::SmartAlbumDepthEffect,
        MediaKind::Spatial => S::SmartAlbumSpatial,
        MediaKind::LongExposure => S::SmartAlbumLongExposures,
        MediaKind::Panoramas => S::SmartAlbumPanoramas,
        MediaKind::TimeLapse => S::SmartAlbumTimelapses,
        MediaKind::SloMo => S::SmartAlbumSlomoVideos,
        MediaKind::Cinematic => S::SmartAlbumCinematic,
        MediaKind::Bursts => S::SmartAlbumBursts,
        MediaKind::Screenshots => S::SmartAlbumScreenshots,
        MediaKind::ScreenRecordings => S::SmartAlbumScreenRecordings,
        MediaKind::Animated => S::SmartAlbumAnimated,
        MediaKind::Raw => S::SmartAlbumRAW,
    }
}

impl PhotoProvider for PhotosLibrary {
    fn start(&self, token: u64, id: &str, want: Want, reach: Reach, sink: &Sink) {
        let known = {
            let mut s = self.state.lock().unwrap();
            s.running.insert(token, Running::Starting);
            s.assets.iter().find_map(|a| a.get(id)).cloned()
        };
        let id = id.to_owned();
        let request = Request {
            token,
            sink: sink.clone(),
            state: Arc::downgrade(&self.state),
            pools: Arc::downgrade(&self.pools),
        };
        // PhotoKit does the waiting for a whole file, wherever that is.
        let file = matches!(want, Want::Full | Want::Here);
        let local = !file && (want != Want::Middle || reach == Reach::Here);
        if !local && self.pools.stopping.waiting() >= MAX_STOPPING {
            return request.finish(Event::Failed);
        }
        let pool = match local {
            true => &self.pools.local,
            false => &self.pools.asking,
        };
        let disk = self.disk.clone();
        pool.run(token, move || {
            if !request.wanted() {
                return;
            }
            let Some(asset) = known.or_else(|| photo(&id)) else {
                return request.finish(Event::Failed);
            };
            match want {
                Want::Quick | Want::Tile => {
                    if want == Want::Quick {
                        // Known by the time someone rests on this photo.
                        *disk.lock().unwrap() = crate::space::left();
                    }
                    request.local(&asset, &[QUICK_EDGE]);
                }
                Want::Middle if reach == Reach::Here => request.local(&asset, MIDDLE_HERE),
                // A small picture, and someone asked for it: there's always room for that.
                Want::Middle if reach == Reach::Away => request.picture(&asset),
                // The small one is there already.
                Want::Local => request.local(&asset, &[MIDDLE_EDGE, 512.0]),
                Want::Middle => {
                    let left = crate::space::left();
                    *disk.lock().unwrap() = left;
                    match request.pools.upgrade() {
                        Some(pools) if left == DiskSpace::Low => {
                            let token = request.token;
                            let local = move || request.local(&asset, MIDDLE_HERE);
                            pools.local.run(token, local);
                        }
                        _ => request.picture(&asset),
                    }
                }
                Want::Full if reach == Reach::IfRoom => {
                    // The ones before it may have used up the room.
                    let left = crate::space::left();
                    *disk.lock().unwrap() = left;
                    request.file(&asset, left != DiskSpace::Low);
                }
                Want::Full | Want::Here => request.file(&asset, reach != Reach::Here),
                Want::Format => request.finish(match format(&asset.0) {
                    Some(known) => Event::Format(known),
                    None => Event::Failed,
                }),
            }
        });
    }

    fn disk_space(&self) -> DiskSpace {
        *self.disk.lock().unwrap()
    }

    fn connection(&self) -> Connection {
        self.connection.now()
    }

    fn cancel(&self, token: u64) {
        let known = self.state.lock().unwrap().running.remove(&token);
        for pool in [&self.pools.local, &self.pools.asking, &self.pools.convert] {
            pool.forget(token);
        }
        // One that's still starting finds its place gone, and cancels itself.
        if let Some(Running::Asked(number)) = known {
            self.pools.stop(token, number);
        }
    }
}

fn stop(number: PHImageRequestID) {
    // SAFETY: any number is fine, also one that's done.
    unsafe { PHImageManager::defaultManager().cancelImageRequest(number) }
}

/// One request, wherever it is. The library may be closed any time: then nothing is left to do.
#[derive(Clone)]
struct Request {
    token: u64,
    sink: Sink,
    state: Weak<Mutex<State>>,
    pools: Weak<Pools>,
}

impl Request {
    fn wanted(&self) -> bool {
        self.state
            .upgrade()
            .is_some_and(|s| s.lock().unwrap().running.contains_key(&self.token))
    }

    /// Remember PhotoKit's number for this request, or cancel it if nobody wants it any more.
    fn asked(&self, number: PHImageRequestID) {
        let still = self.state.upgrade().is_some_and(|s| {
            match s.lock().unwrap().running.get_mut(&self.token) {
                Some(r) => {
                    *r = Running::Asked(number);
                    true
                }
                None => false,
            }
        });
        if !still {
            match self.pools.upgrade() {
                Some(pools) => pools.stop(self.token, number),
                None => stop(number),
            }
        }
    }

    /// The last word on this request, if it's still wanted.
    fn finish(&self, event: Event) {
        let wanted = self
            .state
            .upgrade()
            .is_some_and(|s| s.lock().unwrap().running.remove(&self.token).is_some());
        if wanted {
            self.sink.send(self.token, event);
        }
    }

    /// What's on this Mac, the largest of `edges` that is.
    fn local(&self, asset: &Shared<PHAsset>, edges: &[f64]) {
        for (i, &edge) in edges.iter().enumerate() {
            if !self.wanted() {
                return;
            }
            let got: Arc<Mutex<Option<DecodedImage>>> = Arc::default();
            let into = got.clone();
            let full = size_of_asset(&asset.0);
            let answer = RcBlock::new(move |img: *mut NSImage, _: *mut NSDictionary| {
                // SAFETY: PhotoKit's image, or null, valid for this call.
                *into.lock().unwrap() = unsafe { img.as_ref() }.and_then(|i| convert(i, full));
            });
            let options = options(false);
            // SAFETY: a synchronous request answers once, on this thread, before it returns.
            unsafe {
                options.setSynchronous(true);
                request_image(&asset.0, edge, &options, &answer);
            }
            let picture = got.lock().unwrap().take();
            // PhotoKit hands out 64 pixels when it doesn't have the size.
            let enough = |p: &DecodedImage| {
                p.width.max(p.height) as f64 >= edge * 0.6
                    || (p.width >= p.orig_width && p.height >= p.orig_height)
            };
            match picture {
                Some(p) if enough(&p) || i + 1 == edges.len() => {
                    return self.finish(Event::Picture(Box::new(p)));
                }
                _ => {}
            }
        }
        self.finish(Event::Failed);
    }

    /// The middle picture, from iCloud if need be.
    fn picture(&self, asset: &Shared<PHAsset>) {
        let full = size_of_asset(&asset.0);
        let me = self.clone();
        let answer = RcBlock::new(move |img: *mut NSImage, info: *mut NSDictionary| {
            // SAFETY: PhotoKit's own objects, or null, valid for this call.
            let (img, rough) = unsafe { (Retained::retain(img), is_rough(info)) };
            let Some(img) = img else {
                if !rough {
                    me.finish(Event::Failed);
                }
                return;
            };
            // This may be the main thread. The image is ours to keep, and drawing it can wait
            // for a worker.
            let (request, img) = (me.clone(), Shared(img));
            let Some(pools) = me.pools.upgrade() else {
                return;
            };
            pools.convert.run(me.token, move || {
                let img = img;
                match convert(&img.0, full) {
                    Some(p) if rough => {
                        if request.wanted() {
                            request.sink.send(request.token, Event::Rough(Box::new(p)));
                        }
                    }
                    Some(p) => request.finish(Event::Picture(Box::new(p))),
                    None if rough => {}
                    None => request.finish(Event::Failed),
                }
            });
        });
        let options = options(true);
        self.report_progress(&options);
        // Looking the photo up may have taken a while, and from here on it's a download.
        if !self.wanted() {
            return;
        }
        // SAFETY: the block and options are copied by the call.
        let number = unsafe { request_image(&asset.0, MIDDLE_EDGE, &options, &answer) };
        self.asked(number);
    }

    /// The whole file, with its edits.
    fn file(&self, asset: &Shared<PHAsset>, network: bool) {
        let me = self.clone();
        let answer = RcBlock::new(
            move |data: *mut NSData,
                  uti: *mut NSString,
                  _: CGImagePropertyOrientation,
                  _: *mut NSDictionary| {
                // SAFETY: PhotoKit's own objects, or null, valid for this call.
                let (data, uti) = unsafe { (Retained::retain(data), uti.as_ref()) };
                let (Some(data), Some(uti)) = (data, uti.map(|u| u.to_string())) else {
                    return me.finish(Event::Failed);
                };
                // Copying tens of megabytes is a worker's job as well.
                let (request, data) = (me.clone(), Shared(data));
                if let Some(pools) = me.pools.upgrade() {
                    pools.convert.run(me.token, move || {
                        let data = data;
                        let ext = extension_of(&uti)
                            .map(Arc::from)
                            .or_else(|| system_extension(&uti))
                            .unwrap_or_else(|| "jpg".into());
                        request.finish(Event::File(HeldFile {
                            bytes: Arc::new(data.0.to_vec()),
                            ext,
                        }));
                    });
                }
            },
        );
        let options = options(network);
        self.report_progress(&options);
        if !self.wanted() {
            return;
        }
        // SAFETY: the block and options are copied by the call.
        let number = unsafe {
            PHImageManager::defaultManager()
                .requestImageDataAndOrientationForAsset_options_resultHandler(
                    &asset.0,
                    Some(&options),
                    &answer,
                )
        };
        self.asked(number);
    }

    fn report_progress(&self, options: &PHImageRequestOptions) {
        let me = self.clone();
        // PhotoKit may say the same again and again. Only more is a sign of life.
        let furthest = AtomicU64::new(0);
        let progress = RcBlock::new(
            move |part: f64, _: *mut NSError, stop: NonNull<Bool>, _: *mut NSDictionary| {
                if me.wanted() {
                    let now = (part.clamp(0.0, 1.0) * 1e6) as u64 + 1;
                    if furthest.fetch_max(now, Ordering::Relaxed) < now {
                        me.sink.send(me.token, Event::Progress);
                    }
                } else {
                    // SAFETY: PhotoKit's own flag, valid for this call.
                    unsafe { *stop.as_ptr() = Bool::YES };
                }
            },
        );
        // SAFETY: the setter copies the block.
        unsafe { options.setProgressHandler(RcBlock::as_ptr(&progress)) };
    }
}

fn options(network: bool) -> Retained<PHImageRequestOptions> {
    // SAFETY: a fresh object and plain setters.
    unsafe {
        let o = PHImageRequestOptions::new();
        o.setVersion(PHImageRequestOptionsVersion::Current);
        o.setDeliveryMode(PHImageRequestOptionsDeliveryMode::HighQualityFormat);
        o.setResizeMode(PHImageRequestOptionsResizeMode::Fast);
        o.setNetworkAccessAllowed(network);
        o
    }
}

/// # Safety
/// `answer` must be fine with running on any thread, now or later.
unsafe fn request_image(
    asset: &PHAsset,
    edge: f64,
    options: &PHImageRequestOptions,
    answer: &RcBlock<dyn Fn(*mut NSImage, *mut NSDictionary)>,
) -> PHImageRequestID {
    PHImageManager::defaultManager()
        .requestImageForAsset_targetSize_contentMode_options_resultHandler(
            asset,
            CGSize {
                width: edge,
                height: edge,
            },
            PHImageContentMode::AspectFit,
            Some(options),
            answer,
        )
}

fn size_of_asset(asset: &PHAsset) -> (u32, u32) {
    // SAFETY: plain property reads.
    unsafe {
        (
            asset.pixelWidth().try_into().unwrap_or(0),
            asset.pixelHeight().try_into().unwrap_or(0),
        )
    }
}

/// Whether this answer is a stopgap, with a better one to follow.
///
/// # Safety
/// `info` must be PhotoKit's info dictionary, or null.
unsafe fn is_rough(info: *mut NSDictionary) -> bool {
    let Some(info) = info.as_ref() else {
        return false;
    };
    let key: &AnyObject = PHImageResultIsDegradedKey.as_ref();
    let value: Option<Retained<AnyObject>> = msg_send![info, objectForKey: key];
    value
        .and_then(|v| v.downcast::<NSNumber>().ok())
        .is_some_and(|n| n.boolValue())
}

/// The one place that knows an iPhone would hand over a `UIImage` here.
fn convert(img: &NSImage, full: (u32, u32)) -> Option<DecodedImage> {
    // SAFETY: no rect, context or hints: the image at its own size.
    let cg: Retained<CGImage> =
        unsafe { img.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None)? };
    // SAFETY: a CGImage we hold for the length of the call.
    unsafe {
        blaze_decode::picture_from_cgimage(
            Retained::as_ptr(&cg).cast::<std::ffi::c_void>(),
            full,
            blaze_decode::LIBRARY_PICTURE,
        )
    }
}

/// What the system calls a type we don't name ourselves.
fn system_extension(uti: &str) -> Option<Arc<str>> {
    let class = AnyClass::get(c"UTType")?;
    // SAFETY: `+typeWithIdentifier:` and `preferredFilenameExtension`, both nullable.
    unsafe {
        let t: Option<Retained<AnyObject>> =
            msg_send![class, typeWithIdentifier: &*NSString::from_str(uti)];
        let ext: Option<Retained<NSString>> = msg_send![&*t?, preferredFilenameExtension];
        Some(ext?.to_string().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the system knows about clocks. Nothing here opens a photo library.
    /// Asked of the class, so no library is touched. A macOS without it is fine, but one where it takes or
    /// returns something else isn't.
    #[test]
    fn the_question_about_sharing_has_the_form_we_use() {
        use objc2::{encode::Encode, runtime::Bool, sel, ClassType};
        let ask = sel!(participatesInLibraryScope);
        if let Some(method) = PHAsset::class().instance_method(ask) {
            assert_eq!(method.arguments_count(), 2, "itself and its name");
            let returns = method.return_type();
            assert_eq!(returns.to_str().unwrap(), Bool::ENCODING.to_string());
        } else {
            println!("this macOS doesn't have it");
        }
    }

    #[test]
    fn the_system_knows_the_clocks_of_the_world() {
        let hours = |zone, at: f64| {
            let date = NSDate::dateWithTimeIntervalSince1970(at);
            clock(zone).secondsFromGMTForDate(&date) as f64 / 3600.0
        };
        let (summer, winter) = (1_566_666_720.0, 1_577_835_000.0); // 2019-08-24, 2019-12-31
        assert_eq!(hours(Some("Europe/Rome"), summer), 2.0);
        assert_eq!(hours(Some("Europe/Rome"), winter), 1.0);
        assert_eq!(hours(Some("Asia/Kathmandu"), winter), 5.75);
        assert_eq!(hours(Some("Nowhere/Atlantis"), summer), hours(None, summer));
    }
}
