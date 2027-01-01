//! Markdown as a page (task #173): headings, lists, tables and code as somebody reads them. The core reads the file into blocks. This
//! places them, and has what's selected and looked for in them. Nothing is fetched: a picture on a server is its name, and a link leads
//! somewhere only when somebody clicks it. The Mac's is `MarkdownPage.swift`, with the same sizes.

mod lay;
mod paint;
mod pictures;
mod roll;
mod sheet;
mod spoken;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use blaze_app_core::app_core_impl::text_file::TextSearch;
use blaze_app_core::app_core_impl::text_forms::PageMove;
use blaze_app_core::contract::{ClipboardPayload, CoreEffect};
use blaze_app_core::AppCore;
use blaze_hud::text_lines::word_at;
use egui::{pos2, Pos2, Rect, TextureId};

use super::fonts::Opened;
use super::Wake;
use lay::{Cache, Look, Set};
use pictures::{Made, Pictures};
use roll::Roll;
use sheet::{Sheet, PICTURE};

/// The most places that are kept of what somebody looks for.
const MOST_FOUND: usize = 10_000;
/// The mouse has to stay on a link for so long before its address shows, as anywhere in Windows.
const WAIT: Duration = Duration::from_millis(500);

/// A piece of the page, and a byte of its text.
pub type Spot = (usize, u32);

/// A link under the mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hover {
    link: u32,
    at: Pos2,
    since: Instant,
    says: bool,
}

#[derive(Default)]
struct Find {
    words: String,
    /// From and to, in the order of the page.
    found: Vec<(Spot, u32)>,
    at: Option<usize>,
}

/// A picture's pixels on the graphics card.
struct Texture {
    id: TextureId,
    _kept: egui_wgpu::wgpu::Texture,
}

#[derive(Default)]
pub struct Markdown {
    /// Of the core's page. 0: there's none.
    number: u64,
    /// The file's own, for its place.
    key: String,
    sheet: Sheet,
    look: Option<Look>,
    cache: Cache,
    roll: Roll,
    /// The first letter in the window.
    top: Spot,
    /// Where somebody was in each file, for as long as Blaze runs.
    places: HashMap<String, Spot>,
    /// What's selected, and the part of it where it began: a letter, a word or a paragraph.
    chosen: Option<(Spot, Spot)>,
    pivot: (Spot, Spot),
    clicks: u32,
    find: Find,
    pictures: Pictures,
    textures: HashMap<usize, Texture>,
    /// Pictures that the graphics card doesn't have yet, and textures that it can forget.
    come: Vec<(usize, Made)>,
    gone: Vec<TextureId>,
    hover: Option<Hover>,
    /// The link that the button went down on.
    pressed: Option<u32>,
    /// It has to be drawn again.
    dirty: bool,
}

impl Markdown {
    /// There's a page on the screen.
    pub fn is_on(&self) -> bool {
        self.number != 0
    }

    /// Follow the core: another page, other sizes, or keys. Returns whether it has to be drawn again.
    pub fn follow(
        &mut self,
        core: &mut AppCore,
        font: &mut Opened,
        (page, scale): (Rect, f32),
        wake: &Wake,
    ) -> bool {
        let number = core.text_page_number();
        let mut place = None;
        if number != self.number {
            self.forget();
            self.key = core.text_page_key();
            self.sheet = core.text_page().map(|p| Sheet::of(p)).unwrap_or_default();
            self.number = number;
            self.pictures = Pictures::new(self.sheet.all_pictures());
            place = Some(self.places.get(&self.key).copied().unwrap_or_default());
            self.look = None;
        }
        let size = (core.settings.text_size * 1.15).round();
        let look = Look::new(page, scale, size, font.number);
        if self.look != Some(look) {
            place = place.or(Some(self.top));
            self.look = Some(look);
            self.cache = Cache::default();
            self.roll = Roll::new(lay::guesses(&self.sheet, &look));
            self.dirty = true;
        }
        if let Some(place) = place {
            self.show(font, place, true);
        }
        for to in core.take_page_moves() {
            self.go(core, font, to);
        }
        self.follow_pictures(core, font, wake);
        core.page_selected(self.selected().is_some());
        std::mem::take(&mut self.dirty)
    }

    /// No page is on the screen any more.
    pub fn leave(&mut self, renderer: &mut egui_wgpu::Renderer) {
        if self.is_on() {
            self.forget();
            self.free(renderer);
        }
    }

    fn forget(&mut self) {
        if self.is_on() {
            self.places.insert(std::mem::take(&mut self.key), self.top);
        }
        let gone = (self.textures.drain().map(|(_, t)| t.id)).chain(self.gone.drain(..));
        *self = Markdown {
            gone: gone.collect(),
            places: std::mem::take(&mut self.places),
            dirty: true,
            ..Markdown::default()
        };
    }

