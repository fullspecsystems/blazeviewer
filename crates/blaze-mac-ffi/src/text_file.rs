//! The text view for the Mac (task #173): what `blaze_app_core::text_file::view` has on the screen, line by line. AppKit counts letters
//! in UTF-16, the core in UTF-8, and here's where one becomes the other.

use std::path::Path;
use std::time::Instant;

use blaze_app_core::app_core_impl::text_file::TextSettings;
use blaze_app_core::app_core_impl::text_forms::PageMove;
use blaze_app_core::settings::AsFits;
use blaze_app_core::text_file::encoding::Encoding;
use blaze_app_core::text_file::markdown::{self, Leads};
use blaze_app_core::text_file::pattern::{self, How};
use blaze_app_core::text_file::shown::Stands;
use blaze_app_core::text_file::theme;

use crate::{ffi, AppCoreHandle};

fn utf16(text: &str, at: u32) -> u32 {
    text[..text.floor_char_boundary(at as usize)]
        .encode_utf16()
        .count() as u32
}

/// The same for many places in one line, from left to right. Each letter is counted once: a line can have thousands of places.
struct Along<'a> {
    text: &'a str,
    byte: usize,
    unit: u32,
}

impl<'a> Along<'a> {
    fn of(text: &'a str) -> Self {
        Along {
            text,
            byte: 0,
            unit: 0,
        }
    }

    fn to(&mut self, at: u32) -> u32 {
        let at = self.text.floor_char_boundary(at as usize);
        if at < self.byte {
            (self.byte, self.unit) = (0, 0);
        }
        self.unit += self.text[self.byte..at].encode_utf16().count() as u32;
        self.byte = at;
        self.unit
    }
}

/// The byte where the sign is that has this UTF-16 unit, or the end of the text.
fn utf8(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (byte, c) in text.char_indices() {
        units += c.len_utf16();
        if units > at {
            return byte;
        }
    }
    text.len()
}

pub(crate) fn text_switch(on: bool) {
    blaze_app_core::text_file::switch(on);
}

pub(crate) fn text_dos_font() -> Vec<u8> {
    blaze_app_core::text_file::dos_font().to_vec()
}

pub(crate) fn text_enabled() -> bool {
    blaze_app_core::text_file::enabled()
}

/// By their number on the bridge.
const AS_FITS: [AsFits; 3] = [AsFits::Automatic, AsFits::Always, AsFits::Never];

pub(crate) fn number(of: AsFits) -> u8 {
    AS_FITS.iter().position(|a| *a == of).unwrap_or(0) as u8
}

pub(crate) fn as_fits(number: u8) -> AsFits {
    AS_FITS
        .get(usize::from(number))
        .copied()
        .unwrap_or_default()
}

impl AppCoreHandle {
    pub(crate) fn text_settings(&self) -> ffi::TextSettingsFfi {
        let settings = &self.core.settings;
        ffi::TextSettingsFfi {
            size: settings.text_size,
            line_numbers: number(settings.text_line_numbers),
            wrap: number(settings.text_wrap),
            ligatures: settings.text_ligatures,
        }
    }

    pub(crate) fn set_text_settings(&mut self, font: &str, chosen: ffi::TextSettingsFfi) {
        self.core.now = Instant::now();
        self.core.set_text_settings(TextSettings {
            font: font.to_string(),
            size: chosen.size,
            line_numbers: as_fits(chosen.line_numbers),
            wrap: as_fits(chosen.wrap),
            ligatures: chosen.ligatures,
        });
    }

    pub(crate) fn text_presented(&self) -> bool {
        self.core.text_presented()
    }

    pub(crate) fn sums_up_a_text(&self) -> bool {
        self.core.sums_up_a_text()
    }

    pub(crate) fn text_seq(&self) -> u64 {
        self.core.text_seq()
    }

    pub(crate) fn text_number(&self) -> u64 {
        self.core.text_number()
    }

