//! Saving a rotation to the Mac's Photos library (task #258), as an edit that Photos can revert.
//!
//! - The library keeps the original. The edit is a new picture beside it (`draw.rs`), with a note of ours
//!   that says how far it's turned. Next time we find that note, draw from the original again, and add
//!   up. Back at the start, the edit goes, and nothing is left of it.
//! - Somebody else's edit is left alone. Photos keeps one per photo, so ours would take its place, and
//!   nobody could adjust theirs any more.
//! - A Live Photo's film is turned too, by Apple's own code. That leaves out the still's HDR, so the still
//!   is drawn by us, and gets the mark that ties it to the new film.

use crate::draw::{self, Format};
use crate::edit::{allowed, perform, photos, Step};
use crate::kit::Shared;
use blaze_app_core::library_change::{Answer, Cant, Changed, PhotoId, Reply};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ProtocolObject};
use objc2::{msg_send, AnyThread};
use objc2_foundation::{NSData, NSDictionary, NSError, NSFileManager, NSString, NSURL};
use objc2_photos::{
    PHAdjustmentData, PHAsset, PHAssetEditOperation, PHAssetMediaSubtype, PHAssetMediaType,
    PHAssetPlaybackStyle, PHAssetResource, PHAssetResourceType, PHContentEditingInput,
    PHContentEditingInputRequestOptions, PHContentEditingOutput, PHLivePhotoEditingContext,
    PHLivePhotoFrame,
};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Whose note it is, and how to read it. ⚠ In people's libraries, so never change what these mean.
const OURS: &str = "ca.fullspec.BlazeViewer.rotation";
const VERSION: &str = "1";

/// One photo on its way, from thread to thread.
struct Turn {
    id: PhotoId,
    /// Apple marks it as safe to share.
    photo: Shared<PHAsset>,
    turns: u8,
    /// Only if it's turned that far now.
    from: Option<u8>,
    reply: Reply,
    times: Times,
}

/// How long the steps of a save take, for `PB_PERF=1` (task #288). Never which photo.
struct Times {
    /// It has a film as well, which takes longer to bring and to turn.
    live: bool,
    /// To look it up, and to see whether it may be turned. Photos is asked about its files for that.
    looked: Duration,
    asked: Instant,
    /// How often Photos has said that a part of it is here. For one that's on this Mac it only says that
    /// it's done.
    parts: Arc<AtomicU32>,
    here: Option<Instant>,
}

impl Times {
    fn new(began: Instant, photo: &PHAsset) -> Self {
        // SAFETY: a plain property read.
        let kinds = unsafe { photo.mediaSubtypes() };
        Self {
            live: kinds.contains(PHAssetMediaSubtype::PhotoLive),
            looked: began.elapsed(),
            asked: Instant::now(),
            parts: Arc::default(),
            here: None,
        }
    }

    /// The picture is drawn. What's left is up to Photos.
    fn print_at_the_end(self, reply: Reply) -> Reply {
        if std::env::var_os("PB_PERF").is_none() {
            return reply;
        }
        let drawn = Instant::now();
        Box::new(move |answer| {
            let ms = |from: Instant, to: Instant| to.saturating_duration_since(from).as_millis();
            let here = self.here.unwrap_or(drawn);
            let parts = self.parts.load(Ordering::Relaxed);
            eprintln!(
                "[perf] save rotation ({}): looked it up in {} ms, waited {} ms for the original (it came in {parts} parts), drew for {} ms, Photos took {} ms",
                if self.live { "Live Photo" } else { "still" },
                self.looked.as_millis(),
                ms(self.asked, here),
                ms(here, drawn),
                ms(drawn, Instant::now()),
            );
            reply(answer);
        })
    }
}

/// What an edit needs from Photos: the original with all that belongs to it, also from iCloud. `parts`
/// counts how often some of it came.
fn everything(parts: &Arc<AtomicU32>) -> Retained<PHContentEditingInputRequestOptions> {
    let parts = parts.clone();
    // SAFETY: a new options object, with a block that reads two strings and one that counts.
    unsafe {
        let options = PHContentEditingInputRequestOptions::new();
        options.setNetworkAccessAllowed(true);
        let known =
            RcBlock::new(|note: NonNull<PHAdjustmentData>| Bool::new(is_ours(note.as_ref())));
        options.setCanHandleAdjustmentData(&known);
        let coming = RcBlock::new(move |part: f64, _: NonNull<Bool>| {
            parts.fetch_add(u32::from(part < 1.0), Ordering::Relaxed);
        });
        options.setProgressHandler(Some(&coming));
        options
    }
}

