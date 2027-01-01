//! Which kinds of files Browse lists, and which ones the viewer stops on (task #290, the owner's choice of 2027-01-01): a check and an
//! eye for each. View > Show is the same as the eyes. What both mean is in [`Settings`](crate::settings::Settings).

use super::*;
use crate::media::{Media, Types};
use crate::settings::AsFits;

/// A kind of file in Browse's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    pub media: Media,
    /// How many of them are in the folder, whether or not they're listed.
    pub count: usize,
    pub listed: bool,
    /// Whether the viewer stops on them. `None`: it can't show them.
    pub viewed: Option<bool>,
}

impl AppCore {
    /// The kinds that the folder in Browse has. In an archive, and among files that somebody views together, there are no settings: there
    /// it's a filter for now, and no kind has an eye.
    pub fn browse_kinds(&self) -> Vec<Kind> {
        let (settings, only) = (&self.settings, self.browse.types);
        let Some(listing) = self.kinds_by_settings() else {
            let counts = self.browse_view().counts;
            let here = Media::ALL.into_iter().zip(counts).filter(|(_, n)| *n > 0);
            let kind = |(media, count)| Kind {
                media,
                count,
                listed: only.is_empty() || only.has(media),
                viewed: None,
            };
            return here.map(kind).collect();
        };
        let here = Media::ALL.into_iter().zip(listing.here);
        here.filter(|(_, n)| *n > 0)
            .map(|(media, count)| {
                let listed =
                    settings.browse_all_files || settings.browse_has(media).or(listing.code_fits);
                let viewed = settings.viewer_has(media).or(listing.code_fits);
                Kind {
                    media,
                    count,
                    listed: if only.is_empty() {
                        listed
                    } else {
                        only.has(media)
                    },
                    viewed: (media != Media::Other).then_some(viewed),
                }
            })
            .collect()
    }

    /// The folder on a disk whose kinds the settings are about.
    fn kinds_by_settings(&self) -> Option<&crate::browse_folder::Listing> {
        let listing = self.browse.listing.as_ref()?;
        (listing.here.iter().any(|n| *n > 0)).then_some(listing)
    }

    /// Only this kind is listed for now, and nothing of it is kept.
    pub fn browse_only(&self) -> Option<Media> {
        let only = self.browse.types;
        let mut kinds = Media::ALL.into_iter().filter(|&m| only.has(m));
        kinds.next().filter(|_| kinds.next().is_none())
    }

    /// Whether somebody has hidden a kind that this folder has and that's usually there. Then the button says so, or people wonder where their files are.
    pub fn browse_hides_some(&self) -> bool {
        let usual = |m: Media| m != Media::Other && m != Media::Code;
        let hidden = |k: &Kind| !k.listed && usual(k.media);
        self.browse.types.is_empty() && self.browse_kinds().iter().any(hidden)
    }

    /// List only this kind for now, whatever is checked, or go back to what was.
    pub fn list_only(&mut self, media: Media) {
        let now = match self.browse_only() == Some(media) {
            true => Types::default(),
            false => Types::default().with(media, true),
        };
        self.browse_set_types(now);
    }

    /// List this kind of files in Browse, or don't. The viewer never stops on what isn't listed.
    pub fn list_kind(&mut self, media: Media, on: bool) {
        if self.kinds_by_settings().is_none() {
            return self.filter_kind(media, on);
        }
        // Only one was listed. A click leads back first.
        if !self.browse.types.is_empty() {
            return self.browse_set_types(Types::default());
        }
        let before = self.settings.shown();
        // All Files had everything checked. Without this kind, it's all the others.
        if std::mem::take(&mut self.settings.browse_all_files) {
            for other in Media::ALL {
                self.settings.set_browse_has(other, true);
            }
        }
        self.settings.set_browse_has(media, on);
        self.kinds_changed(before, None);
    }

    fn filter_kind(&mut self, media: Media, on: bool) {
        let kinds = self.browse_kinds();
        let listed = |k: &Kind| if k.media == media { on } else { k.listed };
        let wanted = kinds.iter().filter(|k| listed(k));
        let mut types = wanted.fold(Types::default(), |all, k| all.with(k.media, true));
        // All of them is no filter, and a filter that leaves nothing isn't one either.
        if kinds.iter().all(listed) {
            types = Types::default();
        }
        self.browse_set_types(types);
    }

