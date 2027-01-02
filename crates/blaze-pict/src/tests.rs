//! Made-up pictures, as the real ones stay out of the repository.

use crate::{looks_like_pict, read, Decoded, Embedded, Error, Limits, Picture};

fn rect(top: i16, left: i16, bottom: i16, right: i16) -> Vec<u8> {
    [top, left, bottom, right]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect()
}

/// A picture being written, command by command.
struct Pict {
    bytes: Vec<u8>,
    wide: bool,
    base: usize,
}

impl Pict {
    /// `frame`: top, left, bottom, right. `file`: with the 512 bytes a file has before its picture.
    fn new(version: u8, frame: [i16; 4], file: bool) -> Pict {
        let mut bytes = vec![0u8; if file { 512 } else { 0 }];
        let base = bytes.len();
        bytes.extend([0, 0]);
        bytes.extend(rect(frame[0], frame[1], frame[2], frame[3]));
        match version {
            1 => bytes.extend([0x11, 0x01]),
            _ => {
                bytes.extend([0x00, 0x11, 0x02, 0xFF, 0x0C, 0x00]);
                bytes.extend([0xFF; 4]);
                bytes.extend([0u8; 20]);
            }
        }
        Pict {
            bytes,
            wide: version != 1,
            base,
        }
    }

    fn op(mut self, op: u16, data: &[u8]) -> Pict {
        if self.wide && (self.bytes.len() - self.base) % 2 == 1 {
            self.bytes.push(0);
        }
        match self.wide {
            true => self.bytes.extend(op.to_be_bytes()),
            false => self.bytes.push(op as u8),
        }
        self.bytes.extend(data);
        self
    }

    fn end(self) -> Vec<u8> {
        self.op(0xFF, &[]).bytes
    }
}

/// PackBits the plain way: every byte as it is, in runs of up to 128.
fn packed(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in row.chunks(128) {
        out.push(part.len() as u8 - 1);
        out.extend(part);
    }
    out
}

/// A row behind its length.
fn row(row_bytes: usize, data: &[u8]) -> Vec<u8> {
    let data = packed(data);
    let mut out = match row_bytes > 250 {
        true => (data.len() as u16).to_be_bytes().to_vec(),
        false => vec![data.len() as u8],
    };
    out.extend(data);
    out
}

/// What a pixel map says after its bounds: packing, bits a pixel, parts.
fn pixel_map(pack_type: u16, bits: u16, parts: u16) -> Vec<u8> {
    let mut out = vec![0, 0];
    out.extend(pack_type.to_be_bytes());
    out.extend([0u8; 4]);
    out.extend([0, 72, 0, 0, 0, 72, 0, 0]);
    out.extend(if bits > 8 { 16u16 } else { 0 }.to_be_bytes());
    out.extend(bits.to_be_bytes());
    out.extend(parts.to_be_bytes());
    out.extend((bits / parts.max(1)).to_be_bytes());
    out.extend([0u8; 12]);
    out
}

fn colour_table(colours: &[[u8; 3]]) -> Vec<u8> {
    let mut out = vec![0u8; 6];
    out.extend((colours.len() as u16 - 1).to_be_bytes());
    for (i, c) in colours.iter().enumerate() {
        out.extend((i as u16).to_be_bytes());
        out.extend(c.iter().flat_map(|&v| [v, v]));
    }
    out
}

fn no_decoder() -> impl FnMut(&Embedded) -> Option<Decoded> {
    |_| None
}

fn drawn(bytes: &[u8]) -> Picture {
    read(bytes, &Limits::default(), &mut no_decoder()).unwrap()
}

fn pixel(p: &Picture, x: u32, y: u32) -> [u8; 3] {
    let at = (y * p.width + x) as usize * 4;
    [p.rgba[at], p.rgba[at + 1], p.rgba[at + 2]]
}

const BLACK: [u8; 3] = [0, 0, 0];
const WHITE: [u8; 3] = [255, 255, 255];

