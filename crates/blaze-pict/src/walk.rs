//! A picture's commands, one after the other: what each is, how long it is, and what's drawn of it.
//!
//! The lengths are the whole of it. A command that isn't drawn still has to be stepped over exactly, or everything after it is
//! read as something else. Apple's table gives a length for every number a command can have, also for those it never used.

use crate::bits::{unpack_bytes, unpack_words, Pixels};
use crate::canvas::{knows_mode, Area, At, Canvas, Ink, Lettering, Masks, Paint, Pattern, Rect};
use crate::draw::{self, Shape};
use crate::region::{self, Region};
use crate::words::{font_by_number, from_mac_roman};
use crate::{Decoded, Embedded, Error, Host, Limits, Notes, Picture, Text};

/// The most a picture is drawn larger than its frame says, for bitmaps that have more pixels than the frame has points. A scan of
/// 300 to the inch in a frame of 72 has about four.
const MOST_DETAIL: f64 = 8.0;
/// What a pixel of a run's letters costs, in pixels painted: the host draws each letter, lays it into the run's picture,
/// and that's laid on here. Measured with letters of 2,000 points, which took four times as long as painting their box.
const LETTERS_COST: u64 = 4;

/// What a span costs beside its pixels, in units of work: finding its place on the canvas. Measured, a span of one
/// pixel takes 10 ns, where the two units that its pixel is charged take 1.4 ns each. At one unit a span, a file of
/// lines or outlines took three times as long as one of rectangles.
const SPAN_COST: u64 = 10;

/// What asking one pixel of a piece of a pie for its angle costs, in units of work, for each pixel of the box around
/// the oval. Measured: 6.4 ns for each pixel that's asked, which is three in four of the box.
const ARC_COST: u64 = 4;
/// What a pixel of a picture in another format costs the host to decode, in pixels painted: measured with the kind
/// that takes longest, a progressive JPEG of noise, which took 0.3 s for 16 million pixels where painting as many
/// takes 0.026 s. So a file gets about 43 million pixels of such pictures decoded, and one more picture.
const DECODING_COST: u64 = 12;

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let got = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(got)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }
    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|v| v as i16)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn rect(&mut self) -> Option<Rect> {
        let mut side = || self.i16().map(i32::from);
        Some(Rect {
            top: side()?,
            left: side()?,
            bottom: side()?,
            right: side()?,
        })
    }
    /// A point, which is stored with its row first: across, then down.
    fn point(&mut self) -> Option<(i32, i32)> {
        let (v, h) = (self.i16()?, self.i16()?);
        Some((h.into(), v.into()))
    }
    /// A region: its size, the rectangle around it, and the rows of its shape. There are none when it's only the rectangle.
    fn region(&mut self) -> Option<(Rect, &'a [u8])> {
        let size = self.u16()? as usize;
        let around = self.rect()?;
        Some((around, self.take(size.checked_sub(10)?)?))
    }
}

/// Where a picture begins in a file.
struct Start {
    frame: Rect,
    version: u8,
    /// Its first command.
    at: usize,
    /// Its first byte. Commands of version 2 begin at even places from here.
    base: usize,
}

fn start_at(bytes: &[u8], base: usize) -> Option<Start> {
    let mut cur = Cursor {
        data: bytes,
        pos: base,
    };
    cur.skip(2)?; // the size, which has been wrong since pictures got larger than 32 KB
    let frame = cur.rect()?;
    let (version, at) = match bytes.get(cur.pos..)? {
        [0x00, 0x11, 0x02, 0xFF, ..] => (2, cur.pos + 4),
        [0x11, 0x01, ..] => (1, cur.pos + 2),
        _ => return None,
    };
    if frame.is_empty() {
        return None;
    }
    let frame = own_frame(bytes, at, &frame).unwrap_or(frame);
    Some(Start {
        frame,
        version,
        at,
        base,
    })
}

/// A picture of version 2 can say in its first command that it's finer than 72 points to the inch. Then everything in it is
/// placed in a frame of its own pixels, which that command gives, and the frame at the file's beginning is only how large it
/// is on paper. Whoever draws by the first frame gets the top left corner of a scan and nothing else.
///
/// It's taken only if it has the first frame's shape, give or take the point that the first one was rounded to. Some programs
/// wrote other things there.
fn own_frame(bytes: &[u8], at: usize, first: &Rect) -> Option<Rect> {
    let mut cur = Cursor {
        data: bytes,
        pos: at,
    };
    if cur.u16()? != 0x0C00 || cur.u16()? != 0xFFFE {
        return None;
    }
    cur.skip(2 + 4 + 4)?;
    let own = cur.rect()?;
    let (w, h, fw, fh) = (own.width(), own.height(), first.width(), first.height());
    let same_shape = w * (fh - 1) <= h * (fw + 1) && h * (fw - 1) <= w * (fh + 1);
    (!own.is_empty() && same_shape).then_some(own)
}

/// A file has 512 bytes before the picture that say nothing. A picture from elsewhere, such as a resource, has none.
fn start(bytes: &[u8]) -> Option<Start> {
    start_at(bytes, 512).or_else(|| start_at(bytes, 0))
}

/// Whether these bytes begin as a PICT does. For files without an ending, which is how the old Mac left most of them.
pub fn looks_like_pict(bytes: &[u8]) -> bool {
    start(bytes).is_some()
}

/// Whether the beginning of a file is a PICT's, for a file whose name says nothing: old Macs left most PICT files without
/// an ending. It asks for more than [`looks_like_pict`], as whoever goes by this shows the file as a picture. A picture of
/// version 2 has to go on with its header, and one of version 1 with its clip, which QuickDraw wrote first into every picture
/// it recorded. A few kilobytes of the file are enough.
pub fn begins_as_pict(sample: &[u8]) -> bool {
    let Some(start) = start(sample) else {
        return false;
    };
    let mut cur = Cursor {
        data: sample,
        pos: start.at,
    };
    // (What the header says after its own number differs from one program to the next.)
    if start.version == 2 {
        return cur.u16() == Some(0x0C00) && cur.skip(24).is_some();
    }
    // The clip, after nothing but comments and commands that do nothing.
    for _ in 0..4 {
        match cur.u8() {
            Some(0x00) => {}
            Some(0xA0) => {
                if cur.skip(2).is_none() {
                    return false;
                }
            }
            Some(0xA1) => {
                let long = |cur: &mut Cursor| {
                    cur.skip(2)?;
                    let size = cur.u16()?;
                    cur.skip(size.into())
                };
                if long(&mut cur).is_none() {
                    return false;
                }
            }
            Some(0x01) => {
                let clip = |cur: &mut Cursor| Some((cur.u16()?, cur.rect()?));
                return clip(&mut cur)
                    .is_some_and(|(size, r)| size >= 10 && r.top <= r.bottom && r.left <= r.right);
            }
            _ => return false,
        }
    }
    false
}

