//! Changing the Mac's Photos library (task #258). Only ever because someone gave that very command.
//!
//! - Everything is looked up and checked first. PhotoKit raises an Objective-C exception for a change
//!   that isn't allowed, and that ends the app, so it's asked with `canPerformEditOperation`.
//! - A change request may only be made inside the block of `performChanges`, which does all of it or
//!   nothing.
//! - macOS asks before it deletes. PhotoKit then waits for that answer, and developers report that it
//!   sometimes never calls back. So nothing here waits either.

use crate::kit::{album, also_in_bursts, burst, listed};
use crate::workers::lock;
use blaze_app_core::library_change::{places_back, Answer, Cant, Change, Changed, PhotoId, Reply};
use blaze_app_core::library_tree::UNTITLED_ALBUM;
use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{Bool, ProtocolObject};
use objc2_foundation::{NSArray, NSError, NSFastEnumeration, NSMutableIndexSet, NSString};
use objc2_photos::{
    PHAsset, PHAssetChangeRequest, PHAssetCollection, PHAssetCollectionChangeRequest,
    PHAssetEditOperation, PHCollectionEditOperation, PHContentEditingOutput, PHFetchOptions,
    PHPhotoLibrary,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// `PHPhotosErrorUserCancelled`: someone said no.
const CANCELLED: isize = 3072;

pub(crate) type Photo = Retained<PHAsset>;

/// A change that's allowed, with everything it's about.
pub(crate) enum Step {
    Add(Retained<PHAssetCollection>, Vec<Photo>),
    /// Each with its place in the finished album, from the start to the end.
    Insert(Retained<PHAssetCollection>, Vec<(usize, Photo)>),
    TakeOut(Retained<PHAssetCollection>, Vec<Photo>),
    New(String, Vec<Photo>),
    Rename(Retained<PHAssetCollection>, String),
    Drop(Retained<PHAssetCollection>),
    Favorite(Vec<Photo>, bool),
    Delete(Vec<Photo>),
    /// With the new picture.
    Turn(Photo, Retained<PHContentEditingOutput>),
    /// To what it was before anyone edited it.
    Revert(Photo),
}

/// May take a moment, so this belongs on a worker.
pub(crate) fn change(change: &Change, reply: Reply) {
    autoreleasepool(|_| match change {
        Change::Turn { photo, turns, from } => crate::turn::turn(photo, *turns, *from, reply),
        _ => match prepare(change) {
            Ok((step, did)) => perform(step, did, reply),
            Err(answer) => reply(answer),
        },
    });
}

/// These photos, in this order. One that has left the library is passed over.
pub(crate) fn photos(ids: &[PhotoId]) -> Vec<(PhotoId, Photo)> {
    let names: Vec<_> = ids.iter().map(|id| NSString::from_str(id)).collect();
    let names = NSArray::from_retained_slice(&names);
    let options = also_in_bursts();
    // SAFETY: a class method with a list of strings.
    let found = unsafe { PHAsset::fetchAssetsWithLocalIdentifiers_options(&names, Some(&options)) };
    // Photos gives them in an order of its own.
    let mut found: HashMap<PhotoId, Photo> =
        listed(&found).into_iter().map(|p| (id_of(&p), p)).collect();
    let each = ids
        .iter()
        .filter_map(|id| Some((id.clone(), found.remove(id)?)));
    each.collect()
}

/// Whether any of these is still in the library, also a hidden one. Not what's in Recently Deleted:
/// PhotoKit doesn't find that. May take a moment.
pub(crate) fn has_any(ids: &[PhotoId]) -> bool {
    autoreleasepool(|_| {
        let names: Vec<_> = ids.iter().map(|id| NSString::from_str(id)).collect();
        let names = NSArray::from_retained_slice(&names);
        // SAFETY: a new options object with one plain property, and a class method with a list of
        // strings.
        unsafe {
            let also_hidden = also_in_bursts();
            also_hidden.setIncludeHiddenAssets(true);
            let found =
                PHAsset::fetchAssetsWithLocalIdentifiers_options(&names, Some(&also_hidden));
            found.count() > 0
        }
    })
}

fn id_of(photo: &PHAsset) -> PhotoId {
    // SAFETY: a plain property read.
    unsafe { photo.localIdentifier() }.to_string().into()
}

/// What's in an album now, in its order.
fn inside(album: &PHAssetCollection) -> Vec<PhotoId> {
    // SAFETY: a class method, with an album PhotoKit gave us and nil options.
    let all = unsafe { PHAsset::fetchAssetsInAssetCollection_options(album, None) };
    listed(&all).iter().map(|p| id_of(p)).collect()
}

/// Whether an album holds anything but `known`. PhotoKit doesn't tell about a hidden photo, not even when
/// asked for those (tried on macOS 15.8, where the Hidden album is locked). But macOS itself asks before an
/// album goes.
fn holds_others(album: &PHAssetCollection, known: &[PhotoId]) -> bool {
    // SAFETY: a new options object with one plain property, and a class method with an album PhotoKit
    // gave us.
    let all = unsafe {
        let options = PHFetchOptions::new();
        options.setIncludeHiddenAssets(true);
        PHAsset::fetchAssetsInAssetCollection_options(album, Some(&options))
    };
    listed(&all).iter().any(|p| !known.contains(&id_of(p)))
}

/// What an album is called in Blaze.
fn name_of(album: &PHAssetCollection) -> String {
    match crate::kit::title_of(album) {
        blank if blank.trim().is_empty() => UNTITLED_ALBUM.into(),
        title => title,
    }
}

fn album_for(
    id: &str,
    operation: PHCollectionEditOperation,
) -> Result<Retained<PHAssetCollection>, Answer> {
    let Some(album) = album(id) else {
        return Err(Answer::NotAllowed); // it's gone, and trying again won't help
    };
    // SAFETY: only asks.
    match unsafe { album.canPerformEditOperation(operation) } {
        true => Ok(album),
        false => Err(Answer::NotAllowed),
    }
}

pub(crate) fn allowed(
    photos: &[(PhotoId, Photo)],
    operation: PHAssetEditOperation,
) -> Result<(), Answer> {
    // SAFETY: only asks.
    let may = |p: &Photo| unsafe { p.canPerformEditOperation(operation) };
    match photos.iter().all(|(_, p)| may(p)) {
        true => Ok(()),
        false => Err(Answer::NotAllowed),
    }
}

/// Look everything up. What comes back is what will have changed. An empty step changes nothing.
fn prepare(change: &Change) -> Result<(Step, Changed), Answer> {
    use PHCollectionEditOperation as Op;
    let mut did = Changed::default();
    let mut only = |found: Vec<(PhotoId, Photo)>, keep: &dyn Fn(&PhotoId, &Photo) -> bool| {
        let kept: Vec<_> = found.into_iter().filter(|(id, p)| keep(id, p)).collect();
        did.photos = kept.iter().map(|(id, _)| id.clone()).collect();
        kept.into_iter().map(|(_, p)| p).collect::<Vec<_>>()
    };
    let step = match change {
        Change::Add { photos: ids, to } => {
            let album = album_for(to, Op::AddContent)?;
            let there: HashSet<_> = inside(&album).into_iter().collect();
            let found = photos(ids);
            let missing = ids.len() - found.len();
            let step = Step::Add(album, only(found, &|id, _| !there.contains(id)));
            did.missing = missing as u32;
            step
        }
        Change::PutBack {
            photos: ids,
            to,
            order,
        } => {
            let album = album_for(to, Op::AddContent)?;
            let mut found: HashMap<_, _> = photos(ids).into_iter().collect();
            let known = ids.iter().filter(|id| found.contains_key(*id));
            let known: Vec<_> = known.cloned().collect();
            let places = places_back(&inside(&album), order, &known);
            did.photos = places.iter().map(|(_, id)| id.clone()).collect();
            let photo = |(at, id)| Some((at, found.remove(&id)?));
            Step::Insert(album, places.into_iter().filter_map(photo).collect())
        }
        Change::TakeOut { photos: ids, from } => {
            let album = album_for(from, Op::RemoveContent)?;
            let order = inside(&album);
            let there: HashSet<_> = order.iter().cloned().collect();
            let gone = only(photos(ids), &|id, _| there.contains(id));
            did.order = order;
            Step::TakeOut(album, gone)
        }
        Change::NewAlbum { title, photos: ids } => {
            Step::New(title.clone(), only(photos(ids), &|_, _| true))
        }
        Change::Rename { album, title, was } => {
            did.album = Some(album.clone());
            let there = album_for(album, Op::Rename)?;
            if name_of(&there) != *was {
                return Err(Answer::Cant(Cant::Changed));
            }
            Step::Rename(there, title.clone())
        }
        Change::DropAlbum {
            album,
            title,
            photos: ids,
        } => {
            let album = album_for(album, Op::Delete)?;
            if name_of(&album) != *title || holds_others(&album, ids) {
                return Err(Answer::NotAllowed);
            }
            Step::Drop(album)
        }
        Change::Favorite { photos: ids, on } => {
            let found = photos(ids);
            allowed(&found, PHAssetEditOperation::Properties)?;
            // SAFETY: a plain property read.
            let other = |_: &PhotoId, p: &Photo| unsafe { p.isFavorite() } != *on;
            Step::Favorite(only(found, &other), *on)
        }
        Change::Delete { photos: ids } => {
            let found = photos(ids);
            allowed(&found, PHAssetEditOperation::Delete)?;
            // SAFETY: a plain property read.
            let stands = found.iter().filter(|(_, p)| unsafe { p.representsBurst() });
            let bursts = stands.filter_map(|(_, p)| burst(p));
            let all = bursts.flat_map(|b| listed(&b)).map(|p| id_of(&p));
            let with_it = all.filter(|id| !ids.contains(id)).collect();
            let step = Step::Delete(only(found, &|_, _| true));
            did.with_it = with_it;
            step
        }
        // `turn.rs` sees to it: that takes more than a look.
        Change::Turn { .. } => return Err(Answer::NotAllowed),
    };
    Ok((step, did))
}

fn nothing_to_do(step: &Step) -> bool {
    match step {
        Step::Add(_, p) | Step::TakeOut(_, p) | Step::Favorite(p, _) | Step::Delete(p) => {
            p.is_empty()
        }
        Step::Insert(_, p) => p.is_empty(),
        Step::New(..) | Step::Rename(..) | Step::Drop(_) | Step::Turn(..) | Step::Revert(_) => {
            false
        }
    }
}

pub(crate) fn perform(step: Step, did: Changed, reply: Reply) {
    if nothing_to_do(&step) {
        return reply(Answer::Done(did));
    }
    let made: Arc<Mutex<Made>> = Arc::default();
    let new = made.clone();
    let deletes = matches!(step, Step::Delete(_));
    // PhotoKit runs it on a queue of its own, and only once. Albums and photos may be used on any
    // thread (Apple marks both `NS_SWIFT_SENDABLE`).
    let changes = RcBlock::new(move || {
        // SAFETY: this is the block of `performChanges`, the only place change requests may be made,
        // and `prepare` has asked whether each may.
        unsafe { request(&step, &new) }
    });
    // PhotoKit calls it once. Should it ever do so twice, the second time says nothing.
    let waiting = Mutex::new(Some((did, reply)));
    let done = RcBlock::new(move |ok: Bool, error: *mut NSError| {
        let Some((mut did, reply)) = waiting.lock().unwrap().take() else {
            return;
        };
        let made = std::mem::take(&mut *lock(&made));
        if made.refused {
            return reply(Answer::NotAllowed);
        }
        if ok.as_bool() {
            did.album = made.album.or(did.album);
            if deletes {
                look_what_went(&mut did);
            }
            return reply(Answer::Done(did));
        }
        // SAFETY: PhotoKit passes an error or nil.
        reply(why(unsafe { error.as_ref() }));
    });
    // SAFETY: a class method, and the documented method with its two blocks, which PhotoKit copies.
    // By hand, because the crate's own version needs all of `dispatch2` for the type of the first.
    unsafe {
        let library = PHPhotoLibrary::sharedPhotoLibrary();
        let () = msg_send![&*library, performChanges: &*changes, completionHandler: &*done];
    }
}

/// Photos says yes to a deletion, and may keep some of it: a photo that someone has picked in a burst
/// stays, and so do the picked ones when the burst goes. See `blaze_app_core::bursts::deleted`.
fn look_what_went(did: &mut Changed) {
    let there = |ids: &[PhotoId]| -> HashSet<PhotoId> {
        photos(ids).into_iter().map(|(id, _)| id).collect()
    };
    let kept = there(&did.photos);
    let (stayed, gone) = std::mem::take(&mut did.photos)
        .into_iter()
        .partition(|id| kept.contains(id));
    (did.stayed, did.photos) = (stayed, gone);
    let kept = there(&did.with_it);
    did.with_it.retain(|id| !kept.contains(id));
}

fn why(error: Option<&NSError>) -> Answer {
    let Some(error) = error else {
        return Answer::Failed("no reason given".into());
    };
    let domain = error.domain().to_string();
    match error.code() {
        CANCELLED if domain == "PHPhotosErrorDomain" => Answer::Refused,
        code => Answer::Failed(format!("{domain} {code}")),
    }
}

/// What came of asking for a change, inside the block.
#[derive(Default)]
struct Made {
    /// The new album.
    album: Option<Arc<str>>,
    /// PhotoKit gave no request for the album, because it can't be changed any more. It would call
    /// that a success: nothing was asked for, and nothing went wrong.
    refused: bool,
}

/// # Safety
/// Only inside the block of `performChanges`.
unsafe fn request(step: &Step, made: &Mutex<Made>) {
    let list = |photos: &[Photo]| NSArray::from_retained_slice(photos);
    fn all(list: &NSArray<PHAsset>) -> &ProtocolObject<dyn NSFastEnumeration> {
        ProtocolObject::from_ref(list)
    }
    let edit = |album: &PHAssetCollection| {
        let edit = PHAssetCollectionChangeRequest::changeRequestForAssetCollection(album);
        lock(made).refused |= edit.is_none();
        edit
    };
    match step {
        Step::Add(album, photos) => {
            if let Some(edit) = edit(album) {
                edit.addAssets(all(&list(photos)));
            }
        }
        Step::Insert(album, photos) => {
            if let Some(edit) = edit(album) {
                // The places are those in the finished album, as Apple wants them for several.
                let places = NSMutableIndexSet::new();
                photos.iter().for_each(|(at, _)| places.addIndex(*at));
                let photos: Vec<_> = photos.iter().map(|(_, p)| p.clone()).collect();
                edit.insertAssets_atIndexes(all(&list(&photos)), &places);
            }
        }
        Step::TakeOut(album, photos) => {
            if let Some(edit) = edit(album) {
                edit.removeAssets(all(&list(photos)));
            }
        }
        Step::New(title, photos) => {
            let title = NSString::from_str(title);
            let new =
                PHAssetCollectionChangeRequest::creationRequestForAssetCollectionWithTitle(&title);
            if !photos.is_empty() {
                new.addAssets(all(&list(photos)));
            }
            let id = new.placeholderForCreatedAssetCollection().localIdentifier();
            lock(made).album = Some(id.to_string().into());
        }
        Step::Rename(album, title) => {
            if let Some(edit) = edit(album) {
                edit.setTitle(&NSString::from_str(title));
            }
        }
        Step::Drop(album) => {
            let one = NSArray::from_retained_slice(std::slice::from_ref(album));
            PHAssetCollectionChangeRequest::deleteAssetCollections(ProtocolObject::from_ref(&*one));
        }
        Step::Favorite(photos, on) => {
            for photo in photos {
                PHAssetChangeRequest::changeRequestForAsset(photo).setFavorite(*on);
            }
        }
        Step::Delete(photos) => PHAssetChangeRequest::deleteAssets(all(&list(photos))),
        Step::Turn(photo, output) => {
            PHAssetChangeRequest::changeRequestForAsset(photo)
                .setContentEditingOutput(Some(output));
        }
        Step::Revert(photo) => {
            PHAssetChangeRequest::changeRequestForAsset(photo).revertAssetContentToOriginal();
        }
    }
}
