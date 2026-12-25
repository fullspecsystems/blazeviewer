//! One line of text in a script that can't be drawn letter by letter.
//!
//! Arabic letters join, Hebrew and Arabic run right to left, and India's scripts put some vowels
//! before the letter they follow. The panels (egui) and on-screen messages (fontdue) place one
//! letter after another, so a name in one of these came out backwards or in pieces. This shapes
//! the whole line, with the same engine as subtitles, and hands back a picture of it.

/// A line of text, drawn. Positions are in pixels from where the text starts on its baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapedLine {
    pub width: usize,
    pub height: usize,
    /// How much of each pixel the text covers, row by row.
    pub coverage: Vec<u8>,
    /// Where the picture starts, from the start of the text.
    pub left: i32,
    /// How far the picture reaches above the baseline.
    pub top: i32,
    /// How far the text moves the pen.
    pub advance: f32,
}

/// Whether this letter's shape or place depends on the ones around it.
pub fn needs_shaping(c: char) -> bool {
    matches!(c,
        '\u{0590}'..='\u{08FF}' // Hebrew, Arabic, Syriac, Thaana, N'Ko
        | '\u{0900}'..='\u{0DFF}' // Devanagari to Sinhala
        | '\u{0F00}'..='\u{109F}' // Tibetan, Burmese
        | '\u{1780}'..='\u{18AF}' // Khmer, Mongolian
        | '\u{FB1D}'..='\u{FDFF}' // Hebrew and Arabic presentation forms
        | '\u{FE70}'..='\u{FEFE}')
}

/// `text` as one line at `px` pixels to the em, `heavy` as headers are. `None` when a letter has
/// no font here, or when the picture would be larger than `max_side` either way.
pub fn line(text: &str, px: f32, heavy: bool, max_side: usize) -> Option<ShapedLine> {
    imp::line(text, px, heavy, max_side)
}

mod imp {
    use super::ShapedLine;
    use cosmic_text::fontdb::{Database, Source, Weight};
    use cosmic_text::{Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, SwashCache};
    #[cfg(not(target_os = "macos"))]
    use std::sync::Arc;
    use std::sync::Mutex;

    struct Shaper {
        fonts: FontSystem,
        swash: SwashCache,
        /// The weight of the interface font's heavier face.
        heaviest: Weight,
    }

    impl Shaper {
        /// Only the fonts Blaze already uses. Looking through every font on the PC, as subtitles
        /// do on a thread of their own, can take a quarter of a second.
        #[cfg(not(target_os = "macos"))]
        fn new() -> Self {
            let mut db = Database::new();
            let mut heaviest = Weight::NORMAL;
            for (i, face) in blaze_fonts::interface()
                .iter()
                .chain(blaze_fonts::fallbacks())
                .enumerate()
            {
                let ids = db.load_font_source(Source::Binary(Arc::new(face.data)));
                let family = ids
                    .first()
                    .and_then(|id| db.face(*id)?.families.first().cloned());
                if let Some((name, _)) = family.filter(|_| i == 0) {
                    db.set_sans_serif_family(name);
                }
                if i < blaze_fonts::interface().len() {
                    let weight = ids.first().and_then(|id| db.face(*id)).map(|f| f.weight);
                    heaviest = heaviest.max(weight.unwrap_or(Weight::NORMAL));
                }
            }
            Self::of(db, heaviest)
        }

        /// The panels are native on the Mac. Only the card of a track is drawn here (task #179), on
        /// a decode worker, and it comes here only for letters that the interface font lacks.
        #[cfg(target_os = "macos")]
        fn new() -> Self {
            let mut db = Database::new();
            let own = Source::File("/System/Library/Fonts/SFNS.ttf".into());
            let own = db.load_font_source(own);
            let family = own
                .first()
                .and_then(|id| db.face(*id)?.families.first().cloned());
            if let Some((name, _)) = family {
                db.set_sans_serif_family(name);
            }
            db.load_fonts_dir("/System/Library/Fonts");
            Self::of(db, Weight::SEMIBOLD)
        }

        fn of(db: Database, heaviest: Weight) -> Self {
            Shaper {
                fonts: FontSystem::new_with_locale_and_db("en-US".into(), db),
                swash: SwashCache::new(),
                heaviest,
            }
        }
    }