/// Reads a PICT and draws what can be drawn of it. `decode` is asked for each picture in another format that's in it, and may
/// say no. Text isn't drawn: for that there's [`read_with`].
pub fn read(
    bytes: &[u8],
    limits: &Limits,
    decode: &mut dyn FnMut(&Embedded) -> Option<Decoded>,
) -> Result<Picture, Error> {
    struct Pictures<'a>(&'a mut dyn FnMut(&Embedded) -> Option<Decoded>);
    impl Host for Pictures<'_> {
        fn picture(&mut self, embedded: &Embedded) -> Option<Decoded> {
            (self.0)(embedded)
        }
    }
    read_with(bytes, limits, &mut Pictures(decode))
}

/// Reads a PICT and draws what can be drawn of it. The host is asked for each picture in another format and for each run of
/// text, and may say no to any.
pub fn read_with(bytes: &[u8], limits: &Limits, host: &mut dyn Host) -> Result<Picture, Error> {
    let start = start(bytes).ok_or(Error::NotPict)?;
    let (width, height) = (start.frame.width(), start.frame.height());
    let named = |mut notes: Notes| {
        (notes.version, notes.frame) = (start.version, (width as u32, height as u32));
        notes
    };
    // Once through to see what there is to draw and how much detail it has. No picture is made for a file with nothing to draw
    // in it, whatever size its frame says.
    let mut look = Walk::new(limits, &start, 1.0, None, host);
    look.run(bytes, &start);
    let texts = look.notes.texts > 0 && look.host.draws_text();
    if look.notes.bitmaps == 0 && look.notes.drawn_shapes == 0 && !look.hopeful && !texts {
        return Err(Error::NothingDrawn(named(look.notes)));
    }
    // A picture of nothing but bitmaps is as large as they are. With lines or text in it, it's never smaller than its frame.
    let only_pictures = look.notes.drawn_shapes == 0 && look.notes.texts == 0;
    let least = if only_pictures { 0.0 } else { 1.0 };
    let mut scale = match look.detail > 0.0 {
        true => look.detail.clamp(least, MOST_DETAIL),
        false => 1.0,
    };
    let fits = |scale: f64| {
        let (w, h) = (width as f64 * scale, height as f64 * scale);
        let side = limits.max_side as f64;
        (w <= side && h <= side && w * h <= limits.max_pixels as f64) || scale < 1e-6
    };
    while !fits(scale) {
        scale *= 0.9;
    }
    let size = |side: i64| ((side as f64 * scale).round() as u32).clamp(1, limits.max_side.max(1));
    let (w, mut h) = (size(width), size(height));
    while u64::from(w) * u64::from(h) > limits.max_pixels && h > 1 {
        h -= 1;
    }
    // Then once more to draw at that size.
    let canvas = Canvas::new(w, h, limits.max_work);
    let mut draw = Walk::new(limits, &start, scale, Some(canvas), look.host);
    draw.run(bytes, &start);
    let notes = named(draw.notes);
    let canvas = draw.canvas.take().ok_or(Error::NotPict)?;
    if notes.bitmaps + notes.embedded + notes.drawn_shapes + notes.drawn_texts == 0 {
        return Err(Error::NothingDrawn(notes));
    }
    Ok(Picture {
        width: canvas.width,
        height: canvas.height,
        rgba: canvas.rgba,
        notes,
    })
}

struct Walk<'l, 'd> {
    limits: &'l Limits,
    frame: Rect,
    /// Pixels of the canvas for each point of the frame.
    scale: f64,
    /// How far the coordinates have been moved by the picture's own commands.
    origin: (i32, i32),
    /// Nothing is drawn outside of it, in the frame's coordinates.
    clip: Rect,
    notes: Notes,
    /// `None`: only looking at what there is to draw, and how much detail it has.
    canvas: Option<Canvas>,
    /// The most pixels a bitmap has for each point of where it goes. Nought if there's no bitmap.
    detail: f64,
    /// There's a picture in another format that a decoder may be able to read.
    hopeful: bool,
    /// Rows left to step over or unpack before the file has asked for too much. Rows can take no bytes at all, so the
    /// file's length doesn't count them.
    steps: u64,
    host: &'d mut dyn Host,
    /// How many runs of text the host has been asked for.
    asked: u32,
    /// An embedded picture was just drawn, and what follows is what a Mac without QuickTime drew in its place: a note that
    /// QuickTime is needed, or a coarse bitmap. It's left out until the picture sets its clip again or brings the next one.
    stand_in: bool,
    /// The pen, the patterns and the colours, as the commands so far have left them.
    port: Port,
    /// The clip, when it's another shape than its rectangle. In the frame's coordinates.
    clip_rgn: Option<Region>,
    row: Vec<u8>,
    colours: Vec<[u8; 3]>,
}

/// What QuickDraw keeps between one command and the next.
struct Port {
    /// Where the pen is: across and down.
    pen: (i32, i32),
    /// Its width and height. A pen of no size draws nothing.
    pen_size: (i32, i32),
    pen_mode: u16,
    pen_pattern: Pattern,
    fill_pattern: Pattern,
    back_pattern: Pattern,
    front: [u8; 3],
    back: [u8; 3],
    weight: [u8; 3],
    highlight: [u8; 3],
    /// The oval that rounds a rounded rectangle's corners: width and height.
    corner: (i32, i32),
    /// The last of each kind of shape, for the commands that say "the same again".
    rect: Rect,
    round: Rect,
    oval: Rect,
    arc: Rect,
    polygon: Vec<(i32, i32)>,
    region: Option<Region>,
    /// The font by its number, and by its name where one is known for the number.
    font: i16,
    font_name: String,
    /// The names the picture itself has given for numbers.
    fonts: Vec<(i16, String)>,
    /// In points. Nought is the Mac's own size, which was 12.
    text_size: u16,
    /// Bold, italic and so on, a bit for each.
    text_face: u8,
    text_mode: u16,
    /// Where the last run of text began. The next may say only how far from there it is.
    text_at: (i32, i32),
    /// How much larger text is than its size says, across and down.
    text_ratio: (f64, f64),
    /// The next command that turns things over highlights instead: it swaps the colour behind with the highlight's.
    highlights: bool,
}

impl Default for Port {
    fn default() -> Self {
        Port {
            pen: (0, 0),
            pen_size: (1, 1),
            pen_mode: 8,
            pen_pattern: Pattern::BLACK,
            fill_pattern: Pattern::BLACK,
            back_pattern: Pattern::WHITE,
            front: [0; 3],
            back: [255; 3],
            weight: [128; 3],
            highlight: [181, 213, 255],
            corner: (0, 0),
            rect: Rect::default(),
            round: Rect::default(),
            oval: Rect::default(),
            arc: Rect::default(),
            polygon: Vec::new(),
            region: None,
            font: 0,
            font_name: font_by_number(0).to_string(),
            fonts: Vec::new(),
            text_size: 0,
            text_face: 0,
            text_mode: 1,
            text_at: (0, 0),
            text_ratio: (1.0, 1.0),
            highlights: false,
        }
    }
}

