//! Which kinds of files Browse lists, and which ones the viewer stops on (task #290, the owner's choice of 2027-01-01): a check and an
//! eye for each. View > Show is the same as the eyes. What both mean is in [`Settings`](crate::settings::Settings).

use super::*;
use crate::media::Media;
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
    /// The kinds that the folder in Browse has. Empty where there's nothing to choose, such as in an archive.
    pub fn browse_kinds(&self) -> Vec<Kind> {
        let Some(listing) = self.browse.listing.as_ref() else {
            return Vec::new();
        };
        if self.browse_view().all_files.is_none() {
            return Vec::new();
        }
        let all = self.settings.browse_all_files;
        let here = Media::ALL
            .into_iter()
            .zip(listing.here)
            .filter(|(_, n)| *n > 0);
        here.map(|(media, count)| {
            let listed = self.settings.browse_has(media).or(listing.code_fits);
            let viewed = self.settings.viewer_has(media).or(listing.code_fits);
            Kind {
                media,
                count,
                listed: all || listed,
                viewed: (media != Media::Other).then_some(viewed),
            }
        })
        .collect()
    }

    /// List this kind of files in Browse, or don't. The viewer never stops on what isn't listed.
    pub fn list_kind(&mut self, media: Media, on: bool) {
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

    /// Let the viewer stop on this kind of files, or pass over them: View > Show, and the eye in Browse's menu.
    pub fn view_kind(&mut self, media: Media, on: bool) {
        let before = self.settings.shown();
        self.settings.set_viewer_has(media, on);
        self.kinds_changed(before, Some((media, on)));
    }

    /// For View > Show: whether it has the check mark. For code it's what happens in the folder on the screen.
    pub fn views_kind(&self, media: Media) -> bool {
        let here = || {
            let items = 0..self.source.len().min(5000);
            items
                .into_iter()
                .any(|i| Media::of(self.source.as_ref(), i) == Media::Code)
        };
        match self.settings.viewer_has(media) {
            AsFits::Automatic => here(),
            chosen => chosen.or(false),
        }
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