/// The oldest kind: a bitmap of one bit a pixel in a picture of version 1, its rows too short to be packed.
fn one_bit(version: u8, file: bool) -> Vec<u8> {
    let mut data = vec![0, 2];
    data.extend(rect(0, 0, 2, 16));
    data.extend(rect(0, 0, 2, 16));
    data.extend(rect(0, 0, 2, 16));
    data.extend([0, 0]);
    data.extend([0xFF, 0x00, 0x00, 0xFF]);
    Pict::new(version, [0, 0, 2, 16], file)
        .op(0x90, &data)
        .end()
}

#[test]
fn a_bitmap_of_one_bit_is_black_where_its_bits_are_set() {
    for (version, file) in [(1, true), (1, false), (2, true), (2, false)] {
        let p = drawn(&one_bit(version, file));
        assert_eq!((p.width, p.height), (16, 2));
        assert_eq!(
            (pixel(&p, 0, 0), pixel(&p, 8, 0)),
            (BLACK, WHITE),
            "{version} {file}"
        );
        assert_eq!((pixel(&p, 7, 1), pixel(&p, 15, 1)), (WHITE, BLACK));
        assert_eq!(
            (p.notes.version, p.notes.bitmaps, p.notes.frame),
            (version, 1, (16, 2))
        );
        assert!(!p.notes.incomplete(), "{:?}", p.notes);
    }
}

/// A scan of 144 to the inch: the frame at the beginning says 8 by 1 points, and the first command says that the picture's own
/// frame is 16 by 2 pixels. The bitmap is placed in those. Drawn by the first frame, only its top left quarter was there.
#[test]
fn a_finer_picture_is_drawn_in_its_own_frame() {
    let mut bytes = one_bit(2, true);
    // The frame at the beginning: half the size.
    bytes[512 + 2..512 + 10].copy_from_slice(&rect(0, 0, 1, 8));
    // The first command: version -2, 144 to the inch both ways, and the picture's own frame.
    let header = 512 + 10 + 4 + 2;
    bytes[header..header + 2].copy_from_slice(&[0xFF, 0xFE]);
    bytes[header + 4..header + 12].copy_from_slice(&[0, 144, 0, 0, 0, 144, 0, 0]);
    bytes[header + 12..header + 20].copy_from_slice(&rect(0, 0, 2, 16));
    let p = drawn(&bytes);
    assert_eq!((p.width, p.height), (16, 2));
    assert_eq!(
        (pixel(&p, 0, 0), pixel(&p, 8, 0), pixel(&p, 15, 1)),
        (BLACK, WHITE, BLACK)
    );
}

/// A bitmap of 16 by 2 with its place in the picture, and nothing else in the bitmap command's data.
fn bitmap_16_by_2(dst: [i16; 4]) -> Vec<u8> {
    let mut data = vec![0, 2];
    data.extend(rect(0, 0, 2, 16));
    data.extend(rect(0, 0, 2, 16));
    data.extend(rect(dst[0], dst[1], dst[2], dst[3]));
    data.extend([0, 0]);
    data.extend([0xFF, 0x00, 0x00, 0xFF]);
    data
}

/// A picture of nothing but bitmaps is as large as they are, also when its frame is larger: a scan that says its frame in
/// points finer than it has pixels came out three times as large as its data. With a line in it, it keeps its frame.
#[test]
fn a_picture_of_bitmaps_is_as_large_as_its_bitmaps() {
    let stretched = bitmap_16_by_2([0, 0, 8, 64]);
    let p = drawn(&Pict::new(2, [0, 0, 8, 64], true).op(0x90, &stretched).end());
    assert_eq!((p.width, p.height), (16, 2));
    assert_eq!(
        (pixel(&p, 0, 0), pixel(&p, 8, 0), pixel(&p, 15, 1)),
        (BLACK, WHITE, BLACK)
    );
    let p = drawn(
        &Pict::new(2, [0, 0, 8, 64], true)
            .op(0x20, &[0; 8])
            .op(0x90, &stretched)
            .end(),
    );
    assert_eq!((p.width, p.height), (64, 8));
    assert_eq!(
        (pixel(&p, 31, 3), pixel(&p, 32, 3), pixel(&p, 63, 7)),
        (BLACK, WHITE, BLACK)
    );
}

