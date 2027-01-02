//! A Markdown page as the pieces that come one below the other: a paragraph, a line of code, a row of a table. Each is placed only when
//! it's near the screen, so a long page opens as quickly as a short one. Spaces are in the size of the page's letters.

use std::collections::HashMap;
use std::ops::Range;

use blaze_app_core::text_file::markdown::{Kind, Page, Run};
use blaze_hud::text_lines::Side;

use super::ways::Ends;

/// A paragraph with more letters than this comes in pieces, or its first look would take too long.
const LONGEST: usize = 8 << 10;
/// In the text, a picture is this sign and then its name.
pub const PICTURE: char = '\u{FFFC}';

/// Letters that look the same, as bytes of their piece's text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Letters {
    pub from: u32,
    pub to: u32,
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
    pub code: bool,
    /// Its number in [`Sheet::links`].
    pub link: Option<u32>,
    /// Its number in [`Sheet::pictures`].
    pub picture: Option<u32>,
    /// On a light page and on a dark one.
    pub colours: Option<[u32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Words,
    /// From 1 to 6.
    Heading(u8),
    /// A line in the box of a program, or of HTML, which is pale.
    Code {
        pale: bool,
    },
    /// Of this table.
    Row {
        table: u32,
        head: bool,
    },
    Rule,
    /// The end of a book's page, which is always the last piece ([`Sheet::ends`]).
    Ways,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub shape: Shape,
    pub text: String,
    pub letters: Vec<Letters>,
    /// What's placed side by side, as bytes of the text: the cells of a row, or all of it.
    pub cells: Vec<(u32, u32)>,
    /// A dot, a number or a box in front of it.
    pub marker: String,
    /// How many lists and quotes it's in.
    pub indent: u8,
    pub quotes: u8,
    pub above: f32,
    pub below: f32,
    /// It begins or ends what it's a part of: the box around a program, or a table.
    pub first: bool,
    pub last: bool,
    /// The paragraph before it goes on here.
    pub goes_on: bool,
    pub centered: bool,
}

impl Piece {
    /// The letters that have something between two places of its text. They're in its order, so the others aren't looked at: a row of a
    /// table can have thousands, and each of its cells asks.
    pub fn letters_in(&self, from: u32, to: u32) -> &[Letters] {
        among(&self.letters, from, to)
    }
}