    pub(crate) fn text_resize(&mut self, lines: f32, columns: u32) {
        self.core.now = Instant::now();
        self.core.text_resize(lines, columns);
    }

    pub(crate) fn text_take(&mut self) -> ffi::TextPageFfi {
        let frame = self.core.text_frame().unwrap_or_default();
        let page = theme::page(self.core.hud_dark);
        let settings = &self.core.settings;
        let view = ffi::TextPageFfi {
            lines: frame.lines.len() as u32,
            off: frame.off,
            thumb_at: frame.thumb.0,
            thumb_size: frame.thumb.1,
            margin: self.core.text_margin(),
            measure: self.core.text_measure(),
            dos: self.core.text_is_dos(),
            widest: frame.widest,
            font_size: settings.text_size,
            ligatures: settings.text_ligatures,
            background: page.background,
            foreground: page.foreground,
            selection: page.selection,
            numbers: page.numbers,
            stand_in: page.stand_in,
            found: page.found,
            on_found: page.on_found,
        };
        self.text = frame;
        view
    }

    pub(crate) fn text_line(&self, line: usize) -> ffi::TextLineFfi {
        let line = self.text.lines.get(line).cloned().unwrap_or_default();
        let (from, to) = line.selected.unwrap_or((0, 0));
        ffi::TextLineFfi {
            number: line.number.unwrap_or(0),
            selected_from: utf16(&line.text, from),
            selected_to: utf16(&line.text, to),
            selected_past: line.selected_past,
            row: line.row,
            from: line.from,
        }
    }

    pub(crate) fn text_line_string(&self, line: usize) -> String {
        let line = self.text.lines.get(line);
        line.map(|l| l.text.clone()).unwrap_or_default()
    }

    /// The text as VoiceOver has it. Asked for only while somebody listens.
    pub(crate) fn text_aloud(&self) -> ffi::TextAloudFfi {
        let aloud = self.core.text_aloud();
        let (from, to) = aloud.selected.unwrap_or((0, 0));
        let lines = aloud.starts.iter().zip(&aloud.names);
        ffi::TextAloudFfi {
            lines: lines
                .flat_map(|(at, (row, from))| [u64::from(*at), *row, u64::from(*from)])
                .collect(),
            text: aloud.text,
            first: aloud.first,
            shown: aloud.shown,
            selected_from: from,
            selected_to: to,
        }
    }

    pub(crate) fn text_line_marks(&self, line: usize) -> Vec<u32> {
        let Some(line) = self.text.lines.get(line) else {
            return Vec::new();
        };
        let mut along = Along::of(&line.text);
        let marks = line.marks.iter().flat_map(|&(from, to, stands)| {
            let broken = u32::from(stands == Stands::ForBroken);
            [along.to(from), along.to(to), broken]
        });
        marks.collect()
    }

    pub(crate) fn text_line_spans(&self, line: usize) -> Vec<u32> {
        let Some(line) = self.text.lines.get(line) else {
            return Vec::new();
        };
        let mut spans = Vec::with_capacity(line.spans.len() * 4);
        let mut along = Along::of(&line.text);
        for s in &line.spans {
            let style = u32::from(s.bold) | u32::from(s.italic) << 1 | u32::from(s.underlined) << 2;
            spans.extend([along.to(s.from), along.to(s.to), s.colour, style]);
        }
        spans
    }

    pub(crate) fn text_line_found(&self, line: usize) -> Vec<u32> {
        let Some(line) = self.text.lines.get(line) else {
            return Vec::new();
        };
        let mut along = Along::of(&line.text);
        let found = line.found.iter();
        found
            .flat_map(|&(from, to)| [along.to(from), along.to(to)])
            .collect()
    }

    pub(crate) fn text_find(&mut self, what: &str) {
        self.core.now = Instant::now();
        self.core.text_find(what);
    }

    /// 1: large and small letters aren't the same. 2: it's a regular expression.
    pub(crate) fn text_find_how(&self) -> u8 {
        let how = self.core.text_find_how();
        how.capitals as u8 | (how.pattern as u8) << 1
    }

