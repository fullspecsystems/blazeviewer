//! Browse's menu of kinds (task #290, the owner's choice of 2027-01-01): for each kind of file in the folder a check, which lists it in
//! Browse, and an eye, which lets the viewer stop on it. Windows' pane and the egui one draw it. What's in it, where the keys are and
//! what a click does is here, as on the Mac (`BrowseKinds.swift`).

use blaze_app_core::media::Media;
use blaze_app_core::AppCore;
use std::time::{Duration, Instant};

/// The widest it gets is this, in points, and each row is so high.
pub const WIDTH: f64 = 280.0;
pub const ROW: f64 = 28.0;
/// Of each row, the eye has so much at the right end.
pub const EYE: f64 = 44.0;
pub const ROOM: f64 = 6.0;
pub const HEAD: f64 = 22.0;
/// The line below All Files, with the room around it.
pub const LINE: f64 = 9.0;

pub const HEADS: [&str; 2] = ["In the Browser", "In the Viewer"];
pub const NOTHING: &str = "There are no files here";

/// A row of it. `kind` is `None` for All Files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: Option<Media>,
    pub count: usize,
    pub listed: bool,
    /// `None`: it has no eye.
    pub viewed: Option<bool>,
}

impl Row {
    pub fn name(&self) -> &'static str {
        self.kind.map_or("All Files", Media::words)
    }

    /// What a check or an eye says under the mouse.
    pub fn tip(&self, eye: bool) -> String {
        let name = self.name();
        match (self.kind, eye, self.viewed) {
            (None, ..) => "List the files that Blaze can't show as well".into(),
            (_, true, Some(true)) => {
                format!("The viewer stops on {name}. Click to pass over them.")
            }
            (_, true, _) => format!("The viewer passes over {name}. Click to stop on them."),
            _ => format!("Alt-click to list only {name}"),
        }
    }

    /// What a screen reader says of it, before whether it's checked.
    pub fn spoken(&self, eye: bool) -> String {
        let name = self.name();
        match eye {
            true => format!("{name}, in the viewer"),
            false => {
                let files = if self.count == 1 { "file" } else { "files" };
                let count = crate::browse_pane::group(self.count);
                format!("{name}, in the browser, {count} {files}")
            }
        }
    }
}

/// All Files and the kinds that the folder has. `all_files` is the view's: `None` where there's no choosing, as among files from
/// everywhere, and then it isn't there.
pub fn rows(core: &AppCore, all_files: Option<bool>) -> Vec<Row> {
    let kinds = core.browse_kinds();
    let all = all_files.map(|all| Row {
        kind: None,
        count: kinds.iter().map(|k| k.count).sum(),
        listed: all && core.browse_only().is_none(),
        viewed: None,
    });
    let kinds = kinds.into_iter().map(|k| Row {
        kind: Some(k.media),
        count: k.count,
        listed: k.listed,
        viewed: k.viewed,
    });
    all.into_iter().chain(kinds).collect()
}

/// The button: the one kind that's listed by itself for now, and whether the button stands out because something isn't listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Button {
    pub only: Option<&'static str>,
    pub marked: bool,
}

impl Button {
    pub fn of(core: &AppCore) -> Self {
        let only = core.browse_only().map(Media::words);
        Button {
            only,
            marked: only.is_some() || core.browse_hides_some(),
        }
    }

    pub fn tip(&self) -> String {
        match (self.only, self.marked) {
            (Some(name), _) => format!("Listing only {name}"),
            (None, true) => "Some kinds of files aren't listed".into(),
            (None, false) => "Choose which files show where".into(),
        }
    }

    /// The button's name for a screen reader, which sees no colour.
    pub fn spoken(&self) -> String {
        match (self.only, self.marked) {
            (Some(name), _) => format!("Kinds of files, only {name}"),
            (None, true) => "Kinds of files, some aren't listed".into(),
            (None, false) => "Kinds of files".into(),
        }
    }
}

/// What somebody did in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    All(bool),
    List(Media, bool),
    View(Media, bool),
    /// Only this kind for now, or back to what was.
    Only(Media),
}