/// The frame in a picture's first command is taken only if it has the shape of the frame at the beginning. Anything else
/// there is left alone.
#[test]
fn a_first_command_with_another_shape_isnt_the_frame() {
    let mut bytes = one_bit(2, true);
    let header = 512 + 10 + 4 + 2;
    bytes[header..header + 2].copy_from_slice(&[0xFF, 0xFE]);
    bytes[header + 12..header + 20].copy_from_slice(&rect(0, 0, 16, 2));
    let p = drawn(&bytes);
    assert_eq!((p.width, p.height), (16, 2));
    assert_eq!(
        (pixel(&p, 0, 0), pixel(&p, 8, 0), pixel(&p, 15, 1)),
        (BLACK, WHITE, BLACK)
    );
}

/// A frame larger than the limits makes a smaller picture, not an error: the whole of it, shrunk.
#[test]
fn a_frame_past_the_limits_is_drawn_smaller() {
    let limits = Limits {
        max_side: 100,
        ..Limits::default()
    };
    let pict = Pict::new(2, [0, 0, 50, 400], true)
        .op(0x20, &[0; 8])
        .op(0x90, &bitmap_16_by_2([0, 0, 50, 400]));
    let p = read(&pict.end(), &limits, &mut no_decoder()).unwrap();
    assert!(
        p.width <= 100 && p.height <= 100 && p.width >= 90,
        "{} by {}",
        p.width,
        p.height
    );
    assert_eq!(
        (pixel(&p, 0, 0), pixel(&p, p.width - 1, p.height - 1)),
        (BLACK, BLACK)
    );
    assert_eq!(pixel(&p, p.width - 1, 0), WHITE);
}

/// Rows that take no bytes are work too: a bitmap can say it has 30,000 of them, and a file can have thousands of such bitmaps.
#[test]
fn rows_of_nothing_are_counted() {
    // No pixels across either, so there's nothing to draw of it.
    let mut empty = vec![0, 0];
    empty.extend(rect(0, 0, 30000, 0));
    empty.extend(rect(0, 0, 30000, 8));
    empty.extend(rect(0, 0, 4, 4));
    empty.extend([0, 0]);
    let mut pict = Pict::new(1, [0, 0, 4, 4], true).op(0x90, &bitmap_16_by_2([0, 0, 4, 4]));
    for _ in 0..400 {
        pict = pict.op(0x90, &empty);
    }
    let limits = Limits {
        max_work: 1_000_000,
        ..Limits::default()
    };
    let p = read(&pict.end(), &limits, &mut no_decoder()).unwrap();
    assert!(p.notes.cut_short, "{:?}", p.notes);
}

#[test]
fn a_file_is_known_by_how_it_begins() {
    assert!(looks_like_pict(&one_bit(1, true)) && looks_like_pict(&one_bit(2, false)));
    assert!(
        !looks_like_pict(b"")
            && !looks_like_pict(&[0u8; 2000])
            && !looks_like_pict(b"\x89PNG\r\n\x1a\n and so on")
    );
    let no = read(b"GIF89a", &Limits::default(), &mut no_decoder());
    assert_eq!(no, Err(Error::NotPict));
}

