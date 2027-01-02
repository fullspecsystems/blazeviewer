//! Paragraphs that wrap, in letters of several kinds and sizes, as a Markdown page has them (task #173).

use cosmic_text::{
    Align, Attrs, Family, Hinting, Metrics, ShapeLine, Shaping, Style, Weight, Wrap,
};

use super::{all_of, cells, in_one_piece, place, signs_apart, Line, TextFont};

/// The engine compares each word with every kind of letters there is. So what's longer than this, or has more kinds, is wrapped in parts,
/// of which each begins a line.
const LONGEST: usize = 8 << 10;
const KINDS: usize = 400;

/// Letters from one byte of the text to another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    pub from: u32,
    pub to: u32,
    /// 400 is regular, and 700 is bold.
    pub weight: u16,
    pub italic: bool,
    /// The font for code.
    pub even: bool,
    /// Pixels to the em.
    pub px: f32,
}

/// Room among the words for something that isn't a letter. What's written there takes no room of its own, and isn't drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub from: u32,
    pub to: u32,
    pub width: f32,
    /// Above the line that letters stand on.
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Side {
    /// Where the text's own writing begins.
    #[default]
    Begin,
    Middle,
    Right,
}

/// What a paragraph is like as a whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Manner {
    pub weight: u16,
    /// The font for code.
    pub even: bool,
    pub px: f32,
    /// How high its lines are.
    pub line: f32,
    pub width: f32,
    pub side: Side,
    /// Signs such as `->` are drawn as one, if the font for code can.
    pub ligatures: bool,
}

/// One line of it, as it's wrapped.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Its letters, whose bytes are those of the whole paragraph.
    pub line: Line,
    pub from: u32,
    pub to: u32,
    pub top: f32,
    pub height: f32,
    /// From its top to the line that the letters stand on.
    pub baseline: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flow {
    pub rows: Vec<Row>,
    pub height: f32,
}

impl Flow {
    /// The row that has this letter.
    pub fn row_of(&self, at: u32) -> usize {
        let past = self.rows.partition_point(|r| r.from <= at);
        past.saturating_sub(1)
    }

    /// The row at this height, or the nearest one.
    pub fn row_at(&self, y: f32) -> usize {
        let past = self.rows.partition_point(|r| r.top <= y);
        past.saturating_sub(1)
    }

    /// Its text is a part of a longer one, which begins so many bytes before.
    pub fn move_by(&mut self, bytes: u32) {
        for row in &mut self.rows {
            (row.from, row.to) = (row.from + bytes, row.to + bytes);
            for glyph in &mut row.line.glyphs {
                glyph.at += bytes;
            }
            for cell in &mut row.line.cells {
                (cell.from, cell.to) = (cell.from + bytes, cell.to + bytes);
            }
        }
    }

    /// How wide its longest row is.
    pub fn width(&self) -> f32 {
        self.rows.iter().map(|r| r.line.width).fold(0.0, f32::max)
    }
}

/// Of parts that are in the order of the text and don't overlap: those that have something between two places.
fn between<T>(all: &[T], ends: impl Fn(&T) -> (u32, u32), from: u32, to: u32) -> &[T] {
    let first = all.partition_point(|t| ends(t).1 <= from);
    let rest = &all[first..];
    &rest[..rest.partition_point(|t| ends(t).0 < to)]
}