/// Have Photos bring what a saved rotation will need. It keeps that, so there's nothing to hold on to.
pub(crate) fn get_ready(photo: &PHAsset) {
    let done = RcBlock::new(|_: *mut PHContentEditingInput, _: NonNull<NSDictionary>| {});
    // SAFETY: the documented method with options made here, and a block that PhotoKit copies.
    unsafe {
        photo.requestContentEditingInputWithOptions_completionHandler(
            Some(&everything(&Arc::default())),
            &done,
        );
    }
}

/// May take a moment, so this belongs on a worker. The original may have to come from iCloud first.
pub(crate) fn turn(id: &PhotoId, turns: u8, from: Option<u8>, reply: Reply) {
    let began = Instant::now();
    let Some((_, photo)) = photos(std::slice::from_ref(id)).pop() else {
        return reply(Answer::NotAllowed); // it's gone
    };
    if let Err(answer) = may(id, &photo) {
        return reply(answer);
    }
    let times = Times::new(began, &photo);
    let options = everything(&times.parts);
    let asked = photo.clone();
    // PhotoKit calls it once. Should it ever do so twice, the second time says nothing.
    let waiting = Mutex::new(Some(Turn {
        id: id.clone(),
        photo: Shared(photo),
        turns,
        from,
        reply,
        times,
    }));
    let done = RcBlock::new(
        move |input: *mut PHContentEditingInput, _: NonNull<NSDictionary>| {
            let Some(mut turn) = waiting.lock().unwrap().take() else {
                return;
            };
            turn.times.here = Some(Instant::now());
            // SAFETY: PhotoKit passes an object or nil. It's ours from here on, and only that thread's.
            let Some(input) = (unsafe { Retained::retain(input) }).map(Shared) else {
                return (turn.reply)(Answer::Failed("no original".into()));
            };
            // Perhaps on the main thread, and drawing takes a tenth of a second.
            std::thread::spawn(move || turn.draw(input));
        },
    );
    // SAFETY: the documented method with options made here, and a block that PhotoKit copies.
    unsafe { asked.requestContentEditingInputWithOptions_completionHandler(Some(&options), &done) };
}

/// Whether it's a picture that can be drawn anew without losing what makes it one.
#[allow(deprecated)] // what replaces `uniformTypeIdentifier` isn't in macOS 14
fn may(id: &PhotoId, photo: &Retained<PHAsset>) -> Result<(), Answer> {
    allowed(
        &[(id.clone(), photo.clone())],
        PHAssetEditOperation::Content,
    )?;
    // SAFETY: plain property reads, and a class method with a photo.
    unsafe {
        if photo.mediaType() != PHAssetMediaType::Image {
            return Err(Answer::NotAllowed);
        }
        if photo
            .mediaSubtypes()
            .contains(PHAssetMediaSubtype::SpatialMedia)
        {
            return Err(Answer::Cant(Cant::Spatial));
        }
        let files = PHAssetResource::assetResourcesForAsset(photo);
        let original = files
            .iter()
            .find(|f| f.r#type() == PHAssetResourceType::Photo);
        match original.is_some_and(|f| is_raw(&f.uniformTypeIdentifier())) {
            true => Err(Answer::Cant(Cant::Raw)),
            false => Ok(()),
        }
    }
}

/// The system's name for a kind of file.
fn kind(uti: &NSString) -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"UTType")?;
    // SAFETY: `+typeWithIdentifier:`, which may answer nil.
    unsafe { msg_send![class, typeWithIdentifier: uti] }
}

fn is_raw(uti: &NSString) -> bool {
    let raw = kind(&NSString::from_str("public.camera-raw-image"));
    let Some((this, raw)) = kind(uti).zip(raw) else {
        return false;
    };
    // SAFETY: `-conformsToType:`, with another of its own kind.
    unsafe { msg_send![&*this, conformsToType: &*raw] }
}

fn is_ours(note: &PHAdjustmentData) -> bool {
    // SAFETY: plain property reads.
    let (who, how) = unsafe { (note.formatIdentifier(), note.formatVersion()) };
    who.to_string() == OURS && how.to_string() == VERSION
}