/// Eight bits a pixel with a colour table, rows packed, and drawn at twice its size.
#[test]
fn a_bitmap_with_a_colour_table_is_unpacked_and_stretched() {
    let colours = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
    let mut data = (0x8000u16 | 8).to_be_bytes().to_vec();
    data.extend(rect(0, 0, 2, 8));
    data.extend(pixel_map(0, 8, 1));
    data.extend(colour_table(&colours));
    data.extend(rect(0, 0, 2, 8));
    data.extend(rect(0, 0, 4, 16));
    data.extend([0, 0]);
    data.extend(row(8, &[0, 0, 0, 0, 1, 1, 1, 1]));
    data.extend(row(8, &[2, 2, 2, 2, 9, 9, 9, 9]));
    // With a line in it, a picture is never smaller than its frame.
    let p = drawn(
        &Pict::new(2, [0, 0, 4, 16], true)
            .op(0x20, &[0; 8])
            .op(0x98, &data)
            .end(),
    );
    assert_eq!((p.width, p.height), (16, 4));
    assert_eq!(
        (pixel(&p, 0, 0), pixel(&p, 7, 1), pixel(&p, 8, 1)),
        ([255, 0, 0], [255, 0, 0], [0, 255, 0])
    );
    assert_eq!(pixel(&p, 0, 2), [0, 0, 255]);
    assert_eq!(
        pixel(&p, 15, 3),
        [128, 128, 128],
        "a colour the table doesn't have shows as grey"
    );
}

/// Thirty-two bits a pixel, packed as runs of red, green and blue.
#[test]
fn direct_colours_come_in_runs_of_their_parts() {
    let mut data = vec![0, 0, 0, 0xFF];
    data.extend((0x8000u16 | 32).to_be_bytes());
    data.extend(rect(0, 0, 1, 8));
    data.extend(pixel_map(4, 32, 3));
    data.extend(rect(0, 0, 1, 8));
    data.extend(rect(0, 0, 1, 8));
    data.extend([0, 64]);
    let mut planes = vec![10u8; 8];
    planes.extend([20u8; 8]);
    planes.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    data.extend(row(32, &planes));
    let p = drawn(&Pict::new(2, [0, 0, 1, 8], true).op(0x9A, &data).end());
    assert_eq!(
        (pixel(&p, 0, 0), pixel(&p, 7, 0)),
        ([10, 20, 1], [10, 20, 8])
    );
}

/// Sixteen bits a pixel, packed by words.
#[test]
fn sixteen_bits_are_five_each() {
    let mut data = vec![0, 0, 0, 0xFF];
    data.extend((0x8000u16 | 16).to_be_bytes());
    data.extend(rect(0, 0, 1, 8));
    data.extend(pixel_map(3, 16, 3));
    data.extend(rect(0, 0, 1, 8));
    data.extend(rect(0, 0, 1, 8));
    data.extend([0, 0]);
    // Seven words as they are, then nothing: red, then white six times by a run.
    let mut stored = vec![0u8, 0x7C, 0x00];
    stored.extend([0xFBu8, 0x7F, 0xFF]);
    stored.extend([0u8, 0x00, 0x1F]);
    data.push(stored.len() as u8);
    data.extend(stored);
    let p = drawn(&Pict::new(2, [0, 0, 1, 8], false).op(0x9A, &data).end());
    assert_eq!(
        (
            pixel(&p, 0, 0),
            pixel(&p, 1, 0),
            pixel(&p, 6, 0),
            pixel(&p, 7, 0)
        ),
        ([255, 0, 0], WHITE, WHITE, [0, 0, 255])
    );
}

/// A picture in another format, as QuickTime left it: the caller's decoder is asked, and the picture is drawn at its own size
/// though the frame is half of that.
fn with_a_jpeg(extra: &[(u16, Vec<u8>)]) -> Vec<u8> {
    with_embedded(b"jpeg", (4, 2), 24, b"\xFF\xD8abc", extra)
}