impl Port {
    /// What a command paints with. Those that draw an outline or paint use the pen's pattern and its way of drawing, erasing
    /// uses the pattern behind, filling its own, and inverting turns over what's there.
    fn paint(&self, verb: u16) -> Paint<'_> {
        static ALL: Pattern = Pattern::BLACK;
        let (pattern, mode) = match verb {
            2 => (&self.back_pattern, 8),
            3 if self.highlights => (&ALL, 50),
            4 => (&self.fill_pattern, 8),
            _ => (&self.pen_pattern, self.pen_mode),
        };
        Paint {
            pattern,
            mode,
            front: self.front,
            back: self.back,
            weight: self.weight,
            highlight: self.highlight,
            invert: verb == 3 && !self.highlights,
        }
    }
}

/// The eight colours of the first QuickDraw, by their old numbers.
fn old_colour(number: u32) -> [u8; 3] {
    match number {
        30 => [255, 255, 255],
        205 => [221, 8, 6],
        341 => [0, 128, 17],
        409 => [0, 0, 212],
        273 => [2, 171, 234],
        137 => [242, 8, 132],
        69 => [252, 243, 5],
        _ => [0, 0, 0],
    }
}

/// Where spans go: the canvas, and what cuts them off.
struct Brush<'a> {
    canvas: &'a mut Canvas,
    at: At,
    origin: (i32, i32),
    /// What can show, in the frame's coordinates, and the same as the file's commands count.
    shown: Rect,
    seen: Rect,
    clip: Option<&'a Region>,
    /// Something was painted.
    painted: bool,
}

