//! Made-up pictures, as the real ones stay out of the repository.

use crate::{
    begins_as_pict, looks_like_pict, read, read_with, Decoded, Embedded, Error, Host, Letters,
    Limits, Picture, Text,
};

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

/// For a file whose name says nothing, the beginning has to say more: a picture of version 2 goes on with its header, and one
/// of version 1 with its clip, after nothing but comments. Bytes that only happen to have the version's two bytes in the right
/// place aren't one.
#[test]
fn a_file_without_a_telling_name_has_to_begin_as_a_pict_does() {
    let clip = [vec![0, 10], rect(0, 0, 2, 16)].concat();
    for file in [true, false] {
        assert!(begins_as_pict(&one_bit(2, file)));
        // Version 1 with its clip: at once, and after a comment of each kind.
        let with_clip = Pict::new(1, [0, 0, 2, 16], file)
            .op(0x01, &clip)
            .op(0x90, &bitmap_16_by_2([0, 0, 2, 16]));
        assert!(begins_as_pict(&with_clip.end()));
        let after_comments = Pict::new(1, [0, 0, 2, 16], file)
            .op(0xA0, &[0, 130])
            .op(0xA1, &[0, 100, 0, 3, 1, 2, 3])
            .op(0x00, &[])
            .op(0x01, &clip);
        assert!(begins_as_pict(&after_comments.end()));
        // It's a PICT all the same, for whoever knows by its name that it is one, but not for a name that says nothing.
        let no_clip = one_bit(1, file);
        assert!(looks_like_pict(&no_clip) && !begins_as_pict(&no_clip));
    }
    // A clip whose size can't be, and a version 2 that goes on with something else.
    let bad_clip = Pict::new(1, [0, 0, 2, 16], true).op(0x01, &[0, 4, 0, 0, 0, 0, 0, 2, 0, 16]);
    assert!(!begins_as_pict(&bad_clip.end()));
    let mut other = one_bit(2, true);
    other[512 + 14] = 0x0D;
    assert!(!begins_as_pict(&other));
    assert!(
        !begins_as_pict(b"")
            && !begins_as_pict(&[0u8; 4096])
            && !begins_as_pict(b"#!/bin/sh\necho hello\n")
    );
    // Cut off before its clip: nobody can tell.
    assert!(!begins_as_pict(&after_cut()));
}