impl Asked {
    pub fn apply(self, core: &mut AppCore) {
        match self {
            Asked::All(on) => core.list_all(on),
            Asked::List(kind, on) => core.list_kind(kind, on),
            Asked::View(kind, on) => core.view_kind(kind, on),
            Asked::Only(kind) => core.list_only(kind),
        }
    }
}

/// A check or an eye. By its kind and not by its row, as the folder can change while the menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    /// `None` is All Files.
    pub kind: Option<Media>,
    pub eye: bool,
}

impl Place {
    /// Each row's check, then its eye if it has one.
    pub fn all(rows: &[Row]) -> Vec<Place> {
        let both = |r: &Row| {
            let kind = r.kind;
            let eye = r.viewed.map(|_| Place { kind, eye: true });
            [Some(Place { kind, eye: false }), eye]
        };
        rows.iter().flat_map(both).flatten().collect()
    }

    pub fn row(self, rows: &[Row]) -> Option<usize> {
        let found = |r: &Row| r.kind == self.kind && (!self.eye || r.viewed.is_some());
        rows.iter().position(found)
    }

    /// A click there, or Space. `only`: with Alt.
    pub fn act(self, rows: &[Row], only: bool) -> Option<Asked> {
        let row = rows.get(self.row(rows)?)?;
        Some(match row.kind {
            None => Asked::All(!row.listed),
            Some(kind) if self.eye => Asked::View(kind, !row.viewed?),
            Some(kind) if only => Asked::Only(kind),
            Some(kind) => Asked::List(kind, !row.listed),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
    /// The next check or eye, and the one before.
    Tab {
        back: bool,
    },
    Space,
    Return,
    Escape,
}

/// Where the keys or the mouse are, and what was typed.
#[derive(Clone, Debug, Default)]
pub struct Menu {
    pub at: Option<Place>,
    typed: String,
    typed_at: Option<Instant>,
}

/// What a key did apart from going somewhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pressed {
    pub asked: Option<Asked>,
    pub closes: bool,
}

impl Menu {
    /// A kind can be gone from the folder while the menu is open.
    pub fn follow(&mut self, rows: &[Row]) {
        self.at = self.at.filter(|at| at.row(rows).is_some());
    }

    pub fn press(&mut self, key: Key, alt: bool, repeat: bool, rows: &[Row]) -> Pressed {
        let mut pressed = Pressed::default();
        match key {
            Key::Escape => pressed.closes = true,
            // Return is for those who know what they want, as in a menu. Space stays.
            Key::Space | Key::Return => {
                if let Some(at) = self.at.filter(|_| !repeat) {
                    pressed.asked = at.act(rows, alt);
                    pressed.closes = key == Key::Return;
                }
            }
            _ => self.go(key, rows),
        }
        pressed
    }

    fn go(&mut self, key: Key, rows: &[Row]) {
        let places = Place::all(rows);
        let Some(last) = rows.len().checked_sub(1) else {
            return;
        };
        let around = |n: usize, len: usize, back: bool| (n + if back { len - 1 } else { 1 }) % len;
        // Somebody who goes down the eyes and comes to a row without one is at its check.
        let at_row = |row: usize, eye: bool| Place {
            kind: rows[row].kind,
            eye: eye && rows[row].viewed.is_some(),
        };
        // The first arrow goes to the top, or from the bottom up.
        let Some((at, row)) = self.at.and_then(|at| Some((at, at.row(rows)?))) else {
            self.at = match key {
                Key::Tab { back: true } => places.last().copied(),
                Key::Up | Key::Last => Some(at_row(last, false)),
                _ => Some(at_row(0, false)),
            };
            return;
        };
        self.at = Some(match key {
            // As in a menu, around the end.
            Key::Up | Key::Down => at_row(around(row, rows.len(), key == Key::Up), at.eye),
            Key::First => at_row(0, at.eye),
            Key::Last => at_row(last, at.eye),
            Key::Left | Key::Right => at_row(row, key == Key::Right),
            Key::Tab { back } => {
                let now = places.iter().position(|p| *p == at).unwrap_or(0);
                places[around(now, places.len(), back)]
            }
            Key::Space | Key::Return | Key::Escape => at,
        });
    }

    /// Typing goes to the row whose name begins so.
    pub fn type_in(&mut self, letters: &str, now: Instant, rows: &[Row]) {
        if !letters.chars().next().is_some_and(char::is_alphanumeric) {
            return;
        }
        let goes_on = self
            .typed_at
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(1));
        if !goes_on {
            self.typed.clear();
        }
        self.typed.push_str(&letters.to_lowercase());
        self.typed_at = Some(now);
        let begins = |r: &Row| r.name().to_lowercase().starts_with(&self.typed);
        if let Some(row) = rows.iter().find(|r| begins(r)) {
            self.at = Some(Place {
                kind: row.kind,
                eye: false,
            });
        }
    }
}

/// How high the rows and everything around them are, in points, and where each row begins.
pub fn tops(rows: &[Row]) -> (Vec<f64>, f64) {
    let mut y = ROOM + HEAD;
    let mut tops = Vec::new();
    for row in rows {
        tops.push(y);
        y += ROW;
        if row.kind.is_none() {
            y += LINE;
        }
    }
    if rows.iter().all(|r| r.kind.is_none()) {
        y += ROW; // for the words that there's nothing
    }
    (tops, y + ROOM)
}

/// What's at a point, in points from the corner.
pub fn place_at(rows: &[Row], x: f64, y: f64) -> Option<Place> {
    if !(ROOM..WIDTH - ROOM).contains(&x) {
        return None;
    }
    let (tops, _) = tops(rows);
    let row = tops.iter().position(|top| (*top..top + ROW).contains(&y))?;
    let place = Place {
        kind: rows[row].kind,
        eye: x >= WIDTH - ROOM - EYE,
    };
    // Where a row has no eye there's nothing to click.
    place.row(rows).map(|_| place)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: Option<Media>, viewed: Option<bool>) -> Row {
        Row {
            kind,
            count: 3,
            listed: true,
            viewed,
        }
    }