    pub fn line(text: &str, px: f32, heavy: bool, max_side: usize) -> Option<ShapedLine> {
        // Someone can paste a book into a text box. No letter is this narrow, so don't shape it.
        if text.chars().count() as f32 * px > max_side as f32 * 20.0 {
            return None;
        }
        static SHAPER: Mutex<Option<Shaper>> = Mutex::new(None);
        let mut shaper = SHAPER.lock().unwrap_or_else(|e| e.into_inner());
        let Shaper {
            fonts,
            swash,
            heaviest,
        } = shaper.get_or_insert_with(Shaper::new);
        let heaviest = *heaviest;

        // A file name keeps its extension at the right end, as in Explorer, whatever script it
        // starts with. An invisible left-to-right mark sees to that.
        let mark = if text.contains(|c: char| c.is_ascii_alphabetic()) {
            "\u{200E}"
        } else {
            ""
        };
        let mut buffer = Buffer::new(fonts, Metrics::new(px, px * 2.0));
        {
            let mut b = buffer.borrow_with(fonts);
            b.set_size(None, None);
            let weight = if heavy { heaviest } else { Weight::NORMAL };
            let attrs = Attrs::new().family(Family::SansSerif).weight(weight);
            b.set_text(&format!("{mark}{text}"), &attrs, Shaping::Advanced, None);
            b.shape_until_scroll(false);
        }
        let run = buffer.layout_runs().next()?;
        let glyphs = || run.glyphs.iter().filter(|g| g.start >= mark.len());
        if glyphs().any(|g| g.glyph_id == 0) {
            return None;
        }
        let start = glyphs().map(|g| g.x).reduce(f32::min)?;
        let end = glyphs().map(|g| g.x + g.w).reduce(f32::max)?;

        if end - start > max_side as f32 {
            return None;
        }

        let mut ink: Vec<(i32, i32, u8)> = Vec::new();
        for glyph in glyphs() {
            let at = glyph.physical((-start, 0.0), 1.0);
            swash.with_pixels(fonts, at.cache_key, Color::rgb(0, 0, 0), |x, y, color| {
                if color.a() > 0 {
                    ink.push((at.x + x, at.y + y, color.a()));
                }
            });
        }
        let (left, right) = bounds(ink.iter().map(|p| p.0))?;
        let (up, down) = bounds(ink.iter().map(|p| p.1))?;
        let (width, height) = ((right - left + 1) as usize, (down - up + 1) as usize);
        if width.max(height) > max_side {
            return None;
        }
        let mut coverage = vec![0; width * height];
        for (x, y, a) in ink {
            let at = &mut coverage[(y - up) as usize * width + (x - left) as usize];
            *at = a.max(*at); // joined letters overlap
        }
        Some(ShapedLine {
            width,
            height,
            coverage,
            left,
            top: -up,
            advance: end - start,
        })
    }

    fn bounds(mut values: impl Iterator<Item = i32>) -> Option<(i32, i32)> {
        let first = values.next()?;
        Some(values.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many of the first columns of `a` match those of `b`, more or less.
    fn starts_like(a: &ShapedLine, b: &ShapedLine) -> bool {
        let ink = |l: &ShapedLine, x: usize| -> u32 {
            (0..l.height)
                .map(|y| u32::from(l.coverage[y * l.width + x]))
                .sum()
        };
        let columns = a.width.min(b.width) / 2;
        let off: u32 = (0..columns).map(|x| ink(a, x).abs_diff(ink(b, x))).sum();
        let all: u32 = (0..columns).map(|x| ink(b, x)).sum();
        off * 5 < all
    }

    /// A line the graphics card can't hold as one picture stays as separate letters.
    #[test]
    fn a_line_that_is_too_long_is_left_alone() {
        if line("\u{05D0}", 16.0, false, 2048).is_none() {
            eprintln!("no Hebrew font here: skipped");
            return;
        }
        for letters in [1, 20, 200, 2_000, 200_000] {
            let word = "\u{05D0}".repeat(letters);
            let shaped = line(&word, 16.0, false, 2048);
            assert!(shaped.iter().all(|l| l.width.max(l.height) <= 2048));
            assert!(letters > 20 || shaped.is_some());
            assert!(letters < 2_000 || shaped.is_none());
        }
        assert!(line("\u{05D0}", 40.0, false, 8).is_none(), "too tall");
    }

    #[test]
    fn hebrew_runs_right_to_left_and_keeps_its_extension_on_the_right() {
        let Some(word) = line("\u{05D0}\u{05D1}", 40.0, false, 2048) else {
            eprintln!("no Hebrew font here: skipped");
            return;
        };
        // Alef, then bet: bet is on the left.
        assert!(starts_like(
            &word,
            &line("\u{05D1}", 40.0, false, 2048).unwrap()
        ));
        assert!(!starts_like(
            &word,
            &line("\u{05D0}", 40.0, false, 2048).unwrap()
        ));
        let name = line("\u{05D0}\u{05D1}.jpg", 40.0, false, 2048).unwrap();
        assert!(starts_like(&name, &word));
        assert!(name.advance > word.advance);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn arabic_letters_join() {
        let apart: f32 =
            match ["\u{0633}", "\u{0644}", "\u{0645}"].map(|c| line(c, 40.0, false, 2048)) {
                [Some(a), Some(b), Some(c)] => a.advance + b.advance + c.advance,
                _ => return eprintln!("no Arabic font here: skipped"),
            };
        let word = line("\u{0633}\u{0644}\u{0645}", 40.0, false, 2048).unwrap();
        assert!(word.advance < apart * 0.95, "{} {apart}", word.advance);
        // Headers and the selected folder are heavier.
        let ink = |l: &ShapedLine| l.coverage.iter().map(|c| u32::from(*c)).sum::<u32>();
        let heavy = line("\u{0633}\u{0644}\u{0645}", 40.0, true, 2048).unwrap();
        assert!(blaze_fonts::interface().len() < 2 || ink(&heavy) > ink(&word));
    }

    /// The short i is written before the letter it follows.
    #[test]
    fn a_hindi_vowel_goes_before_its_letter() {
        let Some(ki) = line("\u{0915}\u{093F}", 40.0, false, 2048) else {
            eprintln!("no Hindi font here: skipped");
            return;
        };
        assert!(!starts_like(
            &ki,
            &line("\u{0915}", 40.0, false, 2048).unwrap()
        ));
    }

    #[test]
    fn everything_else_is_drawn_as_before() {
        for text in [
            "IMG_0001.jpg",
            "\u{D55C}\u{AD6D}\u{C5B4}",
            "\u{6771}\u{4EAC}",
            "\u{0E44}\u{0E17}\u{0E22}",
            "caf\u{E9} \u{1F600}",
        ] {
            assert!(!text.chars().any(needs_shaping), "{text}");
        }
        assert!("\u{0633}\u{0644}\u{0627}\u{0645}.jpg"
            .chars()
            .any(needs_shaping));
    }
}
