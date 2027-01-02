//! **Scene art** (task #173, phase 7): `.ans`, `.ice`, `.xb`, `.bin`, and `.nfo`, `.diz` and
//! `.asc` as pictures in the DOS font. `blaze-ansi` reads the file into a grid of cells and draws
//! the grid, and this module makes Blaze's picture of it.
//!
//! Like an SVG, it's drawn at the size that's asked for, larger or smaller than its own, and a
//! [`ScenePicture`] draws any part again when the view is zoomed. So a piece of 20,000 by 4,848
//! pixels never exists in full. Routed by **name**: an ANSI file is text with codes and a
//! BinaryText has no header, so nothing here can be told by its first bytes but an XBIN.
//!
//! How it looks (cells 8 or 9 pixels wide, square pixels or a DOS screen's, iCE colours or
//! blinking) is what the file asks for, unless the viewer chose otherwise with
//! [`set_scene_look`].

use std::sync::atomic::{AtomicU8, Ordering};

use blaze_ansi::{Art, Format, Kind, Limits, Look};

use crate::{common, DecodeError, DecodeRequest, DecodedImage, FitBox};

/// The most pixels of one picture, as for a part of a vector picture.
const MAX_PIXELS: u64 = crate::vector::MAX_REGION_PIXELS;

/// Whether `ext` (no dot, any case) is one of scene art's endings. Most of them need a look at
/// the file too: ask [`is_scene_file`].
pub fn is_scene_extension(ext: &str) -> bool {
    Format::from_extension(ext).is_some()
}

/// The largest file that's read as scene art: 16 MB. Two million cells of a screen's memory
/// are four, and the largest piece in the test corpus is 145 KB. Whoever reads a file for
/// this asks its size first where that's known, and otherwise reads this much and one byte
/// more: a film that's called `large.ans` is never read whole.
pub const MAX_SCENE_BYTES: usize = 16 << 20;

/// What's said of a file over [`MAX_SCENE_BYTES`].
pub const SCENE_TOO_LARGE: &str = "This file is too large to be ANSI art.";

/// Whether a file named `name` with these bytes is a picture of scene art.
///
/// - `.ans`, `.ice`, `.xb`, `.idf` and `.tnd` always are.
/// - An `.adf` must begin as an Artworx file does: the ending is an Amiga disk as well.
/// - A `.bin` must say so in its record, begin as an XBIN, or look like a screen's memory: the
///   ending alone is a disc image as often.
/// - `.nfo`, `.diz` and `.asc` are text, and belong to the text view. They're pictures only
///   with colour codes in them or a record that says so ([`text_is_art`]).
/// - Whatever its name, a file whose record says it's art for a text screen is one, such as a
///   piece saved as `.txt`.
pub fn is_scene_file(name: &str, bytes: &[u8]) -> bool {
    match Format::from_extension(&crate::ext_of(name)) {
        Some(Format::Bin) => {
            record_says_art(bytes)
                || blaze_ansi::is_xbin(bytes)
                || blaze_ansi::looks_like_binary_text(bytes)
        }
        Some(Format::Text | Format::Diz) => text_is_art(bytes, bytes),
        // An Amiga disk has this ending too. The first 193 bytes are enough to say.
        Some(Format::Adf) => blaze_ansi::is_adf(bytes),
        Some(_) => true,
        None => record_says_art(bytes),
    }
}

/// Whether a text file is a picture after all: it has codes for colours or the cursor in the
/// part given, or its record says it's art. `head` may be only the file's beginning and `tail`
/// only its last 128 bytes, so a text reader can ask without reading the file.
pub fn text_is_art(head: &[u8], tail: &[u8]) -> bool {
    head.windows(2).any(|pair| pair == b"\x1b[") || record_says_art(tail)
}

/// Whether the record at the end of a file says it's art for a text screen. It's in the last
/// 128 bytes, so `tail` may be only those: a text reader can ask without reading the file.
pub fn record_says_art(tail: &[u8]) -> bool {
    use blaze_ansi::sauce;
    let (record, _) = sauce::find(tail);
    record.is_some_and(|record| match record.data_type {
        // 0 is plain ASCII, 1 ANSI and 2 an ANSI animation.
        sauce::CHARACTER => record.file_type <= 2,
        sauce::BINARY_TEXT | sauce::XBIN => true,
        _ => false,
    })
}

/// The viewer's choice of how scene art looks. "As the file asks" follows its flags and year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SceneLook {
    #[default]
    AsFile,
    /// The DOS screen: cells 9 pixels wide and pixels taller than wide.
    Dos,
    /// Cells 8 pixels wide and square pixels.
    Square,
}

