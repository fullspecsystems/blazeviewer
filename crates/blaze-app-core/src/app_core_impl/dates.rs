//! Going to a date in a photo library (task #267): the `AppCore` half of [`crate::dates`].

use super::*;
use crate::dates::{find, month_number, near_an_edge, newest, step_month, Found, When};
use crate::library_view::Going;
use crate::settings::PassingDate;
use blaze_core::Direction;
use blaze_source::library::{CollectionId, LibraryOrder};

impl AppCore {
    /// Whether there are dates to go to. A folder's photos keep theirs inside the files.
    pub fn can_go_to_date(&self) -> bool {
        self.source.remote() && self.taken().any(|t| t.is_some())
    }

    fn taken(&self) -> impl Iterator<Item = Option<i64>> + '_ {
        (0..self.source.len()).map(|i| self.source.library_item(i)?.taken)
    }

    /// How far this computer's clock is ahead of UTC. Only roughly: that depends on the day.
    fn rough_offset(&self) -> i64 {
        self.offset_here(0)
    }

    fn offset_here(&self, at: i64) -> i64 {
        let view = self.library_view.as_ref();
        view.map_or(0, |v| v.library.utc_offset(at, None))
    }

    /// When a photo was taken on the clock where that was, as exactly as it takes to say on which side
    /// of the edges it is. Finding out where every photo was taken would take seconds.
    fn local_for(&self, item: usize, rough: i64, edges: impl Fn(i64) -> bool) -> Option<i64> {
        let about = self.source.library_item(item)?.taken? + rough;
        match edges(about) {
            true => self.library_local(item).or(Some(about)),
            false => Some(about),
        }
    }

    /// What someone typed, at the time `now`. A time of day alone is of the day the photo on screen
    /// was taken.
    pub fn date_typed(&self, text: &str, now: i64) -> Option<When> {
        let here = self.playlist.current().and_then(|i| self.library_local(i));
        When::parse(text, now + self.offset_here(now), here)
    }

    /// Whether only the first photos of the album are here so far.
    fn more_coming(&self) -> bool {
        let rest = self.library_view.as_ref().and_then(|v| v.rest.as_ref());
        rest.is_some_and(|rest| rest.items_due)
    }

    /// Whether the photo before this one isn't known yet. Then this one may not be the first of its month.
    fn follows_a_gap(&self, item: usize) -> bool {
        self.more_coming() && item > 0 && self.source.stable_id(item - 1).is_none()
    }

    /// The years of the photos here, for someone who doesn't know where to begin.
    pub fn dates_here(&self) -> String {
        let dated = || self.taken().enumerate().filter_map(|(i, t)| Some((t?, i)));
        let (Some(first), Some(last)) = (dated().min(), dated().max()) else {
            return String::new();
        };
        let year = |(t, i)| crate::dates::year_of(self.library_local(i).unwrap_or(t));
        match (year(first), year(last)) {
            (a, b) if a == b => format!("Photos from {a}"),
            (a, b) => format!("Photos from {a} to {b}"),
        }
    }

    /// Go to the first photo from then, or to the closest one. `deck` is the one the question was
    /// about: another may have been opened since.
    pub(super) fn go_to_date(&mut self, deck: u64, when: When) {
        if deck != self.content_gen || !self.source.remote() {
            return;
        }
        let (span, rough) = (when.span(), self.rough_offset());
        let edges = |t| near_an_edge(t, span);
        let local = |i| self.local_for(i, rough, edges);
        let found = find((0..self.source.len()).map(local), span);
        let sure = matches!(found, Some(Found::Here(i)) if !self.follows_a_gap(i));
        if !sure && self.more_coming() {
            // It's probably among those still being read.
            if let Some(view) = &mut self.library_view {
                view.going_to = Some(Going::To(when));
            }
            return;
        }
        match found {
            Some(Found::Here(i)) => self.thumb_jump(i),
            // There's hardly ever a photo from that very minute. One from the same day will do.
            Some(Found::Nearest(i)) if when.moment && self.same_day(i, &when) => self.thumb_jump(i),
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

    fn same_day(&self, item: usize, when: &When) -> bool {
        let day = |t: i64| t.div_euclid(86_400);
        let there = self.library_local(item);
        there.is_some_and(|t| day(t) == day(when.span().0))
    }

    /// Which way time goes in the album that's open: 0 = newest first, 1 = oldest first, 2 = neither,
    /// because someone arranged it.
    pub fn album_order(&self) -> u8 {
        let Some(view) = &self.library_view else {
            return 2;
        };
        match view.current {
            Some(CollectionId::Album(_)) | None => 2,
            Some(CollectionId::Burst(_)) => 1, // as they were taken
            Some(_) => u8::from(view.read_as == LibraryOrder::OldestFirst),
        }
    }

    /// Notice whether someone is moving fast.
    pub(super) fn tick_passing(&mut self) {
        // Random photos have random dates, and nobody could read those.
        let along = self.playlist.last_direction() != Direction::Random;
        let (item, now) = (self.displayed_item, self.now);
        if along {
            self.passing.look(item, now);
        }
        let date = self.passing.is_up(now) && item.is_some_and(|i| self.item_stamp(i).is_some());
        self.passing.note(date, now);
    }

    /// When the date going by comes down.
    pub(super) fn passing_wake(&self) -> Option<Instant> {
        self.passing.until.filter(|_| self.passing.is_up(self.now))
    }

    /// The date of the photo going by, "2019-08-24 14:05", while someone moves fast. It takes the place
    /// of the info line, whether that's open or not. The host writes it as `settings.passing_date` says,
    /// so that every part stays where it is. Empty: this one has no date, and others did, so the place
    /// stays.
    ///
    /// An album someone arranged isn't sorted by date, so its dates would only jump about. A folder may
    /// not be either, but photos from a camera mostly are, by their names.
    pub fn date_passing(&self) -> Option<String> {
        let up = self.shows_dates
            && self.passing.is_up(self.now)
            && self.passing.dated
            && self.settings.passing_date != PassingDate::Off
            && !self.panels.hidden
            && self.video_osd.is_none()
            // An empty box stood there for a second, below the card of a photo that can't be read (Armin, 2026-12-30).
            && !(self.failure_presented() && self.held_nav().is_none())
            && !(self.source.remote() && self.album_order() == 2);
        let stamp = || self.item_stamp(self.displayed_item?);
        up.then(|| stamp().unwrap_or_default())
    }

    /// When a photo was taken, or for a file that doesn't say, when it was last changed.
    fn item_stamp(&self, item: usize) -> Option<String> {
        if self.source.remote() {
            return self.library_stamp(item);
        }
        let taken = self.meta_cache.get(&item)?.taken?;
        Some(crate::dates::stamp(taken))
    }

    /// To the photo taken last. In an album it may be anywhere, and that's not always here yet.
    pub(super) fn go_to_newest(&mut self) {
        if self.album_order() == 2 && self.more_coming() {
            if let Some(view) = &mut self.library_view {
                view.going_to = Some(Going::Newest);
            }
        } else if let Some(i) = self.newest_here() {
            self.thumb_jump(i);
        }
    }

    /// Where the newest photo is in the deck. Looking through a large library takes a moment, and the
    /// window asks with every photo.
    fn newest_here(&self) -> Option<usize> {
        let view = self.library_view.as_ref()?;
        let deck = (self.content_gen, self.source.len());
        if let Some(known) = view.newest.get().filter(|known| known.deck == deck) {
            return known.at;
        }
        let at = newest(self.taken(), self.album_order() == 0);
        view.newest
            .set(Some(crate::library_view::Newest { deck, at }));
        at
    }

    /// Back to where the list begins: to the newest photo of a library's album, and to the first of
    /// anything else. Among the selected ones while only those are shown.
    pub(super) fn go_to_first(&mut self) {
        if self.among_selected() {
            if let Some(first) = self.selection.items().iter().copied().min() {
                self.thumb_jump(first);
            }
        } else if self.source.remote() && !self.in_burst() {
            self.go_to_newest();
        } else {
            self.thumb_jump(0);
        }
    }

    /// And to its other end: the oldest photo of a library's album, among those that are here by now, and the last of anything else.
    pub(super) fn go_to_last(&mut self) {
        if self.among_selected() {
            if let Some(last) = self.selection.items().iter().copied().max() {
                self.thumb_jump(last);
            }
        } else if self.source.remote() && !self.in_burst() {
            if let Some(i) = crate::dates::oldest(self.taken(), self.album_order() == 0) {
                self.thumb_jump(i);
            }
        } else if let Some(last) = self.source.len().checked_sub(1) {
            self.thumb_jump(last);
        }
    }

    /// The arrow in the row of the open album, which leads to its newest photo: 1 = that's further up
    /// the list, 2 = further down, 0 = this is it.
    pub fn newest_arrow(&self) -> u8 {
        if !self.source.remote() || self.among_selected() || self.in_burst() {
            return 0;
        }
        let Some(at) = self.playlist.current() else {
            return 0;
        };
        if self.album_order() == 2 && self.more_coming() {
            return 2; // among the ones that aren't here yet
        }
        match self.newest_here() {
            Some(newest) if newest < at => 1,
            Some(newest) if newest > at => 2,
            _ => 0,
        }
    }

    /// The panel only hears of a step when there's something new to draw.
    pub(super) fn tick_newest_arrow(&mut self) {
        let arrow = self.newest_arrow();
        let Some(view) = &mut self.library_view else {
            return;
        };
        if std::mem::replace(&mut view.arrow, arrow) != arrow {
            self.emit_panels_changed();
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
        let rough = self.rough_offset();
        let edges = |t| near_an_edge(t, When::month_of(t).span());
        let month = |i| self.local_for(i, rough, edges).map(month_number);
        let newest_first = match self.album_order() {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        };
        let there = step_month(self.source.len(), at, forward, newest_first, month);
        match there.filter(|&i| !self.follows_a_gap(i)) {
            Some(i) => {
                let there = self.local_for(i, rough, |_| true);
                self.thumb_jump(i);
                if let Some(there) = there {
                    self.show_toast(&When::month_of(there).text);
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
            taken: When::parse(date, NOW, None).map(|w| w.span().0 + 3600),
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
        assert_eq!(r.core.dates_here(), "Photos from 2017 to 2024");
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

    const VANCOUVER: Option<(f64, f64)> = Some((49.2844, -123.1089));
    const SEATTLE: Option<(f64, f64)> = Some((47.6205, -122.3493));
    const ROME: Option<(f64, f64)> = Some((41.8893, 12.4696));

    /// Someone from Vancouver, with a photo for each time (in UTC) and place.
    struct World(Vec<(&'static str, Option<(f64, f64)>)>);

    fn utc(text: &str) -> i64 {
        let (day, time) = text.split_once(' ').unwrap();
        let (hours, minutes) = time.split_once(':').unwrap();
        let clock = hours.parse::<i64>().unwrap() * 60 + minutes.parse::<i64>().unwrap();
        When::parse(day, NOW, None).unwrap().span().0 + 60 * clock
    }

    impl crate::library_fetch::PhotoProvider for World {
        fn start(
            &self,
            _: u64,
            _: &str,
            _: crate::library_fetch::Want,
            _: crate::library_fetch::Reach,
            _: &crate::library_fetch::Sink,
        ) {
        }
        fn cancel(&self, _: u64) {}
    }
    impl crate::library_view::PhotoLibrary for World {
        fn collections(&self, _: Option<&CollectionId>) -> Vec<blaze_source::library::Collection> {
            Vec::new()
        }
        fn items(&self, _: &CollectionId, order: LibraryOrder) -> Vec<LibraryItem> {
            let item = |(i, (taken, _)): (usize, &(&str, _))| LibraryItem {
                id: i.to_string().into(),
                width: 4032,
                height: 3024,
                taken: Some(utc(taken)),
                ..Default::default()
            };
            let mut items = self.0.iter().enumerate().map(item).collect::<Vec<_>>();
            blaze_source::library::sort_by_date(&mut items, order);
            items
        }
        fn date_text(&self, taken: i64, zone: Option<&str>) -> Option<String> {
            Some(crate::dates::stamp(taken + self.utc_offset(taken, zone)))
        }
        fn utc_offset(&self, at: i64, zone: Option<&str>) -> i64 {
            let within = |from, to| (utc(from)..utc(to)).contains(&at);
            let hours = match zone.unwrap_or("America/Vancouver") {
                "Europe/Rome" if within("2019-03-31 01:00", "2019-10-27 01:00") => 2,
                "Europe/Rome" => 1,
                // The last time it changed was in 2026.
                "America/Vancouver" if at >= utc("2026-03-08 10:00") => -7,
                "America/Vancouver" | "America/Los_Angeles"
                    if within("2019-03-10 10:00", "2019-11-03 09:00")
                        || within("2026-03-08 10:00", "2026-11-01 09:00") =>
                {
                    -7
                }
                "America/Vancouver" | "America/Los_Angeles" => -8,
                other => panic!("{other}"),
            };
            hours * 3600
        }
        fn clock_code(&self, at: i64, zone: &str) -> Option<String> {
            Some(match (zone, self.utc_offset(at, Some(zone)) / 3600) {
                ("America/Los_Angeles", -8) => "PST".into(),
                (_, hours) => format!("GMT{hours:+}"),
            })
        }
        fn taken_at(&self, id: &str) -> Option<(f64, f64)> {
            self.0[id.parse::<usize>().unwrap()].1
        }
        fn watch(&self, _: Arc<dyn Fn() + Send + Sync>) {}
        fn changes(&self) -> u64 {
            0
        }
        fn gone(&self, _: &CollectionId) -> Vec<Arc<str>> {
            Vec::new()
        }
    }

    /// Newest first.
    fn around(photos: &[(&'static str, Option<(f64, f64)>)]) -> AppCore {
        crate::places::load();
        let mut core = super::super::test_support::test_core();
        core.native_toast = true;
        let library = Arc::new(World(photos.to_vec()));
        core.open_library(library, LibraryOptions::newest_first(), Arc::new(|| {}));
        let start = std::time::Instant::now();
        while core
            .library_view
            .as_ref()
            .is_none_or(|v| v.current.is_none() || v.rest.is_some())
        {
            core.tick();
            assert!(start.elapsed().as_secs() < 10, "it never opened");
            std::thread::sleep(Duration::from_millis(1));
        }
        core
    }

    #[test]
    fn a_photo_says_the_time_where_it_was_taken() {
        let core = around(&[
            ("2026-12-20 20:00", SEATTLE),
            ("2026-12-19 20:00", VANCOUVER),
            ("2025-12-20 20:00", SEATTLE),
            ("2019-08-24 17:12", ROME),
            ("2019-08-23 17:12", None),
        ]);
        let said: Vec<_> = (0..5)
            .map(|i| core.library_date_in_full(i).unwrap())
            .collect();
        assert_eq!(
            said,
            [
                // Vancouver doesn't change its clocks any more, and Seattle does.
                "2026-12-20 12:00 (Los Angeles time)",
                "2026-12-19 13:00",
                "2025-12-20 12:00",
                "2019-08-24 19:12 (Rome time)",
                "2019-08-23 10:12",
            ]
        );
        // The info line has less room.
        let said: Vec<_> = (0..5)
            .map(|i| core.library_date_in_line(i).unwrap())
            .collect();
        assert_eq!(
            said,
            [
                "2026-12-20 12:00 PST",
                "2026-12-19 13:00",
                "2025-12-20 12:00",
                "2019-08-24 19:12 GMT+2",
                "2019-08-23 10:12",
            ]
        );
        assert_eq!(core.thumbnail_name(3), "2019-08-24 19:12");
        assert_eq!(core.dates_here(), "Photos from 2019 to 2026");
    }

    #[test]
    #[ignore = "a measurement: cargo test --release -p blaze-app-core big_library -- --ignored --nocapture"]
    fn how_long_a_big_library_takes() {
        // 20,000 photos of one New Year's Eve, and 80,000 from before.
        let party = ("2019-12-31 23:30", ROME);
        let mut photos = vec![party; 20_000];
        photos.extend(vec![("2019-06-15 12:00", VANCOUVER); 80_000]);
        let mut core = around(&photos);
        for text in ["2019-12-31", "2019-12-31", "2019-06", "2010"] {
            let when = core.date_typed(text, NOW).unwrap();
            let start = std::time::Instant::now();
            core.go_to_date(core.content_gen, when);
            println!("{text}: {:?}", start.elapsed());
        }
        core.playlist.jump_to(99_999);
        let start = std::time::Instant::now();
        core.step_month(false);
        println!("a month back: {:?}", start.elapsed());
    }

    #[test]
    fn a_time_leads_to_the_closest_photo_of_that_day() {
        let mut core = around(&[
            ("2019-08-24 21:30", ROME),
            ("2019-08-24 13:20", ROME),
            ("2019-08-24 12:40", ROME),
            ("2019-08-24 07:15", ROME),
            ("2019-08-23 20:00", VANCOUVER),
        ]);
        let mut go = |text: &str| {
            let when = core.date_typed(text, NOW).unwrap();
            core.toast_native = None;
            core.go_to_date(core.content_gen, when);
            core.displayed_item = core.playlist.current(); // there's no screen here
            (core.displayed_item.unwrap(), core.toast_native.is_some())
        };
        // Three in the afternoon in Rome is between the second and the third.
        assert_eq!(go("aug 24 2019 3pm"), (1, false));
        assert_eq!(go("2:45 pm"), (2, false), "of the same day");
        assert_eq!(go("morning"), (3, false));
        assert_eq!(go("evening"), (1, true), "there are none");
        assert_eq!(go("aug 23 2019 1pm"), (4, false));
        assert_eq!(go("aug 25 2019 1am"), (0, true), "from the day before");
    }

    /// Folders as well (task #274). Every photo's date comes with its picture.
    #[test]
    fn dates_go_by_in_a_folder() {
        let mut core = super::super::test_support::test_core();
        core.now = std::time::Instant::now();
        let photo = |taken: Option<i64>| crate::meta::PhotoMeta {
            rel: "a.jpg".into(),
            w: 40,
            h: 30,
            size: None,
            codec: "JPEG",
            animated: None,
            pages: None,
            model: None,
            recovered: None,
            taken,
            song: None,
            karaoke: false,
        };
        let dates = [
            None,
            Some("2019-08-24 14:05"),
            None,
            Some("2019-08-25 09:00"),
        ];
        for (i, date) in dates.into_iter().enumerate() {
            core.meta_cache.insert(i, photo(date.map(utc)));
        }
        fn go(core: &mut AppCore, item: usize) -> Option<String> {
            core.now += Duration::from_millis(16);
            core.displayed_item = Some(item);
            core.tick_passing();
            core.date_passing()
        }
        for i in 0..60 {
            assert_eq!(
                go(&mut core, 1 + i % 3),
                None,
                "the shell doesn't show dates"
            );
        }
        core.shows_dates = true;
        assert_eq!(go(&mut core, 1).as_deref(), Some("2019-08-24 14:05"));
        assert_eq!(go(&mut core, 2).as_deref(), Some(""), "the place stays");
        assert_eq!(go(&mut core, 3).as_deref(), Some("2019-08-25 09:00"));
        core.now += Duration::from_secs(2);
        core.tick_passing();
        assert_eq!(core.date_passing(), None);
        // Nothing with a date yet, so the info line stays.
        for i in 0..60 {
            assert_eq!(go(&mut core, 4 * (i % 2)), None);
        }
    }

    /// New Year in Rome: half past midnight there, and still the afternoon before in Vancouver.
    #[test]
    fn a_day_is_the_day_it_was_there() {
        let mut core = around(&[
            ("2020-01-02 20:00", VANCOUVER),
            ("2019-12-31 23:30", ROME),
            ("2019-12-31 22:30", ROME),
            ("2019-12-30 23:30", None),
        ]);
        let mut go = |text: &str| {
            let when = core.date_typed(text, NOW).unwrap();
            core.go_to_date(core.content_gen, when);
            core.displayed_item = core.playlist.current(); // there's no screen here
            core.displayed_item.unwrap()
        };
        assert_eq!(go("2020-01-01"), 1);
        assert_eq!(go("2019-12-31"), 2);
        assert_eq!(go("2019"), 2);
        assert_eq!(go("2020"), 0);
        assert_eq!(go("2019-12-30"), 3);
        // And a month at a time.
        core.step_month(false);
        assert_eq!(core.playlist.current(), Some(0));
        let toast = core.toast_native.as_ref().map(|t| t.message.as_str());
        assert_eq!(toast, Some("January 2020"));
        core.displayed_item = Some(0);
        core.step_month(true);
        assert_eq!(core.playlist.current(), Some(2));
    }
}