/// How far we've turned it before.
fn so_far(note: &PHAdjustmentData) -> Option<u8> {
    // SAFETY: a plain property read.
    let data = unsafe { note.data() };
    match data.to_vec().as_slice() {
        [n @ b'0'..=b'3'] if is_ours(note) => Some(n - b'0'),
        _ => None,
    }
}

fn note(turns: u8) -> Retained<PHAdjustmentData> {
    let data = NSData::with_bytes(&[b'0' + turns]);
    // SAFETY: the documented initializer.
    unsafe {
        PHAdjustmentData::initWithFormatIdentifier_formatVersion_data(
            PHAdjustmentData::alloc(),
            &NSString::from_str(OURS),
            &NSString::from_str(VERSION),
            &data,
        )
    }
}

/// An edit being made: the picture to draw from, and where Photos wants the new one.
struct Edit {
    from: Retained<NSURL>,
    to: Retained<NSURL>,
    output: Retained<PHContentEditingOutput>,
    format: Format,
    turns: u8,
}

/// Given to one other thread for good. The first one doesn't look at it again.
struct Handed(Edit);
// SAFETY: that, and nothing in it belongs to a thread.
unsafe impl Send for Handed {}

impl Handed {
    fn take(self) -> Edit {
        self.0
    }
}

impl Turn {
    /// `now` = how far that turns it from the original.
    fn save(self, step: Step, now: u8) {
        let did = Changed {
            photos: vec![self.id],
            turned: Some(now),
            ..Changed::default()
        };
        perform(step, did, self.times.print_at_the_end(self.reply));
    }

    fn fail(self, why: impl std::fmt::Display) {
        (self.reply)(Answer::Failed(why.to_string()));
    }

    /// Whether there's more than one frame, of which a turned picture would keep the first. Photos calls
    /// every GIF animated, so only the file can tell.
    fn moves(&self, input: &PHContentEditingInput) -> bool {
        // SAFETY: plain property reads.
        let (style, file) = unsafe { (self.photo.0.playbackStyle(), input.fullSizeImageURL()) };
        style == PHAssetPlaybackStyle::ImageAnimated
            && file
                .and_then(|url| url.path())
                .and_then(|path| std::fs::read(path.to_string()).ok())
                .is_none_or(|bytes| blaze_decode::detect_animation(&bytes).is_some())
    }

    fn draw(self, input: Shared<PHContentEditingInput>) {
        let input = input.0;
        // SAFETY: plain property reads.
        let (before, edited) = unsafe {
            let before = input.adjustmentData().and_then(|n| so_far(&n));
            (before, self.photo.0.hasAdjustments())
        };
        let theirs = edited && before.is_none();
        if self
            .from
            .is_some_and(|from| theirs || before.unwrap_or(0) != from)
        {
            return (self.reply)(Answer::Cant(Cant::Changed));
        }
        if theirs {
            return (self.reply)(Answer::Cant(Cant::Edited));
        }
        if before.is_none() && self.moves(&input) {
            return (self.reply)(Answer::Cant(Cant::Animated));
        }
        let turns = (before.unwrap_or(0) + self.turns) % 4;
        if turns == 0 {
            let photo = self.photo.0.clone();
            return self.save(Step::Revert(photo), turns);
        }
        let edit = match Edit::new(&input, turns) {
            Ok(edit) => edit,
            Err(why) => return self.fail(why),
        };
        // SAFETY: a plain property read.
        let live = unsafe { self.photo.0.mediaSubtypes() }.contains(PHAssetMediaSubtype::PhotoLive);
        match live {
            true => self.film(&input, edit),
            false => self.still(edit, None),
        }
    }

