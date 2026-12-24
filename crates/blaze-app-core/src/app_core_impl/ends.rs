//! The `AppCore` half of [`ends`](crate::ends): the ends of a list (task #291).

use super::*;
use crate::ends::{say, went_round, Time};
use blaze_source::library::CollectionId;

/// Where a step begins, for finding out later whether it went past the end.
pub(super) struct From {
    at: Option<usize>,
    deck: u64,
    /// The step may put in what's new in the library, and then the places are others.
    id: Option<String>,
}

impl AppCore {
    /// Which way time goes, in a list the library sorts by date. Not in a burst: that's a moment.
    fn time_goes(&self) -> Option<Time> {
        if !self.source.remote() || self.in_burst() || self.among_selected() {
            return None;
        }
        match self.album_order() {
            0 => Some(Time::NewestFirst),
            1 => Some(Time::OldestFirst),
            _ => None,
        }
    }

    /// "photo", or "video" in a list of nothing else.
    fn what_a_list_holds(&self) -> &'static str {
        use blaze_source::library::MediaKind as Kind;
        match self.library_view.as_ref().and_then(|v| v.current.as_ref()) {
            Some(CollectionId::Media(
                Kind::Videos
                | Kind::SloMo
                | Kind::TimeLapse
                | Kind::Cinematic
                | Kind::ScreenRecordings,
            )) => "video",
            _ => "photo",
        }
    }

    /// Moving on: the message about the end was about another photo.
    pub(super) fn leave_the_end(&mut self) {
        let told = self.ends.leave(self.now);
        if told == Some(self.toast_seq) && self.toast_native.is_some() {
            self.clear_toast();
        }
    }

    pub(super) fn step_from(&self) -> From {
        let at = self.playlist.current();
        let view = self.library_view.as_ref();
        let news = view.is_some_and(|v| v.news.here.is_some() || !v.gone.is_empty());
        let id = at.filter(|_| news).and_then(|at| self.source.stable_id(at));
        From {
            at,
            deck: self.content_gen,
            id: id.map(str::to_owned),
        }
    }

    /// Say so when a step has gone past the end.
    pub(super) fn say_went_round(&mut self, nav: Nav, from: From, how: Step) {
        let at = match from.deck == self.content_gen {
            true => from.at,
            false => {
                (0..self.source.len()).find(|&i| self.source.stable_id(i) == from.id.as_deref())
            }
        };
        let len = match self.among_selected() {
            true => self.selection.len(),
            false => self.source.len(),
        };
        let step = at.zip(self.playlist.current());
        let Some(round) = step.and_then(|step| went_round(nav, step, len)) else {
            return;
        };
        let time = self.time_goes();
        if how == Step::Slideshow && time.is_none() {
            return; // that goes round for hours, with nobody there who wonders
        }
        let live = self.space_toggles_video();
        let back = match nav {
            Nav::Forward => Action::Prev,
            _ => Action::Next,
        };
        let back = self
            .keymap
            .menu_hint(back, live)
            .map(|c| c.shortcut_label());
        let back = back.unwrap_or_default();
        self.show_toast(&say(round, time, self.what_a_list_holds(), &back));
        self.ends.told = time.map(|_| (self.now, self.toast_seq));
    }
}

#[cfg(test)]
mod tests {
    use crate::app_core_impl::test_support::{five_photos, photos_named, test_core};
    use crate::blaze_key::BlazeKey;
    use crate::contract::{CoreEvent, Modifiers};
    use crate::{AppCore, Nav};

    fn at(photo: usize) -> AppCore {
        let mut core = test_core();
        core.source = five_photos();
        core.playlist = blaze_core::Playlist::new(5, 7).with_cursor(photo);
        core.displayed_item = Some(photo);
        core.target_item = Some(photo);
        core.native_toast = true;
        core
    }

    fn said(core: &AppCore) -> &str {
        let toast = core.toast_native.as_ref();
        toast.map_or("", |t| t.message.as_str())
    }

    #[test]
    fn a_folder_goes_round_at_once_and_says_so() {
        let mut core = at(3);
        core.advance(Nav::Forward);
        assert_eq!((core.playlist.current(), said(&core)), (Some(4), ""));
        core.displayed_item = Some(4);
        core.advance(Nav::Forward);
        assert_eq!(core.playlist.current(), Some(0));
        assert_eq!(said(&core), "Back to the beginning");
        core.displayed_item = Some(0);
        core.advance(Nav::Backward);
        assert_eq!(core.playlist.current(), Some(4));
        assert_eq!(said(&core), "Jumped to the end");
    }

    /// It goes through the same door as every other key.
    #[test]
    fn so_does_the_key() {
        let mut core = at(4);
        core.handle(CoreEvent::KeyDown {
            key: BlazeKey::Space,
            mods: Modifiers::default(),
            repeat: false,
        });
        assert_eq!(core.playlist.current(), Some(0));
        assert_eq!(said(&core), "Back to the beginning");
    }

    #[test]
    fn three_photos_go_round_without_a_word() {
        let mut core = at(2);
        core.source = photos_named(&["a.jpg", "b.jpg", "c.jpg"]);
        core.playlist = blaze_core::Playlist::new(3, 7).with_cursor(2);
        core.advance(Nav::Forward);
        assert_eq!((core.playlist.current(), said(&core)), (Some(0), ""));
    }
}