fn among(letters: &[Letters], from: u32, to: u32) -> &[Letters] {
    let first = letters.partition_point(|l| l.to <= from);
    let rest = &letters[first..];
    &rest[..rest.partition_point(|l| l.from < to)]
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub sides: Vec<Side>,
    /// Its pieces, from the first to after the last.
    pub rows: (usize, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub piece: usize,
    pub from: u32,
    pub to: u32,
    /// Where it is, as the page says it.
    pub link: String,
    /// How many letters of the page come before it.
    pub before: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub pieces: Vec<Piece>,
    pub tables: Vec<Table>,
    pub links: Vec<String>,
    pub pictures: Vec<Picture>,
    /// The piece of each heading, by the name that links have for it.
    pub anchors: HashMap<String, usize>,
    /// The piece where each block of the page begins.
    pub starts: Vec<usize>,
    pub ends: Option<Ends>,
    /// How many letters come before each piece, and at the end, how many there are.
    pub before: Vec<usize>,
}

/// The words of a piece while they're collected.
#[derive(Default)]
struct Words {
    text: String,
    letters: Vec<Letters>,
}

impl Sheet {
    pub fn of(page: &Page) -> Sheet {
        let mut sheet = Sheet::default();
        for (n, block) in page.blocks.iter().enumerate() {
            let next = page.blocks.get(n + 1);
            sheet.starts.push(sheet.pieces.len());
            let plain = Piece {
                shape: Shape::Words,
                text: String::new(),
                letters: Vec::new(),
                cells: Vec::new(),
                marker: block.marker.clone(),
                indent: block.indent,
                quotes: block.quotes,
                above: 0.0,
                below: 0.55,
                first: true,
                last: true,
                goes_on: false,
                centered: block.centered,
            };
            match block.kind {
                Kind::Paragraph => {
                    // A list's last item is as far from what follows as any paragraph.
                    let listed = block.indent > 0 && next.is_none_or(|b| b.indent > 0);
                    let below = if listed { 0.35 } else { 0.75 };
                    let words = sheet.words(&block.words);
                    sheet.add_words(words, Piece { below, ..plain });
                }
                Kind::Heading => {
                    let level = block.level.clamp(1, 6);
                    let above = match level {
                        _ if n == 0 => 0.0,
                        1 | 2 => 1.1,
                        _ => 0.7,
                    };
                    let at = sheet.pieces.len();
                    sheet.anchors.entry(block.anchor.clone()).or_insert(at);
                    let words = sheet.words(&block.words);
                    let shape = Shape::Heading(level);
                    let piece = Piece {
                        shape,
                        above,
                        below: 0.75,
                        ..plain
                    };
                    sheet.add_words(words, piece);
                }
                Kind::Code | Kind::Raw => {
                    let pale = block.kind == Kind::Raw;
                    let words = sheet.words(&block.words);
                    let lines = words.lines();
                    let count = lines.len();
                    for (n, line) in lines.into_iter().enumerate() {
                        let (first, last) = (n == 0, n + 1 == count);
                        let piece = Piece {
                            shape: Shape::Code { pale },
                            below: if last { 0.55 } else { 0.0 },
                            marker: if first {
                                plain.marker.clone()
                            } else {
                                String::new()
                            },
                            first,
                            last,
                            ..plain.clone()
                        };
                        sheet.add_words(line, piece);
                    }
                }
                Kind::Table => sheet.add_table(block, plain),
                Kind::Rule => sheet.add(Piece {
                    shape: Shape::Rule,
                    cells: vec![(0, 0)],
                    ..plain
                }),
                Kind::Ways => {
                    let Some(ways) = &block.ways else { continue };
                    sheet.ends = Some(Ends::of(ways, &mut sheet.links));
                    sheet.add(Piece {
                        shape: Shape::Ways,
                        above: 1.2,
                        below: 0.0,
                        ..plain
                    });
                }
            }
        }
        sheet.count();
        sheet
    }

    /// Where each picture is in the page, and where its file is, as the page says it.
    pub fn all_pictures(&self) -> impl Iterator<Item = (Range<usize>, &str)> {
        let long = |p: &Picture| (p.to - p.from) as usize;
        let pictures = self.pictures.iter();
        pictures.map(move |p| (p.before..p.before + long(p), p.link.as_str()))
    }

    fn words(&mut self, runs: &[Run]) -> Words {
        let mut words = Words::default();
        for run in runs {
            let from = words.text.len() as u32;
            let mut letters = Letters {
                from,
                bold: run.bold,
                italic: run.italic,
                struck: run.struck,
                code: run.code,
                colours: run.colours,
                ..Letters::default()
            };
            if !run.link.is_empty() {
                if self.links.last() != Some(&run.link) {
                    self.links.push(run.link.clone());
                }
                letters.link = Some(self.links.len() as u32 - 1);
            }
            if run.picture.is_empty() {
                words.text.push_str(&run.text);
            } else {
                words.text.push(PICTURE);
                words.text.push(' ');
                words.text.push_str(&run.text.replace('\n', " "));
                letters.picture = Some(self.pictures.len() as u32);
                // Where it is becomes known with its piece.
                self.pictures.push(Picture {
                    piece: 0,
                    from: 0,
                    to: 0,
                    link: run.picture.clone(),
                    before: 0,
                });
            }
            letters.to = words.text.len() as u32;
            if letters.from < letters.to {
                words.letters.push(letters);
            }
        }
        words
    }

    fn add_words(&mut self, words: Words, like: Piece) {
        let parts = words.cut(LONGEST);
        let count = parts.len();
        for (n, part) in parts.into_iter().enumerate() {
            let (begins, ends) = (n == 0, n + 1 == count);
            let cells = vec![(0, part.text.len() as u32)];
            self.add(Piece {
                text: part.text,
                letters: part.letters,
                cells,
                marker: if begins {
                    like.marker.clone()
                } else {
                    String::new()
                },
                above: if begins { like.above } else { 0.0 },
                below: if ends { like.below } else { 0.0 },
                first: like.first && begins,
                last: like.last && ends,
                goes_on: !begins,
                ..like.clone()
            });
        }
    }

    fn add_table(&mut self, block: &blaze_app_core::text_file::markdown::Block, like: Piece) {
        let columns = block.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let side = |n: usize| match block.sides.get(n) {
            Some(0) => Side::Middle,
            Some(1) => Side::Right,
            _ => Side::Begin,
        };
        let table = self.tables.len() as u32;
        let begin = self.pieces.len();
        for (n, row) in block.rows.iter().enumerate() {
            let (mut all, mut cells) = (Words::default(), Vec::new());
            for column in 0..columns {
                if column > 0 {
                    all.text.push('\t');
                }
                let from = all.text.len() as u32;
                let words = row.get(column).map(|c| self.words(c)).unwrap_or_default();
                all.text.push_str(&words.text);
                let moved = words.letters.iter().map(|l| Letters {
                    from: l.from + from,
                    to: l.to + from,
                    ..*l
                });
                all.letters.extend(moved);
                cells.push((from, all.text.len() as u32));
            }
            let (first, last) = (n == 0, n + 1 == block.rows.len());
            self.add(Piece {
                shape: Shape::Row { table, head: first },
                text: all.text,
                letters: all.letters,
                cells,
                below: if last { like.below } else { 0.0 },
                first,
                last,
                ..like.clone()
            });
        }
        self.tables.push(Table {
            sides: (0..columns).map(side).collect(),
            rows: (begin, self.pieces.len()),
        });
    }

    fn add(&mut self, piece: Piece) {
        for letters in &piece.letters {
            let picture = letters
                .picture
                .and_then(|p| self.pictures.get_mut(p as usize));
            if let Some(picture) = picture {
                picture.piece = self.pieces.len();
                (picture.from, picture.to) = (letters.from, letters.to);
            }
        }
        self.pieces.push(piece);
    }

    fn count(&mut self) {
        let mut sum = 0;
        self.before = Vec::with_capacity(self.pieces.len() + 1);
        for piece in &self.pieces {
            self.before.push(sum);
            sum += piece.text.len() + 1;
        }
        self.before.push(sum);
        for picture in &mut self.pictures {
            picture.before = self.before[picture.piece] + picture.from as usize;
        }
    }
}

impl Words {
    fn part(&self, from: usize, to: usize) -> Words {
        let (a, b) = (from as u32, to as u32);
        let here = among(&self.letters, a, b).iter();
        Words {
            text: self.text[from..to].to_string(),
            letters: here
                .map(|l| Letters {
                    from: l.from.max(a) - a,
                    to: l.to.min(b) - a,
                    ..*l
                })
                .collect(),
        }
    }

    fn lines(self) -> Vec<Words> {
        let mut from = 0;
        let mut lines = Vec::new();
        // The letters are in order, so each line goes on where the last one has ended.
        let mut first = 0;
        for line in self.text.split('\n') {
            let (a, to) = (from as u32, from + line.len());
            while self.letters.get(first).is_some_and(|l| l.to <= a) {
                first += 1;
            }
            let here = self.letters[first..].iter();
            let here = here.take_while(|l| l.from < to as u32);
            lines.push(Words {
                text: line.trim_end_matches('\r').to_string(),
                letters: here
                    .map(|l| Letters {
                        from: l.from.max(a) - a,
                        to: l.to.min(to as u32) - a,
                        ..*l
                    })
                    .collect(),
            });
            from = to + 1;
        }
        lines
    }

    /// In pieces of at most so many bytes, which end between two words. A picture isn't cut.
    fn cut(self, most: usize) -> Vec<Words> {
        if self.text.len() <= most {
            return vec![self];
        }
        let mut parts = Vec::new();
        let mut from = 0;
        while self.text.len() - from > most {
            let mut end = from + most;
            while !self.text.is_char_boundary(end) {
                end -= 1;
            }
            let space = self.text[from..end].rfind(' ').filter(|n| *n > 0);
            let mut to = space.map_or(end, |n| from + n + 1);
            let there = among(&self.letters, to as u32, to as u32 + 1).first();
            let inside = |l: &&Letters| l.picture.is_some() && (l.from as usize) < to;
            if let Some(picture) = there.filter(inside) {
                let before = picture.from as usize;
                to = if before > from {
                    before
                } else {
                    picture.to as usize
                };
            }
            parts.push(self.part(from, to));
            from = to;
        }
        if from < self.text.len() {
            parts.push(self.part(from, self.text.len()));
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blaze_app_core::text_file::markdown;

    fn sheet(text: &str) -> Sheet {
        Sheet::of(&markdown::page(text).unwrap())
    }

    #[test]
    fn code_comes_a_line_at_a_time() {
        let sheet = sheet("Words.\n\n```rust\nlet a = 1;\n\nlet b;\n```\n\nMore.");
        let texts: Vec<_> = sheet.pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["Words.", "let a = 1;", "", "let b;", "More."]);
        let ends: Vec<_> = sheet.pieces[1..4]
            .iter()
            .map(|p| (p.first, p.last))
            .collect();
        assert_eq!(ends, [(true, false), (false, false), (false, true)]);
        for piece in &sheet.pieces {
            for l in &piece.letters {
                assert!(piece.text.get(l.from as usize..l.to as usize).is_some());
            }
        }
        // All of the line has its letters, one after the other.
        let first = &sheet.pieces[1];
        assert_eq!(first.letters[0].from, 0);
        assert_eq!(first.letters.last().unwrap().to, first.text.len() as u32);
        assert!(first.letters.windows(2).all(|w| w[0].to == w[1].from));
    }

    #[test]
    fn a_row_has_a_cell_for_each_column() {
        let sheet = sheet("| a | b |\n|:-:|--:|\n| one | **two** |\n| x |\n");
        let row = &sheet.pieces[1];
        assert_eq!(row.text, "one\ttwo");
        assert_eq!(row.cells, [(0, 3), (4, 7)]);
        let bold = row.letters.iter().find(|l| l.bold).unwrap();
        assert_eq!((bold.from, bold.to), (4, 7));
        assert_eq!(sheet.pieces[2].cells.len(), 2);
        assert_eq!(sheet.tables[0].sides, [Side::Middle, Side::Right]);
        assert_eq!(sheet.tables[0].rows, (0, 3));
        assert!(sheet.pieces[2].last && !row.last);
    }

    #[test]
    fn each_cell_has_its_own_letters() {
        let sheet = sheet("| a | b |\n|---|---|\n| one **two** | `x` three *four* |\n| | y |\n");
        for piece in &sheet.pieces {
            let end = piece.text.len() as u32;
            for from in 0..=end {
                for to in from + 1..=end + 1 {
                    let slow = |l: &&Letters| l.from < to && l.to > from;
                    let slow: Vec<_> = piece.letters.iter().filter(slow).copied().collect();
                    assert_eq!(piece.letters_in(from, to), slow, "{from} to {to}");
                }
            }
        }
        let row = &sheet.pieces[1];
        let (from, to) = row.cells[1];
        let kinds = row.letters_in(from, to).iter().map(|l| (l.code, l.italic));
        let kinds: Vec<_> = kinds.collect();
        assert_eq!(kinds, [(true, false), (false, false), (false, true)]);
    }

    #[test]
    fn links_headings_and_pictures_can_be_found_again() {
        let sheet = sheet("# The End\n\nSee [this](#the-end) ![A cat](cat.png).");
        assert_eq!(sheet.anchors["the-end"], 0);
        assert_eq!(sheet.links, ["#the-end"]);
        let picture = &sheet.pictures[0];
        assert_eq!((picture.piece, picture.link.as_str()), (1, "cat.png"));
        let text = &sheet.pieces[1].text[picture.from as usize..picture.to as usize];
        assert_eq!(text, "\u{FFFC} A cat");
        assert_eq!(picture.before, sheet.before[1] + picture.from as usize);
    }

    #[test]
    fn a_very_long_paragraph_comes_in_pieces() {
        let long = "word ".repeat(5000);
        let sheet = sheet(&format!("- {long}![A cat](cat.png)\n"));
        assert!(sheet.pieces.len() > 2);
        assert!(sheet.pieces.iter().all(|p| p.text.len() <= LONGEST + 64));
        assert_eq!(sheet.pieces[0].marker, "\u{2022}");
        assert!(sheet.pieces[1..]
            .iter()
            .all(|p| p.goes_on && p.marker.is_empty()));
        let all: String = sheet.pieces.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(all, format!("{long}\u{FFFC} A cat"));
        let last = sheet.pieces.last().unwrap();
        assert!(last.below > 0.0 && sheet.pieces[0].below == 0.0);
        // Nothing to cut at, and letters of more than one byte.
        let words = Words {
            text: "é".repeat(100),
            letters: Vec::new(),
        };
        let parts = words.cut(31);
        assert_eq!(parts.iter().map(|p| p.text.len()).sum::<usize>(), 200);
    }
}
