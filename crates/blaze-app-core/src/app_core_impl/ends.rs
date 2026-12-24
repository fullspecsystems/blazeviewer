//! The `AppCore` half of [`ends`](crate::ends): the ends of a list (task #291).

use super::*;
use crate::ends::{this_is_the_end, went_round, AtTheEnd, Stopped, Time};
use crate::overlay::Toast;
use blaze_source::library::CollectionId;

impl AppCore {
    /// Which way time goes, in a list the library sorts by date. Not in a burst: that's a moment.
    pub(super) fn time_goes(&self) -> Option<Time> {
        if !self.source.remote() || self.in_burst() || self.among_selected() {
            return None;
        }
        match self.album_order() {
            0 => Some(Time::NewestFirst),
            1 => Some(Time::OldestFirst),
            _ => None,
        }
    }

    /// Whether there's no photo after the one at `at`, or before it. One that has left the library is
    /// none, and one that has just come into it is.
    fn is_the_end(&self, at: usize, forward: bool) -> bool {
        let Some(view) = &self.library_view else {
            return false;
        };
        let gone = |i: usize| view.gone.contains(&i);
        let last = match forward {
            true => (at + 1..self.source.len()).all(gone),
            false => (0..at).all(gone),
        };
        let new = view.news.here.as_ref();
        let new = new.filter(|new| Some(&new.of) == view.current.as_ref() && last);
        let id = self.source.stable_id(at);
        let place = new.and_then(|new| new.what.iter().position(|i| Some(&*i.id) == id));
        last && match (new, place) {
            (Some(new), Some(place)) if forward => place + 1 == new.what.len(),
            (Some(_), Some(place)) => place == 0,
            _ => true,
        }
    }

    /// A step past the end of a library's list by date stops there first, and says what the next one
    /// does. Returns whether it stopped.
    pub(super) fn stops_at_the_end(&mut self, nav: Nav, how: Step) -> bool {
        let forward = match nav {
            Nav::Forward => true,
            Nav::Backward => false,
            Nav::Random | Nav::RandomPrev => return false,
        };
        let (Some(time), Some(at)) = (self.time_goes(), self.playlist.current()) else {
            return false;
        };
        if self.source.len() < 2 || !self.is_the_end(at, forward) {
            return false;
        }
        let place = (self.content_gen, at);
        match self.ends.step(place, how, self.now) {
            AtTheEnd::GoRound => return false,
            AtTheEnd::Wait => return true,
            AtTheEnd::Stop => {}
        }
        let live = self.space_toggles_video();
        let key = |a| {
            let key = self.keymap.menu_hint(a, live).map(|c| c.shortcut_label());
            key.unwrap_or_default()
        };
        let (on, back) = match forward {
            true => (key(Action::Next), key(Action::Prev)),
            false => (key(Action::Prev), key(Action::Next)),
        };
        let newest = forward == (time == Time::OldestFirst);
        let said = this_is_the_end(newest, self.what_a_list_holds(), &back, &on);
        self.show_toast(&said);
        self.ends.stopped = Some(Stopped {
            at: place,
            since: self.now,
            until: self.now + Toast::hold_for(&said) + Toast::FADE,
            toast: self.toast_seq,
        });
        true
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
        if let Some(told) = self.ends.stopped.take() {
            if told.toast == self.toast_seq && self.toast_native.is_some() {
                self.clear_toast();
            }
        }
    }

    /// Say so when a step has gone past the end.
    pub(super) fn say_went_round(&mut self, nav: Nav, from: Option<usize>, how: Step) {
        let step = from.zip(self.playlist.current());
        let time = self.time_goes();
        let len = match self.among_selected() {
            true => self.selection.len(),
            false => self.source.len(),
        };
        if let Some(said) = step.and_then(|step| went_round(nav, step, len, time, how)) {
            self.show_toast(said);
        }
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