/// The viewer's choice for the blink bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SceneIce {
    #[default]
    AsFile,
    /// Bright backgrounds (iCE colours).
    Bright,
    /// Blinking text, which a still picture shows as it is.
    Blink,
}

static LOOK: AtomicU8 = AtomicU8::new(0);
static ICE: AtomicU8 = AtomicU8::new(0);

thread_local! {
    /// A test's own choice (see [`force_scene_look`]).
    static FORCED: std::cell::Cell<Option<(SceneLook, SceneIce)>> =
        const { std::cell::Cell::new(None) };
}

/// A choice that holds for one thread until this is dropped (see [`force_scene_look`]).
pub struct ForcedSceneLook(Option<(SceneLook, SceneIce)>);

impl Drop for ForcedSceneLook {
    fn drop(&mut self) {
        FORCED.with(|forced| forced.set(self.0));
    }
}

/// For tests: the choice for what **this thread** draws and asks, until the guard is dropped.
/// The process-wide choice is every test's that runs beside this one, and one that changed it
/// would change their pictures' sizes. While a guard holds, [`set_scene_look`] on this thread
/// changes the thread's choice and leaves the process-wide one alone. Other threads, a decode
/// worker's among them, don't see it.
pub fn force_scene_look(look: SceneLook, ice: SceneIce) -> ForcedSceneLook {
    ForcedSceneLook(FORCED.with(|forced| forced.replace(Some((look, ice)))))
}

/// Sets how scene art is drawn from now on. Process-wide like the model colour, and a change
/// moves the [look generation](crate::look_generation), so what was drawn before is drawn again.
pub fn set_scene_look(look: SceneLook, ice: SceneIce) {
    let changed = match FORCED.with(std::cell::Cell::get) {
        Some(before) => {
            FORCED.with(|forced| forced.set(Some((look, ice))));
            before != (look, ice)
        }
        None => {
            let changed = LOOK.swap(look as u8, Ordering::AcqRel) != look as u8;
            (ICE.swap(ice as u8, Ordering::AcqRel) != ice as u8) || changed
        }
    };
    if changed {
        crate::model::look_changed();
    }
}

/// The current choice (see [`set_scene_look`]).
pub fn scene_look() -> (SceneLook, SceneIce) {
    if let Some(forced) = FORCED.with(std::cell::Cell::get) {
        return forced;
    }
    let look = match LOOK.load(Ordering::Acquire) {
        1 => SceneLook::Dos,
        2 => SceneLook::Square,
        _ => SceneLook::AsFile,
    };
    let ice = match ICE.load(Ordering::Acquire) {
        1 => SceneIce::Bright,
        2 => SceneIce::Blink,
        _ => SceneIce::AsFile,
    };
    (look, ice)
}

/// The file's look with the viewer's choice laid over it.
fn chosen(file: Look, (look, ice): (SceneLook, SceneIce)) -> Look {
    let (nine, dos_aspect) = match look {
        SceneLook::AsFile => (file.nine, file.dos_aspect),
        SceneLook::Dos => (true, true),
        SceneLook::Square => (false, false),
    };
    Look {
        nine,
        dos_aspect,
        ice: match ice {
            SceneIce::AsFile => file.ice,
            SceneIce::Bright => true,
            SceneIce::Blink => false,
        },
        blink_off: false,
    }
}

/// What a file is read as: what its ending says. A piece saved under another ending is known
/// by its record, which also says whether it's plain text (lines, as wide as its longest) or
/// codes to play.
fn format_of(name: &str, bytes: &[u8]) -> Format {
    Format::from_extension(&crate::ext_of(name)).unwrap_or_else(|| {
        let plain = |record: blaze_ansi::Sauce| {
            record.data_type == blaze_ansi::sauce::CHARACTER && record.file_type == 0
        };
        match blaze_ansi::sauce::find(bytes).0.is_some_and(plain) {
            true => Format::Text,
            false => Format::Ansi,
        }
    })
}

/// A piece to play a few bytes at a time, as a modem delivered it, and the look to draw it in
/// (the file's, with the viewer's choice over it). `None` for a piece with no order in time:
/// a screen's memory (BinaryText, XBIN) and the drawing programs' files. Also for one that
/// can't be opened or is over [`MAX_SCENE_BYTES`].
pub fn scene_playback(name: &str, bytes: &[u8]) -> Option<(blaze_ansi::Playback, Look)> {
    if bytes.len() > MAX_SCENE_BYTES {
        return None;
    }
    let playback = blaze_ansi::Playback::new(format_of(name, bytes), bytes, &Limits::default())?;
    let look = chosen(playback.whole().look(), scene_look());
    Some((playback, look))
}

