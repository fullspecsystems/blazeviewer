//! What a screen reader gets of the page on the screen, and what it asks of it (task #173).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

use blaze_app_core::text_file::view::Drawn;
use blaze_app_core::AppCore;
use blaze_hud::text_lines::letters_of;
use egui::Rect;

use super::access::{area, lines, Asked, Of, Read, Spoken, Spot, LONG, MORE};
use super::place::Row;
use super::{row, Followed, TextPage};

impl TextPage {
    /// What a reader has now.
    pub fn read(&self) -> Option<&Rc<Spoken>> {
        self.reader.now()
    }

    /// Give a reader what's on the page, if one `listens`. Returns whether it's something new, and when to come back.
    pub fn read_out(
        &mut self,
        core: &AppCore,
        listens: bool,
        done: Followed,
        now: Instant,
    ) -> (bool, Option<Instant>) {
        if !listens || !done.shown || !done.legible {
            return (self.reader.stop(), None);
        }
        match self.reader.is_due(done.changed, now) {
            Ok(false) => (false, None),
            Err(later) => (false, Some(later)),
            Ok(true) => {
                let spoken = self.spoken(core);
                (self.reader.has(spoken), None)
            }
        }
    }

    fn read_of(&self, core: &AppCore) -> Option<Of> {
        let number = |of: &dyn Fn(&mut DefaultHasher)| {
            let mut number = DefaultHasher::new();
            of(&mut number);
            number.finish()
        };
        let text = (self.of?, core.text_sides().map(|s| s.now as u8));
        Some(Of {
            name: core.source.name(core.displayed_item?).to_string(),
            file: number(&|n| text.hash(n)),
            page: number(&|n| core.text_page_key().hash(n)),
        })
    }

    fn spoken(&mut self, core: &AppCore) -> Option<Spoken> {
        let page = self.drawn.as_ref()?.2.page;
        let of = self.read_of(core)?;
        let (parts, chosen) = match self.markdown.is_on() {
            true => self.markdown.spoken(self.fonts.pages()?)?,
            false => {
                let (all, before) = core.text_lines_around(MORE)?;
                self.lines_of(&all, before)?
            }
        };
        Some(Spoken {
            of,
            page: Some(page),
            parts,
            chosen,
            left: None,
        })
    }

    /// `before`: how many of these lines come before those in the window.
    fn lines_of(&mut self, all: &[Drawn], before: usize) -> Option<Read> {
        let (_, frame, place) = self.drawn.as_ref()?;
        let shown = before..(before + frame.lines.len()).min(all.len());
        let (begin, cell) = (place.begin(), place.cell);
        let mut font = self.fonts.now();
        let placed = &mut self.lines;
        let where_is = |n: usize, line: &Drawn| -> (Rect, Option<Vec<(f32, f32)>>) {
            let top = place.top(n);
            let Some(font) = font.as_mut() else {
                return (area(begin, top, 0.0, cell.height), None);
            };
            let row = row(&mut font.font, placed, line, cell);
            let places = (line.text.len() <= LONG).then(|| match &row {
                Row::Whole(row) => row.places_of(0, &letters_of(&line.text)),
                Row::Even { bytes, wide } => {
                    Some((0..*bytes).map(|n| (n as f32 * wide, *wide)).collect())
                }
            });
            let there = area(begin, top, row.width(), cell.height);
            (there, places.flatten())
        };
        Some(lines(all, shown, frame.off, where_is))
    }

    /// Do what a reader asks for. Returns where a link leads that it follows.
    pub fn answer(&mut self, core: &mut AppCore, asked: Asked) -> Option<String> {
        if !self.is_shown() {
            return None;
        }
        // A reader has the last page for a moment after another one has come, and its places aren't those of this one.
        let is_of_this = (self.read_of(core)).is_some_and(|of| self.reader.is_of(&of));
        if !is_of_this && asked != Asked::Keys {
            return None;
        }
        match asked {
            Asked::Show(line) => {
                self.reader.scrolls();
                self.bring(core, (line, 0));
            }
            Asked::Select(from, to) => {
                self.reader.goes(to);
                self.choose(core, from, to);
            }
            Asked::Follow(link) => return self.markdown.link(link),
            Asked::Fetch(picture) => self.markdown.fetch(picture),
            Asked::Keys => {}
        }
        None
    }

    fn bring(&mut self, core: &mut AppCore, spot: Spot) {
        if self.markdown.is_on() {
            if let Some(font) = self.fonts.pages() {
                self.markdown.bring(font, spot);
            }
            return;
        }
        let (Some((_, frame, place)), Some((all, before))) =
            (&self.drawn, core.text_lines_around(MORE))
        else {
            return;
        };
        let Some(n) = all.iter().position(|l| (l.row, l.from) == spot.0) else {
            return;
        };
        // Counted from the first line in the window, of which a part may be off.
        let n = n as f32 - before as f32;
        let whole = ((place.page.bottom() - place.first) / place.cell.height).floor();
        core.text_scroll(way_to(n, frame.off, whole));
    }

    fn choose(&mut self, core: &mut AppCore, from: Spot, to: Spot) {
        if self.markdown.is_on() {
            return self.markdown.choose(from, to);
        }
        let Some((all, _)) = core.text_lines_around(MORE) else {
            return;
        };
        let line = |spot: Spot| {
            let line = all.iter().find(|l| (l.row, l.from) == spot.0)?;
            Some((line, (spot.1 as usize).min(line.text.len())))
        };
        if let (Some((a, from)), Some((b, to))) = (line(from), line(to)) {
            core.text_press(a, from, 1, false);
            core.text_drag(b, to);
        }
    }
}

/// How many lines to scroll so that the n-th one is in the window. `off`: how much of the first one is gone. `whole`: how many fit.
fn way_to(n: f32, off: f32, whole: f32) -> f32 {
    if n < off {
        n - off
    } else {
        (n + 1.0 - off - whole).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::way_to;

    #[test]
    fn a_reader_scrolls_no_further_than_it_has_to() {
        // Ten lines fit, and a quarter of the first one is gone.
        let way = |n: f32| (way_to(n, 0.25, 10.0) * 100.0).round() / 100.0;
        assert_eq!(way(5.0), 0.0);
        assert_eq!(way(0.0), -0.25, "the first one is cut off");
        assert_eq!(way(-3.0), -3.25);
        assert_eq!(way(9.0), 0.0);
        assert_eq!(way(10.0), 0.75, "the last one is cut off");
        assert_eq!(way(20.0), 10.75);
    }
}