    pub(crate) fn set_text_find_how(&mut self, how: u8, what: &str) {
        self.core.now = Instant::now();
        let how = How {
            capitals: how & 1 != 0,
            pattern: how & 2 != 0,
        };
        self.core.set_text_find_how(how, what);
    }

    /// The text is a part of a book, and Find looks only there.
    pub(crate) fn text_finds_in_a_part(&self) -> bool {
        self.core.finds_in_a_part()
    }

    /// What's wrong with an expression that somebody is still typing, or nothing.
    pub(crate) fn text_find_wrong(&self, what: &str) -> String {
        self.core.text_find_wrong(what).unwrap_or_default().into()
    }

    /// Where it is in a text that the host has, such as a page: pairs of places in UTF-16.
    pub(crate) fn text_places(&self, text: &str, what: &str, most: usize) -> Vec<u32> {
        let places = pattern::places(text, what, self.core.text_find_how(), most);
        let mut along = Along::of(text);
        let each = places.into_iter().flat_map(|p| [p.start, p.end]);
        each.map(|at| along.to(at as u32)).collect()
    }

    pub(crate) fn text_find_next(&mut self, back: bool) {
        self.core.now = Instant::now();
        self.core.text_find_next(back);
    }

    pub(crate) fn text_search(&self) -> ffi::TextSearchFfi {
        let search = self.core.text_search();
        let looks = search.is_some();
        let search = search.unwrap_or_default();
        ffi::TextSearchFfi {
            looks,
            at: search.at,
            count: search.count,
            more: search.more,
            done: search.done,
            covered: search.covered,
        }
    }

    pub(crate) fn text_page_number(&self) -> u64 {
        self.core.text_page_number()
    }

    pub(crate) fn text_page_key(&self) -> String {
        self.core.text_page_key()
    }

    pub(crate) fn text_page_json(&self) -> String {
        let page = self.core.text_page();
        page.map_or(String::new(), |p| p.json())
    }

    pub(crate) fn text_page_moves(&mut self) -> Vec<i32> {
        let two = |m| match m {
            PageMove::Lines(n) => [0, n],
            PageMove::Pages(n) => [1, n],
            PageMove::Top => [2, 0],
            PageMove::End => [3, 0],
            PageMove::SelectAll => [4, 0],
            PageMove::Copy => [5, 0],
        };
        self.core
            .take_page_moves()
            .into_iter()
            .flat_map(two)
            .collect()
    }

    pub(crate) fn book_part_says(&self, part: u32) -> String {
        self.core.book_part_says(part as usize)
    }

    pub(crate) fn book_go_to(&mut self, part: u32) {
        self.core.book_go_to(part as usize, "");
    }

    pub(crate) fn book_has_contents(&self) -> bool {
        self.core.book_has_contents()
    }

    pub(crate) fn book_contents_seq(&self) -> u64 {
        self.core.book_contents_seq()
    }

    pub(crate) fn book_contents(&self) -> String {
        self.core
            .book_contents()
            .map_or(String::new(), |c| c.json())
    }

    pub(crate) fn book_contents_go(&mut self, line: u32) {
        self.core.book_contents_go(line as usize);
    }

    pub(crate) fn book_contents_fold(&mut self, line: u32) {
        self.core.book_contents_fold(line as usize);
    }

    pub(crate) fn toggle_book_contents(&mut self) {
        self.core.toggle_book_contents();
    }

    pub(crate) fn book_photo_ways(&self) -> String {
        let ways = self.core.book_photo_ways();
        ways.map_or(String::new(), |w| w.json())
    }

    pub(crate) fn page_glides(&self) -> bool {
        self.core.page_glides()
    }

    pub(crate) fn page_glide(&mut self) -> f32 {
        self.core.page_glide(std::time::Instant::now())
    }

    pub(crate) fn text_page_selected(&mut self, something: bool) {
        self.core.page_selected(something);
    }