    /// All Files, above the kinds.
    pub fn list_all(&mut self, all: bool) {
        // Only one was listed. A click leads back to the others.
        if !self.browse.types.is_empty() {
            return self.browse_set_types(Types::default());
        }
        self.browse_set_all_files(all);
    }

    /// What's read for the list: what's checked, and the kind that somebody wants to see by itself.
    pub(super) fn browse_lists(&self) -> crate::scan::Shown {
        let (mut shown, only) = (self.settings.browse_shown(), self.browse.types);
        for media in Media::ALL.into_iter().filter(|&m| only.has(m)) {
            match media {
                Media::Other => shown.others = true,
                Media::Code => shown.code = AsFits::Always,
                _ => {}
            }
            shown.kinds = shown.kinds.with(media, true);
        }
        shown
    }

    /// Let the viewer stop on this kind of files, or pass over them: View > Show, and the eye in Browse's menu.
    pub fn view_kind(&mut self, media: Media, on: bool) {
        let before = self.settings.shown();
        self.settings.set_viewer_has(media, on);
        self.kinds_changed(before, Some((media, on)));
    }

    /// For View > Show: the kinds with a check mark, and whether code goes by the folder, which is neither on nor off.
    pub fn viewed_kinds(&self) -> (Types, bool) {
        let has = |m: &Media| self.settings.viewer_has(*m) == AsFits::Always;
        let on = Media::ALL.into_iter().filter(has);
        let on = on.fold(Types::default(), |all, m| all.with(m, true));
        let by_folder = self.settings.viewer_has(Media::Code) == AsFits::Automatic;
        (on, by_folder)
    }

    /// Settings: code and data by the folder, always or never, in the viewer and in Browse.
    pub fn set_code_shown(&mut self, code: AsFits) {
        let before = self.settings.shown();
        self.settings.code_in_viewer = code;
        self.settings.code_in_browse = code;
        self.kinds_changed(before, None);
    }

    fn kinds_changed(&mut self, before: crate::scan::Shown, said: Option<(Media, bool)>) {
        self.save_settings_soon();
        self.browse.counts.look_again();
        self.browse.sizes.look_again();
        self.read_for_browse();
        self.emit_panels_changed();
        if self.settings.shown() == before {
            return;
        }
        let turned_on = said.is_none_or(|(_, on)| on);
        let mut message = said.map(|(media, on)| {
            let on = if on { "on" } else { "off" };
            format!("Show {}: {on}", words(media))
        });
        // What's on the screen is passed over from now on, so the nearest other one takes its place.
        let gone = |core: &Self, i: usize| {
            let media = Media::of(core.source.as_ref(), i);
            core.settings.viewer_has(media) == AsFits::Never
        };
        let mut cursor = self.current_photo_cursor();
        if let Some(here) = self.displayed_item.filter(|&i| gone(self, i)) {
            let others = (here + 1..self.source.len()).chain((0..here).rev());
            let other = others.into_iter().find(|&i| !gone(self, i));
            match other.and_then(|i| self.source.path(i)) {
                Some(path) => cursor = blaze_core::open::Cursor::At(path.to_path_buf()),
                // Another kind is back, and what was only still there because there was nothing else can go. With the place of a
                // photo the folder would be read as if somebody had opened that one.
                None if turned_on => cursor = blaze_core::open::Cursor::First,
                None => {
                    message = message.map(|m| format!("{m}. This folder has nothing else."));
                }
            }
        }
        self.emit_rescan_at(self.recursive, cursor);
        if let Some(message) = message {
            self.show_toast(&message);
        }
    }
}

fn words(media: Media) -> &'static str {
    match media {
        Media::Photo => "photos",
        Media::Video => "videos",
        Media::Audio => "audio files",
        Media::Document => "documents",
        Media::Code => "code and data",
        Media::Drawing => "drawings",
        Media::Model => "3D models",
        Media::Archive => "archives",
        Media::Other => "other files",
    }
}

#[cfg(test)]
#[path = "kinds_tests.rs"]
mod tests;