    /// All Files, photos, 3D models, and files that Blaze can't show.
    fn four() -> Vec<Row> {
        vec![
            row(None, None),
            row(Some(Media::Photo), Some(true)),
            row(Some(Media::Model), Some(false)),
            row(Some(Media::Other), None),
        ]
    }

    fn at(row: usize, eye: bool) -> Option<Place> {
        let kind = four()[row].kind;
        Some(Place { kind, eye })
    }

    #[test]
    fn arrows_go_around_the_end_and_to_the_eyes() {
        let (rows, mut menu) = (four(), Menu::default());
        for (key, want) in [
            (Key::Down, at(0, false)),
            (Key::Right, at(0, false)),
            (Key::Down, at(1, false)),
            (Key::Right, at(1, true)),
            (Key::Down, at(2, true)),
            (Key::Down, at(3, false)),
            (Key::Down, at(0, false)),
            (Key::Up, at(3, false)),
            (Key::First, at(0, false)),
            (Key::Last, at(3, false)),
            (Key::Up, at(2, false)),
            (Key::Right, at(2, true)),
            (Key::Left, at(2, false)),
        ] {
            menu.press(key, false, false, &rows);
            assert_eq!(menu.at, want, "{key:?}");
        }
        let mut menu = Menu::default();
        menu.press(Key::Up, false, false, &rows);
        assert_eq!(menu.at, at(3, false), "from the bottom up");
    }

    #[test]
    fn tab_goes_through_every_check_and_eye() {
        let (rows, mut menu) = (four(), Menu::default());
        let all = [(0, false), (1, false), (1, true), (2, false), (2, true)];
        let all = all.into_iter().chain([(3, false)]).map(|(r, e)| at(r, e));
        let all: Vec<_> = all.collect();
        for want in all.iter().chain(&all[..1]) {
            menu.press(Key::Tab { back: false }, false, false, &rows);
            assert_eq!(menu.at, *want);
        }
        for want in all.iter().rev() {
            menu.press(Key::Tab { back: true }, false, false, &rows);
            assert_eq!(menu.at, *want);
        }
    }