    pub(crate) fn text_follow_link(&mut self, link: &str) -> String {
        self.core.now = Instant::now();
        match self.core.follow_link(link) {
            Leads::Out(address) => address,
            Leads::Here(heading) => format!("#{heading}"),
            // No web address and no heading looks like that.
            Leads::Block(n) => format!("#\u{b6}{n}"),
            Leads::File(_) | Leads::Nowhere => String::new(),
        }
    }

    /// Where the page's file is, for [`page_picture_is_inside`].
    pub(crate) fn text_page_folder(&self) -> String {
        let folder = self.core.page_folder();
        folder.map_or(String::new(), |f| f.to_string_lossy().into_owned())
    }

    /// A picture of the page: a file on the disk, or the link itself if it's in a book ([`Self::book_picture`]).
    pub(crate) fn text_page_picture(&self, link: &str) -> String {
        if link.starts_with(blaze_app_core::book::INSIDE) {
            return link.to_string();
        }
        let file = self.core.page_picture(link);
        file.map_or(String::new(), |f| f.to_string_lossy().into_owned())
    }

    /// Whether the book has this picture: 0 if it's on its way, 1 once it's here, and 2 if there's none.
    pub(crate) fn book_has_picture(&mut self, link: &str) -> u8 {
        self.core.now = Instant::now();
        match self.core.book_picture(link) {
            None => 0,
            Some(Some(_)) => 1,
            Some(None) => 2,
        }
    }

    pub(crate) fn book_picture(&mut self, link: &str) -> Vec<u8> {
        let bytes = self.core.book_picture(link).flatten();
        bytes.map_or(Vec::new(), |b| b.to_vec())
    }

    /// On to the next page of the book, or back. Returns whether there is one.
    pub(crate) fn book_turn(&mut self, on: bool) -> bool {
        self.core.now = Instant::now();
        self.core.book_turn(on)
    }

    /// Where the page on the screen begins: -1 where somebody was in it, -2 at its top, -3 at its end, or the number of a block.
    pub(crate) fn page_begins(&self) -> i64 {
        use blaze_app_core::app_core_impl::book::Begins;
        match self.core.page_begins() {
            Begins::Own => -1,
            Begins::Top => -2,
            Begins::End => -3,
            Begins::Block(n) => n as i64,
        }
    }

    pub(crate) fn text_shows_source(&self) -> u8 {
        match self.core.text_shows_source() {
            None => 0,
            Some(true) => 1,
            Some(false) => 2,
        }
    }

    pub(crate) fn text_sides(&self) -> u8 {
        use blaze_app_core::app_core_impl::text_forms::Side;
        self.core.text_sides().map_or(0, |s| {
            let now = match s.now {
                Side::Preview => 1,
                Side::Formatted => 2,
                Side::Source => 3,
            };
            let what = u8::from(s.picture) << 2 | u8::from(s.raw) << 3;
            u8::from(s.preview) | u8::from(s.formatted) << 1 | what | now << 4
        })
    }

    pub(crate) fn text_show_side(&mut self, side: u8) {
        use blaze_app_core::app_core_impl::text_forms::Side;
        self.core.now = std::time::Instant::now();
        self.core.show_side(match side {
            1 => Side::Preview,
            2 => Side::Formatted,
            _ => Side::Source,
        });
    }

    pub(crate) fn text_wraps(&self) -> bool {
        self.core.text_wraps()
    }

    pub(crate) fn text_has_numbers(&self) -> bool {
        self.core.text_has_numbers()
    }

    pub(crate) fn toggle_text_wrap(&mut self) {
        self.core.now = Instant::now();
        self.core.toggle_text_wrap();
    }

    pub(crate) fn toggle_text_numbers(&mut self) {
        self.core.now = Instant::now();
        self.core.toggle_text_numbers();
    }