/// Pays for work: from the canvas's account when there's one, and from the steps of only looking when there isn't.
fn pay(canvas: &mut Option<Canvas>, steps: &mut u64, count: u64) -> Option<()> {
    match canvas {
        Some(canvas) => canvas.spend(count).ok(),
        None => {
            *steps = steps.checked_sub(count)?;
            Some(())
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many pieces of a clip this thread's spans have looked at.
    static PIECES_LOOKED_AT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// For the tests: how many pieces of a clip this thread's spans have looked at since this was last asked.
#[cfg(test)]
pub(crate) fn pieces_of_the_clip_looked_at() -> u64 {
    PIECES_LOOKED_AT.with(|count| count.replace(0))
}

impl Brush<'_> {
    /// A span in the coordinates the file's commands use.
    fn span(&mut self, paint: &Paint, y: i32, x0: i32, x1: i32) -> Option<()> {
        // Every span costs something, also one that turns out not to show.
        self.charge(SPAN_COST)?;
        let y = y.saturating_sub(self.origin.1);
        let x0 = x0.saturating_sub(self.origin.0).max(self.shown.left);
        let x1 = x1.saturating_sub(self.origin.0).min(self.shown.right);
        if y < self.shown.top || y >= self.shown.bottom || x1 <= x0 {
            return Some(());
        }
        match self.clip {
            None => self.canvas.paint(y, x0, x1, &self.at, paint).ok()?,
            Some(clip) => {
                // The clip's pieces in this row are in their order from the left. The first that ends after this
                // span begins is found by halving, and the first that begins after it ends is the last looked at:
                // a span of one pixel behind a comb of thousands of teeth looks at one of them, and not at all.
                let row = clip.spans(y);
                let (mut first, mut after) = (0, row.len() / 2);
                while first < after {
                    let middle = first + (after - first) / 2;
                    match row[2 * middle + 1] <= x0 {
                        true => first = middle + 1,
                        false => after = middle,
                    }
                }
                for pair in row[2 * first..].chunks_exact(2) {
                    #[cfg(test)]
                    PIECES_LOOKED_AT.with(|count| count.set(count.get() + 1));
                    if pair[0] >= x1 {
                        break;
                    }
                    let (a, b) = (pair[0].max(x0), pair[1].min(x1));
                    if b > a {
                        // Each piece that shows is a span of its own.
                        self.canvas.spend(SPAN_COST).ok()?;
                        self.canvas.paint(y, a, b, &self.at, paint).ok()?;
                    }
                }
            }
        }
        self.painted = true;
        Some(())
    }

    /// Counts work that paints nothing: rows gone through, bands looked at. `None` when the file has asked for too much.
    fn charge(&mut self, work: u64) -> Option<()> {
        self.canvas.spend(work).ok()
    }

    /// The rows of a box that can show: what going through them costs.
    fn rows_of(&self, r: &Rect) -> u64 {
        (i64::from(r.bottom.min(self.seen.bottom)) - i64::from(r.top.max(self.seen.top))).max(0)
            as u64
    }

    /// A line with the pen. It's gone through by its rows and columns that can show, also where nothing of it does.
    fn line(
        &mut self,
        paint: &Paint,
        from: (i32, i32),
        to: (i32, i32),
        pen: (i32, i32),
    ) -> Option<()> {
        let reach = Rect {
            top: from.1.min(to.1).saturating_sub(pen.1.max(0)),
            left: from.0.min(to.0).saturating_sub(pen.0.max(0)),
            bottom: from.1.max(to.1).saturating_add(1),
            right: from.0.max(to.0).saturating_add(1),
        };
        let across =
            i64::from(reach.right.min(self.seen.right)) - i64::from(reach.left.max(self.seen.left));
        self.charge(self.rows_of(&reach) + across.max(0) as u64)?;
        let seen = self.seen;
        draw::line(from, to, pen, &seen, &mut |y, a, b| {
            self.span(paint, y, a, b)
        })
    }
}

/// What a command leaves to do.
enum Next {
    Go,
    End,
}

impl<'l, 'd> Walk<'l, 'd> {
    fn new(
        limits: &'l Limits,
        start: &Start,
        scale: f64,
        canvas: Option<Canvas>,
        host: &'d mut dyn Host,
    ) -> Self {
        Walk {
            limits,
            frame: start.frame,
            scale,
            origin: (0, 0),
            clip: start.frame,
            notes: Notes::default(),
            canvas,
            detail: 0.0,
            hopeful: false,
            steps: limits.max_work,
            host,
            asked: 0,
            stand_in: false,
            port: Port::default(),
            clip_rgn: None,
            row: Vec::new(),
            colours: Vec::new(),
        }
    }

    fn run(&mut self, bytes: &[u8], start: &Start) {
        let mut cur = Cursor {
            data: bytes,
            pos: start.at,
        };
        let wide = start.version == 2;
        for _ in 0..self.limits.max_ops {
            if wide && (cur.pos - start.base) % 2 == 1 {
                cur.pos += 1;
            }
            let op = match wide {
                true => cur.u16(),
                false => cur.u8().map(u16::from),
            };
            match op.and_then(|op| self.command(&mut cur, op, wide)) {
                Some(Next::Go) => {}
                Some(Next::End) => return,
                None => break,
            }
        }
        self.notes.cut_short = true;
    }

    /// A rectangle of the picture on the canvas.
    fn area(&self, r: Rect) -> Area {
        let at = |v: i32, from: i32| ((v as f64 - from as f64) * self.scale).round() as i64;
        Area {
            x0: at(r.left, self.frame.left),
            y0: at(r.top, self.frame.top),
            x1: at(r.right, self.frame.left),
            y1: at(r.bottom, self.frame.top),
        }
    }

    fn here(&self, r: Rect) -> Rect {
        r.shifted(self.origin.0, self.origin.1)
    }

    /// Counts work that paints nothing, such as a bitmap's rows. `None` when one file has asked for too much of it.
    /// When drawing, it's paid from the account that the pixels are paid from: a file has one, and can't use up two
    /// of them one after the other. Only looking has its own, as there's no canvas then.
    fn step(&mut self, count: u64) -> Option<()> {
        pay(&mut self.canvas, &mut self.steps, count)
    }

    /// One command. `None`: the file ended in it, or it's one whose length nobody can know.
    fn command(&mut self, cur: &mut Cursor, op: u16, wide: bool) -> Option<Next> {
        // What there is, unless it's cut away anyway: a picture with a QuickTime picture in it carries a note for readers that
        // can't show that, with everything cut away for those that can. When drawing, a shape counts once it has painted.
        if !self.clip.is_empty() && !self.stand_in {
            match op {
                0x20..=0x23 | 0x30..=0x8F if self.canvas.is_none() && op & 7 <= 4 => {
                    self.notes.drawn_shapes += 1
                }
                _ => {}
            }
        }
        match op {
            0xFF => return Some(Next::End),
            0x01 => {
                let (around, rows) = cur.region()?;
                self.clip = self.here(around);
                self.stand_in = false;
                self.clip_rgn = None;
                if !rows.is_empty() && !around.is_empty() && self.canvas.is_some() {
                    self.step(rows.len() as u64)?;
                    match Region::read(around, rows) {
                        Some(shape) if shape.is_rect() => {}
                        Some(shape) => {
                            self.clip_rgn = Some(shape.moved(self.origin.0, self.origin.1))
                        }
                        // Too much of a shape to keep: its rectangle has to do.
                        None => self.notes.simplified = true,
                    }
                }
            }
            0x02 | 0x09 | 0x0A => {
                let pattern = Pattern::Bits(cur.take(8)?.try_into().ok()?);
                match op {
                    0x02 => self.port.back_pattern = pattern,
                    0x09 => self.port.pen_pattern = pattern,
                    _ => self.port.fill_pattern = pattern,
                }
            }
            0x07 => {
                let (across, down) = cur.point()?;
                self.port.pen_size = (across, down);
            }
            0x08 => {
                self.port.pen_mode = cur.u16()?;
                self.notes.simplified |= !knows_mode(self.port.pen_mode);
            }
            0x0B => self.port.corner = cur.point()?,
            0x0E | 0x0F => {
                let colour = old_colour(cur.u32()?);
                match op {
                    0x0E => self.port.front = colour,
                    _ => self.port.back = colour,
                }
            }
            0x1A | 0x1B | 0x1D | 0x1F => {
                let colour = [cur.u16()?, cur.u16()?, cur.u16()?].map(|v| (v >> 8) as u8);
                match op {
                    0x1A => self.port.front = colour,
                    0x1B => self.port.back = colour,
                    0x1D => self.port.highlight = colour,
                    _ => self.port.weight = colour,
                }
            }
            0x1C => self.port.highlights = true,
            0x20..=0x23 | 0x30..=0x8F => {
                let done = self.shape(cur, op);
                // Highlighting holds for one command.
                self.port.highlights = false;
                done?
            }
            0x0C => {
                let (dh, dv) = (cur.i16()?, cur.i16()?);
                self.origin = (
                    self.origin.0.saturating_add(dh.into()),
                    self.origin.1.saturating_add(dv.into()),
                );
            }
            0x11 => cur.skip(if wide { 2 } else { 1 })?,
            0x12..=0x14 => {
                let pattern = self.pattern(cur)?;
                match op {
                    0x12 => self.port.back_pattern = pattern,
                    0x13 => self.port.pen_pattern = pattern,
                    _ => self.port.fill_pattern = pattern,
                }
            }
            0x03 => {
                self.port.font = cur.i16()?;
                let named = self
                    .port
                    .fonts
                    .iter()
                    .find(|(number, _)| *number == self.port.font);
                self.port.font_name = match named {
                    Some((_, name)) => name.clone(),
                    None => font_by_number(self.port.font).to_string(),
                };
            }
            0x04 => self.port.text_face = cur.u8()?,
            0x05 => self.port.text_mode = cur.u16()?,
            0x0D => self.port.text_size = cur.u16()?,
            0x10 => {
                let ((above_h, above_v), (below_h, below_v)) = (cur.point()?, cur.point()?);
                let ratio = |above: i32, below: i32| match above > 0 && below > 0 {
                    true => (f64::from(above) / f64::from(below)).clamp(0.01, 100.0),
                    false => 1.0,
                };
                self.port.text_ratio = (ratio(above_h, below_h), ratio(above_v, below_v));
            }
            // A font's name for a number, which the picture says before it uses the number.
            0x2C => {
                let size = cur.u16()? as usize;
                let mut inside = Cursor {
                    data: cur.take(size)?,
                    pos: 0,
                };
                let named = |inside: &mut Cursor| {
                    let number = inside.i16()?;
                    let length = inside.u8()?;
                    Some((number, from_mac_roman(inside.take(length.into())?)))
                };
                if let Some((number, name)) = named(&mut inside) {
                    self.port.fonts.retain(|(known, _)| *known != number);
                    if self.port.fonts.len() < 256 {
                        self.port.fonts.push((number, name));
                    }
                }
            }
            0x28..=0x2B => {
                // Where it begins: a place of its own, or so far right of or below where the last one began.
                let mut at = self.port.text_at;
                match op {
                    0x28 => at = cur.point()?,
                    0x29 => at.0 += i32::from(cur.u8()?),
                    0x2A => at.1 += i32::from(cur.u8()?),
                    _ => at = (at.0 + i32::from(cur.u8()?), at.1 + i32::from(cur.u8()?)),
                }
                self.port.text_at = at;
                let count = cur.u8()?;
                self.text(at, cur.take(count.into())?)?;
            }
            0x90 | 0x91 | 0x98 | 0x99 | 0x9A | 0x9B => self.bitmap(cur, op)?,
            0xA1 => {
                cur.skip(2)?;
                let size = cur.u16()?;
                cur.skip(size.into())?;
            }
            0x24..=0x27 | 0x2D..=0x2F | 0x92..=0x97 | 0x9C..=0x9F | 0xA2..=0xAF => {
                let size = cur.u16()?;
                cur.skip(size.into())?;
            }
            0x8200 => self.embedded(cur)?,
            0x8201 => self.uncompressed(cur)?,
            0xD0..=0xFE | 0x8100..=0xFFFF => {
                let size = cur.u32()?;
                cur.skip(size as usize)?;
            }
            _ => cur.skip(plain(op)?)?,
        }
        Some(Next::Go)
    }

    fn unread(&mut self, codec: [u8; 4]) {
        if !self.notes.unread.contains(&codec) && self.notes.unread.len() < 16 {
            self.notes.unread.push(codec);
        }
    }

    /// A colour table: for each number a pixel can have, its colour.
    fn colour_table(cur: &mut Cursor) -> Option<Vec<[u8; 3]>> {
        cur.skip(4)?;
        let by_place = cur.u16()? & 0x8000 != 0;
        let count = cur.u16()? as usize + 1;
        let mut colours = vec![[0u8; 3]; count.min(256)];
        for place in 0..count {
            let value = cur.u16()? as usize;
            let rgb = [cur.u16()?, cur.u16()?, cur.u16()?].map(|v| (v >> 8) as u8);
            let index = if by_place { place } else { value };
            if let Some(slot) = colours.get_mut(index) {
                *slot = rgb;
            }
        }
        Some(colours)
    }

    /// What comes after a pixel map's row bytes and bounds: how it's packed, how many bits a pixel has, and how many parts.
    fn pixel_map(cur: &mut Cursor) -> Option<(u16, u16, u16)> {
        cur.skip(2)?;
        let pack_type = cur.u16()?;
        cur.skip(14)?;
        let pixel_size = cur.u16()?;
        let parts = cur.u16()?;
        cur.skip(14)?;
        Some((pack_type, pixel_size, parts))
    }

    /// A pattern made of pixels, which fills shapes: one colour, or a small picture of up to 64 pixels a side. A larger one,
    /// or one of more than 8 bits a pixel, falls back on the eight rows of bits that every pattern carries for old Macs.
    fn pattern(&mut self, cur: &mut Cursor) -> Option<Pattern> {
        let kind = cur.u16()?;
        let bits: [u8; 8] = cur.take(8)?.try_into().ok()?;
        match kind {
            2 => Some(Pattern::Colour(
                [cur.u16()?, cur.u16()?, cur.u16()?].map(|v| (v >> 8) as u8),
            )),
            1 => {
                let row_bytes = (cur.u16()? & 0x7FFF) as usize;
                let bounds = cur.rect()?;
                let (_, pixel_size, _) = Self::pixel_map(cur)?;
                let colours = Self::colour_table(cur)?;
                let (width, height) = (bounds.width(), bounds.height());
                let small = (1..=64).contains(&width) && (1..=64).contains(&height);
                let keep = self.canvas.is_some() && small && matches!(pixel_size, 1 | 2 | 4 | 8);
                let pixels = Pixels::Indexed {
                    bits: pixel_size.into(),
                    colours,
                };
                let mut tile = Vec::new();
                for _ in 0..height.max(0) {
                    self.step(1)?;
                    let bytes = stored_row(cur, row_bytes, row_bytes, row_bytes >= 8)?;
                    if !keep {
                        continue;
                    }
                    match row_bytes >= 8 {
                        true => unpack_bytes(bytes, &mut self.row, row_bytes),
                        false => {
                            self.row.clear();
                            self.row.extend_from_slice(bytes);
                        }
                    }
                    pixels.colours(&self.row, width as usize, &mut self.colours);
                    tile.extend_from_slice(&self.colours);
                }
                Some(match keep {
                    true => Pattern::Tile {
                        width: width as usize,
                        height: height as usize,
                        pixels: tile,
                    },
                    false => Pattern::Bits(bits),
                })
            }
            _ => None,
        }
    }

    /// A run of text: the host draws its letters, and they're laid on the canvas in the colour in front.
    fn text(&mut self, at: (i32, i32), bytes: &[u8]) -> Option<()> {
        // Cut away, or what a Mac without QuickTime wrote in place of a picture that's drawn here: nothing, and nothing missing.
        if self.stand_in || self.clip.within(&self.frame).is_empty() {
            return Some(());
        }
        let words = from_mac_roman(bytes);
        if words.trim().is_empty() {
            return Some(());
        }
        let Some(canvas) = self.canvas.as_mut() else {
            // Only looking: there's text, and whether it's drawn is the host's to say.
            self.notes.texts += 1;
            return Some(());
        };
        let port = &self.port;
        let lettering = match port.text_mode {
            // The pen mode for printers only.
            23 => return Some(()),
            2 | 6 => Lettering::Invert,
            3 | 7 => Lettering::Colour(port.back),
            // Greyed text, as in a menu that can't be chosen.
            49 => Lettering::Colour(
                [0, 1, 2].map(|i| ((u16::from(port.front[i]) + u16::from(port.back[i])) / 2) as u8),
            ),
            _ => Lettering::Colour(port.front),
        };
        self.asked += 1;
        let letters = (self.asked <= self.limits.max_texts && self.host.draws_text())
            .then(|| {
                let face = |bit: u8| port.text_face & bit != 0;
                let points = if port.text_size == 0 {
                    12.0
                } else {
                    f64::from(port.text_size)
                };
                self.host.letters(&Text {
                    words: &words,
                    font: &port.font_name,
                    font_number: port.font,
                    size: (points * port.text_ratio.1 * self.scale) as f32,
                    bold: face(1),
                    italic: face(2),
                    underline: face(4),
                    outline: face(8),
                    shadow: face(16),
                    condensed: face(32),
                    extended: face(64),
                })
            })
            .flatten()
            // A host can hand back anything. What doesn't hold together, or is larger than any run of text, isn't drawn.
            .filter(|l| {
                let pixels = u64::from(l.width) * u64::from(l.height);
                pixels > 0 && pixels <= 64_000_000 && l.cover.len() as u64 == pixels
            });
        let Some(letters) = letters else {
            self.notes.texts += 1;
            return Some(());
        };
        // The host has drawn them by now, which is work the file asked for whether they show or not: a run beside the
        // picture, or under another, costs the host the same.
        let pixels = u64::from(letters.width) * u64::from(letters.height);
        canvas.spend(pixels.saturating_mul(LETTERS_COST)).ok()?;
        let here = At {
            left: self.frame.left,
            top: self.frame.top,
            scale: self.scale,
        };
        let corner = (
            here.col(at.0.saturating_sub(self.origin.0)) + i64::from(letters.left),
            here.row(at.1.saturating_sub(self.origin.1)) + i64::from(letters.top),
        );
        let masks = Masks {
            clip: Area {
                x0: here.col(self.clip.left),
                y0: here.row(self.clip.top),
                x1: here.col(self.clip.right),
                y1: here.row(self.clip.bottom),
            },
            at: here,
            shapes: [self.clip_rgn.as_ref(), None],
        };
        canvas
            .letters(
                corner,
                (letters.width, letters.height),
                &letters.cover,
                lettering,
                &masks,
            )
            .ok()?;
        self.notes.drawn_texts += 1;
        Some(())
    }

    /// Whether anything is painted now: there's a canvas, something can show, and this isn't what stands in for a picture that
    /// was drawn.
    fn drawing(&self) -> bool {
        self.canvas.is_some() && !self.stand_in && !self.clip.within(&self.frame).is_empty()
    }

    /// The canvas and the pen, each to be used while the other is.
    fn brush(&mut self) -> Option<(Brush<'_>, &Port)> {
        let shown = self.clip.within(&self.frame);
        let brush = Brush {
            canvas: self.canvas.as_mut()?,
            at: At {
                left: self.frame.left,
                top: self.frame.top,
                scale: self.scale,
            },
            origin: self.origin,
            shown,
            seen: shown.shifted(-self.origin.0, -self.origin.1),
            clip: self.clip_rgn.as_ref(),
            painted: false,
        };
        Some((brush, &self.port))
    }

    /// A line or a shape: reads it, keeps it for "the same again", and paints it.
    fn shape(&mut self, cur: &mut Cursor, op: u16) -> Option<()> {
        let verb = op & 7;
        let again = op & 8 != 0;
        match op {
            0x20..=0x23 => {
                let from = match op {
                    0x20 | 0x22 => cur.point()?,
                    _ => self.port.pen,
                };
                let to = match op {
                    0x20 | 0x21 => cur.point()?,
                    _ => {
                        let (across, down) = (cur.u8()? as i8, cur.u8()? as i8);
                        (from.0 + i32::from(across), from.1 + i32::from(down))
                    }
                };
                self.port.pen = to;
                self.painted(|brush, port, _| brush.line(&port.paint(0), from, to, port.pen_size))
            }
            0x30..=0x5F => {
                let r = match again {
                    true => None,
                    false => Some(cur.rect()?),
                };
                let (last, shape) = match op {
                    0x30..=0x3F => (&mut self.port.rect, Shape::Rect),
                    0x40..=0x4F => (
                        &mut self.port.round,
                        Shape::Round(self.port.corner.0, self.port.corner.1),
                    ),
                    _ => (&mut self.port.oval, Shape::Oval),
                };
                let r = *r.as_ref().inspect(|r| *last = **r).unwrap_or(last);
                if verb > 4 {
                    return Some(());
                }
                self.painted(|brush, port, seen| {
                    let (paint, pen) = (port.paint(verb), port.pen_size);
                    brush.charge(brush.rows_of(&r))?;
                    let mut sink = |y, a, b| brush.span(&paint, y, a, b);
                    match verb {
                        0 if pen.0 <= 0 || pen.1 <= 0 => Some(()),
                        0 => draw::frame(shape, &r, pen, seen, &mut sink),
                        _ => draw::fill(shape, &r, seen, &mut sink),
                    }
                })
            }
            0x60..=0x6F => {
                if !again {
                    self.port.arc = cur.rect()?;
                }
                let (r, angles) = (
                    self.port.arc,
                    (i32::from(cur.i16()?), i32::from(cur.i16()?)),
                );
                if verb > 4 {
                    return Some(());
                }
                self.painted(|brush, port, seen| {
                    let (paint, pen) = (port.paint(verb), port.pen_size);
                    // Every pixel of the oval that can show is asked whether it's in the piece.
                    let asked = r.within(seen);
                    let pixels = (asked.width().max(0) * asked.height().max(0)) as u64;
                    brush.charge(pixels.saturating_mul(ARC_COST))?;
                    let mut sink = |y, a, b| brush.span(&paint, y, a, b);
                    match verb {
                        0 if pen.0 <= 0 || pen.1 <= 0 => Some(()),
                        0 => draw::wedge(&r, angles, Some(pen), seen, &mut sink),
                        _ => draw::wedge(&r, angles, None, seen, &mut sink),
                    }
                })
            }
            0x70..=0x7F => {
                if !again {
                    let size = cur.u16()? as usize;
                    let points = cur.take(size.checked_sub(2)?)?.get(8..)?;
                    self.port.polygon.clear();
                    if self.canvas.is_some() {
                        let point = |p: &[u8]| {
                            let (v, h) = (
                                i16::from_be_bytes([p[0], p[1]]),
                                i16::from_be_bytes([p[2], p[3]]),
                            );
                            (i32::from(h), i32::from(v))
                        };
                        self.port.polygon.extend(points.chunks_exact(4).map(point));
                    }
                }
                if verb > 4 {
                    return Some(());
                }
                self.step(self.port.polygon.len() as u64)?;
                self.painted(|brush, port, seen| {
                    let (paint, pen) = (port.paint(verb), port.pen_size);
                    match verb {
                        // An outline is the lines from each point to the next. It isn't closed unless its points close it.
                        0 => port
                            .polygon
                            .windows(2)
                            .try_for_each(|pair| brush.line(&paint, pair[0], pair[1], pen)),
                        _ => {
                            // The rows from its highest point to its lowest are gone through, also those with nothing in them.
                            let downs = port.polygon.iter().map(|point| point.1);
                            let (Some(top), Some(bottom)) = (downs.clone().min(), downs.max())
                            else {
                                // Without a point it's nothing.
                                return Some(());
                            };
                            brush.charge(brush.rows_of(&Rect {
                                top,
                                bottom,
                                ..Rect::default()
                            }))?;
                            draw::polygon(&port.polygon, seen, &mut |piece| match piece {
                                draw::Piece::Row(cost) => brush.charge(cost),
                                draw::Piece::Span(y, a, b) => brush.span(&paint, y, a, b),
                            })
                        }
                    }
                })
            }
            _ => {
                if !again {
                    let (around, rows) = cur.region()?;
                    self.port.region = None;
                    if self.canvas.is_some() {
                        self.step(rows.len() as u64)?;
                        self.port.region = Region::read(around, rows);
                        // Too much of a shape to keep: it isn't drawn.
                        self.notes.simplified |= self.port.region.is_none();
                    }
                }
                if verb > 4 {
                    return Some(());
                }
                self.painted(|brush, port, seen| {
                    let Some(shape) = &port.region else {
                        return Some(());
                    };
                    let (paint, pen) = (port.paint(verb), port.pen_size);
                    let (mut inner, mut narrow, mut edge) = (Vec::new(), Vec::new(), Vec::new());
                    for (from, to, spans) in shape.bands() {
                        // A band is looked at, and each of its rows that can show is gone through.
                        brush.charge(
                            1 + brush.rows_of(&Rect {
                                top: from,
                                bottom: to,
                                ..Rect::default()
                            }),
                        )?;
                        for y in from.max(seen.top)..to.min(seen.bottom) {
                            let spans = match verb {
                                0 if pen.0 <= 0 || pen.1 <= 0 => &[][..],
                                // The outline is what's in the shape and isn't as far inside it as the pen is wide and high:
                                // in this row, in the one above and in the one below.
                                0 => {
                                    region::narrower(spans, pen.0, &mut inner);
                                    for beside in [y.saturating_sub(pen.1), y.saturating_add(pen.1)]
                                    {
                                        region::narrower(shape.spans(beside), pen.0, &mut narrow);
                                        region::both(&inner, &narrow, &mut edge);
                                        std::mem::swap(&mut inner, &mut edge);
                                    }
                                    region::without(spans, &inner, &mut edge);
                                    &edge[..]
                                }
                                _ => spans,
                            };
                            for pair in spans.chunks_exact(2) {
                                brush.span(&paint, y, pair[0], pair[1])?;
                            }
                        }
                    }
                    Some(())
                })
            }
        }
    }

    /// Paints, if anything is painted now, and counts the shape once something of it showed.
    fn painted(
        &mut self,
        paint: impl FnOnce(&mut Brush, &Port, &Rect) -> Option<()>,
    ) -> Option<()> {
        if !self.drawing() {
            return Some(());
        }
        self.step(1)?;
        let (mut brush, port) = self.brush()?;
        let seen = brush.seen;
        let done = paint(&mut brush, port, &seen);
        let painted = brush.painted;
        self.notes.drawn_shapes += u32::from(painted);
        done
    }

    /// A picture that QuickTime put in without packing it: a bitmap like any other, behind where it goes. What follows it is a
    /// stand-in too.
    fn uncompressed(&mut self, cur: &mut Cursor) -> Option<()> {
        let size = cur.u32()? as usize;
        let mut q = Cursor {
            data: cur.take(size)?,
            pos: 0,
        };
        let inside = |q: &mut Cursor| {
            q.skip(2 + 36)?;
            let matte = q.u32()? as usize;
            q.skip(8)?;
            q.skip(matte)?;
            q.u16()
        };
        let before = self.notes.bitmaps;
        match inside(&mut q) {
            Some(op @ (0x90 | 0x91 | 0x98 | 0x99 | 0x9A | 0x9B)) if !self.stand_in => {
                // Cut off inside, it's a damaged bitmap and the picture goes on after it.
                if self.bitmap(&mut q, op).is_none() {
                    self.notes.bad_bitmaps += 1;
                }
            }
            _ if !self.stand_in && !self.clip.is_empty() => self.unread(*b"raw "),
            _ => {}
        }
        self.stand_in |= self.notes.bitmaps > before;
        Some(())
    }

    fn bitmap(&mut self, cur: &mut Cursor, op: u16) -> Option<()> {
        let direct = matches!(op, 0x9A | 0x9B);
        if direct {
            cur.skip(4)?;
        }
        let first = cur.u16()?;
        let row_bytes = (first & 0x7FFF) as usize;
        let bounds = cur.rect()?;
        let (mut pack_type, mut pixel_size, mut parts) = (0, 1, 1);
        let mut colours = vec![[255u8; 3], [0u8; 3]];
        if direct || first & 0x8000 != 0 {
            (pack_type, pixel_size, parts) = Self::pixel_map(cur)?;
            if !direct {
                colours = Self::colour_table(cur)?;
            }
        }
        let (src, dst, mode) = (cur.rect()?, cur.rect()?, cur.u16()?);
        // The bitmap's own shape, if it has one that isn't its rectangle.
        let (mut clip, mut own) = (self.clip, None);
        if matches!(op, 0x91 | 0x99 | 0x9B) {
            let (around, rows) = cur.region()?;
            clip = clip.within(&self.here(around));
            if !rows.is_empty() && self.canvas.is_some() {
                self.step(rows.len() as u64)?;
                match Region::read(around, rows) {
                    Some(shape) if shape.is_rect() => {}
                    Some(shape) => own = Some(shape.moved(self.origin.0, self.origin.1)),
                    None => self.notes.simplified = true,
                }
            }
        }
        let masks = Masks {
            clip: self.area(clip),
            at: At {
                left: self.frame.left,
                top: self.frame.top,
                scale: self.scale,
            },
            shapes: [self.clip_rgn.as_ref(), own.as_ref()],
        };
        let (width, height) = (bounds.width().max(0) as usize, bounds.height().max(0));
        let pixels = match pixel_size {
            1 | 2 | 4 | 8 if !direct => Some(Pixels::Indexed {
                bits: pixel_size.into(),
                colours,
            }),
            16 => Some(Pixels::Words),
            32 => Some(match pack_type {
                1 => Pixels::Long,
                2 => Pixels::Triple,
                _ if row_bytes < 8 => Pixels::Long,
                _ => Pixels::Planes(if parts == 4 { 4 } else { 3 }),
            }),
            _ => None,
        };
        // How a row is stored: as it is, or packed behind its length.
        let packed = row_bytes >= 8 && !(direct && matches!(pack_type, 1 | 2));
        let stored = match &pixels {
            Some(Pixels::Triple) => width * 3,
            _ => row_bytes,
        };
        let want = match &pixels {
            Some(p @ (Pixels::Planes(_) | Pixels::Triple)) => p.row_bytes(width),
            _ => row_bytes,
        };
        let drawable =
            pixels.is_some() && width > 0 && !src.is_empty() && !dst.is_empty() && !self.stand_in;
        if drawable {
            let most = (src.width() as f64 / dst.width() as f64)
                .max(src.height() as f64 / dst.height() as f64);
            self.detail = self.detail.max(most);
        }
        let to = self.area(self.here(dst));
        let clip = self.area(clip);
        let ink = match (mode, &pixels) {
            (1, Some(Pixels::Indexed { bits: 1, .. })) => Ink::Or,
            (36, _) => Ink::Transparent,
            (0 | 1 | 64, _) => Ink::Copy,
            _ => {
                self.notes.simplified = true;
                Ink::Copy
            }
        };
        let part = (
            src.left as i64 - bounds.left as i64,
            src.width(),
            src.height(),
        );
        let by_words = matches!(pixels, Some(Pixels::Words));
        let mut drew = false;
        for line in 0..height {
            pay(&mut self.canvas, &mut self.steps, 1)?;
            let bytes = stored_row(cur, row_bytes, stored, packed)?;
            let rel = bounds.top as i64 + line - src.top as i64;
            if !drawable || rel < 0 || rel >= src.height() || clip.is_empty() {
                continue;
            }
            pay(&mut self.canvas, &mut self.steps, width as u64)?;
            let (Some(canvas), Some(pixels)) = (self.canvas.as_mut(), &pixels) else {
                // Only looking: it would be drawn.
                drew = true;
                continue;
            };
            match (packed, by_words) {
                (true, true) => unpack_words(bytes, &mut self.row, want),
                (true, false) => unpack_bytes(bytes, &mut self.row, want),
                (false, _) => {
                    self.row.clear();
                    self.row.extend_from_slice(bytes);
                }
            }
            pixels.colours(&self.row, width, &mut self.colours);
            canvas.row(&self.colours, rel, part, to, ink, &masks).ok()?;
            drew = true;
        }
        if !self.stand_in {
            match (drew, pixels.is_some() || clip.is_empty()) {
                (true, _) => self.notes.bitmaps += 1,
                (false, false) => self.notes.bad_bitmaps += 1,
                (false, true) => {}
            }
        }
        Some(())
    }

    /// A picture in another format, as QuickTime wrote it into the picture.
    fn embedded(&mut self, cur: &mut Cursor) -> Option<()> {
        let size = cur.u32()? as usize;
        let mut q = Cursor {
            data: cur.take(size)?,
            pos: 0,
        };
        q.skip(2)?;
        let mut matrix = [0i32; 9];
        for m in &mut matrix {
            *m = q.u32()? as i32;
        }
        let matte = q.u32()? as usize;
        q.skip(8 + 2)?;
        let src = q.rect()?;
        q.skip(4)?;
        let mask = q.u32()? as usize;
        q.skip(matte)?;
        q.skip(mask)?;
        // What the picture is: the length of this description, its format, and in it its size and how many bytes it has.
        let about = q.pos;
        let about_len = q.u32()? as usize;
        let codec: [u8; 4] = q.take(4)?.try_into().ok()?;
        let word = |at: usize| {
            q.data
                .get(about + at..about + at + 2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]))
        };
        let (width, height) = (word(32)?, word(34)?);
        let data_len = q
            .data
            .get(about + 44..about + 48)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))? as usize;
        q.pos = about.checked_add(about_len.max(86))?;
        let rest = q.data.get(q.pos..)?;
        let data = match data_len {
            0 => rest,
            n => rest.get(..n).unwrap_or(rest),
        };
        // Where it goes: moved and stretched. Turned or slanted it's drawn upright.
        let fixed = |v: i32| v as f64 / 65536.0;
        let (mut sx, mut sy) = (fixed(matrix[0]), fixed(matrix[4]));
        if matrix[1] != 0 || matrix[3] != 0 || sx <= 0.0 || sy <= 0.0 {
            self.notes.simplified |= matrix[1] != 0 || matrix[3] != 0;
            (sx, sy) = (sx.abs().max(1.0), sy.abs().max(1.0));
        }
        let (tx, ty) = (fixed(matrix[6]), fixed(matrix[7]));
        let src = match src.is_empty() {
            true => Rect {
                top: 0,
                left: 0,
                bottom: height.into(),
                right: width.into(),
            },
            false => src,
        };
        let at = |v: i32, by: f64, moved: f64| {
            (v as f64 * by + moved).round().clamp(-65536.0, 65536.0) as i32
        };
        let dst = self.here(Rect {
            top: at(src.top, sy, ty),
            left: at(src.left, sx, tx),
            bottom: at(src.bottom, sy, ty),
            right: at(src.right, sx, tx),
        });
        if dst.is_empty() || width == 0 || height == 0 {
            return Some(());
        }
        self.detail = self
            .detail
            .max((width as f64 / dst.width() as f64).max(height as f64 / dst.height() as f64));
        let (to, clip) = (self.area(dst), self.area(self.clip));
        self.stand_in = false;
        if clip.is_empty() {
            return Some(());
        }
        if self.canvas.is_none() {
            self.hopeful = true;
            return Some(());
        }
        // QuickTime's own "no packing at all" needs no decoder: its pixels are there as they are.
        let depth = word(82).unwrap_or(0);
        let plain = (codec == *b"raw ")
            .then(|| unpacked(depth, width, height, data))
            .flatten();
        let decoded = plain.or_else(|| {
            self.host.picture(&Embedded {
                codec,
                data,
                width,
                height,
            })
        });
        let good = decoded.filter(|d| {
            d.width > 0
                && d.height > 0
                && d.rgba.len() as u64 == d.width as u64 * d.height as u64 * 4
        });
        let (Some(picture), Some(canvas)) = (good, self.canvas.as_mut()) else {
            self.unread(codec);
            return Some(());
        };
        // The host has decoded it by now, which is work the file asked for whatever shows of it: a large picture drawn
        // into one pixel costs the host the same. (Laying it on is counted below, row by row.)
        let pixels = u64::from(picture.width) * u64::from(picture.height);
        canvas.spend(pixels.saturating_mul(DECODING_COST)).ok()?;
        let (w, h) = (picture.width as usize, picture.height as i64);
        let masks = Masks {
            clip,
            at: At {
                left: self.frame.left,
                top: self.frame.top,
                scale: self.scale,
            },
            shapes: [self.clip_rgn.as_ref(), None],
        };
        for (line, row) in picture.rgba.chunks_exact(w * 4).enumerate() {
            canvas.spend(w as u64).ok()?;
            self.colours.clear();
            self.colours
                .extend(row.chunks_exact(4).map(|p| [p[0], p[1], p[2]]));
            canvas
                .row(
                    &self.colours,
                    line as i64,
                    (0, w as i64, h),
                    to,
                    Ink::Copy,
                    &masks,
                )
                .ok()?;
        }
        self.notes.embedded += 1;
        self.stand_in = true;
        Some(())
    }
}