/// How much of `text` is wrapped at once. It ends between two words, and not in a room.
fn part_of(text: &str, base: u32, kinds: &[Kind], rooms: &[Room]) -> usize {
    let here = between(kinds, |k| (k.from, k.to), base, base + text.len() as u32);
    let many = here.get(KINDS).map(|k| (k.from - base) as usize);
    let most = many.unwrap_or(text.len()).min(LONGEST);
    if most >= text.len() {
        return text.len();
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let space = text[..end].rfind(' ').map(|n| n + 1);
    let end = space.unwrap_or(end);
    let at = base + end as u32;
    match between(rooms, |r| (r.from, r.to), at, at + 1).first() {
        Some(r) if r.from > base => (r.from.min(at) - base) as usize,
        Some(r) if r.from == base => ((r.to - base) as usize).min(text.len()),
        _ => end,
    }
}

impl TextFont {
    /// Place a paragraph's letters, and wrap its lines. A line break in it is one. The kinds are in the order of the text and don't
    /// overlap, and so are the rooms.
    pub fn flow(&mut self, text: &str, kinds: &[Kind], rooms: &[Room], of: Manner) -> Flow {
        let sizes = self.sizes_of(of.even, of.px);
        let letters = sizes.ascent + sizes.descent;
        let baseline = ((of.line - letters) / 2.0 + sizes.ascent).round();
        let mut flow = Flow::default();
        let mut from = 0;
        for part in text.split('\n') {
            let first = flow.rows.len();
            let end = (from + part.len()) as u32;
            let (mut rest, mut at) = (part, from as u32);
            loop {
                let (now, more) = rest.split_at(part_of(rest, at, kinds, rooms));
                self.wrap(now, at, kinds, rooms, of, &mut flow.rows);
                if more.is_empty() {
                    break;
                }
                (rest, at) = (more, at + now.len() as u32);
            }
            let rows = &mut flow.rows[first..];
            for n in 0..rows.len() {
                let next = rows.get(n + 1).map_or(end, |r| r.from);
                let row = &mut rows[n];
                row.to = next.max(row.from);
                let begin = rooms.partition_point(|r| r.from < row.from);
                let begun = rooms[begin..].iter().take_while(|r| r.from < next);
                let tall = begun.filter(|r| r.width > 0.0).map(|r| r.height);
                let up = tall.fold(baseline, f32::max).ceil();
                row.top = flow.height;
                row.height = up + (of.line - baseline).ceil();
                row.baseline = up;
                flow.height += row.height;
            }
            from += part.len() + 1;
        }
        flow
    }

    fn wrap(
        &mut self,
        text: &str,
        base: u32,
        kinds: &[Kind],
        rooms: &[Room],
        of: Manner,
        rows: &mut Vec<Row>,
    ) {
        let end = base + text.len() as u32;
        let row = |line, from| Row {
            line,
            from,
            to: from,
            top: 0.0,
            height: 0.0,
            baseline: 0.0,
        };
        if text.is_empty() {
            return rows.push(row(Line::default(), base));
        }
        let (reading, code) = (self.reading.clone(), self.family.clone());
        let attrs = |weight: u16, italic: bool, even: bool, px: f32| {
            let family = Family::Name(if even { &code } else { &reading });
            let style = if italic { Style::Italic } else { Style::Normal };
            let attrs = Attrs::new().family(family).weight(Weight(weight));
            let attrs = attrs.style(style).metrics(Metrics::new(px, px));
            match even && !of.ligatures {
                true => attrs.font_features(signs_apart()),
                false => attrs,
            }
        };
        let plain = attrs(of.weight, false, of.even, of.px);
        let mut list = all_of(text, &plain);
        for k in between(kinds, |k| (k.from, k.to), base, end) {
            let (from, to) = (k.from.max(base) - base, k.to.min(end) - base);
            let own = attrs(k.weight, k.italic, k.even, k.px);
            if from < to {
                list.add_span(from as usize..to as usize, &own);
            }
        }
        let shown = in_one_piece(text);
        let mut shaped = ShapeLine::new(&mut self.fonts, &shown, &list, Shaping::Advanced, 4);
        let rooms = between(rooms, |r| (r.from, r.to), base, end);
        let room_at = |at: usize| {
            let at = base + at as u32;
            between(rooms, |r| (r.from, r.to), at, at + 1).first()
        };
        if !rooms.is_empty() {
            let glyphs = shaped.spans.iter_mut().flat_map(|s| s.words.iter_mut());
            for glyph in glyphs.flat_map(|w| w.glyphs.iter_mut()) {
                if let Some(room) = room_at(glyph.start) {
                    let first = base + glyph.start as u32 == room.from;
                    let px = glyph.metrics_opt.map_or(of.px, |m| m.font_size);
                    glyph.x_advance = if first { room.width / px } else { 0.0 };
                }
            }
        }
        let align = match of.side {
            Side::Begin => None,
            Side::Middle => Some(Align::Center),
            Side::Right => Some(Align::Right),
        };
        let width = of.width.max(1.0);
        let wrap = Wrap::WordOrGlyph;
        let laid = shaped.layout(of.px, Some(width), wrap, align, None, Hinting::Disabled);
        for laid in &laid {
            let mut line = Line {
                bytes: text.len() as u32,
                ..Line::default()
            };
            let mut first = u32::MAX;
            for glyph in &laid.glyphs {
                first = first.min(glyph.start as u32);
                if room_at(glyph.start).is_none() {
                    let mut placed = place(glyph, 0.0);
                    placed.at += base;
                    line.glyphs.push(placed);
                }
            }
            cells(text, &laid.glyphs, 0.0, &mut line.cells);
            for cell in &mut line.cells {
                (cell.from, cell.to) = (cell.from + base, cell.to + base);
            }
            // From the left edge of the paragraph on, whichever side it's on.
            let ends = laid.glyphs.iter().map(|g| g.x + g.w);
            line.width = ends.fold(0.0, f32::max);
            let first = if first == u32::MAX { 0 } else { first };
            let from = rows.last().map_or(0, |r| r.from).max(base + first);
            rows.push(row(line, from));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Manner = Manner {
        weight: 400,
        even: false,
        px: 20.0,
        line: 30.0,
        width: 200.0,
        side: Side::Begin,
        ligatures: true,
    };

    fn font() -> TextFont {
        TextFont::open_for_pages("").expect("this PC has fonts")
    }

    #[test]
    fn it_wraps_between_words_and_loses_none() {
        let text = "Some words that are far too long for one line of this page";
        let flow = font().flow(text, &[], &[], PLAIN);
        assert!(flow.rows.len() > 1, "{}", flow.rows.len());
        assert!(flow.width() <= PLAIN.width);
        assert_eq!(flow.rows[0].from, 0);
        assert_eq!(flow.rows.last().unwrap().to, text.len() as u32);
        for two in flow.rows.windows(2) {
            assert_eq!(two[0].to, two[1].from);
            assert_eq!(two[0].top + two[0].height, two[1].top);
            let before = &text[..two[1].from as usize];
            assert!(before.ends_with(' '), "{before:?}");
        }
        assert_eq!(flow.row_of(0), 0);
        assert_eq!(flow.row_of(text.len() as u32), flow.rows.len() - 1);
    }

    /// The comma after `code` isn't in the font for code.
    #[test]
    fn a_comma_after_code_is_the_paragraph_s_own() {
        let code = Kind {
            from: 0,
            to: 4,
            weight: 400,
            italic: false,
            even: true,
            px: 18.0,
        };
        let mut font = font();
        let mut fonts = |kinds: &[Kind]| {
            let flow = font.flow("code, then", kinds, &[], PLAIN);
            let glyphs = &flow.rows[0].line.glyphs;
            glyphs.iter().map(|g| g.key.font_id).collect::<Vec<_>>()
        };
        let (plain, mixed) = (fonts(&[]), fonts(&[code]));
        assert_ne!(plain[0], mixed[0]);
        assert_eq!(plain[4..], mixed[4..]);
    }

    #[test]
    fn a_break_begins_a_line_and_an_empty_text_has_one() {
        let mut font = font();
        let flow = font.flow("one\n\ntwo", &[], &[], PLAIN);
        let parts: Vec<_> = flow.rows.iter().map(|r| (r.from, r.to)).collect();
        assert_eq!(parts, [(0, 3), (4, 4), (5, 8)]);
        assert_eq!(font.flow("", &[], &[], PLAIN).height, 30.0);
        let second = &flow.rows[2].line;
        assert_eq!(second.place_at(0.0), 5, "bytes are the paragraph's");
        assert_eq!(second.place_at(1000.0), 8);
    }

    #[test]
    fn a_picture_has_its_room_and_its_words_none() {
        let text = "a \u{FFFC} its name b";
        let (from, to) = (2, 2 + "\u{FFFC} its name".len() as u32);
        let room = Room {
            from,
            to,
            width: 120.0,
            height: 90.0,
        };
        let mut font = font();
        let flow = font.flow(text, &[], &[room], PLAIN);
        assert_eq!(flow.rows.len(), 1);
        let row = &flow.rows[0];
        assert!(row.baseline >= 90.0 && row.height > 90.0);
        let at: Vec<_> = row.line.glyphs.iter().map(|g| g.at).collect();
        assert!(at.iter().all(|a| !(from..to).contains(a)), "{at:?}");
        let (left, right) = row.line.parts(from, to)[0];
        assert!((right - left - 120.0).abs() < 1.0, "{left} to {right}");
        // One that's wider than what's left of the line goes to the next.
        let wide = Room {
            width: 195.0,
            ..room
        };
        let flow = font.flow(text, &[], &[wide], PLAIN);
        assert!(flow.rows.len() > 1);
        assert_eq!(flow.rows[0].height, 30.0);
    }

    /// A cell of a table can hold any number of pictures. Twice as many take twice as long, and not four times.
    #[test]
    fn thousands_of_pictures_in_a_paragraph_take_no_time() {
        let many = 6000;
        let text = "\u{FFFC} x ".repeat(many);
        let each = "\u{FFFC} x ".len() as u32;
        let room = |n: u32| Room {
            from: n * each,
            to: (n + 1) * each - 1,
            width: 20.0,
            height: 20.0 + (n % 3) as f32 * 20.0,
        };
        let rooms: Vec<Room> = (0..many as u32).map(room).collect();
        let bold = |r: &Room| Kind {
            from: r.from,
            to: r.to,
            weight: 700,
            italic: false,
            even: false,
            px: 20.0,
        };
        let kinds: Vec<Kind> = rooms.iter().map(bold).collect();
        let mut font = font();
        let plain = std::time::Instant::now();
        font.flow(&text, &[], &[], PLAIN);
        let plain = plain.elapsed();
        let started = std::time::Instant::now();
        let flow = font.flow(&text, &kinds, &rooms, PLAIN);
        let took = started.elapsed();
        // A paragraph this long is wrapped in parts, and each part ends with a short row. How many pictures that one has goes by the computer's font.
        for row in &flow.rows {
            let begun = rooms.iter().skip_while(|r| r.from < row.from);
            let mut begun = begun.take_while(|r| r.from < row.to);
            assert!(begun.all(|r| r.height <= row.baseline), "each has its room");
        }
        let low = flow.rows.iter().filter(|r| r.height <= 60.0).count();
        println!("{} rows, {low} low", flow.rows.len());
        assert!(low < flow.rows.len() / 20, "{low}");
        assert!(took < 12 * plain, "{took:?}, and {plain:?} without them");
    }

    #[test]
    fn a_long_cell_is_wrapped_in_parts_and_loses_nothing() {
        let word = "\u{FFFC} a b \u{E9} ";
        let text = word.repeat(3000);
        let each = word.len() as u32;
        let room = |n: u32| Room {
            from: n * each,
            to: n * each + 6,
            width: 20.0,
            height: 10.0,
        };
        let rooms: Vec<Room> = (0..3000).map(room).collect();
        let mut font = font();
        for rooms in [&rooms[..], &[]] {
            let flow = font.flow(&text, &[], rooms, PLAIN);
            assert_eq!(flow.rows[0].from, 0);
            assert_eq!(flow.rows.last().unwrap().to, text.len() as u32);
            for two in flow.rows.windows(2) {
                assert_eq!(two[0].to, two[1].from);
                let cut = two[1].from % each;
                assert!(rooms.is_empty() || cut == 0 || cut >= 6, "{cut}");
            }
            let letters: usize = flow.rows.iter().map(|r| r.line.glyphs.len()).sum();
            assert!(letters >= 3000 * 3, "{letters}");
        }
        // Nowhere to cut, and a room that's longer than any part.
        let long = "\u{E9}".repeat(20_000);
        let all = Room {
            from: 0,
            to: long.len() as u32,
            width: 20.0,
            height: 10.0,
        };
        assert_eq!(font.flow(&long, &[], &[all], PLAIN).rows.len(), 1);
        let flow = font.flow(&long, &[], &[], PLAIN);
        assert_eq!(flow.rows.last().unwrap().to, long.len() as u32);
    }

    #[test]
    fn code_and_bold_words_have_their_own_letters() {
        let text = "iii iii iii";
        let mut font = font();
        let width = |font: &mut TextFont, kind: Option<Kind>| {
            let kinds: Vec<Kind> = kind.into_iter().collect();
            font.flow(text, &kinds, &[], PLAIN).width()
        };
        let all = Kind {
            from: 0,
            to: text.len() as u32,
            weight: 400,
            italic: false,
            even: false,
            px: 20.0,
        };
        let plain = width(&mut font, None);
        let code = width(&mut font, Some(Kind { even: true, ..all }));
        let large = width(&mut font, Some(Kind { px: 30.0, ..all }));
        assert!(code > plain * 1.2, "{code} and {plain}");
        assert!(large > plain * 1.3, "{large} and {plain}");
    }

    #[test]
    fn a_column_of_numbers_ends_on_the_right() {
        let right = Manner {
            side: Side::Right,
            ..PLAIN
        };
        let flow = font().flow("12", &[], &[], right);
        let (left, end) = flow.rows[0].line.parts(0, 2)[0];
        assert!(left > 150.0 && (end - 200.0).abs() < 1.0, "{left} to {end}");
    }

    /// The setting for a text's letters is for the code of a Markdown page as well (Codex, 2027-01-01).
    #[cfg(windows)]
    #[test]
    fn signs_stay_apart_in_code_if_somebody_wants_that() {
        let Some(mut font) = TextFont::open_for_pages("Cascadia Code") else {
            return;
        };
        if font.family() != "Cascadia Code" {
            return eprintln!("no Cascadia Code here: skipped");
        }
        let text = "a -> b != c";
        let mut letters = |even, ligatures| {
            let of = Manner {
                width: 900.0,
                even,
                ligatures,
                ..PLAIN
            };
            let flow = font.flow(text, &[], &[], of);
            let glyphs = flow.rows[0].line.glyphs.iter();
            glyphs.map(|g| g.key.glyph_id).collect::<Vec<_>>()
        };
        assert_ne!(letters(true, true), letters(true, false));
        assert_eq!(letters(false, true), letters(false, false), "the words");
    }
}