/// What Details shows for a scene file. Bounded: a record's fields and a few numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneInfo {
    /// `ANSI`, `BinaryText`, `XBIN` or `DOS Text`.
    pub kind: &'static str,
    pub columns: u32,
    pub rows: u32,
    /// The size it's meant to be seen at, in pixels: taller than its own on a DOS screen.
    pub size: (u32, u32),
    /// From the record at the file's end. Empty where it has none or says nothing.
    pub title: String,
    pub artist: String,
    pub group: String,
    /// Year, month and day as the record has them. Month and day are 0 when left out.
    pub date: Option<(u16, u8, u8)>,
    pub comments: Vec<String>,
    /// The font the file names, such as `IBM VGA` or `Amiga Topaz 2+`. Empty when it names none.
    pub font: String,
    /// The named font isn't one Blaze has, and the picture is in VGA's instead.
    pub font_missing: bool,
    /// The file brings its own font (an XBIN).
    pub own_font: bool,
    /// A cell's size in pixels, before a DOS screen's stretch.
    pub cell: (u32, u32),
    /// Drawn for a DOS screen, whose pixels are taller than wide.
    pub dos_aspect: bool,
    /// Bright backgrounds in place of blinking.
    pub ice: bool,
    /// Some of its text blinks.
    pub blinks: bool,
    /// It's made of codes in the order they were sent, so it can be played at a modem's speed.
    /// A screen's memory and a drawing program's file can't.
    pub plays: bool,
    /// Not all of it is shown: it asks for more than Blaze allows, or the file ends early.
    pub cut_short: bool,
}

/// A scene file, read: ready to draw whole or by the part at any size. Keeping it between
/// redraws saves playing the file again.
pub struct ScenePicture {
    art: Art,
    /// How long the file is.
    source_bytes: u64,
}

impl ScenePicture {
    /// Reads `bytes`, as what `name`'s ending says they are.
    pub fn open(name: &str, bytes: &[u8]) -> Result<ScenePicture, DecodeError> {
        // Whoever reads for this stops at the limit. Should more arrive all the same, it isn't
        // played.
        if bytes.len() > MAX_SCENE_BYTES {
            return Err(DecodeError::NothingToShow(SCENE_TOO_LARGE.into()));
        }
        match blaze_ansi::open(format_of(name, bytes), bytes, &Limits::default()) {
            Ok(art) => Ok(ScenePicture {
                art,
                source_bytes: bytes.len() as u64,
            }),
            Err(blaze_ansi::Error::Empty) => Err(DecodeError::NothingToShow(
                "Nothing is drawn in this file".into(),
            )),
            Err(why) => Err(DecodeError::Corrupt(why.to_string())),
        }
    }

    /// The look it's drawn in: the file's, with the viewer's choice over it.
    pub fn look(&self) -> Look {
        chosen(self.art.look(), scene_look())
    }