    fn set<'a>(
        sheet: &'a Sheet,
        pictures: &'a Pictures,
        look: &'a Look,
        cache: &'a mut Cache,
        font: &'a mut Opened,
    ) -> Set<'a> {
        Set {
            sheet,
            pictures: &pictures.all,
            look,
            cache,
            font: &mut font.font,
        }
    }

    /// Do something with the scrolling and with what places the pieces.
    fn with<T>(
        &mut self,
        font: &mut Opened,
        act: impl FnOnce(&mut Roll, &mut Set, f32) -> T,
    ) -> Option<T> {
        let look = self.look?;
        let (sheet, cache) = (&self.sheet, &mut self.cache);
        let mut set = Self::set(sheet, &self.pictures, &look, cache, font);
        Some(act(&mut self.roll, &mut set, look.page.height()))
    }

    /// The page has moved.
    fn moved_on(&mut self, font: &mut Opened) {
        let (at, off) = (self.roll.at, self.roll.off);
        let top = self.with(font, |_, set, _| set.letter_below(at, off));
        self.top = top.unwrap_or_default();
        self.hover = None;
        self.dirty = true;
    }

    fn go(&mut self, core: &mut AppCore, font: &mut Opened, to: PageMove) {
        let Some(look) = self.look else { return };
        let line = look.size * 1.5;
        let page = (look.page.height() - 2.0 * line).max(line);
        match to {
            PageMove::Lines(n) => self.by(font, 3.0 * n as f32 * line),
            PageMove::Pages(n) => self.by(font, n as f32 * page),
            PageMove::Top => self.show(font, (0, 0), true),
            PageMove::End => {
                self.with(font, |roll, set, view| roll.end(view, set));
                self.moved_on(font);
            }
            PageMove::SelectAll => {
                let last = self.sheet.pieces.len().saturating_sub(1);
                let end = self.sheet.pieces.last().map_or(0, |p| p.text.len() as u32);
                self.chosen = Some(((0, 0), (last, end)));
                self.dirty = true;
            }
            PageMove::Copy => {
                if let Some(text) = self.copied() {
                    let toast = Some("Copied text".to_string());
                    let text = ClipboardPayload::Text { text, toast };
                    core.effects.push(CoreEffect::WriteClipboard(text));
                }
            }
        }
    }

    /// Down by so many pixels.
    pub fn by(&mut self, font: &mut Opened, y: f32) {
        self.with(font, |roll, set, view| roll.by(y, view, set));
        self.moved_on(font);
    }

    pub fn go_to_part(&mut self, font: &mut Opened, part: f64) {
        self.with(font, |roll, set, view| roll.go_to_part(part, view, set));
        self.moved_on(font);
    }

    pub fn thumb(&self) -> (f64, f64) {
        let view = self.look.map_or(0.0, |l| l.page.height());
        self.roll.thumb(view)
    }

    /// `on_top`: this letter is in the first line, or else only somewhere that somebody sees it.
    fn show(&mut self, font: &mut Opened, (piece, byte): Spot, on_top: bool) {
        let sheet = &self.sheet;
        if sheet.pieces.is_empty() {
            return;
        }
        let piece = piece.min(sheet.pieces.len() - 1);
        self.with(font, |roll, set, view| {
            if on_top {
                let off = match (piece, byte) {
                    (0, 0) => 0.0,
                    _ => set.line_of(piece, byte).0 - 4.0 * set.look.scale,
                };
                return roll.show(piece, off, view, set);
            }
            let (top, bottom) = set.line_of(piece, byte);
            let begins = set.top_of(piece, (roll.at, roll.off), view);
            let (near, far) = (50.0 * set.look.scale, 20.0 * set.look.scale);
            let sees = begins.is_some_and(|y| y + top >= near && y + bottom <= view - far);
            if !sees {
                roll.show(piece, top - view / 3.0, view, set);
            }
        });
        self.moved_on(font);
    }

    // --- pictures ----------------------------------------------------------------------------------------------------

    fn follow_pictures(&mut self, core: &AppCore, font: &mut Opened, wake: &Wake) {
        if self.sheet.pictures.is_empty() {
            return;
        }
        if let Some((n, made)) = self.pictures.take() {
            let piece = self.sheet.pictures[n].piece;
            // What's on the screen stays where it is, also when the picture is above it in the same piece.
            let top = self.top;
            self.cache.forget(&self.sheet, piece);
            if top.0 == piece && top.1 > self.sheet.pictures[n].from {
                self.show(font, top, true);
            } else {
                self.by(font, 0.0);
            }
            self.come.push((n, made));
        }
        let Some(look) = self.look else { return };
        let (at, off) = (self.roll.at, self.roll.off);
        let view = look.page.height();
        let last = self.with(font, |_, set, _| set.spot_at(at, off, pos2(f32::MAX, view)));
        let letter = |(piece, byte): Spot| {
            let before = self.sheet.before.get(piece).copied();
            before.unwrap_or(0) + byte as usize
        };
        let from = letter(self.top);
        let screen = from..last.map_or(from, letter).max(from + 1);
        for n in self.pictures.tidy(&screen) {
            self.gone.extend(self.textures.remove(&n).map(|t| t.id));
            self.come.retain(|(m, _)| *m != n);
        }
        let path = |n: usize| core.page_picture(&self.sheet.pictures[n].link);
        (self.pictures).ask(&screen, core.page_folder(), path, look.scale, wake);
    }

    // --- the mouse ---------------------------------------------------------------------------------------------------

    /// The letter at this place of the window, or the nearest one.
    fn spot_at(&mut self, font: &mut Opened, at: Pos2) -> Option<Spot> {
        if self.sheet.pieces.is_empty() {
            return None;
        }
        let min = self.look?.page.min;
        let (first, off) = (self.roll.at, self.roll.off);
        self.with(font, |_, set, _| {
            set.spot_at(first, off, pos2(at.x, at.y - min.y))
        })
    }

    fn link_at(&mut self, font: &mut Opened, at: Pos2) -> Option<u32> {
        let look = self.look.filter(|l| l.page.contains(at))?;
        let (first, off) = (self.roll.at, self.roll.off);
        let at = pos2(at.x, at.y - look.page.min.y);
        self.with(font, |_, set, _| set.link_at(first, off, at))?
    }

    /// The mouse is here, and holds nothing.
    pub fn hovers(&mut self, font: &mut Opened, at: Pos2, now: Instant) {
        let link = self.link_at(font, at);
        if link != self.hover.map(|h| h.link) {
            self.dirty |= self.hover.is_some_and(|h| h.says);
            self.hover = link.map(|link| Hover {
                link,
                at,
                since: now,
                says: false,
            });
        } else if let Some(hover) = self.hover.as_mut().filter(|h| !h.says) {
            hover.at = at;
        }
    }

    pub fn is_on_link(&self) -> bool {
        self.hover.is_some()
    }

    /// The mouse is somewhere else.
    pub fn left(&mut self) {
        self.dirty |= self.hover.take().is_some_and(|h| h.says);
    }

    /// A link's address shows after a moment. Returns when.
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        let hover = self.hover.as_mut().filter(|h| !h.says)?;
        let when = hover.since + WAIT;
        if now < when {
            return Some(when);
        }
        hover.says = true;
        self.dirty = true;
        None
    }

    /// The button went down. `clicks`: 2 for a word, and 3 for a paragraph.
    pub fn press(&mut self, font: &mut Opened, at: Pos2, clicks: u32, extend: bool) {
        self.pressed = self.link_at(font, at).filter(|_| clicks == 1 && !extend);
        let Some(spot) = self.spot_at(font, at) else {
            return;
        };
        if extend {
            self.pivot = match self.chosen {
                Some(_) => self.pivot,
                None => (self.top, self.top),
            };
            self.clicks = 1;
            self.choose_to(spot);
        } else {
            self.clicks = clicks;
            self.pivot = self.unit(spot);
            self.chosen = Some(self.pivot);
        }
        self.left();
        self.dirty = true;
    }

    /// The mouse selects as far as here.
    pub fn drag(&mut self, font: &mut Opened, at: Pos2) {
        if let Some(spot) = self.spot_at(font, at) {
            self.choose_to(spot);
        }
    }

    fn choose_to(&mut self, spot: Spot) {
        let to = self.unit(spot);
        let chosen = (self.pivot.0.min(to.0), self.pivot.1.max(to.1));
        if self.chosen != Some(chosen) {
            self.chosen = Some(chosen);
            self.dirty = true;
        }
    }

    /// The letter, word or paragraph there.
    fn unit(&self, (piece, byte): Spot) -> (Spot, Spot) {
        let text = self.sheet.pieces.get(piece).map_or("", |p| &p.text);
        match self.clicks {
            2 => {
                let (from, to) = word_at(text, byte as usize);
                ((piece, from as u32), (piece, to as u32))
            }
            3 => ((piece, 0), (piece, text.len() as u32)),
            _ => ((piece, byte), (piece, byte)),
        }
    }

    /// The button is up again. Returns where the link leads that was clicked.
    pub fn release(&mut self, font: &mut Opened, at: Pos2) -> Option<String> {
        let link = self.pressed.take()?;
        let same = self.selected().is_none() && self.link_at(font, at) == Some(link);
        same.then(|| self.sheet.links[link as usize].clone())
    }

    /// A link leads to this heading.
    pub fn go_to(&mut self, font: &mut Opened, heading: &str) {
        if let Some(piece) = self.sheet.anchors.get(heading).copied() {
            self.show(font, (piece, 0), true);
        }
    }

    // --- what's selected -----------------------------------------------------------------------------------------------

    fn selected(&self) -> Option<(Spot, Spot)> {
        self.chosen.filter(|(from, to)| from < to)
    }

    /// As plain text, without the signs that stand for pictures.
    fn copied(&self) -> Option<String> {
        let (from, to) = self.selected()?;
        let mut all = String::new();
        for n in from.0..=to.0 {
            let piece = self.sheet.pieces.get(n)?;
            let begin = if n == from.0 { from.1 as usize } else { 0 };
            let end = match n == to.0 {
                true => to.1 as usize,
                false => piece.text.len(),
            };
            if n > from.0 && !piece.goes_on {
                all.push('\n');
            }
            if begin == 0 && !piece.marker.is_empty() {
                all.push_str(&piece.marker);
                all.push(' ');
            }
            let text = piece.text.get(begin..end).unwrap_or_default();
            all.push_str(&text.replace("\u{FFFC} ", "").replace(PICTURE, ""));
        }
        Some(all)
    }

    // --- looking for something ---------------------------------------------------------------------------------------

    /// Look for these words, and go to the first one from the top of the window on. Nothing ends the search.
    pub fn look_for(&mut self, font: &mut Opened, words: &str) {
        if words == self.find.words {
            return;
        }
        // While somebody goes on typing, it stays at the place where they began.
        let here = match self.find.at.and_then(|n| self.find.found.get(n)) {
            Some((spot, _)) => *spot,
            None => self.top,
        };
        if words.is_empty() {
            self.chosen = self.is_at().or(self.chosen);
        }
        self.find = Find {
            words: words.to_string(),
            found: places(&self.sheet, words),
            at: None,
        };
        self.dirty = true;
        let after = self.find.found.partition_point(|(spot, _)| *spot < here);
        let count = self.find.found.len();
        if count > 0 {
            self.find_at(font, after % count);
        }
    }

    pub fn find_next(&mut self, font: &mut Opened, back: bool) {
        let count = self.find.found.len();
        if count > 0 {
            let step = if back { count - 1 } else { 1 };
            self.find_at(font, self.find.at.map_or(0, |n| (n + step) % count));
        }
    }

    /// The one that was found last.
    fn is_at(&self) -> Option<(Spot, Spot)> {
        let (from, to) = *self.find.found.get(self.find.at?)?;
        Some((from, (from.0, to)))
    }

    fn find_at(&mut self, font: &mut Opened, n: usize) {
        self.find.at = Some(n);
        self.show(font, self.find.found[n].0, false);
    }

    pub fn search(&self) -> Option<TextSearch> {
        (!self.find.words.is_empty()).then(|| TextSearch {
            at: self.find.at.map_or(0, |n| n + 1),
            count: self.find.found.len(),
            more: self.find.found.len() == MOST_FOUND,
            done: true,
            covered: 1.0,
        })
    }
}

/// Where these words are in the page. Large and small letters are the same.
fn places(sheet: &Sheet, words: &str) -> Vec<(Spot, u32)> {
    let small = |c: char| c.to_lowercase().next().unwrap_or(c);
    let words: Vec<char> = words.chars().map(small).collect();
    let mut found = Vec::new();
    let Some((first, rest)) = words.split_first() else {
        return found;
    };
    for (n, piece) in sheet.pieces.iter().enumerate() {
        let mut from = 0;
        while let Some(begin) = piece.text[from..].find(|c| small(c) == *first) {
            let begin = from + begin;
            let mut after = piece.text[begin..].char_indices().skip(1);
            let same = rest
                .iter()
                .all(|w| after.next().is_some_and(|(_, c)| small(c) == *w));
            let end = after.next().map_or(piece.text.len(), |(n, _)| begin + n);
            let next = piece.text[begin..].chars().next().map_or(1, char::len_utf8);
            if same {
                found.push(((n, begin as u32), end as u32));
                if found.len() == MOST_FOUND {
                    return found;
                }
            }
            from = if same { end } else { begin + next };
        }
    }
    found
}

#[cfg(test)]
#[path = "markdown/tests.rs"]
mod tests;