    #[test]
    fn space_stays_and_return_closes() {
        let (rows, mut menu) = (four(), Menu::default());
        let nothing = menu.press(Key::Return, false, false, &rows);
        assert_eq!(nothing, Pressed::default(), "nothing is chosen yet");
        menu.at = at(1, false);
        let photos = |on| Some(Asked::List(Media::Photo, on));
        let pressed = menu.press(Key::Space, false, false, &rows);
        assert_eq!((pressed.asked, pressed.closes), (photos(false), false));
        let held = menu.press(Key::Space, false, true, &rows);
        assert_eq!(held, Pressed::default(), "a held key isn't a second press");
        let pressed = menu.press(Key::Return, true, false, &rows);
        assert_eq!(pressed.asked, Some(Asked::Only(Media::Photo)));
        assert!(pressed.closes);
        menu.at = at(2, true);
        let pressed = menu.press(Key::Space, true, false, &rows);
        assert_eq!(pressed.asked, Some(Asked::View(Media::Model, true)));
        assert!(menu.press(Key::Escape, false, false, &rows).closes);
    }

    #[test]
    fn typing_finds_a_name() {
        let (rows, mut menu) = (four(), Menu::default());
        let t = Instant::now();
        menu.type_in("o", t, &rows);
        assert_eq!(menu.at, at(3, false));
        // "op" is none, and a second later it's a new word.
        menu.type_in("p", t + Duration::from_millis(300), &rows);
        assert_eq!(menu.at, at(3, false));
        menu.type_in("P", t + Duration::from_secs(2), &rows);
        assert_eq!(menu.at, at(1, false));
        menu.type_in("3", t + Duration::from_secs(4), &rows);
        menu.type_in("d", t + Duration::from_millis(4200), &rows);
        assert_eq!(menu.at, at(2, false));
        menu.type_in(" ", t + Duration::from_secs(9), &rows);
        assert_eq!(menu.at, at(2, false));
    }

    #[test]
    fn a_click_is_for_what_it_hits() {
        let rows = four();
        let (tops, height) = tops(&rows);
        let eye = WIDTH - ROOM - EYE / 2.0;
        for (n, top) in tops.iter().enumerate() {
            let y = top + ROW / 2.0;
            assert_eq!(place_at(&rows, 40.0, y), at(n, false));
            let has = rows[n].viewed.is_some();
            assert_eq!(place_at(&rows, eye, y), at(n, true).filter(|_| has));
        }
        assert_eq!(tops[1] - tops[0], ROW + LINE);
        assert_eq!(place_at(&rows, 40.0, tops[0] + ROW + LINE / 2.0), None);
        assert_eq!(place_at(&rows, 40.0, 4.0), None);
        assert!(tops[3] + ROW < height && height < tops[3] + 2.0 * ROW);
        // An empty folder still says something.
        assert!(super::tops(&[]).1 > ROW);
    }

    #[test]
    fn a_kind_thats_gone_isnt_chosen_any_longer() {
        let (mut rows, mut menu) = (four(), Menu::default());
        menu.at = at(2, true);
        menu.follow(&rows);
        assert_eq!(menu.at, at(2, true));
        rows.insert(1, row(Some(Media::Audio), Some(true)));
        menu.follow(&rows);
        assert_eq!(menu.at, at(2, true), "it has moved down by one");
        menu.press(Key::Down, false, false, &rows);
        assert_eq!(menu.at, at(3, false));
        menu.at = at(2, true);
        rows.remove(3);
        menu.follow(&rows);
        assert_eq!(menu.at, None);
    }

    #[test]
    fn a_screen_reader_hears_which_of_the_two_it_is() {
        let rows = four();
        assert_eq!(rows[1].spoken(false), "Photos, in the browser, 3 files");
        assert_eq!(rows[1].spoken(true), "Photos, in the viewer");
        assert_eq!(rows[0].spoken(false), "All Files, in the browser, 3 files");
    }
}