/// A picture of `size` in QuickTime's format `codec`, in a frame of 2 by 1, and then `extra` commands.
fn with_embedded(
    codec: &[u8; 4],
    size: (u16, u16),
    depth: u16,
    picture: &[u8],
    extra: &[(u16, Vec<u8>)],
) -> Vec<u8> {
    let mut q = vec![0u8, 0];
    for m in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        q.extend(m.to_be_bytes());
    }
    q.extend([0u8; 4]);
    q.extend(rect(0, 0, 0, 0));
    q.extend([0, 0]);
    q.extend(rect(0, 0, 1, 2));
    q.extend([0u8; 8]);
    let mut about = 86u32.to_be_bytes().to_vec();
    about.extend(codec);
    about.resize(32, 0);
    about.extend(size.0.to_be_bytes());
    about.extend(size.1.to_be_bytes());
    about.resize(44, 0);
    about.extend((picture.len() as u32).to_be_bytes());
    about.resize(82, 0);
    about.extend(depth.to_be_bytes());
    about.resize(86, 0);
    q.extend(about);
    q.extend(picture);
    let mut data = (q.len() as u32).to_be_bytes().to_vec();
    data.extend(q);
    let mut pict = Pict::new(2, [0, 0, 1, 2], true).op(0x8200, &data);
    for (op, data) in extra {
        pict = pict.op(*op, data);
    }
    pict.end()
}

#[test]
fn an_embedded_picture_goes_to_the_callers_decoder() {
    let mut asked = Vec::new();
    let mut decode = |e: &Embedded| {
        asked.push((e.codec, e.data.to_vec(), e.width, e.height));
        let rgba = (0..8u8).flat_map(|i| [i * 10, 0, 0, 255]).collect();
        Some(Decoded {
            width: 4,
            height: 2,
            rgba,
        })
    };
    let p = read(&with_a_jpeg(&[]), &Limits::default(), &mut decode).unwrap();
    assert_eq!(asked, [(*b"jpeg", b"\xFF\xD8abc".to_vec(), 4, 2)]);
    assert_eq!((p.width, p.height, p.notes.embedded), (4, 2, 1));
    assert_eq!((pixel(&p, 0, 0), pixel(&p, 3, 1)), ([0, 0, 0], [70, 0, 0]));
    assert!(!p.notes.incomplete());
}

/// QuickTime's pictures without any packing are read here, with no decoder asked: 24 bits a pixel, then 32, whose first
/// byte isn't a colour.
#[test]
fn an_unpacked_quicktime_picture_needs_no_decoder() {
    for (depth, pixels) in [
        (24, vec![1u8, 2, 3, 4, 5, 6]),
        (32, vec![0, 1, 2, 3, 0, 4, 5, 6]),
    ] {
        let bytes = with_embedded(b"raw ", (2, 1), depth, &pixels, &[]);
        let p = read(&bytes, &Limits::default(), &mut no_decoder())
            .unwrap_or_else(|e| panic!("{depth}: {e:?}"));
        assert_eq!((p.width, p.height, p.notes.embedded), (2, 1, 1), "{depth}");
        assert_eq!(
            (pixel(&p, 0, 0), pixel(&p, 1, 0)),
            ([1, 2, 3], [4, 5, 6]),
            "{depth}"
        );
    }
    // Too few bytes for its size, or a depth that needs a colour table: nobody reads it, and that's said.
    let short = with_embedded(b"raw ", (2, 1), 24, &[1, 2, 3], &[]);
    let Err(Error::NothingDrawn(notes)) = read(&short, &Limits::default(), &mut no_decoder())
    else {
        panic!()
    };
    assert_eq!(notes.unread, [*b"raw "]);
}

/// Nobody can read it: that's said, with the format's name, and there's no white page.
#[test]
fn a_picture_nobody_can_read_is_an_error_that_names_it() {
    let err = read(&with_a_jpeg(&[]), &Limits::default(), &mut no_decoder()).unwrap_err();
    let Error::NothingDrawn(notes) = &err else {
        panic!("{err:?}")
    };
    assert_eq!(notes.unread, [*b"jpeg"]);
    assert_eq!(
        err.to_string(),
        "a PICT with only a picture in the format \u{201c}jpeg\u{201d}"
    );
}