/// A picture that QuickTime stored without packing it: 16, 24 or 32 bits a pixel, row after row. `None` for fewer bits, which
/// need a colour table, and when there are fewer bytes than the picture needs.
fn unpacked(depth: u16, width: u16, height: u16, data: &[u8]) -> Option<Decoded> {
    let each = match depth {
        16 => 2,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let (w, h) = (width as usize, height as usize);
    let pixels = data.get(..w * h * each)?;
    let five = |v: u16| ((v << 3) | (v >> 2)) as u8;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in pixels.chunks_exact(each) {
        let rgb = match each {
            2 => {
                let v = u16::from_be_bytes([p[0], p[1]]);
                [five((v >> 10) & 31), five((v >> 5) & 31), five(v & 31)]
            }
            3 => [p[0], p[1], p[2]],
            _ => [p[1], p[2], p[3]],
        };
        rgba.extend([rgb[0], rgb[1], rgb[2], 255]);
    }
    Some(Decoded {
        width: width.into(),
        height: height.into(),
        rgba,
    })
}

/// One row of a bitmap as it's stored: `stored` bytes as they are, or packed behind a length that's one byte, or two for rows of
/// more than 250 bytes.
fn stored_row<'a>(
    cur: &mut Cursor<'a>,
    row_bytes: usize,
    stored: usize,
    packed: bool,
) -> Option<&'a [u8]> {
    if !packed {
        return cur.take(stored);
    }
    let count = match row_bytes > 250 {
        true => cur.u16()? as usize,
        false => cur.u8()? as usize,
    };
    cur.take(count)
}

