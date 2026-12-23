//! Going to a date in a photo library (task #267): the `AppCore` half of [`crate::dates`].

use super::*;
use crate::dates::{find, newest, step_month, Found, Span, When};
use crate::library_view::Going;
use blaze_source::library::{CollectionId, LibraryOrder};

impl AppCore {
    /// Whether there are dates to go to. A folder's photos keep theirs inside the files.
    pub fn can_go_to_date(&self) -> bool {
        self.source.remote() && self.taken().any(|t| t.is_some())
    }

    fn taken(&self) -> impl Iterator<Item = Option<i64>> + '_ {
        (0..self.source.len()).map(|i| self.source.library_item(i)?.taken)
    }

    /// The local clock at `at`.
    fn local(&self, at: i64) -> i64 {
        let offset = |v: &crate::library_view::LibraryView| v.library.utc_offset(at);
        at + self.library_view.as_ref().map_or(0, offset)
    }

    /// The real times of a span on the local clock. Each end has the offset of its own day: there may
    /// be a change to summer time in between.
    fn real(&self, (from, to): Span) -> Span {
        let real = |local: i64| {
            let guess = local - (self.local(local) - local);
            local - (self.local(guess) - guess)
        };
        (real(from), real(to))
    }

    /// What someone typed, at the time `now`.
    pub fn date_typed(&self, text: &str, now: i64) -> Option<When> {
        When::parse(text, self.local(now))
    }

    /// Whether only the first photos of the album are here so far.
    fn more_coming(&self) -> bool {
        let rest = self.library_view.as_ref().and_then(|v| v.rest.as_ref());
        rest.is_some_and(|rest| rest.items_due)
    }

    /// The years of the photos here, for someone who doesn't know where to begin.
    pub fn dates_here(&self) -> String {
        let years = || self.taken().flatten();
        let (Some(first), Some(last)) = (years().min(), years().max()) else {
            return String::new();
        };
        let year = |at| crate::dates::year_of(self.local(at));
        match (year(first), year(last)) {
            (a, b) if a == b => format!("The photos here are from {a}."),
            (a, b) => format!("The photos here are from {a} to {b}."),
        }
    }

    /// Go to the first photo from then, or to the closest one. `deck` is the one the question was
    /// about: another may have been opened since.
    pub(super) fn go_to_date(&mut self, deck: u64, when: When) {
        if deck != self.content_gen || !self.source.remote() {
            return;
        }
        let found = find(self.taken(), self.real(when.span()));
        if !matches!(found, Some(Found::Here(_))) && self.more_coming() {
            // It's probably among those still being read.
            if let Some(view) = &mut self.library_view {
                view.going_to = Some(Going::To(when));
            }
            return;
        }
        match found {
            Some(Found::Here(i)) => self.thumb_jump(i),
            Some(Found::Nearest(i)) => {
                self.thumb_jump(i);
                self.show_toast(&format!(
                    "No photos from {}. This is the closest.",
                    when.text
                ));
            }
            None => self.show_toast("These photos have no dates"),
        }
    }

    /// Which way time goes in the album that's open: 0 = newest first, 1 = oldest first, 2 = neither,
    /// because someone arranged it.
    pub fn album_order(&self) -> u8 {
        let Some(view) = &self.library_view else {
            return 2;
        };
        match view.current {
            Some(CollectionId::Album(_)) | None => 2,
            Some(_) => u8::from(view.read_as == LibraryOrder::OldestFirst),
        }
    }

    /// To the photo taken last. It may be at the end of the list, and that's not always here yet.
    pub(super) fn go_to_newest(&mut self) {
        let first = self.album_order() == 0;
        if !first && self.more_coming() {
            if let Some(view) = &mut self.library_view {
                view.going_to = Some(Going::Newest);
            }
        } else if let Some(i) = newest(self.taken(), first) {
            self.thumb_jump(i);
        }
    }

    /// To the first photo of the next month in the list, or of the one before.
    pub fn step_month(&mut self, forward: bool) {
        if !self.source.remote() {
            return;
        }
        let Some(at) = self.playlist.current() else {
            return;
        };
        let taken = |i: usize| self.source.library_item(i)?.taken;
        let month = |t: i64| self.real(When::month_of(self.local(t)).span());
        match step_month(self.source.len(), at, forward, taken, month) {
            Some(i) => {
                let there = taken(i).map(|t| When::month_of(self.local(t)).text);
                self.thumb_jump(i);
                if let Some(there) = there {
                    self.show_toast(&there);
                }
            }
            None if self.more_coming() => self.show_toast("Still reading the library"),
            None => self.show_toast(match forward {
                true => "This is the last month",
                false => "This is the first month",
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::library_fetch::tests::{rig, Does, Rig, LAPTOP};
    use super::*;
    use crate::library_view::LibraryOptions;
    use crate::CoreEvent;
    use blaze_source::library::{LibraryItem, LibrarySource};

    /// 2026-12-23, half past one.
    const NOW: i64 = 1_798_032_600;

    /// A library with one photo for each of these dates, in this order.
    fn dated(dates: &[&str]) -> Rig {
        let mut r = rig(5, Does::Answers, Does::Answers, Does::Answers, LAPTOP);
        let item = |(i, date): (usize, &&str)| LibraryItem {
            id: format!("{i}").into(),
            width: 4032,
            height: 3024,
            taken: When::parse(date, NOW).map(|w| w.span().0 + 3600),
            ..Default::default()
        };
        let items = dates.iter().enumerate().map(item).collect();
        let deck = LibrarySource::new(items, Arc::default());
        r.core
            .install_playlist(Arc::new(deck), "x".into(), None, false, 0, false);
        r.core.native_toast = true;
        r.pass(300);
        r
    }

    fn said(r: &Rig) -> Option<&str> {
        Some(r.core.toast_native.as_ref()?.message.as_str())
    }

    fn go(r: &mut Rig, text: &str) -> Option<usize> {
        let when = r.core.date_typed(text, NOW)?;
        r.core.effects.clear();
        let deck = r.core.content_gen;
        let chosen = contract::DialogResult::DateChosen { deck, when };
        r.core.handle(CoreEvent::DialogResolved(chosen));
        assert!(matches!(
            r.core.effects.first(),
            Some(contract::CoreEffect::CloseDialog)
        ));
        r.pass(100);
        r.core.displayed_item
    }

    const LIST: [&str; 7] = [
        "2024-05-30",
        "2024-05-01",
        "2019-08-24",
        "2019-08-02",
        "2019-08-02",
        "2017-07-01",
        "?",
    ];

    #[test]
    fn a_date_leads_to_the_first_photo_in_the_list_from_then() {
        let mut r = dated(&LIST);
        assert_eq!(
            r.core.dates_here(),
            "The photos here are from 2017 to 2024."
        );
        assert_eq!(go(&mut r, "2019"), Some(2));
        assert_eq!(go(&mut r, "aug 2 2019"), Some(3));
        assert_eq!(go(&mut r, "canada day 2017"), Some(5));
        // Nothing from then: the closest, and a word about it.
        assert_eq!(go(&mut r, "2019-09"), Some(2));
        let word = "No photos from September 2019. This is the closest.";
        assert_eq!(said(&r), Some(word));
        // The whole library is still there on both sides.
        r.core.advance(Nav::Backward);
        assert_eq!(r.core.playlist.current(), Some(1));
        assert_eq!(r.core.source.len(), 7);
    }

    #[test]
    fn the_key_asks_for_a_date_only_where_there_are_some() {
        let asks = |r: &mut Rig| {
            r.core.effects.clear();
            r.core.dispatch_action(Action::GoToPage);
            r.core.effects.iter().any(|e| {
                matches!(
                    e,
                    contract::CoreEffect::ShowDialog(contract::DialogKind::GoToDate)
                )
            })
        };
        assert!(asks(&mut dated(&LIST)));
        assert!(!asks(&mut dated(&["?", "?"])));
        let mut folder = super::super::test_support::test_core();
        folder.dispatch_action(Action::GoToPage);
        assert!(folder.effects.is_empty());
    }

    #[test]
    fn an_answer_for_another_deck_goes_nowhere() {
        let mut r = dated(&LIST);
        let when = r.core.date_typed("2019", NOW).unwrap();
        let deck = r.core.content_gen - 1;
        let chosen = contract::DialogResult::DateChosen { deck, when };
        r.core.handle(CoreEvent::DialogResolved(chosen));
        assert_eq!(r.core.playlist.current(), Some(0));
    }

    #[test]
    fn months_step_along_the_list_and_say_where_they_are() {
        let mut r = dated(&LIST);
        for (forward, to, word) in [
            (true, 2, "August 2019"),
            (true, 5, "July 2017"),
            (true, 5, "This is the last month"),
            (false, 2, "August 2019"),
            (false, 0, "May 2024"),
            (false, 0, "This is the first month"),
        ] {
            r.core.step_month(forward);
            assert_eq!(r.core.playlist.current(), Some(to));
            assert_eq!(said(&r), Some(word));
        }
    }

    /// A library where the clock is this many hours ahead in summer time, which lasts from and to
    /// these moments, and one less for the rest of the year.
    struct In(i64, std::ops::Range<i64>);
    impl crate::library_fetch::PhotoProvider for In {
        fn start(
            &self,
            _: u64,
            _: &str,
            _: crate::library_fetch::Want,
            _: bool,
            _: &crate::library_fetch::Sink,
        ) {
        }
        fn cancel(&self, _: u64) {}
    }
    impl crate::library_view::PhotoLibrary for In {
        fn collections(&self, _: Option<&CollectionId>) -> Vec<blaze_source::library::Collection> {
            Vec::new()
        }
        fn items(&self, _: &CollectionId, _: LibraryOrder) -> Vec<LibraryItem> {
            Vec::new()
        }
        fn date_text(&self, _: i64) -> Option<String> {
            None
        }
        fn utc_offset(&self, at: i64) -> i64 {
            (self.0 - i64::from(!self.1.contains(&at))) * 3600
        }
        fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}
        fn changes(&self) -> u64 {
            0
        }
        fn gone(&self, _: &CollectionId) -> Vec<Arc<str>> {
            Vec::new()
        }
    }

    #[test]
    fn a_day_begins_at_midnight_where_the_computer_is() {
        // In 2025. The days with a change are 23 and 25 hours long.
        let vancouver = || In(-7, 1_741_514_400..1_762_074_000);
        let sydney = || In(11, 1_759_593_600..i64::MAX);
        for (place, day, from, to) in [
            (vancouver(), "2025-01-01", 1_735_718_400, 1_735_804_800),
            (vancouver(), "2025-07-01", 1_751_353_200, 1_751_439_600),
            (vancouver(), "2025-03-09", 1_741_507_200, 1_741_590_000),
            (vancouver(), "2025-11-02", 1_762_066_800, 1_762_156_800),
            (sydney(), "2025-10-05", 1_759_586_400, 1_759_669_200),
        ] {
            let mut core = super::super::test_support::test_core();
            core.open_library(Arc::new(place), LibraryOptions::default(), Arc::new(|| {}));
            let when = When::parse(day, NOW).unwrap();
            assert_eq!(core.real(when.span()), (from, to), "{day}");
        }
    }
}