/// After an embedded picture comes what a Mac without QuickTime drew in its place: a note that QuickTime is needed, or a coarse
/// bitmap. Once the picture itself is drawn, none of that is, and none of it counts as missing. If nobody could read the
/// picture, the stand-in is what there is.
#[test]
fn what_stands_in_for_an_embedded_picture_is_left_out_when_the_picture_is_there() {
    let mut text = vec![0u8; 4];
    text.extend([3, b'a', b'b', b'c']);
    let mut black = vec![0, 1];
    black.extend(rect(0, 0, 1, 8));
    black.extend(rect(0, 0, 1, 8));
    black.extend(rect(0, 0, 1, 2));
    black.extend([0, 0, 0xFF]);
    let bytes = with_a_jpeg(&[(0x28, text.clone()), (0x90, black)]);
    // With nothing but the note after a picture nobody can read, the error is about the picture.
    let only_note = with_a_jpeg(&[(0x28, text)]);
    let err = read(&only_note, &Limits::default(), &mut no_decoder()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "a PICT with only a picture in the format \u{201c}jpeg\u{201d}"
    );

    let mut grey = |_: &Embedded| {
        Some(Decoded {
            width: 1,
            height: 1,
            rgba: vec![9, 9, 9, 255],
        })
    };
    let p = read(&bytes, &Limits::default(), &mut grey).unwrap();
    assert_eq!(
        (p.notes.embedded, p.notes.bitmaps, p.notes.texts),
        (1, 0, 0)
    );
    assert_eq!(pixel(&p, 0, 0), [9, 9, 9]);
    assert!(!p.notes.incomplete());
    let p = read(&bytes, &Limits::default(), &mut no_decoder()).unwrap();
    assert_eq!(
        (p.notes.embedded, p.notes.bitmaps, p.notes.texts),
        (0, 1, 1)
    );
    assert_eq!(
        (pixel(&p, 0, 0), p.notes.unread.as_slice()),
        (BLACK, &[*b"jpeg"][..])
    );
    assert!(p.notes.incomplete());
}

/// The same with everything cut away, which some pictures do themselves.
#[test]
fn what_is_cut_away_doesnt_count_as_missing() {
    let mut empty = vec![0, 10];
    empty.extend(rect(0, 0, 0, 0));
    let mut text = rect(0, 0, 0, 0)[..4].to_vec();
    text.extend([3, b'a', b'b', b'c']);
    let bytes = with_a_jpeg(&[(0x01, empty), (0x28, text), (0x20, vec![0; 8])]);
    let mut decode = |_: &Embedded| {
        Some(Decoded {
            width: 1,
            height: 1,
            rgba: vec![9, 9, 9, 255],
        })
    };
    let p = read(&bytes, &Limits::default(), &mut decode).unwrap();
    assert_eq!((p.notes.shapes, p.notes.texts), (0, 0));
    assert!(!p.notes.incomplete());
}

/// Lines and text aren't drawn yet. A picture of nothing else is an error that says so, and one with a bitmap says what's missing.
#[test]
fn what_isnt_drawn_is_said() {
    let mut text = vec![0u8; 4];
    text.extend([2, b'h', b'i']);
    let shapes = Pict::new(1, [0, 0, 10, 10], true)
        .op(0x20, &[0; 8])
        .op(0x28, &text)
        .op(0x30, &[0; 8])
        .end();
    let err = read(&shapes, &Limits::default(), &mut no_decoder()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "a PICT with only drawing commands, which Blaze doesn't draw yet"
    );
    let Error::NothingDrawn(notes) = err else {
        panic!()
    };
    assert_eq!((notes.shapes, notes.texts, notes.cut_short), (2, 1, false));
}