/// A picture of version 1 that ends in the middle of a long comment, as a sample of a file's beginning can.
fn after_cut() -> Vec<u8> {
    let mut comment = vec![0, 100, 0x20, 0];
    comment.extend([7u8; 0x2000]);
    let mut bytes = Pict::new(1, [0, 0, 2, 16], true).op(0xA1, &comment).end();
    bytes.truncate(4096);
    bytes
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

/// Text isn't drawn yet. A picture of nothing else is an error that says so, and one with a line beside it is drawn and says
/// what's missing.
#[test]
fn what_isnt_drawn_is_said() {
    let mut text = vec![0u8; 4];
    text.extend([2, b'h', b'i']);
    let only_text = Pict::new(1, [0, 0, 10, 10], true).op(0x28, &text).end();
    let err = read(&only_text, &Limits::default(), &mut no_decoder()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "a PICT with only text that couldn't be drawn"
    );
    let Error::NothingDrawn(notes) = err else {
        panic!()
    };
    assert_eq!(
        (notes.drawn_shapes, notes.texts, notes.cut_short),
        (0, 1, false)
    );
    let with_a_line = Pict::new(1, [0, 0, 10, 10], true)
        .op(0x20, &[0, 1, 0, 1, 0, 1, 0, 5])
        .op(0x28, &text)
        .end();
    let p = drawn(&with_a_line);
    assert_eq!(
        (p.notes.drawn_shapes, p.notes.texts, p.notes.shapes),
        (1, 1, 0)
    );
    assert!(p.notes.incomplete());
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
            (p.notes.bitmaps, p.notes.drawn_shapes, p.notes.cut_short),
            (1, 1, false)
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

/// The picture as rows of characters: `#` black, `.` white, and a letter for the first of red, green and blue that's strongest.
fn rows(p: &Picture) -> Vec<String> {
    (0..p.height)
        .map(|y| {
            (0..p.width)
                .map(|x| match pixel(p, x, y) {
                    BLACK => '#',
                    WHITE => '.',
                    [r, g, b] if r >= g && r >= b => 'r',
                    [_, g, b] if g >= b => 'g',
                    _ => 'b',
                })
                .collect()
        })
        .collect()
}

/// A picture of version 1 with these commands in a frame of 8 across and `height` down.
fn drawing(height: i16, commands: &[(u16, Vec<u8>)]) -> Picture {
    let mut pict = Pict::new(1, [0, 0, height, 8], true);
    for (op, data) in commands {
        pict = pict.op(*op, data);
    }
    drawn(&pict.end())
}

/// A point as a file has it: down, then across.
fn point(across: i16, down: i16) -> Vec<u8> {
    [down, across]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect()
}

fn two(a: Vec<u8>, b: Vec<u8>) -> Vec<u8> {
    [a, b].concat()
}

/// A line covers what the pen covers on its way, its end included. The pen hangs below and to the right of its point.
#[test]
fn a_line_is_as_thick_as_its_pen() {
    let level = drawing(3, &[(0x20, two(point(1, 1), point(5, 1)))]);
    assert_eq!(rows(&level), ["........", ".#####..", "........"]);
    let leaning = drawing(4, &[(0x20, two(point(0, 0), point(3, 3)))]);
    assert_eq!(
        rows(&leaning),
        ["#.......", ".#......", "..#.....", "...#...."]
    );
    // A pen of two by two, which the size's own command gives as down, then across.
    let thick = drawing(
        4,
        &[(0x07, point(2, 2)), (0x20, two(point(1, 1), point(4, 1)))],
    );
    assert_eq!(
        rows(&thick),
        ["........", ".#####..", ".#####..", "........"]
    );
    // From where the pen is: to a point, and by a short way across and down.
    let on = drawing(
        4,
        &[
            (0x22, [point(0, 0), vec![2, 0]].concat()),
            (0x23, vec![0, 3]),
            (0x21, point(7, 3)),
        ],
    );
    assert_eq!(rows(&on), ["###.....", "..#.....", "..#.....", "..######"]);
    assert_eq!(on.notes.drawn_shapes, 3);
}

/// The five things that can be done with a shape: its outline, painted with the pen's pattern, erased to the pattern behind,
/// turned over, and filled with the fill's pattern.
#[test]
fn a_rectangle_is_framed_painted_erased_inverted_and_filled() {
    let whole = rect(0, 0, 5, 8);
    let framed = drawing(5, &[(0x30, whole.clone())]);
    assert_eq!(
        rows(&framed),
        ["########", "#......#", "#......#", "#......#", "########"]
    );
    let painted = drawing(5, &[(0x31, rect(1, 1, 4, 7))]);
    assert_eq!(
        rows(&painted),
        ["........", ".######.", ".######.", ".######.", "........"]
    );
    // Painted, then its middle erased, then all of it turned over.
    let erased = drawing(
        5,
        &[
            (0x31, whole.clone()),
            (0x32, rect(1, 2, 4, 6)),
            (0x33, whole.clone()),
        ],
    );
    assert_eq!(
        rows(&erased),
        ["........", "..####..", "..####..", "..####..", "........"]
    );
    // Filled with every other pixel, and then its outline by "the same again".
    let pattern = vec![0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55];
    let filled = drawing(5, &[(0x0A, pattern), (0x34, whole), (0x38, vec![])]);
    assert_eq!(
        rows(&filled),
        ["########", "##.#.#.#", "#.#.#.##", "##.#.#.#", "########"]
    );
    assert_eq!(filled.notes.drawn_shapes, 2);
    assert!(!filled.notes.incomplete());
}

/// A pattern's set bits are the colour in front and its clear ones the colour behind. Laid on with "or", only the set ones
/// are painted.
#[test]
fn patterns_have_two_colours_and_ways_of_laying_them_on() {
    let red = vec![0xFF, 0xFF, 0, 0, 0, 0];
    let blue = vec![0, 0, 0, 0, 0xFF, 0xFF];
    let halves = vec![0xF0; 8];
    let copied = drawing(
        2,
        &[
            (0x1A, red.clone()),
            (0x1B, blue.clone()),
            (0x09, halves.clone()),
            (0x31, rect(0, 0, 2, 8)),
        ],
    );
    assert_eq!(rows(&copied), ["rrrrbbbb", "rrrrbbbb"]);
    let laid = drawing(
        2,
        &[
            (0x1A, red),
            (0x1B, blue),
            (0x09, halves),
            (0x08, vec![0, 9]),
            (0x31, rect(0, 0, 2, 8)),
        ],
    );
    assert_eq!(rows(&laid), ["rrrr....", "rrrr...."]);
    // The old numbers for colours: 205 is red and 409 blue.
    let old = drawing(
        1,
        &[
            (0x0E, vec![0, 0, 0, 205]),
            (0x31, rect(0, 0, 1, 4)),
            (0x0E, vec![0, 0, 1, 153]),
            (0x31, rect(0, 4, 1, 8)),
        ],
    );
    assert_eq!(rows(&old), ["rrrrbbbb"]);
    // A pattern that's one colour, as newer pictures have them.
    let mut green = vec![0, 2];
    green.extend([0xFF; 8]);
    green.extend([0, 0, 0xFF, 0xFF, 0, 0]);
    let one_colour = drawing(1, &[(0x14, green), (0x34, rect(0, 0, 1, 8))]);
    assert_eq!(rows(&one_colour), ["gggggggg"]);
}

/// "Highlight" before a command that turns things over makes it swap the paper's colour with the highlight's, as a selection
/// does, and leave the rest. It holds for that one command.
#[test]
fn highlighting_swaps_the_paper_for_the_highlight() {
    let whole = rect(0, 0, 1, 8);
    let p = drawing(
        1,
        &[
            (0x31, rect(0, 0, 1, 2)),
            (0x1C, vec![]),
            (0x33, whole.clone()),
        ],
    );
    assert_eq!(rows(&p), ["##bbbbbb"]);
    assert_eq!(pixel(&p, 4, 0), [181, 213, 255]);
    // The next one turns everything over again, as it wasn't asked to highlight.
    let p = drawing(
        1,
        &[
            (0x31, rect(0, 0, 1, 2)),
            (0x1C, vec![]),
            (0x33, whole.clone()),
            (0x33, whole),
        ],
    );
    assert_eq!((pixel(&p, 0, 0), pixel(&p, 4, 0)), (WHITE, [74, 42, 0]));
}

/// A pattern that's a small picture: two pixels across, red and blue, with its colour table.
#[test]
fn a_pattern_can_be_a_small_picture() {
    let mut tile = vec![0, 1];
    tile.extend([0xFF; 8]);
    tile.extend((0x8000u16 | 2).to_be_bytes());
    tile.extend(rect(0, 0, 1, 2));
    tile.extend(pixel_map(0, 8, 1));
    tile.extend(colour_table(&[[255, 0, 0], [0, 0, 255]]));
    tile.extend([0, 1]);
    let p = drawing(2, &[(0x14, tile), (0x34, rect(0, 0, 2, 8))]);
    assert_eq!(rows(&p), ["rbrbrbrb", "rbrbrbrb"]);
}

/// An oval is round: its corners are left out, it's the same from every side, and its outline has a hole.
#[test]
fn an_oval_is_round() {
    let painted = drawing(8, &[(0x51, rect(0, 0, 8, 8))]);
    let all = rows(&painted);
    assert_eq!(all[0], "..####..");
    assert_eq!(all[3], "########");
    for (i, row) in all.iter().enumerate() {
        assert_eq!(row, &all[7 - i], "the same from above and below");
        assert_eq!(
            row.chars().rev().collect::<String>(),
            *row,
            "and from left and right"
        );
    }
    let framed = rows(&drawing(8, &[(0x50, rect(0, 0, 8, 8))]));
    assert_eq!((&framed[0][..], &framed[3][..]), ("..####..", "#......#"));
    // And "the same again", erased: nothing is left.
    let gone = rows(&drawing(
        8,
        &[
            (0x51, rect(0, 0, 8, 8)),
            (0x5A, vec![]),
            (0x20, two(point(0, 0), point(0, 0))),
        ],
    ));
    assert_eq!((&gone[0][..], &gone[3][..]), ("#.......", "........"));
}

/// A rounded rectangle has its corners cut by an oval of the size that the command before it gave.
#[test]
fn a_rounded_rectangle_has_its_corners_cut() {
    let p = drawing(6, &[(0x0B, point(4, 4)), (0x41, rect(0, 0, 6, 8))]);
    let all = rows(&p);
    assert_eq!(
        (&all[0][..], &all[1][..], &all[2][..]),
        (".######.", "########", "########")
    );
    assert_eq!(all[5], all[0]);
    // With corners of no size it's a rectangle.
    assert_eq!(
        rows(&drawing(2, &[(0x41, rect(0, 0, 2, 8))])),
        ["########", "########"]
    );
}

/// A piece of an oval: from straight up, a quarter of the way round to the right.
#[test]
fn a_piece_of_pie() {
    let mut arc = rect(0, 0, 8, 8);
    arc.extend([0, 0, 0, 90]);
    let p = drawing(8, &[(0x61, arc.clone())]);
    assert_eq!(
        rows(&p),
        [
            "....##..", "....###.", "....####", "....####", "........", "........", "........",
            "........"
        ]
    );
    // The other way round from the same place: the quarter to the left.
    arc[10..12].copy_from_slice(&(-90i16).to_be_bytes());
    let left = rows(&drawing(8, &[(0x61, arc)]));
    assert_eq!(
        (&left[0][..], &left[3][..], &left[4][..]),
        ("..##....", "####....", "........")
    );
}

fn polygon(points: &[(i16, i16)]) -> Vec<u8> {
    let mut data = ((10 + points.len() * 4) as u16).to_be_bytes().to_vec();
    data.extend(rect(0, 0, 8, 8));
    for &(across, down) in points {
        data.extend(point(across, down));
    }
    data
}

/// A polygon is filled inside its outline, which closes itself: the pixels whose middles are inside, so that two polygons
/// side by side leave no gap and share no pixel. Its outline alone is the lines from point to point, and isn't closed.
#[test]
fn a_polygon_is_filled_inside_its_outline() {
    let corner = polygon(&[(0, 0), (6, 0), (0, 6)]);
    let p = drawing(6, &[(0x71, corner.clone())]);
    assert_eq!(
        rows(&p),
        ["#####...", "####....", "###.....", "##......", "#.......", "........"]
    );
    let outline = rows(&drawing(7, &[(0x70, corner)]));
    assert_eq!(outline[0], "#######.");
    assert_eq!(
        (&outline[3][..], &outline[6][..]),
        ("...#....", "#......."),
        "down the slope, and no third side"
    );
    // A square with a square hole: what's inside an even number of outlines is outside.
    let ring = polygon(&[
        (0, 0),
        (8, 0),
        (8, 4),
        (0, 4),
        (0, 0),
        (2, 1),
        (6, 1),
        (6, 3),
        (2, 3),
        (2, 1),
    ]);
    assert_eq!(
        rows(&drawing(4, &[(0x71, ring)])),
        ["########", "##....##", "##....##", "########"]
    );
}

/// A polygon without a single point is nothing, and the picture goes on after it. Reading broke off there, and a logo lost
/// its last strokes.
#[test]
fn a_polygon_without_points_doesnt_end_the_picture() {
    let p = drawing(
        1,
        &[
            (0x71, polygon(&[])),
            (0x79, vec![]),
            (0x31, rect(0, 0, 1, 2)),
        ],
    );
    assert_eq!(rows(&p), ["##......"]);
    assert!(!p.notes.cut_short);
}

/// A region of any shape: here an L, four across for two rows and then two across for two more.
fn l_shape() -> Vec<u8> {
    let rows: [i16; 13] = [0, 0, 4, 0x7FFF, 2, 2, 4, 0x7FFF, 4, 0, 2, 0x7FFF, 0x7FFF];
    let mut data = ((10 + rows.len() * 2) as u16).to_be_bytes().to_vec();
    data.extend(rect(0, 0, 4, 4));
    data.extend(rows.iter().flat_map(|v| v.to_be_bytes()));
    data
}

#[test]
fn a_region_is_painted_in_its_own_shape() {
    let p = drawing(5, &[(0x81, l_shape())]);
    assert_eq!(
        rows(&p),
        ["####....", "####....", "##......", "##......", "........"]
    );
    // Its outline, and "the same again" turned over, which leaves its inside.
    let edge = rows(&drawing(5, &[(0x80, l_shape())]));
    assert_eq!(
        edge,
        ["####....", "####....", "##......", "##......", "........"],
        "too thin to have an inside"
    );
    let twice = drawing(5, &[(0x81, l_shape()), (0x8B, vec![])]);
    assert!(rows(&twice).iter().all(|row| row == "........"));
    // A region that's only its rectangle.
    let mut plain = vec![0, 10];
    plain.extend(rect(1, 1, 3, 5));
    assert_eq!(
        rows(&drawing(4, &[(0x81, plain)])),
        ["........", ".####...", ".####...", "........"]
    );
}

/// The clip can be any shape too, and everything after it is cut to it: shapes and lines.
#[test]
fn a_clip_of_any_shape_cuts_what_is_drawn() {
    let p = drawing(5, &[(0x01, l_shape()), (0x31, rect(0, 0, 5, 8))]);
    assert_eq!(
        rows(&p),
        ["####....", "####....", "##......", "##......", "........"]
    );
    assert!(!p.notes.simplified);
    let line = drawing(
        5,
        &[(0x01, l_shape()), (0x20, two(point(0, 3), point(7, 3)))],
    );
    assert_eq!(rows(&line)[3], "##......");
    // A clip that's a rectangle, and then the whole picture again.
    let mut half = vec![0, 10];
    half.extend(rect(0, 0, 5, 4));
    let mut all = vec![0, 10];
    all.extend(rect(0, 0, 5, 8));
    let p = drawing(
        5,
        &[
            (0x01, half),
            (0x31, rect(0, 0, 1, 8)),
            (0x01, all),
            (0x31, rect(2, 0, 3, 8)),
        ],
    );
    assert_eq!(
        (&rows(&p)[0][..], &rows(&p)[2][..]),
        ("####....", "########")
    );
}

/// A bitmap is cut to shapes as well: to its own, which some of its commands carry, and to the clip's.
#[test]
fn a_bitmap_is_cut_to_a_shape() {
    // Eight by five, all black, with the L as its own shape.
    let black = |op: u16, shape: Option<Vec<u8>>| {
        let mut data = vec![0, 1];
        data.extend(rect(0, 0, 5, 8));
        data.extend(rect(0, 0, 5, 8));
        data.extend(rect(0, 0, 5, 8));
        data.extend([0, 0]);
        data.extend(shape.unwrap_or_default());
        data.extend([0xFF; 5]);
        (op, data)
    };
    let own = drawing(5, &[black(0x91, Some(l_shape()))]);
    assert_eq!(
        rows(&own),
        ["####....", "####....", "##......", "##......", "........"]
    );
    assert!(!own.notes.simplified);
    let clipped = drawing(5, &[(0x01, l_shape()), black(0x90, None)]);
    assert_eq!(rows(&clipped), rows(&own));
    // Both at once: what's in the L and in a rectangle that's the right half of it.
    let mut right = vec![0, 10];
    right.extend(rect(0, 1, 5, 8));
    let both = drawing(5, &[(0x01, l_shape()), black(0x91, Some(right))]);
    assert_eq!(
        rows(&both),
        [".###....", ".###....", ".#......", ".#......", "........"]
    );
}

/// Drawing programs set a pen mode that's in no book, 23, for what only a PostScript printer should draw. QuickDraw drew
/// nothing with it, and neither does this.
#[test]
fn the_pen_mode_for_printers_draws_nothing() {
    let p = drawing(
        2,
        &[
            (0x31, rect(0, 0, 1, 2)),
            (0x08, vec![0, 23]),
            (0x20, two(point(0, 1), point(7, 1))),
            (0x31, rect(0, 4, 2, 8)),
        ],
    );
    assert_eq!(rows(&p), ["##......", "........"]);
    assert!(!p.notes.simplified);
    // A mode nobody knows is drawn as a copy, and that's said.
    let p = drawing(1, &[(0x08, vec![0, 77]), (0x31, rect(0, 0, 1, 2))]);
    assert_eq!(rows(&p), ["##......"]);
    assert!(p.notes.simplified);
}

/// The origin moves everything that comes after it.
#[test]
fn the_origin_moves_what_comes_after() {
    let p = drawing(
        3,
        &[(0x0C, vec![0, 100, 0, 50]), (0x31, rect(50, 101, 52, 104))],
    );
    assert_eq!(rows(&p), [".###....", ".###....", "........"]);
}

/// A pen of no size draws nothing, which some programs use to hide what a printer draws better. A picture of nothing else
/// has nothing in it.
#[test]
fn a_pen_of_no_size_draws_nothing() {
    let hidden = Pict::new(1, [0, 0, 4, 8], true)
        .op(0x07, &point(0, 0))
        .op(0x20, &two(point(0, 0), point(5, 0)))
        .op(0x30, &rect(0, 0, 4, 8));
    let Err(Error::NothingDrawn(notes)) =
        read(&hidden.end(), &Limits::default(), &mut no_decoder())
    else {
        panic!()
    };
    assert_eq!(notes.drawn_shapes, 0);
    // Painting needs no pen.
    let p = drawing(1, &[(0x07, point(0, 0)), (0x31, rect(0, 0, 1, 2))]);
    assert_eq!(rows(&p), ["##......"]);
}

/// A shape may be as large as a file likes, and a file may have thousands of them: it costs what shows, and what shows is
/// counted.
#[test]
fn shapes_cost_what_shows_of_them() {
    let everything = rect(-30000, -30000, 30000, 30000);
    let mut pict = Pict::new(1, [0, 0, 100, 100], true);
    for _ in 0..200 {
        pict = pict
            .op(0x31, &everything)
            .op(0x51, &everything)
            .op(0x20, &two(point(-30000, -30000), point(30000, 30000)));
    }
    let bytes = pict.end();
    let p = drawn(&bytes);
    assert!(!p.notes.cut_short);
    assert_eq!(pixel(&p, 50, 50), BLACK);
    let small = Limits {
        max_work: 100_000,
        ..Limits::default()
    };
    let p = read(&bytes, &small, &mut no_decoder()).unwrap();
    assert!(
        p.notes.cut_short && p.notes.drawn_shapes < 40,
        "{:?}",
        p.notes
    );
}

/// What doesn't show is work too, and is counted: a line beside the picture still goes through its rows, a thin oval has rows
/// with nothing in them, and "the same again" brings back a region of thousands of bands for no bytes at all.
#[test]
fn what_doesnt_show_is_counted_too() {
    let small = Limits {
        max_work: 200_000,
        ..Limits::default()
    };
    let tall = |commands: Vec<(u16, Vec<u8>)>| {
        let mut pict = Pict::new(1, [0, 0, 20000, 8], true).op(0x31, &rect(0, 0, 1, 1));
        for (op, data) in &commands {
            pict = pict.op(*op, data);
        }
        read(&pict.end(), &small, &mut no_decoder()).unwrap().notes
    };
    let beside = two(point(-100, 0), point(-100, 20000));
    assert!(
        tall(vec![(0x20, beside); 300]).cut_short,
        "lines beside the picture"
    );
    assert!(
        tall(vec![(0x51, rect(0, 0, 20000, 2)); 300]).cut_short,
        "ovals too thin to have a middle"
    );
    // Two thousand bands below the picture, painted again three thousand times.
    let mut numbers: Vec<i16> = Vec::new();
    for band in 0..2000i16 {
        numbers.extend([20001 + band, band % 7, 100 + band % 5, 0x7FFF]);
    }
    numbers.push(0x7FFF);
    let mut below = ((10 + numbers.len() * 2) as u16).to_be_bytes().to_vec();
    below.extend(rect(20001, 0, 22001, 200));
    below.extend(numbers.iter().flat_map(|v| v.to_be_bytes()));
    let mut again = vec![(0x81, below)];
    again.extend(vec![(0x89, vec![]); 3000]);
    assert!(tall(again).cut_short, "a region painted again and again");
}

/// A region can ask for far more than its bytes: thousands of columns in its first row, and one more change in every row
/// after it. It isn't kept then, and nothing is drawn of it.
#[test]
fn a_region_that_asks_for_too_much_isnt_kept() {
    let mut numbers: Vec<i16> = vec![0];
    numbers.extend(0..12000);
    numbers.push(0x7FFF);
    for y in 1..4000i16 {
        numbers.extend([y, 20000, 20001 + y, 0x7FFF]);
    }
    numbers.push(0x7FFF);
    let mut data = ((10 + numbers.len() * 2) as u16).to_be_bytes().to_vec();
    data.extend(rect(0, 0, 4000, 12000));
    data.extend(numbers.iter().flat_map(|v| v.to_be_bytes()));
    let p = drawing(
        2,
        &[
            (0x31, rect(0, 0, 1, 1)),
            (0x81, data.clone()),
            (0x01, data),
            (0x31, rect(1, 0, 2, 8)),
        ],
    );
    assert!(p.notes.simplified);
    assert_eq!(rows(&p), ["#.......", "########"]);
}

/// The made-up pictures of the tests in blaze-decode and blaze-app-core, byte for byte: text alone, and text before a bitmap.
#[test]
fn the_other_crates_made_up_pictures() {
    let mut text_only = vec![0u8; 512];
    text_only.extend([0, 0, 0, 0, 0, 0, 0, 10, 0, 10, 0x11, 0x01]);
    text_only.extend([0x28, 0, 0, 0, 0, 2, b'h', b'i', 0xFF]);
    let err = read(&text_only, &Limits::default(), &mut no_decoder()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "a PICT with only text that couldn't be drawn"
    );
    let mut with_bitmap = vec![0u8; 512];
    with_bitmap.extend([0, 0, 0, 0, 0, 0, 0, 2, 0, 16, 0x11, 0x01]);
    with_bitmap.extend([0x28, 0, 0, 0, 0, 2, b'h', b'i']);
    with_bitmap.extend([0x90, 0, 2]);
    for _ in 0..3 {
        with_bitmap.extend([0, 0, 0, 0, 0, 2, 0, 16]);
    }
    with_bitmap.extend([0, 0, 0xFF, 0x00, 0x00, 0xFF, 0xFF]);
    let p = drawn(&with_bitmap);
    assert_eq!((p.width, p.height), (16, 2));
    assert_eq!((p.notes.texts, p.notes.shapes, p.notes.bitmaps), (1, 0, 1));
}

/// A host that draws every letter as a block two pixels wide and three high, standing on the baseline, and keeps what it
/// was asked for.
#[derive(Default)]
struct Blocks {
    asked: Vec<(String, String, i16, f32, u8)>,
    /// What it makes of a picture in another format.
    picture: Option<Decoded>,
    /// Draws no run at all, or hands back a box that doesn't hold together.
    refuses: bool,
    broken: bool,
}

impl Host for Blocks {
    fn picture(&mut self, _: &Embedded) -> Option<Decoded> {
        self.picture.clone()
    }
    fn draws_text(&self) -> bool {
        true
    }
    fn letters(&mut self, text: &Text) -> Option<Letters> {
        let style = [
            text.bold,
            text.italic,
            text.underline,
            text.outline,
            text.shadow,
            text.condensed,
            text.extended,
        ];
        let bits = style
            .iter()
            .enumerate()
            .map(|(i, on)| u8::from(*on) << i)
            .sum();
        self.asked.push((
            text.words.to_string(),
            text.font.to_string(),
            text.font_number,
            text.size,
            bits,
        ));
        if self.refuses {
            return None;
        }
        let width = text.words.chars().count() as u32 * 2;
        let cover = vec![255; if self.broken { 5 } else { width as usize * 3 }];
        Some(Letters {
            width,
            height: 3,
            left: 0,
            top: -3,
            cover,
        })
    }
}

/// A picture of version 1, 8 across, read with a host.
fn lettered(height: i16, commands: &[(u16, Vec<u8>)], host: &mut Blocks) -> Result<Picture, Error> {
    let mut pict = Pict::new(1, [0, 0, height, 8], true);
    for (op, data) in commands {
        pict = pict.op(*op, data);
    }
    read_with(&pict.end(), &Limits::default(), host)
}

/// Text at a place of its own: the place, how many bytes, and the bytes.
fn text_at(across: i16, down: i16, words: &[u8]) -> (u16, Vec<u8>) {
    (
        0x28,
        [point(across, down), vec![words.len() as u8], words.to_vec()].concat(),
    )
}

/// Text is drawn by the host, which has the fonts, and laid on where the run begins: its letters stand on that row.
#[test]
fn text_is_drawn_by_the_host_where_it_begins() {
    let mut host = Blocks::default();
    let p = lettered(5, &[text_at(1, 4, b"ab")], &mut host).unwrap();
    assert_eq!(
        rows(&p),
        ["........", ".####...", ".####...", ".####...", "........"]
    );
    assert_eq!((p.notes.drawn_texts, p.notes.texts), (1, 0));
    assert!(!p.notes.incomplete());
    // The Mac's own font and size, as nothing else was said.
    assert_eq!(
        host.asked,
        [("ab".to_string(), "Chicago".to_string(), 0, 12.0, 0)]
    );
}

/// The next run may say only how far it is from where the last one began: to the right, down, or both.
#[test]
fn the_next_run_says_how_far_it_is_from_the_last() {
    let mut host = Blocks::default();
    let commands = [
        text_at(0, 3, b"a"),
        (0x29, vec![4, 1, b'b']),
        (0x2A, vec![3, 1, b'c']),
        (0x2B, vec![2, 3, 1, b'd']),
    ];
    let p = lettered(9, &commands, &mut host).unwrap();
    let expected = [
        "##..##..", "##..##..", "##..##..", // a at 0, b four to the right of it
        "....##..", "....##..", "....##..", // c three below b
        "......##", "......##", "......##", // d two to the right of c and three below
    ];
    assert_eq!(rows(&p), expected);
    assert_eq!(p.notes.drawn_texts, 4);
}

/// The font by its name, where the picture says it or the number is an old Mac's own, and the size and the style.
#[test]
fn the_font_its_size_and_its_style_go_to_the_host() {
    let mut name = vec![0, 11, 0, 200, 8];
    name.extend(b"Palatino");
    let commands = [
        (0x2C, name),
        (0x03, vec![0, 200]),
        (0x0D, vec![0, 24]),
        (0x04, vec![3]),
        text_at(0, 3, b"x"),
        (0x03, vec![0, 20]),
        (0x04, vec![4 | 64]),
        text_at(0, 3, b"y"),
        (0x03, vec![3, 231]),
        text_at(0, 3, b"z"),
    ];
    let mut host = Blocks::default();
    lettered(4, &commands, &mut host).unwrap();
    let asked: Vec<_> = host
        .asked
        .iter()
        .map(|(words, font, number, size, style)| (&words[..], &font[..], *number, *size, *style))
        .collect();
    assert_eq!(
        asked,
        [
            ("x", "Palatino", 200, 24.0, 0b11),
            ("y", "Times", 20, 24.0, 0b100_0100),
            ("z", "", 999, 24.0, 0b100_0100)
        ]
    );
}

/// Text is as large as the picture is drawn: twice its size in points when a scan makes the picture twice as fine.
#[test]
fn text_is_as_large_as_the_picture_is_drawn() {
    let mut host = Blocks::default();
    let fine = Pict::new(1, [0, 0, 1, 8], true)
        .op(0x90, &bitmap_16_by_2([0, 0, 1, 8]))
        .op(0x0D, &[0, 10]);
    let (op, data) = text_at(0, 1, b"a");
    let p = read_with(&fine.op(op, &data).end(), &Limits::default(), &mut host).unwrap();
    assert_eq!((p.width, p.height), (16, 2));
    assert_eq!(host.asked[0].3, 20.0);
}

#[test]
fn text_is_read_from_mac_roman() {
    let mut host = Blocks::default();
    lettered(
        4,
        &[text_at(
            0,
            3,
            &[0x8E, b't', 0x8E, b' ', 0xD2, 0xA5, 0xD3, 0x0D],
        )],
        &mut host,
    )
    .unwrap();
    assert_eq!(host.asked[0].0, "été “•” ");
    // A run of nothing but spaces is nothing: not asked for, and not missing.
    let mut host = Blocks::default();
    let p = lettered(
        4,
        &[(0x31, rect(0, 0, 1, 1)), text_at(0, 3, b"  \r")],
        &mut host,
    )
    .unwrap();
    assert!(host.asked.is_empty() && !p.notes.incomplete());
}

/// Text has the colour in front. Its own ways of drawing: turned over, in the colour behind, and the one for printers only.
#[test]
fn text_takes_the_colour_in_front_and_its_own_modes() {
    let red = vec![0xFF, 0xFF, 0, 0, 0, 0];
    let blue = vec![0, 0, 0, 0, 0xFF, 0xFF];
    let mut host = Blocks::default();
    let coloured = lettered(3, &[(0x1A, red), text_at(0, 3, b"a")], &mut host).unwrap();
    assert_eq!(rows(&coloured)[0], "rr......");
    // Turned over: white on what was painted black, black on the paper.
    let over = lettered(
        3,
        &[
            (0x31, rect(0, 0, 3, 2)),
            (0x05, vec![0, 2]),
            text_at(0, 3, b"ab"),
        ],
        &mut host,
    )
    .unwrap();
    assert_eq!(rows(&over)[0], "..##....");
    let behind = lettered(
        3,
        &[
            (0x31, rect(0, 0, 3, 8)),
            (0x1B, blue),
            (0x05, vec![0, 3]),
            text_at(0, 3, b"a"),
        ],
        &mut host,
    )
    .unwrap();
    assert_eq!(rows(&behind)[0], "bb######");
    let asked = host.asked.len();
    let hidden = lettered(
        3,
        &[
            (0x31, rect(0, 0, 1, 1)),
            (0x05, vec![0, 23]),
            text_at(2, 3, b"a"),
        ],
        &mut host,
    )
    .unwrap();
    assert_eq!(rows(&hidden)[0], "#.......");
    assert!(host.asked.len() == asked && !hidden.notes.incomplete());
}

/// Text is cut to the clip like everything else, also to a clip that's no rectangle.
#[test]
fn text_is_cut_to_the_clip() {
    let mut host = Blocks::default();
    let p = lettered(5, &[(0x01, l_shape()), text_at(1, 3, b"abc")], &mut host).unwrap();
    assert_eq!(
        rows(&p),
        [".###....", ".###....", ".#......", "........", "........"]
    );
}

/// What the host doesn't draw is counted, and a picture of nothing else is no picture. A host can also hand back a box that
/// doesn't hold together: that's a run it didn't draw.
#[test]
fn text_that_isnt_drawn_is_counted() {
    let only_text = [text_at(0, 3, b"ab")];
    for mut host in [
        Blocks {
            refuses: true,
            ..Blocks::default()
        },
        Blocks {
            broken: true,
            ..Blocks::default()
        },
    ] {
        let Err(Error::NothingDrawn(notes)) = lettered(4, &only_text, &mut host) else {
            panic!()
        };
        assert_eq!(
            (notes.texts, notes.drawn_texts, host.asked.len()),
            (1, 0, 1)
        );
        let beside = lettered(
            4,
            &[(0x31, rect(0, 0, 1, 1)), text_at(0, 3, b"ab")],
            &mut host,
        )
        .unwrap();
        assert!(beside.notes.incomplete());
    }
    // Whoever reads without a host for text gets no memory for a picture of nothing else.
    let bytes = Pict::new(1, [0, 0, 30000, 30000], true)
        .op(0x28, &only_text[0].1)
        .end();
    let err = read(&bytes, &Limits::default(), &mut no_decoder()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "a PICT with only text that couldn't be drawn"
    );
}

/// Each run is the host's work, which nobody here can count. So only so many are asked for.
#[test]
fn only_so_many_runs_are_asked_for() {
    let mut host = Blocks::default();
    let mut pict = Pict::new(1, [0, 0, 4, 8], true);
    for _ in 0..5 {
        let (op, data) = text_at(0, 3, b"a");
        pict = pict.op(op, &data);
    }
    let limits = Limits {
        max_texts: 2,
        ..Limits::default()
    };
    let p = read_with(&pict.end(), &limits, &mut host).unwrap();
    assert_eq!(
        (host.asked.len(), p.notes.drawn_texts, p.notes.texts),
        (2, 2, 3)
    );
}

/// The note that a Mac without QuickTime wrote in place of a picture isn't asked for once the picture is drawn. Where nobody
/// could read the picture, the note is what there is.
#[test]
fn the_note_in_place_of_a_picture_isnt_asked_for() {
    let bytes = with_a_jpeg(&[text_at(0, 1, b"QuickTime and a decompressor are needed")]);
    let mut host = Blocks {
        picture: Some(Decoded {
            width: 1,
            height: 1,
            rgba: vec![9, 9, 9, 255],
        }),
        ..Blocks::default()
    };
    let p = read_with(&bytes, &Limits::default(), &mut host).unwrap();
    assert!(host.asked.is_empty() && !p.notes.incomplete());
    let mut host = Blocks::default();
    let p = read_with(&bytes, &Limits::default(), &mut host).unwrap();
    assert_eq!(
        (host.asked.len(), p.notes.drawn_texts, p.notes.unread.len()),
        (1, 1, 1)
    );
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
    // And each of them is known by its first 8 KB, as a file without an ending has to be. (One of the collection isn't a PICT.)
    let known = |path: &std::path::PathBuf| {
        let whole = std::fs::read(path).unwrap();
        begins_as_pict(&whole[..whole.len().min(8192)])
    };
    let unknown: Vec<_> = files
        .iter()
        .filter(|path| !known(path))
        .filter_map(|p| p.file_name())
        .collect();
    eprintln!(
        "{} of {} aren't known by their beginnings: {unknown:?}",
        unknown.len(),
        files.len()
    );
    assert!(unknown.len() <= 1, "{unknown:?}");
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

/// A polygon's row costs what sorting its crossings costs, whatever shows of it. A zigzag of thousands of points from
/// the top to the bottom and back has every side in every row: 50 of 16,000 points over a picture of 8,000 rows took
/// ten seconds, as only the slivers they paint were counted (found by the attack tests, 2027-01-02).
#[test]
fn a_polygons_rows_cost_what_sorting_them_costs() {
    let zigzag = |points: usize, across: i16, down: i16| {
        let mut data = ((10 + points * 4) as u16).to_be_bytes().to_vec();
        data.extend(rect(0, 0, down, across));
        for n in 0..points {
            let x = (n * across as usize / points) as i16;
            data.extend(point(x, if n % 2 == 0 { 0 } else { down }));
        }
        data
    };
    // Two thousand sides in each of 400 rows.
    let bytes = Pict::new(1, [0, 0, 400, 2000], true)
        .op(0x71, &zigzag(2000, 2000, 400))
        .end();
    let limits = Limits {
        max_work: 2_000_000,
        ..Limits::default()
    };
    let p = read(&bytes, &limits, &mut no_decoder()).unwrap();
    assert!(p.notes.cut_short, "{:?}", p.notes);
    // Its first rows are drawn, and its last aren't.
    let row_has_ink = |y: u32| (0..p.width).any(|x| pixel(&p, x, y) == BLACK);
    assert!(row_has_ink(2) && !row_has_ink(p.height - 3));
    // The same room is plenty for polygons of a few sides over all the rows: what they cost is what they paint.
    let mut many = Pict::new(1, [0, 0, 400, 2000], true);
    for n in 0..40i16 {
        let mut star = 26u16.to_be_bytes().to_vec();
        star.extend(rect(0, 0, 400, 2000));
        for (x, y) in [(n, 0), (n + 40, 390), (n + 80, 10), (n + 120, 399)] {
            star.extend(point(x, y));
        }
        many = many.op(0x71, &star);
    }
    let p = read(&many.end(), &limits, &mut no_decoder()).unwrap();
    assert!(!p.notes.cut_short, "{:?}", p.notes);
    assert_eq!(p.notes.drawn_shapes, 40);
}

/// A run of text costs what its letters' picture has, whether it shows or not. The host has drawn it by then, and that
/// work is the file's doing: thousands of runs of huge letters beside the picture cost nothing, as only what shows was
/// counted (found while repairing what the attack tests found, 2027-01-02).
#[test]
fn a_run_of_text_costs_its_letters_whether_they_show_or_not() {
    /// Draws every run as a picture of a thousand by a thousand, and counts how often it's asked.
    struct Large(u32);
    impl Host for Large {
        fn picture(&mut self, _: &Embedded) -> Option<Decoded> {
            None
        }
        fn draws_text(&self) -> bool {
            true
        }
        fn letters(&mut self, _: &Text) -> Option<Letters> {
            self.0 += 1;
            Some(Letters {
                width: 1000,
                height: 1000,
                left: 0,
                top: 0,
                cover: vec![255; 1_000_000],
            })
        }
    }
    let far = |across: i16, down: i16| {
        let mut pict = Pict::new(1, [0, 0, 8, 8], true).op(0x31, &rect(0, 0, 1, 1));
        for _ in 0..500 {
            let (op, data) = text_at(across, down, b"far away");
            pict = pict.op(op, &data);
        }
        pict.end()
    };
    let limits = Limits {
        max_work: 40_000_000,
        ..Limits::default()
    };
    // Beside the picture, and in it: the same work for the host.
    for (across, down) in [(20_000, 20_000), (0, 0)] {
        let mut host = Large(0);
        let p = read_with(&far(across, down), &limits, &mut host).unwrap();
        assert!(p.notes.cut_short, "at {across}, {down}: {:?}", p.notes);
        assert!(host.0 <= 11, "at {across}, {down}: asked {} times", host.0);
    }
    // A page of ordinary text is far from that: two thousand runs of sixty letters, as `Blocks` draws them.
    let mut pict = Pict::new(1, [0, 0, 8, 8], true);
    for _ in 0..2000 {
        let (op, data) = text_at(0, 4, &[b'a'; 60]);
        pict = pict.op(op, &data);
    }
    let mut host = Blocks::default();
    let p = read_with(&pict.end(), &limits, &mut host).unwrap();
    assert!(!p.notes.cut_short);
    assert_eq!((p.notes.drawn_texts, host.asked.len()), (2000, 2000));
}

/// A picture in another format costs what the host decoded of it, whatever shows: twelve times its pixels, as decoding
/// the slowest kind takes that much longer than painting. Hundreds of large pictures, each drawn into one pixel, were
/// counted as what was laid on and no more (found while repairing what the attack tests found, 2027-01-02).
#[test]
fn a_picture_inside_costs_what_was_decoded_of_it() {
    /// Decodes every picture as a thousand by a thousand, and counts how often it's asked.
    struct Decoder(u32);
    impl Host for Decoder {
        fn picture(&mut self, _: &Embedded) -> Option<Decoded> {
            self.0 += 1;
            Some(Decoded {
                width: 1000,
                height: 1000,
                rgba: vec![128; 4_000_000],
            })
        }
    }
    // QuickTime's command for a picture of `size` in its own format, drawn into `to`.
    let inside = |size: (u16, u16), to: [i16; 4]| {
        let mut q = vec![0u8, 0];
        for m in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
            q.extend(m.to_be_bytes());
        }
        q.extend([0u8; 4]);
        q.extend(rect(0, 0, 0, 0));
        q.extend([0, 0]);
        q.extend(rect(to[0], to[1], to[2], to[3]));
        q.extend([0u8; 8]);
        let mut about = 86u32.to_be_bytes().to_vec();
        about.extend(b"jpeg");
        about.resize(32, 0);
        about.extend(size.0.to_be_bytes());
        about.extend(size.1.to_be_bytes());
        about.resize(44, 0);
        about.extend(5u32.to_be_bytes());
        about.resize(82, 0);
        about.extend(24u16.to_be_bytes());
        about.resize(86, 0);
        q.extend(about);
        q.extend(b"\xFF\xD8abc");
        let mut data = (q.len() as u32).to_be_bytes().to_vec();
        data.extend(q);
        data
    };
    let limits = Limits {
        max_work: 80_000_000,
        ..Limits::default()
    };
    // 300 of them, each into the one pixel at the top left of a picture of 100 by 100.
    let mut pict = Pict::new(2, [0, 0, 100, 100], true).op(0x31, &rect(50, 50, 60, 60));
    for _ in 0..300 {
        pict = pict.op(0x8200, &inside((1000, 1000), [0, 0, 1, 1]));
    }
    let mut host = Decoder(0);
    let p = read_with(&pict.end(), &limits, &mut host).unwrap();
    assert!(p.notes.cut_short, "{:?}", p.notes);
    assert!(host.0 <= 7, "the host decoded {} pictures", host.0);
    // A picture made of a few is far from that.
    let mut pict = Pict::new(2, [0, 0, 100, 100], true);
    for band in 0..4i16 {
        pict = pict.op(
            0x8200,
            &inside((1000, 1000), [band * 25, 0, band * 25 + 25, 100]),
        );
    }
    let mut host = Decoder(0);
    let p = read_with(&pict.end(), &limits, &mut host).unwrap();
    assert!(!p.notes.cut_short);
    assert_eq!((p.notes.embedded, host.0), (4, 4));
}

/// A picture of version 1 with this frame and these commands, as bytes.
fn small_file(width: i16, height: i16, commands: &[u8]) -> Vec<u8> {
    let mut file = vec![0u8; 514];
    for side in [0, 0, height, width] {
        file.extend(side.to_be_bytes());
    }
    file.extend([0x11, 0x01]);
    file.extend(commands);
    file.push(0xFF);
    file
}

/// Files of a few hundred bytes that ask for as much work as a file may, each in another way (after the second
/// review, 2027-01-02). With its name, each file.
fn files_that_ask_for_the_most() -> Vec<(&'static str, Vec<u8>)> {
    let (w, h) = (8000i16, 8000i16);
    let all = rect(0, 0, h, w);
    let angles = |a: i16, b: i16| [a.to_be_bytes(), b.to_be_bytes()].concat();
    let mut files = Vec::new();
    let mut add =
        |name: &'static str, commands: Vec<u8>| files.push((name, small_file(w, h, &commands)));
    // A piece of a pie that's one degree wide, again and again, and one that's half of it.
    for (name, sweep) in [("thin pieces of a pie", 1), ("halves of a pie", 180)] {
        let again = [&[0x69][..], &angles(90, sweep)].concat().repeat(20);
        add(
            name,
            [&[0x61][..], &all, &angles(0, sweep), &again].concat(),
        );
    }
    for (name, sweep) in [("thin arcs", 1), ("half arcs", 180)] {
        let again = [&[0x68][..], &angles(90, sweep)].concat().repeat(20);
        add(
            name,
            [&[0x60][..], &all, &angles(0, sweep), &again].concat(),
        );
    }
    add(
        "rectangles",
        [&[0x31][..], &all, &[0x39].repeat(20)].concat(),
    );
    // In a way that mixes the colours.
    add(
        "mixed rectangles",
        [&[0x08, 0, 32][..], &[0x31][..], &all, &[0x39].repeat(20)].concat(),
    );
    add("ovals", [&[0x51][..], &all, &[0x59].repeat(20)].concat());
    add(
        "rounded rectangles",
        [
            &[0x0B, 0x1F, 0x40, 0x1F, 0x40, 0x41][..],
            &all,
            &[0x49].repeat(20),
        ]
        .concat(),
    );
    // A pen of 1 by 1 along the whole picture.
    add(
        "lines",
        [&[0x20][..], &rect(0, 0, h, w)].concat().repeat(50_000),
    );
    add(
        "outlines of ovals",
        [&[0x50][..], &all, &[0x58].repeat(900_000)].concat(),
    );
    // A region with thousands of columns that holds for every row: its outline, and all of it.
    let columns: Vec<i16> = (0..8000).collect();
    let mut rows: Vec<u8> = Vec::new();
    rows.extend(0i16.to_be_bytes());
    columns.iter().for_each(|c| rows.extend(c.to_be_bytes()));
    rows.extend(0x7FFFi16.to_be_bytes());
    rows.extend(h.to_be_bytes());
    columns.iter().for_each(|c| rows.extend(c.to_be_bytes()));
    rows.extend([0x7F, 0xFF, 0x7F, 0xFF]);
    let size = (10 + rows.len()) as u16;
    for (name, verb) in [("outlines of a comb", 0u8), ("painted combs", 1)] {
        let again = [0x88 | verb].repeat(100);
        add(
            name,
            [&[0x80 | verb][..], &size.to_be_bytes(), &all, &rows, &again].concat(),
        );
    }
    // The same as what nothing is drawn outside of, and rectangles through it.
    let clip = [&[0x01][..], &size.to_be_bytes(), &all, &rows].concat();
    add(
        "rectangles through a comb",
        [&clip[..], &[0x31], &all, &[0x39].repeat(50)].concat(),
    );
    // And lines through it: each row of a line is a pixel, and the comb has 4,000 teeth to look through for it.
    let lines = [&[0x20][..], &rect(0, 0, h, w)].concat().repeat(50_000);
    add("lines through a comb", [&clip[..], &lines[..]].concat());
    let zigzag: Vec<u8> = (0..8000i16)
        .flat_map(|n| {
            [if n % 2 == 0 { 0 } else { h }, n]
                .map(|v| v.to_be_bytes())
                .concat()
        })
        .collect();
    let size = (10 + zigzag.len()) as u16;
    for (name, verb) in [("outlines of a zigzag", 0u8), ("painted zigzags", 1)] {
        let again = [0x78 | verb].repeat(50);
        add(
            name,
            [
                &[0x70 | verb][..],
                &size.to_be_bytes(),
                &all,
                &zigzag,
                &again,
            ]
            .concat(),
        );
    }
    // Three rectangles that mix, which is most of what the pixels may cost, and then outlines for the rest.
    let mixed = [&[0x08, 0, 32][..], &[0x31][..], &all, &[0x39, 0x39]].concat();
    let outlines = [&[0x50][..], &all, &[0x58].repeat(100_000)].concat();
    add(
        "mixed rectangles, then outlines",
        [mixed, outlines].concat(),
    );
    // A bitmap of the thinnest row, stretched over everything.
    let mut bits = vec![0x90u8, 0, 2];
    bits.extend(rect(0, 0, 1, 16));
    bits.extend(rect(0, 0, 1, 16));
    bits.extend(rect(0, 0, h, w));
    bits.extend([0, 0, 0xAA, 0xAA]);
    add(
        "stretched bitmaps",
        [&[0x31][..], &rect(0, 0, 1, 1), &bits.repeat(50)].concat(),
    );
    files
}

/// A comb: a region of `teeth` columns, each a pixel wide with a pixel between, over rows 0 to `height`. As the bytes
/// of a region, with its size before them.
fn comb(teeth: i16, height: i16) -> Vec<u8> {
    let mut rows: Vec<u8> = Vec::new();
    for down in [0, height] {
        rows.extend(down.to_be_bytes());
        (0..2 * teeth).for_each(|column| rows.extend(column.to_be_bytes()));
        rows.extend(0x7FFFi16.to_be_bytes());
    }
    rows.extend(0x7FFFi16.to_be_bytes());
    let mut region = ((10 + rows.len()) as u16).to_be_bytes().to_vec();
    region.extend(rect(0, 0, height, 2 * teeth));
    region.extend(rows);
    region
}

/// A unit of work is about the same work, whatever it's spent on: what takes long is charged for it. Each of these
/// was drawn several times as often before it was cut short, and took three to five times as long as rectangles
/// for the same count (the second review, 2027-01-02). In small: 1,000 by 1,000 with 8 million of work is 8,000 by
/// 8,000 with all of it.
#[test]
fn what_takes_long_is_charged_for_it() {
    let limits = Limits {
        max_work: 8_000_000,
        ..Limits::default()
    };
    let drawn = |commands: Vec<u8>| {
        let file = small_file(1000, 1000, &commands);
        let picture = read(&file, &limits, &mut no_decoder()).unwrap();
        assert!(picture.notes.cut_short);
        picture.notes.drawn_shapes
    };
    let all = rect(0, 0, 1000, 1000);
    let angles = |a: i16, b: i16| [a.to_be_bytes(), b.to_be_bytes()].concat();
    // Every pixel of a piece of a pie is asked for its angle: 7 of them before.
    let again = [&[0x69][..], &angles(90, 180)].concat().repeat(20);
    let pies = drawn([&[0x61][..], &all, &angles(0, 180), &again].concat());
    assert!(pies <= 2, "{pies} halves of a pie");
    // A line from corner to corner is a thousand spans of one pixel: 2,666 of them before.
    let lines = drawn([&[0x20][..], &all].concat().repeat(5000));
    assert!((300..=1000).contains(&lines), "{lines} lines");
    // The outline of an oval is two such spans in every row: 1,280 before.
    let ovals = drawn([&[0x50][..], &all, &[0x58].repeat(5000)].concat());
    assert!((150..=500).contains(&ovals), "{ovals} outlines of ovals");
    // A comb of 500 teeth is 500 spans in every row, painted or as its outline: 8 before, each.
    for verb in [0u8, 1] {
        let combs = drawn(
            [
                &[0x80 | verb][..],
                &comb(500, 1000),
                &[0x88 | verb].repeat(50),
            ]
            .concat(),
        );
        assert!(combs <= 2, "{combs} combs, painted as {verb}");
    }
    // And so is a rectangle behind such a comb: 8 before.
    let behind = drawn(
        [
            &[0x01][..],
            &comb(500, 1000),
            &[0x31],
            &all,
            &[0x39].repeat(50),
        ]
        .concat(),
    );
    assert!(behind <= 2, "{behind} rectangles through a comb");
}

/// Drawing has one account for all its work. With one for pixels and another for everything else, a file could use
/// up the first with rectangles and then the second with lines, and take twice as long as either.
#[test]
fn drawing_has_one_account_for_all_its_work() {
    let limits = Limits {
        max_work: 8_000_000,
        ..Limits::default()
    };
    let all = rect(0, 0, 1000, 1000);
    // Three rectangles over everything are six of the eight million: two for each pixel.
    let rectangles = [&[0x31][..], &all, &[0x39, 0x39]].concat();
    let lines = [&[0x20][..], &all].concat().repeat(5000);
    let file = small_file(1000, 1000, &[rectangles, lines].concat());
    let picture = read(&file, &limits, &mut no_decoder()).unwrap();
    assert!(picture.notes.cut_short);
    // What's left is for 140 lines and a bit, where the lines had eight million of their own: 666 of them.
    let lines = picture.notes.drawn_shapes - 3;
    assert!(
        (100..=150).contains(&lines),
        "{lines} lines after the rectangles"
    );
}

/// A span behind a clip of many pieces looks only at the pieces it can touch. Each row of a line is a span of one
/// pixel, and it looked through all 500 teeth of a comb for it, for nothing: 300 lines behind 4,000 teeth took 4.6 s
/// and weren't cut short, and a file's 21,000 would have taken five minutes.
#[test]
fn a_span_looks_only_at_the_pieces_of_the_clip_it_can_touch() {
    let line = [&[0x20][..], &rect(0, 0, 1000, 1000)].concat();
    let file = small_file(1000, 1000, &[&[0x01][..], &comb(500, 1000), &line].concat());
    crate::walk::pieces_of_the_clip_looked_at();
    let picture = read(&file, &Limits::default(), &mut no_decoder()).unwrap();
    let looked = crate::walk::pieces_of_the_clip_looked_at();
    assert!(
        looked <= 2000,
        "{looked} pieces looked at for a thousand spans"
    );
    // The line is there where the comb lets it through, and nowhere else.
    assert_eq!(
        (picture.notes.drawn_shapes, picture.notes.cut_short),
        (1, false)
    );
    assert_eq!(
        [pixel(&picture, 10, 10), pixel(&picture, 11, 11)],
        [BLACK, WHITE]
    );
    assert_eq!(
        [pixel(&picture, 998, 998), pixel(&picture, 999, 999)],
        [BLACK, WHITE]
    );
}

/// How long each of them takes. To look at, as the computer is never still: `--ignored --nocapture --test-threads=1`.
#[test]
#[ignore = "a measurement"]
fn how_long_the_most_work_takes() {
    for (name, file) in files_that_ask_for_the_most() {
        let began = std::time::Instant::now();
        let got = read(&file, &Limits::default(), &mut no_decoder());
        let took = began.elapsed().as_secs_f64();
        let got = got.map(|p| (p.notes.drawn_shapes, p.notes.bitmaps, p.notes.cut_short));
        println!(
            "{took:5.2} s  {name}, {} bytes: {:?}",
            file.len(),
            got.map_err(|why| why.to_string())
        );
    }
}