    /// The size it's meant to be seen at, in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.art.size(self.look())
    }

    fn codec(&self) -> &'static str {
        match (self.art.kind, self.art.format) {
            (Kind::Xbin, _) => "XBIN",
            (Kind::BinaryText, _) => "BinaryText",
            (Kind::Artworx, _) => "Artworx",
            (Kind::IceDraw, _) => "iCE Draw",
            (Kind::Tundra, _) => "TundraDraw",
            (Kind::Ansi, Format::Text | Format::Diz) => "DOS Text",
            (Kind::Ansi, _) => "ANSI",
        }
    }

    pub fn info(&self) -> SceneInfo {
        let look = self.look();
        let art = &self.art;
        let record = art.sauce.clone().unwrap_or_default();
        SceneInfo {
            kind: self.codec(),
            columns: art.grid.width(),
            rows: art.grid.height(),
            size: art.size(look),
            title: record.title,
            artist: record.author,
            group: record.group,
            date: record.date.map(|d| (d.year, d.month, d.day)),
            comments: record.comments,
            font: record.font,
            font_missing: art.missing_font.is_some(),
            own_font: art.own_font,
            cell: (if look.nine { 9 } else { 8 }, art.font.height()),
            dos_aspect: look.dos_aspect,
            ice: look.ice,
            blinks: self.blinks(),
            plays: art.kind == Kind::Ansi,
            cut_short: art.cut_short,
        }
    }

    /// The characters as text, a line for each row: what selecting and copying from an NFO get.
    pub fn text(&self) -> String {
        self.art.grid.text()
    }

    /// What the piece says, without what it's drawn with (`blaze_ansi::Grid::words`). Empty for one without words.
    pub fn words(&self) -> String {
        self.art.grid.words()
    }

    /// The whole picture: within `fit`, larger or smaller than its own size, or at its own size
    /// without one. Never more than [`crate::MAX_REGION_PIXELS`]: a larger piece comes out
    /// smaller, and its detail comes from [`ScenePicture::render_region`].
    pub fn draw_whole(&self, fit: Option<FitBox>) -> Result<DecodedImage, DecodeError> {
        self.draw_phase(fit, false)
    }

    /// Whether some of its text blinks in the look it's drawn in. With iCE colours nothing does.
    pub fn blinks(&self) -> bool {
        self.art.has_blink && !self.look().ice
    }

    /// [`draw_whole`](Self::draw_whole) in one of blinking's two halves: `dark` is the one in
    /// which blinking text isn't there. The two change over every [`blaze_ansi::BLINK_HALF`].
    pub fn draw_phase(&self, fit: Option<FitBox>, dark: bool) -> Result<DecodedImage, DecodeError> {
        let look = Look {
            blink_off: dark,
            ..self.look()
        };
        let (own_width, own_height) = self.art.size(look);
        let (mut width, mut height) = match fit {
            Some(fit) => self
                .art
                .size_within(look, (fit.max_width.max(1), fit.max_height.max(1))),
            None => (own_width, own_height),
        };
        (width, height) = as_drawn((width, height));
        let mut img = self.drawn(look, [0.0, 0.0, 1.0, 1.0], (width, height))?;
        // What Details shows comes along with the picture, as a label's does, so that nobody
        // reads the file a second time for it.
        img.model = Some(std::sync::Arc::new(crate::ModelInfo {
            source_bytes: self.source_bytes,
            geometry: None,
            metadata: Vec::new(),
            label: None,
            scene: Some(self.info()),
            pict: None,
        }));
        Ok(img)
    }

    /// The part `uv` (`[u0, v0, u1, v1]`, 0 to 1) of the picture, drawn at `out` pixels.
    pub fn render_region(
        &self,
        uv: [f32; 4],
        out: (u32, u32),
    ) -> Result<DecodedImage, DecodeError> {
        if out.0 as u64 * out.1 as u64 > MAX_PIXELS {
            return Err(DecodeError::Corrupt("not a drawable region".into()));
        }
        self.drawn(self.look(), uv.map(f64::from), out)
    }

    fn drawn(
        &self,
        look: Look,
        part: [f64; 4],
        out: (u32, u32),
    ) -> Result<DecodedImage, DecodeError> {
        let rgba = self
            .art
            .draw(look, part, out)
            .map_err(|why| DecodeError::Corrupt(why.to_string()))?;
        common::finalize(rgba, out.0, out.1, None, self.codec(), None, false)
    }
}

/// What Details shows for a scene file, without drawing it.
pub fn scene_info(name: &str, bytes: &[u8]) -> Result<SceneInfo, DecodeError> {
    Ok(ScenePicture::open(name, bytes)?.info())
}

/// A scene file's characters as text, a line for each row.
pub fn scene_text(name: &str, bytes: &[u8]) -> Result<String, DecodeError> {
    Ok(ScenePicture::open(name, bytes)?.text())
}

/// A scene file's characters, and the words among them: all of it for whoever copies the piece as text, and what it says for whoever
/// reads it. The second is empty for a piece that's only drawn.
pub fn scene_text_and_words(name: &str, bytes: &[u8]) -> Result<(String, String), DecodeError> {
    let piece = ScenePicture::open(name, bytes)?;
    Ok((piece.text(), piece.words()))
}

/// The size a piece that should be this large is drawn at: within the most pixels of one picture, and no side longer than can be drawn. A piece
/// of 20,000 rows is 400,000 pixels tall.
fn as_drawn((width, height): (u32, u32)) -> (u32, u32) {
    let pixels = width.max(1) as u64 * height.max(1) as u64;
    let longest = width.max(height).max(1) as f64;
    let smaller = (MAX_PIXELS as f64 / pixels as f64)
        .sqrt()
        .min(blaze_ansi::MAX_SIDE as f64 / longest);
    if smaller >= 1.0 {
        return (width, height);
    }
    let side = |side: u32| ((side as f64 * smaller).floor() as u32).max(1);
    (side(width), side(height))
}

/// The size to export a piece at whose own size is `own` and that's `shown` so large: as many times its own as makes it at least as large as on
/// the screen. At a whole multiple each of its dots is a block of the same size, and the patterns of its half tones stay even.
pub fn scene_export_size(own: (u32, u32), shown: (u32, u32)) -> (u32, u32) {
    let times = shown.0.div_ceil(own.0.max(1)).clamp(1, 8);
    let size = |n: u32| (own.0.saturating_mul(n), own.1.saturating_mul(n));
    let whole = (1..=times).rev().map(size).find(|s| as_drawn(*s) == *s);
    whole.unwrap_or_else(|| as_drawn(own))
}