/// Commands this doesn't draw are stepped over by their lengths, so that what comes after them is still found: of every kind
/// of length there is, before a bitmap.
#[test]
fn every_kind_of_command_is_stepped_over() {
    let mut bitmap = vec![0, 1];
    bitmap.extend(rect(0, 0, 1, 8));
    bitmap.extend(rect(0, 0, 1, 8));
    bitmap.extend(rect(0, 0, 1, 8));
    bitmap.extend([0, 0, 0xF0]);
    for version in [1, 2] {
        let mut poly = vec![0, 14];
        poly.extend(rect(0, 0, 5, 5));
        poly.extend([0, 1, 0, 2]);
        let mut comment = vec![0, 100, 0, 3];
        comment.extend(b"abc");
        let mut long = 5u32.to_be_bytes().to_vec();
        long.extend(b"12345");
        let pict = Pict::new(version, [0, 0, 1, 8], true)
            .op(0x00, &[])
            .op(0x03, &[0, 4])
            .op(0x04, &[1])
            .op(0x09, &[0xAA; 8])
            .op(0x1A, &[0; 6])
            .op(0x22, &[0; 6])
            .op(0x2C, &[0, 5, 0, 1, 2, b'a', b'b'])
            .op(0x60, &[0; 12])
            .op(0x70, &poly)
            .op(0xA0, &[0, 130])
            .op(0xA1, &comment)
            .op(0xD0, &long)
            .op(0x90, &bitmap);
        let p = drawn(&pict.end());
        assert_eq!(
            (pixel(&p, 0, 0), pixel(&p, 4, 0)),
            (BLACK, WHITE),
            "version {version}"
        );
        assert_eq!(
            (p.notes.bitmaps, p.notes.shapes, p.notes.cut_short),
            (1, 3, false)
        );
    }
}

/// A file that asks for too much gets an answer at once, and never the memory.
#[test]
fn a_file_cant_ask_for_more_than_the_limits() {
    let limits = Limits::default();
    // A frame of nine hundred million pixels with nothing in it: no picture is made for it.
    let huge = Pict::new(2, [0, 0, 30000, 30000], true).end();
    let Err(Error::NothingDrawn(notes)) = read(&huge, &limits, &mut no_decoder()) else {
        panic!()
    };
    assert_eq!((notes.frame, notes.cut_short), ((30000, 30000), false));
    // A bitmap that says it has 32,000 rows and has none.
    let mut tall = (0x8000u16 | 4000).to_be_bytes().to_vec();
    tall.extend(rect(0, 0, 32000, 30000));
    tall.extend(pixel_map(0, 8, 1));
    tall.extend(colour_table(&[[0; 3]]));
    tall.extend(rect(0, 0, 32000, 30000));
    tall.extend(rect(0, 0, 100, 100));
    tall.extend([0, 0]);
    let cut = read(
        &Pict::new(2, [0, 0, 100, 100], true).op(0x98, &tall).bytes,
        &limits,
        &mut no_decoder(),
    );
    let Err(Error::NothingDrawn(notes)) = cut else {
        panic!("{cut:?}")
    };
    assert!(notes.cut_short);
    // Nothing but commands that do nothing, more of them than are read.
    let mut idle = Pict::new(1, [0, 0, 4, 4], true).bytes;
    idle.resize(idle.len() + 2_000_000, 0);
    let Err(Error::NothingDrawn(notes)) = read(&idle, &limits, &mut no_decoder()) else {
        panic!()
    };
    assert!(notes.cut_short);
    // One small bitmap stretched over the picture again and again: the work is counted.
    let mut over = Pict::new(1, [0, 0, 1000, 1000], true).op(0x20, &[0; 8]);
    let mut bitmap = vec![0, 1];
    bitmap.extend(rect(0, 0, 1, 8));
    bitmap.extend(rect(0, 0, 1, 8));
    bitmap.extend(rect(0, 0, 1000, 1000));
    bitmap.extend([0, 0, 0xF0]);
    for _ in 0..50 {
        over = over.op(0x90, &bitmap);
    }
    let small = Limits {
        max_work: 10_000_000,
        ..limits
    };
    let p = read(&over.end(), &small, &mut no_decoder()).unwrap();
    assert!(p.notes.cut_short && p.notes.bitmaps < 12, "{:?}", p.notes);
}