    /// The names for the menu. 0 says what's used while nobody has chosen, and "" comes after the last one. A book has none.
    pub(crate) fn text_encoding_name(&self, number: u32) -> String {
        if self.core.text_is_book() {
            return String::new();
        }
        if let Some(at) = number.checked_sub(1) {
            let encoding = Encoding::ALL.get(at as usize);
            return encoding.map_or(String::new(), |e| e.name().into());
        }
        match self.core.text_encoding() {
            Some((encoding, false)) => format!("Automatic ({})", encoding.name()),
            _ => "Automatic".into(),
        }
    }

    pub(crate) fn text_encoding_chosen(&self) -> u32 {
        let Some((encoding, true)) = self.core.text_encoding() else {
            return 0;
        };
        let at = Encoding::ALL.iter().position(|e| *e == encoding);
        at.map_or(0, |at| at as u32 + 1)
    }

    pub(crate) fn choose_text_encoding(&mut self, number: u32) {
        self.core.now = Instant::now();
        let chosen = number.checked_sub(1);
        let chosen = chosen.and_then(|at| Encoding::ALL.get(at as usize));
        self.core.choose_text_encoding(chosen.copied());
    }

    pub(crate) fn text_for_a_browser(&self) -> String {
        let page = self.core.text_for_a_browser();
        page.map_or(String::new(), |p| p.to_string_lossy().into_owned())
    }

    pub(crate) fn text_font(&self) -> String {
        self.core.settings.text_font.clone()
    }

    pub(crate) fn text_trouble(&self) -> Vec<String> {
        let trouble = self.core.text_trouble();
        trouble.map_or_else(Vec::new, |(a, b)| vec![a.into(), b.into()])
    }

    /// How many of the lines were too many: there the text springs.
    pub(crate) fn text_scroll(&mut self, lines: f32) -> f32 {
        self.core.now = Instant::now();
        self.core.text_scroll_and_rest(lines)
    }

    pub(crate) fn text_scroll_to(&mut self, part: f64) {
        self.core.now = Instant::now();
        self.core.text_scroll_to(part);
    }

    pub(crate) fn text_press(&mut self, line: usize, at: usize, clicks: u32, extend: bool) {
        self.core.now = Instant::now();
        if let Some(line) = self.text.lines.get(line) {
            let at = utf8(&line.text, at);
            self.core.text_press(line, at, clicks, extend);
        }
    }

    pub(crate) fn text_drag(&mut self, line: usize, at: usize) {
        self.core.now = Instant::now();
        if let Some(line) = self.text.lines.get(line) {
            self.core.text_drag(line, utf8(&line.text, at));
        }
    }

    pub(crate) fn text_has_selection(&self) -> bool {
        self.core.text_has_selection()
    }
}

pub(crate) fn web_links(text: &str) -> Vec<String> {
    let units = |part: &str| part.encode_utf16().count();
    let links = blaze_app_core::web_links::links(text).into_iter();
    let say = |(at, to): (std::ops::Range<usize>, String)| {
        let (from, length) = (units(&text[..at.start]), units(&text[at]));
        format!("{from} {length} {to}")
    };
    links.map(say).collect()
}

/// Asks the disk, so never on the main thread.
pub(crate) fn page_picture_is_inside(folder: &str, picture: &str) -> bool {
    markdown::is_inside(Path::new(folder), Path::new(picture))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_counted_along_the_line() {
        let text = "aé😀b";
        let mut along = Along::of(text);
        for (byte, unit) in [
            (0, 0),
            (1, 1),
            (3, 2),
            (5, 2),
            (7, 4),
            (8, 5),
            (99, 5),
            (1, 1),
        ] {
            assert_eq!(along.to(byte), unit, "{byte}");
        }
    }

    #[test]
    fn letters_are_counted_as_appkit_does() {
        let text = "aé😀b";
        assert_eq!(utf16(text, text.len() as u32), 5);
        let bytes: Vec<_> = (0..6).map(|at| utf8(text, at)).collect();
        assert_eq!(bytes, [0, 1, 3, 3, 7, 8]);
    }
}