pub(crate) fn decode(name: &str, req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    ScenePicture::open(name, req.bytes)?.draw_whole(req.fit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{decode_named_bytes, VectorPicture};
    use blaze_ansi::sauce;

    #[test]
    fn a_piece_is_exported_at_a_whole_multiple() {
        let own = (640, 992);
        for (shown, size) in [
            ((1779, 2758), (1920, 2976)),
            ((640, 992), (640, 992)),
            ((641, 994), (1280, 1984)),
            ((200, 310), (640, 992)),
            ((0, 0), (640, 992)),
        ] {
            assert_eq!(scene_export_size(own, shown), size, "{shown:?}");
        }
        // A very long one stays within what can be drawn, and is as large as its decode makes it.
        let long = (640, 400_000);
        let size = scene_export_size(long, (1600, 1_000_000));
        assert_eq!(size, as_drawn(long));
        assert!(size.0 as u64 * size.1 as u64 <= MAX_PIXELS);
    }

    /// Two rows: a white block and a blue one, then a red one under the first.
    const ANSI: &[u8] = b"\x1b[1;37m\xdb\x1b[0;34m\xdb\r\n\x1b[31m\xdb";

    fn fit(max_width: u32, max_height: u32) -> Option<FitBox> {
        Some(FitBox {
            max_width,
            max_height,
        })
    }

    fn at(img: &DecodedImage, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * img.width + x) * 4) as usize;
        [img.pixels[i], img.pixels[i + 1], img.pixels[i + 2]]
    }

    /// The look for one test: it holds for the test's own thread, so the tests that run beside
    /// it keep theirs.
    fn with_look<T>(look: SceneLook, ice: SceneIce, test: impl FnOnce() -> T) -> T {
        let _look = force_scene_look(look, ice);
        test()
    }

    fn as_file<T>(test: impl FnOnce() -> T) -> T {
        with_look(SceneLook::AsFile, SceneIce::AsFile, test)
    }

    fn modern(body: &[u8]) -> Vec<u8> {
        let mut file = body.to_vec();
        file.push(0x1A);
        // 8 pixels, square.
        file.extend(sauce::record(
            sauce::CHARACTER,
            1,
            [80, 2],
            0b10010,
            "IBM VGA",
        ));
        file
    }

    /// More than a piece ever has isn't played, whoever read it.
    #[test]
    fn a_file_over_the_limit_isnt_played() {
        let mut large = vec![b' '; MAX_SCENE_BYTES + 1];
        let got = decode_named_bytes("large.ans", &large, fit(64, 64), false);
        match got {
            Err(DecodeError::NothingToShow(why)) => assert_eq!(why, SCENE_TOO_LARGE),
            other => panic!("{:?}", other.map(|img| img.width)),
        }
        assert!(scene_text("large.ans", &large).is_err());
        assert!(VectorPicture::open("large.xb", &large).is_err());
        // At the limit it's a piece: blanks, cut short at the most rows there may be.
        large.pop();
        let img = decode_named_bytes("large.ans", &large, fit(64, 64), false).unwrap();
        let facts = img.model.as_ref().unwrap().scene.as_ref().unwrap();
        assert!(facts.cut_short);
    }

    #[test]
    fn an_ansi_file_decodes_by_its_name_at_its_own_size() {
        as_file(|| {
            let img = decode_named_bytes("two.ans", &modern(ANSI), None, false).unwrap();
            assert_eq!((img.width, img.height, img.codec), (640, 32, "ANSI"));
            assert!(img.is_well_formed());
            assert_eq!(at(&img, 0, 0), [255, 255, 255]);
            assert_eq!(at(&img, 8, 0), [0, 0, 0xAA]);
            assert_eq!(at(&img, 0, 16), [0xAA, 0, 0]);
            assert_eq!(at(&img, 639, 31), [0, 0, 0]);
        });
    }

    /// Like an SVG, it's drawn at the size of the box, larger or smaller than its own, and a
    /// whole multiple of its pixels stays sharp.
    #[test]
    fn it_is_drawn_to_the_box_larger_or_smaller() {
        as_file(|| {
            let file = modern(ANSI);
            let big = decode_named_bytes("two.ans", &file, fit(1920, 1080), false).unwrap();
            assert_eq!((big.width, big.height), (1920, 96));
            // Three times: the white block's edge is between two pixels, nothing in between.
            assert_eq!(at(&big, 23, 47), [255, 255, 255]);
            assert_eq!(at(&big, 24, 47), [0, 0, 0xAA]);
            assert_eq!(at(&big, 23, 48), [0xAA, 0, 0]);
            let small = decode_named_bytes("two.ans", &file, fit(320, 320), false).unwrap();
            assert_eq!((small.width, small.height), (320, 16));
        });
    }

    #[test]
    fn every_ending_is_routed_and_bin_only_when_it_looks_like_one() {
        as_file(|| {
            for name in ["a.ans", "a.ICE"] {
                let img = decode_named_bytes(name, b"text", fit(100, 100), false);
                assert!(img.is_ok(), "{name}");
            }
            // Text is a picture only with codes in it. Plain, it's the text view's.
            for name in ["a.nfo", "a.diz", "a.asc"] {
                let art = decode_named_bytes(name, b"\x1b[1;36mtext", fit(100, 100), false);
                assert!(art.is_ok(), "{name}");
                let plain = decode_named_bytes(name, b"text", fit(100, 100), false);
                assert!(plain.is_err(), "{name}");
            }
            let mut xb = blaze_ansi::xbin_header(2, 1, 16, 0);
            xb.extend(b"a\x07b\x07");
            let img = decode_named_bytes("a.xb", &xb, None, false).unwrap();
            assert_eq!((img.width, img.height, img.codec), (16, 16, "XBIN"));
            // A screen's memory: 160 columns of blanks and blocks.
            let screen = [0xDB, 0x1F, b' ', 0x07].repeat(160);
            let img = decode_named_bytes("a.bin", &screen, None, false).unwrap();
            assert_eq!(img.codec, "BinaryText");
            assert_eq!(img.width, 160 * 9);
            // Something else called .bin isn't taken for one.
            let other: Vec<u8> = (0..640u32).map(|i| (i * 7 % 251) as u8 | 1).collect();
            assert!(!is_scene_file("disc.bin", &other));
            assert!(decode_named_bytes("disc.bin", &other, None, false).is_err());
        });
    }

    #[test]
    fn what_is_scene_art_by_name_and_by_record() {
        assert!(is_scene_extension("ANS") && is_scene_extension("bin"));
        assert!(!is_scene_extension("txt") && !is_scene_extension(""));
        assert!(is_scene_file("a.ans", b"") && is_scene_file("a.xb", b""));
        assert!(is_scene_file("a.idf", b"") && is_scene_file("a.TND", b""));
        // An .adf is an Amiga disk as often: only one that begins as Artworx does.
        let mut artworx = vec![1u8];
        artworx.extend([63u8; 192]);
        assert!(is_scene_file("a.adf", &artworx));
        assert!(!is_scene_file("disk.adf", b"DOS\0"));
        assert!(!is_scene_file(
            "disk.adf",
            &[b"DOS\0".as_slice(), &[0u8; 300]].concat()
        ));
        assert!(!is_scene_file("a.txt", b"plain"));
        // Text with one of scene art's endings: only with codes or a record. A PGP signature
        // is called .asc too, and stays text.
        assert!(!is_scene_file("a.nfo", b"plain"));
        assert!(!is_scene_file("key.asc", b"-----BEGIN PGP SIGNATURE-----"));
        assert!(is_scene_file("a.nfo", b"\x1b[0;1mbold"));
        assert!(is_scene_file("a.diz", &modern(b"art")));
        // Asked with the file's beginning and end only.
        assert!(text_is_art(b"so \x1b[31m red", b""));
        assert!(!text_is_art(b"an escape \x1b alone", b"short"));
        // A piece saved as .txt says what it is in its record, which is its last 128 bytes.
        let art = modern(b"art");
        assert!(is_scene_file("a.txt", &art));
        assert!(record_says_art(&art[art.len() - 128..]));
        // A record for something else, such as a picture or a song, doesn't count.
        let mut song = b"x".to_vec();
        song.extend(sauce::record(4, 0, [0, 0], 0, ""));
        assert!(!record_says_art(&song));
        assert!(!record_says_art(b"short"));
    }

    /// Art saved as `.txt` says what it is in its record, and is then a picture. Without the
    /// record the same bytes are nobody's, and a photo with such a record stays a photo.
    #[test]
    fn art_under_another_ending_is_known_by_its_record() {
        as_file(|| {
            let mut art = b"  /\\_/\\\r\n ( o.o )".to_vec();
            art.push(0x1A);
            // Text art (kind 0), 8 pixels, square.
            art.extend(sauce::record(sauce::CHARACTER, 0, [80, 2], 0b10010, ""));
            let img = decode_named_bytes("cat.txt", &art, None, false).unwrap();
            assert_eq!((img.width, img.height, img.codec), (640, 32, "DOS Text"));
            assert!(decode_named_bytes("cat.txt", b"  /\\_/\\", None, false).is_err());
            // A real picture with a record glued on is still decoded as what it is.
            let mut png = Vec::new();
            let one = image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
            image::DynamicImage::ImageRgba8(one)
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
            png.extend(sauce::record(sauce::CHARACTER, 1, [80, 25], 0, ""));
            let img = decode_named_bytes("photo.png", &png, None, false).unwrap();
            assert_eq!((img.width, img.height, img.codec), (3, 2, "PNG"));
        });
    }

    #[test]
    fn an_empty_file_has_nothing_to_show_and_a_broken_one_is_an_error() {
        as_file(|| {
            let empty = decode_named_bytes("a.ans", b"\r\n", None, false);
            assert!(matches!(empty, Err(DecodeError::NothingToShow(_))));
            let cut = decode_named_bytes("a.xb", b"XBIN\x1a\x01\x00\x01\x00\x10\x01", None, false);
            assert!(matches!(cut, Err(DecodeError::Corrupt(_))));
        });
    }

    #[test]
    fn details_come_from_the_record_and_the_grid() {
        as_file(|| {
            let mut file = b"\x1b[5mHi\x1a".to_vec();
            let mut record = sauce::record(sauce::CHARACTER, 1, [44, 1], 0b01100, "Amiga Topaz 2+");
            record[7..12].copy_from_slice(b"Title");
            record[42..48].copy_from_slice(b"Artist");
            record[62..67].copy_from_slice(b"Group");
            record[82..90].copy_from_slice(b"19960901");
            file.extend(record);
            let info = scene_info("a.ans", &file).unwrap();
            assert_eq!((info.kind, info.columns, info.rows), ("ANSI", 44, 1));
            // 44 cells of 9 pixels, and one row of 16 made 35% taller.
            assert_eq!(info.size, (396, 22));
            // The same comes along with the picture.
            let img = decode_named_bytes("a.ans", &file, fit(200, 200), false).unwrap();
            let facts = img.model.unwrap();
            assert_eq!(facts.scene.as_ref(), Some(&info));
            assert_eq!(facts.source_bytes, file.len() as u64);
            assert_eq!(
                (info.title.as_str(), info.artist.as_str()),
                ("Title", "Artist")
            );
            assert_eq!(
                (info.group.as_str(), info.date),
                ("Group", Some((1996, 9, 1)))
            );
            assert_eq!(
                (info.font.as_str(), info.font_missing),
                ("Amiga Topaz 2+", true)
            );
            assert_eq!((info.cell, info.dos_aspect), ((9, 16), true));
            assert!(info.blinks && !info.ice && !info.cut_short && !info.own_font);
            assert_eq!(scene_text("a.ans", &file).unwrap(), "Hi\n");
            assert_eq!(scene_info("a.nfo", b"x").unwrap().kind, "DOS Text");
        });
    }

    /// Blinking text is there in one half and gone in the other, and only without iCE colours.
    #[test]
    fn the_two_halves_of_blinking_differ_where_text_blinks() {
        let file = modern(b"\x1b[5;37mX\x1b[0m Y");
        let pictures = |ice| {
            with_look(SceneLook::AsFile, ice, || {
                let picture = ScenePicture::open("a.ans", &file).unwrap();
                let lit = picture.draw_phase(None, false).unwrap();
                let dark = picture.draw_phase(None, true).unwrap();
                (picture.blinks(), lit.pixels, dark.pixels)
            })
        };
        let (blinks, lit, dark) = pictures(SceneIce::AsFile);
        assert!(blinks);
        // The first cell's text is gone in the dark half, and the steady Y is the same in both.
        let cell = |pixels: &[u8], column: usize| -> Vec<u8> {
            (0..16)
                .flat_map(|y| pixels[(y * 640 + column * 8) * 4..][..32].to_vec())
                .collect()
        };
        assert_ne!(cell(&lit, 0), cell(&dark, 0));
        assert!(cell(&dark, 0).chunks(4).all(|px| px[..3] == [0, 0, 0]));
        assert_eq!(cell(&lit, 2), cell(&dark, 2));
        let (blinks, lit, dark) = pictures(SceneIce::Bright);
        assert!(!blinks);
        assert_eq!(lit, dark);
    }

    /// The viewer's choice goes over the file's, and changing it is a new look.
    #[test]
    fn the_viewers_choice_of_look_is_followed() {
        let file = modern(b"\x1b[5;41mx");
        let sizes = |look, ice| {
            with_look(look, ice, || {
                let picture = ScenePicture::open("a.ans", &file).unwrap();
                (picture.size(), picture.look().ice)
            })
        };
        assert_eq!(
            sizes(SceneLook::AsFile, SceneIce::AsFile),
            ((640, 16), false)
        );
        // 720 by 16, and 35% taller: 21.6 rows, rounded.
        assert_eq!(sizes(SceneLook::Dos, SceneIce::Bright), ((720, 22), true));
        assert_eq!(
            sizes(SceneLook::Square, SceneIce::Blink),
            ((640, 16), false)
        );
        // The generation is the models' too, so their lock. The choice is this thread's own.
        let _generation = crate::model::tests::LOOK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _look = force_scene_look(SceneLook::AsFile, SceneIce::AsFile);
        let before = crate::look_generation();
        set_scene_look(SceneLook::Dos, SceneIce::AsFile);
        let changed = crate::look_generation();
        set_scene_look(SceneLook::Dos, SceneIce::AsFile);
        let again = crate::look_generation();
        assert!(changed > before, "a new look is a new generation");
        assert_eq!(again, changed, "the same look again is not");
        assert_eq!(scene_look(), (SceneLook::Dos, SceneIce::AsFile));
    }

    /// A test's choice is its thread's alone: another thread has the process-wide one, which
    /// a test never changes, and when the guard goes the thread has it again too.
    #[test]
    fn a_tests_look_is_its_threads_alone() {
        let process_wide = std::thread::spawn(scene_look).join().unwrap();
        {
            let _look = force_scene_look(SceneLook::Dos, SceneIce::Bright);
            assert_eq!(scene_look(), (SceneLook::Dos, SceneIce::Bright));
            set_scene_look(SceneLook::Square, SceneIce::AsFile);
            assert_eq!(scene_look(), (SceneLook::Square, SceneIce::AsFile));
            let beside = std::thread::spawn(scene_look).join().unwrap();
            assert_eq!(beside, process_wide);
            // One inside another gives back what the outer one had.
            {
                let _inner = force_scene_look(SceneLook::Dos, SceneIce::AsFile);
                assert_eq!(scene_look().0, SceneLook::Dos);
            }
            assert_eq!(scene_look().0, SceneLook::Square);
        }
        assert_eq!(scene_look(), process_wide);
    }

    /// A part drawn again lines up with the picture it was taken from, through the same door
    /// the vector pictures use.
    #[test]
    fn a_part_lines_up_with_the_whole() {
        as_file(|| {
            let file = modern(ANSI);
            let img = decode_named_bytes("two.ans", &file, fit(1280, 1280), false).unwrap();
            let base = (img.width, img.height);
            let picture = VectorPicture::open("two.ans", &file).unwrap();
            let whole = picture
                .render_region(base, [0.0, 0.0, 1.0, 1.0], base)
                .unwrap();
            assert_eq!(whole.pixels, img.pixels);
            // The left eighth, eight times as large: the two blocks fill it edge to edge.
            let part = picture
                .render_region(base, [0.0, 0.0, 0.025, 0.5], (256, 256))
                .unwrap();
            assert_eq!(at(&part, 127, 100), [255, 255, 255]);
            assert_eq!(at(&part, 128, 100), [0, 0, 0xAA]);
            assert!(picture
                .render_region(base, [0.0, 0.0, 1.0, 1.0], (100_000, 100_000))
                .is_err());
        });
    }

    /// A piece of 20,000 rows is 432,000 pixels tall on a DOS screen. Without a box it's made
    /// as large as one picture may be, which is a narrow strip, and not refused.
    #[test]
    fn a_very_long_piece_comes_out_within_the_longest_side() {
        as_file(|| {
            let file = b"x\r\n".repeat(20_000);
            let picture = ScenePicture::open("long.ans", &file).unwrap();
            assert_eq!(picture.size(), (720, 432_000));
            let img = picture.draw_whole(None).unwrap();
            assert!(
                img.height <= blaze_ansi::MAX_SIDE && img.height > 60_000,
                "{}",
                img.height
            );
            assert!(img.width >= 100, "{}", img.width);
            let fitted = picture.draw_whole(fit(2560, 1440)).unwrap();
            assert_eq!((fitted.width, fitted.height), (2, 1440));
        });
    }

    /// The widest piece known, 20,000 by 4,848 pixels: without a box it comes out within the
    /// most pixels one picture may have, not at 370 MB.
    #[test]
    fn a_huge_piece_is_never_drawn_in_full() {
        as_file(|| {
            let mut file = blaze_ansi::xbin_header(2500, 303, 16, 4);
            for run in 0..(2500 * 303usize).div_ceil(64) {
                file.extend([0xFF, 0xB1, 0x10 + (run % 100) as u8]);
            }
            let picture = ScenePicture::open("wide.xb", &file).unwrap();
            assert_eq!(picture.size(), (20_000, 4_848));
            let img = picture.draw_whole(None).unwrap();
            assert!(img.width as u64 * img.height as u64 <= MAX_PIXELS);
            assert!(img.width > 11_000, "{}", img.width);
            let fitted = picture.draw_whole(fit(2560, 1440)).unwrap();
            assert_eq!((fitted.width, fitted.height), (2560, 621));
        });
    }
}