mod any_bytes {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        /// Whatever follows a picture's beginning, reading ends with an answer.
        #[test]
        fn reading_always_ends(version in 1u8..=2, file in any::<bool>(), rest in proptest::collection::vec(any::<u8>(), 0..600)) {
            let mut bytes = Pict::new(version, [0, 0, 40, 40], file).bytes;
            bytes.extend(rest);
            let limits = Limits { max_work: 2_000_000, ..Limits::default() };
            let _ = read(&bytes, &limits, &mut |e: &Embedded| {
                Some(Decoded { width: 2, height: 2, rgba: vec![e.data.len() as u8; 16] })
            });
        }

        /// A real picture with some of its bytes changed.
        #[test]
        fn a_damaged_picture_ends_too(changes in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..8)) {
            let mut bytes = with_a_jpeg(&[(0x90, { let mut b = vec![0, 1]; b.extend(rect(0, 0, 1, 8)); b.extend(rect(0, 0, 1, 8)); b.extend(rect(0, 0, 1, 2)); b.extend([0, 0, 0xF0]); b })]);
            for (at, value) in changes {
                let at = 512 + at % (bytes.len() - 512);
                bytes[at] = value;
            }
            let _ = read(&bytes, &Limits::default(), &mut |_: &Embedded| Some(Decoded { width: 1, height: 1, rgba: vec![0; 4] }));
        }
    }
}

/// Real files, damaged thousands of times over: none may panic, hang or get a picture past the limits. The files stay out of
/// the repository, so this runs only where `BLAZE_PICT_CORPUS` names their folder:
/// `BLAZE_PICT_CORPUS=… cargo test --release -p blaze-pict -- --ignored`.
#[test]
#[ignore = "needs a folder of real PICT files in BLAZE_PICT_CORPUS"]
fn real_files_survive_damage() {
    let Some(root) = std::env::var_os("BLAZE_PICT_CORPUS") else {
        panic!("BLAZE_PICT_CORPUS isn't set");
    };
    let mut files = Vec::new();
    let mut folders = vec![std::path::PathBuf::from(root)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap().flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() => folders.push(entry.path()),
                Ok(t) if t.is_file() => files.push(entry.path()),
                _ => {}
            }
        }
    }
    files.sort();
    assert!(!files.is_empty());
    let limits = Limits {
        max_pixels: 2_000_000,
        max_work: 8_000_000,
        ..Limits::default()
    };
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (mut reads, mut drawn) = (0u32, 0u32);
    for path in &files {
        let whole = std::fs::read(path).unwrap();
        for round in 0..300 {
            let mut bytes = whole.clone();
            match round % 3 {
                // A few bytes changed, mostly near the beginning, where the sizes are.
                0 | 1 => {
                    for _ in 0..1 + next() % 6 {
                        let reach = if round % 3 == 0 {
                            bytes.len().min(1500)
                        } else {
                            bytes.len()
                        };
                        if reach > 0 {
                            let at = (next() as usize) % reach;
                            bytes[at] = next() as u8;
                        }
                    }
                }
                // Cut off somewhere.
                _ => bytes.truncate((next() as usize) % (bytes.len() + 1)),
            }
            let mut decode = |e: &Embedded| {
                let (w, h) = (
                    u32::from(e.width).clamp(1, 300),
                    u32::from(e.height).clamp(1, 300),
                );
                Some(Decoded {
                    width: w,
                    height: h,
                    rgba: vec![7; (w * h * 4) as usize],
                })
            };
            reads += 1;
            if let Ok(p) = read(&bytes, &limits, &mut decode) {
                drawn += 1;
                assert!(
                    u64::from(p.width) * u64::from(p.height) <= limits.max_pixels,
                    "{path:?}"
                );
                assert_eq!(p.rgba.len(), p.width as usize * p.height as usize * 4);
            }
        }
    }
    eprintln!(
        "{} files, {reads} damaged copies read, {drawn} of them drew something",
        files.len()
    );
}