/// How many bytes follow a command that's stepped over whole. `None` for a number that no picture may have.
fn plain(op: u16) -> Option<usize> {
    Some(match op {
        0x00
        | 0x17..=0x19
        | 0x1C
        | 0x1E
        | 0x38..=0x3F
        | 0x48..=0x4F
        | 0x58..=0x5F
        | 0x78..=0x7F
        | 0x88..=0x8F
        | 0xB0..=0xCF
        | 0x8000..=0x80FF => 0,
        0x04 => 1,
        0x03 | 0x05 | 0x08 | 0x0D | 0x15 | 0x16 | 0x23 | 0xA0 | 0x0100..=0x01FF | 0x02FF => 2,
        0x06 | 0x07 | 0x0B | 0x0E | 0x0F | 0x21 | 0x68..=0x6F | 0x0200..=0x02FE => 4,
        0x1A | 0x1B | 0x1D | 0x1F | 0x22 => 6,
        0x02 | 0x09 | 0x0A | 0x10 | 0x20 | 0x30..=0x37 | 0x40..=0x47 | 0x50..=0x57 => 8,
        0x60..=0x67 => 12,
        0x0C00 => 24,
        0x7F00..=0x7FFF => 254,
        0x0300..=0x0BFF | 0x0C01..=0x7EFF => (op >> 8) as usize * 2,
        _ => return None,
    })
}
