//! Describe and Ask for a library's photos (task #295).
//!
//! The describer makes every picture small, so the one in between ([`Want::Middle`]) is all it needs,
//! and a photo that's only in the cloud keeps its original there. The worker starts at once and waits
//! for that picture. Where it's sent is up to the same settings as for folders.
//!
//! A video that's playing or paused is described as it is on screen, like everywhere in Blaze. Only
//! the player can say what that looks like, so the shell takes the frame from it.
//!
//! Only when someone asks: automatic descriptions are off here whatever the setting says, until
//! there's one for libraries. They'd go through someone's whole photo library as they browse.

use super::*;
use crate::describe::{Arrived, DescribeScan};
use crate::frame_capture::{FrameKey, FrameSource};
use crate::library_fetch::{PictureWanted, Want};
use crate::prompt::DescribeContext;
use blaze_source::library::LibraryItem;
use std::collections::HashMap;

/// Numbers for the frames asked for, in every album.
static NEXT_FRAME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Descriptions of an album's photos, while the album is put up again.
#[derive(Default)]
pub(super) struct Kept {
    done: Vec<(LibraryItem, Result<String, String>, Option<FrameKey>)>,
    under_way: Option<(LibraryItem, DescribeScan, Option<PictureWanted>)>,
}

impl AppCore {
    /// Whether an open Describe tab describes by itself.
    pub(super) fn describes_by_itself(&self) -> bool {
        self.settings.describe_auto && !self.source.remote()
    }

    /// Ask for the picture of `item` to describe, if this is a library. The worker reads it from the
    /// channel, or says why there's nothing in it. `None`: the frame can be read here.
    pub(super) fn library_picture_to_describe(
        &mut self,
        item: usize,
        frame: &FrameSource,
        cancel: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Option<(std::sync::mpsc::Receiver<Arrived>, &'static str)> {
        let film = matches!(frame, FrameSource::Video { .. });
        if !self.source.remote() || !(film || frame.is_still()) {
            return None;
        }
        let (to, picture) = std::sync::mpsc::channel();
        if let FrameSource::Video { at, .. } = frame {
            let player = self.video.as_ref().and_then(|v| v.as_native());
            if let (Some(lib), Some(player)) = (self.library.as_mut(), player) {
                let request_id = NEXT_FRAME.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                lib.frame_wanted = Some((request_id, to));
                self.effects.push(contract::CoreEffect::GrabVideoFrame {
                    request_id,
                    session_id: player.session_id,
                    at_secs: at.as_secs_f64(),
                    max_edge: crate::describe::MAX_EDGE,
                });
            }
            return Some((picture, crate::describe::NO_FRAME));
        }
        if let Some(lib) = self.library.as_mut() {
            // Someone asked, so earlier failures don't count.
            lib.worked(item, Want::Middle);
            lib.picture_wanted = Some(PictureWanted {
                item,
                to,
                cancel: Arc::clone(cancel),
            });
        }
        Some((picture, crate::describe::NO_PICTURE))
    }

    /// The shell has the frame it was asked for ([`GrabVideoFrame`]), as RGBA, or no pixels when it
    /// couldn't get one.
    ///
    /// [`GrabVideoFrame`]: contract::CoreEffect::GrabVideoFrame
    pub fn library_frame_ready(&mut self, request_id: u64, w: u32, h: u32, rgba: Vec<u8>) {
        let Some(lib) = self.library.as_mut() else {
            return;
        };
        let Some((_, to)) = lib.frame_wanted.take_if(|(id, _)| *id == request_id) else {
            return;
        };
        if w > 0 && h > 0 && rgba.len() == w as usize * h as usize * 4 {
            let color = blaze_decode::ColorTransform::srgb();
            let img = crate::frame_capture::rgba8_image(rgba, w, h, "Video", color);
            let _ = to.send(Arrived::Picture(Box::new(img)));
        }
    }

    /// What's known of a library's photo, for the prompt. The same facts as a file's, but from the
    /// library, so they don't depend on whether its file happens to be here. The place goes by its
    /// name.
    pub(super) fn library_context(&mut self, item: usize) -> DescribeContext {
        self.ensure_exif_cached(item);
        let fields = self.exif_cache.get(&item).map(|d| d.fields.as_slice());
        let file = crate::prompt::build_context("", fields.unwrap_or(&[]), None);
        let name = self.library_file_name(item);
        let name = name.unwrap_or(self.source.name(item));
        DescribeContext {
            filename: Some(name.to_string()).filter(|n| !n.is_empty()),
            folder: None,
            datetime: self.library_stamp(item),
            camera: file.camera,
            location: self.library_spot(item),
        }
    }

    /// Take the album's descriptions out before its photos get other places.
    pub(super) fn keep_descriptions(&mut self) -> Kept {
        let source = Arc::clone(&self.source);
        let photo = |i: usize| source.library_item(i).cloned();
        let frames = &self.frame_capture.described;
        let done = std::mem::take(&mut self.descriptions)
            .into_iter()
            .filter_map(|(i, text)| Some((photo(i)?, text, frames.get(&i).copied())))
            .collect();
        let gen = self.describe_gen;
        let scan = self.describe_scan.take().filter(|s| s.gen == gen);
        let wanted = self.library.as_mut().and_then(|l| l.picture_wanted.take());
        let under_way = scan.and_then(|s| Some((photo(s.item)?, s, wanted)));
        Kept { done, under_way }
    }

    /// And put them back, each with its own photo. One that has changed needs another description.
    pub(super) fn put_back_descriptions(&mut self, kept: Kept) {
        let source = Arc::clone(&self.source);
        let ids = kept.done.iter().map(|d| &*d.0.id);
        let ids: HashSet<_> = ids.chain(kept.under_way.iter().map(|u| &*u.0.id)).collect();
        if ids.is_empty() {
            return;
        }
        // Once through the album, which can have a hundred thousand photos.
        let places: HashMap<_, _> = (0..source.len())
            .filter_map(|i| Some((source.stable_id(i).filter(|id| ids.contains(id))?, i)))
            .collect();
        let place = |was: &LibraryItem| {
            let at = *places.get(&*was.id)?;
            let is = source.library_item(at)?;
            // Whether it's a favorite doesn't change the picture.
            let same = (is.width, is.height, is.taken) == (was.width, was.height, was.taken)
                && is.kind == was.kind;
            same.then_some(at)
        };
        let mut done = Vec::new();
        for (photo, text, frame) in &kept.done {
            done.extend(place(photo).map(|i| (i, text.clone(), frame.unwrap_or_default())));
        }
        let at = kept.under_way.as_ref().and_then(|u| place(&u.0));
        for (i, text, frame) in done {
            self.descriptions.insert(i, text);
            self.frame_capture.described.insert(i, frame);
        }
        if let (Some(i), Some((_, mut scan, wanted))) = (at, kept.under_way) {
            (scan.item, scan.gen) = (i, self.describe_gen);
            self.describe_scan = Some(scan);
            if let Some(lib) = self.library.as_mut() {
                lib.picture_wanted = wanted.map(|w| PictureWanted { item: i, ..w });
            }
        }
    }

    /// For an album that's put up again by itself: nobody loses a description they have, or wait for,
    /// because a new photo came. (Refresh is asked for, and starts over the way it does for a folder.)
    pub(super) fn with_descriptions_kept(&mut self, put_up: impl FnOnce(&mut Self)) {
        let kept = self.keep_descriptions();
        put_up(self);
        self.put_back_descriptions(kept);
    }
}

#[cfg(test)]
#[path = "library_describe_tests.rs"]
mod tests;