    /// Both halves of a Live Photo.
    fn film(self, input: &PHContentEditingInput, edit: Edit) {
        let quarters = draw::exif(edit.turns);
        let frame = RcBlock::new(
            move |frame: NonNull<ProtocolObject<dyn PHLivePhotoFrame>>,
                  _: NonNull<*mut NSError>| {
                // SAFETY: Photos passes a frame, and takes the new picture over from the pool.
                unsafe {
                    let image = frame.as_ref().image();
                    Retained::autorelease_ptr(image.imageByApplyingOrientation(quarters))
                }
            },
        );
        // SAFETY: the documented initializer, and a setter that copies the block.
        let context = unsafe {
            let context = PHLivePhotoEditingContext::alloc();
            PHLivePhotoEditingContext::initWithLivePhotoEditingInput(context, input).inspect(|c| {
                c.setFrameProcessor(RcBlock::as_ptr(&frame));
            })
        };
        let Some(context) = context else {
            return self.fail("no film");
        };
        let output = edit.output.clone();
        // Apple's code stops when nobody holds it any more, so the block does.
        let waiting = Mutex::new(Some((self, Shared(context.clone()), Handed(edit))));
        let done = RcBlock::new(move |ok: Bool, error: *mut NSError| {
            let Some((turn, context, edit)) = waiting.lock().unwrap().take() else {
                return;
            };
            if !ok.as_bool() {
                // SAFETY: Photos passes an error or nil.
                let why = unsafe { error.as_ref() }.map(|e| format!("{} {}", e.domain(), e.code()));
                return turn.fail(why.unwrap_or_else(|| "no reason given".into()));
            }
            std::thread::spawn(move || {
                let (edit, _context) = (edit.take(), context);
                let mark = draw::pair(&edit.to);
                turn.still(edit, mark.as_deref());
            });
        });
        // SAFETY: the documented method. Photos copies the block.
        unsafe { context.saveLivePhotoToOutput_options_completionHandler(&output, None, &done) };
    }

    fn still(self, edit: Edit, pair: Option<&str>) {
        // In a Live Photo, Apple's code has put its own here.
        let _ = NSFileManager::defaultManager().removeItemAtURL_error(&edit.to);
        if let Err(why) = draw::turned(&edit.from, &edit.to, edit.turns, edit.format, pair) {
            return self.fail(why);
        }
        // SAFETY: a setter.
        unsafe { edit.output.setAdjustmentData(Some(&note(edit.turns))) };
        let photo = self.photo.0.clone();
        self.save(Step::Turn(photo, edit.output), edit.turns);
    }
}

impl Edit {
    #[allow(deprecated)] // as above
    fn new(input: &PHContentEditingInput, turns: u8) -> Result<Self, String> {
        // SAFETY: plain property reads, the documented initializer, and a method of macOS 14 with the
        // kind of file it wants.
        unsafe {
            let from = input.fullSizeImageURL().ok_or("no file")?;
            let uti = input.uniformTypeIdentifier().ok_or("no kind")?;
            let format = Format::of(&uti.to_string());
            let output = PHContentEditingOutput::alloc();
            let output = PHContentEditingOutput::initWithContentEditingInput(output, input);
            let kind = kind(&NSString::from_str(format.uti())).ok_or("no such kind")?;
            // Also tells Apple's code for Live Photos which format to use.
            let to: Result<Retained<NSURL>, Retained<NSError>> =
                msg_send![&*output, renderedContentURLForType: &*kind, error: _];
            let to = to.map_err(|e| format!("{} {}", e.domain(), e.code()))?;
            Ok(Self {
                from,
                to,
                output,
                format,
                turns,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_note_counts() {
        for turns in 1..4 {
            assert_eq!(so_far(&note(turns)), Some(turns));
        }
        let other = |who, how, data: &[u8]| {
            // SAFETY: the documented initializer.
            let note = unsafe {
                PHAdjustmentData::initWithFormatIdentifier_formatVersion_data(
                    PHAdjustmentData::alloc(),
                    &NSString::from_str(who),
                    &NSString::from_str(how),
                    &NSData::with_bytes(data),
                )
            };
            (is_ours(&note), so_far(&note))
        };
        assert_eq!(other("com.apple.photo", "1.12", b"1"), (false, None));
        assert_eq!(other(OURS, "2", b"1"), (false, None), "from a later Blaze");
        assert_eq!(
            other(OURS, VERSION, b"90"),
            (true, None),
            "not ours after all"
        );
    }

    #[test]
    fn a_raw_photo_is_told_by_its_kind() {
        let raw = |uti| is_raw(&NSString::from_str(uti));
        assert!(raw("com.adobe.raw-image") && raw("com.sony.arw-raw-image"));
        assert!(!raw("public.heic") && !raw("public.jpeg") && !raw("no.such.kind"));
    }
}
