use super::*;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Fails after a number of bytes, as a budget does, and counts what was read.
struct Metered<'a> {
    bytes: &'a [u8],
    left: usize,
    read: usize,
}

impl ReadAt for Metered<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        if self.left < buf.len() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "enough"));
        }
        self.left -= buf.len();
        self.read += buf.len();
        let mut bytes = self.bytes;
        ReadAt::read_at(&mut bytes, at, buf)
    }
}

fn read_tags(bytes: &[u8]) -> Tags {
    let mut src = bytes;
    tags(&mut src)
}

/// What FFmpeg would see.
fn shown(bytes: &[u8]) -> Result<Vec<u8>, Refused> {
    let mut src = bytes;
    let v = view(&mut src)?;
    let mut all = bytes[..v.len as usize].to_vec();
    v.apply(0, &mut all);
    // The same in pieces of any size.
    for size in [1, 7, 4096] {
        let mut pieces = bytes[..v.len as usize].to_vec();
        for (i, piece) in pieces.chunks_mut(size).enumerate() {
            v.apply((i * size) as u64, piece);
        }
        assert_eq!(pieces, all, "in pieces of {size}");
    }
    Ok(all)
}

fn safe(n: usize) -> [u8; 4] {
    [
        (n >> 21) as u8 & 127,
        (n >> 14) as u8 & 127,
        (n >> 7) as u8 & 127,
        n as u8 & 127,
    ]
}

fn frame(version: u8, id: &str, body: &[u8]) -> Vec<u8> {
    let n = body.len();
    let size = match version {
        2 => vec![(n >> 16) as u8, (n >> 8) as u8, n as u8],
        3 => [&(n as u32).to_be_bytes()[..], &[0, 0]].concat(),
        _ => [&safe(n)[..], &[0, 0]].concat(),
    };
    [id.as_bytes(), &size, body].concat()
}

fn id3(version: u8, flags: u8, frames: &[Vec<u8>]) -> Vec<u8> {
    let body = frames.concat();
    [&b"ID3"[..], &[version, 0, flags], &safe(body.len()), &body].concat()
}

/// Something that looks like the rest of an MP3.
fn audio() -> Vec<u8> {
    [0xFF, 0xFB, 0x90, 0x64]
        .iter()
        .copied()
        .chain((0..2000).map(|i| (i % 7) as u8))
        .collect()
}

fn first(tags: &Tags, field: Field) -> &str {
    tags.get(field).next().unwrap_or("-")
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n and the rest of a picture \xFF\x00\xFF\x00\x00 with zeros";

#[test]
fn every_version_of_id3() {
    let utf16 = |s: &str| -> Vec<u8> {
        let units = s.encode_utf16().flat_map(u16::to_le_bytes);
        [0xFF, 0xFE].into_iter().chain(units).collect()
    };
    for v in [2, 3, 4] {
        let id = |long: &'static str, short: &'static str| if v == 2 { short } else { long };
        let picture = match v {
            2 => [&b"\0PNG\x03cover\0"[..], PNG].concat(),
            _ => [&b"\0image/jpeg\0\x03cover\0"[..], PNG].concat(),
        };
        let frames = [
            frame(
                v,
                id("TIT2", "TT2"),
                &[&[1], &utf16("Über 🎵")[..]].concat(),
            ),
            frame(v, id("TPE1", "TP1"), b"\0Caf\xE9"),
            frame(v, id("TRCK", "TRK"), b"\x003/12"),
            frame(v, id("TCON", "TCO"), b"\0(52)Electronic"),
            frame(v, id("COMM", "COM"), b"\0engiTunNORM\0 0000"),
            frame(v, id("COMM", "COM"), b"\0eng\0A note"),
            frame(v, id("TXXX", "TXX"), b"\0REPLAYGAIN_TRACK_GAIN\0-7.20 dB"),
            frame(v, id("APIC", "PIC"), &picture),
        ];
        let file = [id3(v, 0, &frames), audio()].concat();
        let t = read_tags(&file);
        assert!(t.stopped.is_none(), "{v}: {:?}", t.stopped);
        assert_eq!(first(&t, Field::Title), "Über 🎵", "{v}");
        assert_eq!(first(&t, Field::Artist), "Café", "{v}");
        assert_eq!(first(&t, Field::Track), "3/12", "{v}");
        assert_eq!(t.joined(Field::Genre).as_deref(), Some("Electronic"), "{v}");
        assert_eq!(t.joined(Field::Comment).as_deref(), Some("A note"), "{v}");
        assert_eq!(first(&t, Field::TrackGain), "-7.20 dB", "{v}");
        let cover = t.cover().unwrap();
        assert!(matches!(cover.bytes, Bytes::At(..)), "it stays where it is");
        assert_eq!(cover.load(&mut &file[..], 1000).unwrap(), PNG);
        assert!(matches!(
            cover.load(&mut &file[..], 10),
            Err(Refused::TooLarge(_))
        ));
    }
}

/// Zeros are put in after each 0xFF: in the whole tag up to 2.3, frame by frame in 2.4.
#[test]
fn a_tag_with_stuffed_zeros() {
    let stuff = |b: &[u8]| -> Vec<u8> {
        let two = |&b: &u8| if b == 0xFF { vec![0xFF, 0] } else { vec![b] };
        b.iter().flat_map(two).collect()
    };
    let picture = [&b"\0image/png\0\x03\0"[..], PNG].concat();
    let whole = stuff(&[frame(3, "TIT2", b"\0Title"), frame(3, "APIC", &picture)].concat());
    let old = [
        &b"ID3"[..],
        &[3, 0, 0x80],
        &safe(whole.len()),
        &whole,
        &audio(),
    ]
    .concat();
    let mut one = frame(4, "APIC", &stuff(&picture));
    one[9] = 2;
    let new = [id3(4, 0, &[frame(4, "TIT2", b"\0Title"), one]), audio()].concat();
    for file in [old, new] {
        let t = read_tags(&file);
        assert_eq!(first(&t, Field::Title), "Title");
        assert_eq!(t.cover().unwrap().load(&mut &file[..], 1000).unwrap(), PNG);
    }
}

/// iTunes once wrote the sizes of 2.4 as plain numbers.
#[test]
fn a_size_that_isnt_what_the_standard_says() {
    let long = [&b"\0"[..], &[b'x'; 299]].concat();
    let mut wrong = frame(4, "TALB", &long);
    wrong[4..8].copy_from_slice(&300u32.to_be_bytes());
    let file = [
        id3(4, 0, &[wrong, frame(4, "TIT2", b"\0After it")]),
        audio(),
    ]
    .concat();
    let t = read_tags(&file);
    assert_eq!(first(&t, Field::Album).len(), 299);
    assert_eq!(first(&t, Field::Title), "After it");
}

#[test]
fn chapters_with_their_own_pictures() {
    let chapter = |v: u8, id: &str, start: u32, end: u32, title: &str| {
        let times = [start, end, u32::MAX, u32::MAX]
            .map(u32::to_be_bytes)
            .concat();
        let picture = [&b"\0image/png\0\x03\0"[..], PNG].concat();
        let inner = [
            frame(v, "TIT2", &[b"\x03", title.as_bytes()].concat()),
            frame(v, "APIC", &picture),
        ];
        frame(
            v,
            "CHAP",
            &[id.as_bytes(), b"\0", &times, &inner.concat()].concat(),
        )
    };
    for v in [3, 4] {
        let frames = [
            frame(v, "TIT2", b"\0Episode"),
            chapter(v, "c2", 30_000, 45_500, "Second"),
            chapter(v, "c1", 0, 30_000, "First"),
        ];
        let file = [id3(v, 0, &frames), audio()].concat();
        let t = read_tags(&file);
        let all: Vec<_> = t.chapters.iter().map(|c| (c.start_ms, c.end_ms)).collect();
        assert_eq!(all, [(0, Some(30_000)), (30_000, Some(45_500))]);
        assert_eq!(t.chapters[0].title.as_deref(), Some("First"));
        let picture = t.chapters[1].picture.as_ref().unwrap();
        assert_eq!(picture.load(&mut &file[..], 1000).unwrap(), PNG);
        assert_eq!(
            first(&t, Field::Title),
            "Episode",
            "a chapter's title isn't the file's"
        );
        assert!(t.pictures.is_empty());
    }
}

fn v1(title: &str) -> Vec<u8> {
    let mut t = vec![0; 128];
    t[..3].copy_from_slice(b"TAG");
    t[3..3 + title.len()].copy_from_slice(title.as_bytes());
    t[33..38].copy_from_slice(b"Old  ");
    (t[126], t[127]) = (5, 52);
    t
}

fn ape(items: &[(&str, u32, &[u8])]) -> Vec<u8> {
    let item = |(key, flags, value): &(&str, u32, &[u8])| {
        let head = [(value.len() as u32).to_le_bytes(), flags.to_le_bytes()].concat();
        [&head[..], key.as_bytes(), b"\0", value].concat()
    };
    let body: Vec<u8> = items.iter().flat_map(item).collect();
    let end = |flags: u32| {
        let n = [
            2000,
            body.len() as u32 + 32,
            items.len() as u32,
            flags,
            0,
            0,
        ];
        [&b"APETAGEX"[..], &n.map(u32::to_le_bytes).concat()].concat()
    };
    [end(0xA000_0000), body.clone(), end(0x8000_0000)].concat()
}

/// Newer tags first, and older ones for what those don't have.
#[test]
fn tags_at_the_end_are_read_and_hidden() {
    let cover = [&b"cover.png\0"[..], PNG].concat();
    let items: [(&str, u32, &[u8]); 4] = [
        ("Title", 0, b"APE"),
        ("Artist", 0, b"One\0Two"),
        ("Year", 0, b"1999"),
        ("Cover Art (Front)", 2, &cover),
    ];
    let head = id3(3, 0, &[frame(3, "TIT2", b"\0New")]);
    let file = [head.clone(), audio(), ape(&items), v1("Ancient")].concat();
    let t = read_tags(&file);
    assert_eq!(t.joined(Field::Title).as_deref(), Some("New"));
    assert_eq!(t.joined(Field::Artist).as_deref(), Some("One, Two"));
    assert_eq!(
        (first(&t, Field::Track), first(&t, Field::Genre)),
        ("5", "Electronic")
    );
    assert_eq!(t.found, ["ID3v2.3", "APEv2", "ID3v1"]);
    assert_eq!(t.cover().unwrap().load(&mut &file[..], 1000).unwrap(), PNG);
    let seen = shown(&file).unwrap();
    assert_eq!(seen.len(), head.len() + audio().len());
    assert_eq!(seen[head.len()..], audio());

    let file = [audio(), v1("Ancient")].concat();
    assert_eq!(first(&read_tags(&file), Field::Title), "Ancient");
    assert_eq!(shown(&file).unwrap(), audio());
}

/// FFmpeg has a name of its own for the year in these.
#[test]
fn the_year_as_ffmpeg_writes_it() {
    let file = [audio(), ape(&[("date", 0, b"2009")])].concat();
    assert_eq!(first(&read_tags(&file), Field::Date), "2009");
}

/// A phone's film: Apple's way, Android's, and a camera that says nothing but when the file was made.
#[test]
fn when_and_where_a_film_was_made() {
    let file = |boxes: &[Vec<u8>]| {
        let moov = mp4_box(b"moov", &boxes.concat());
        [
            mp4_box(b"ftyp", b"qt  \0\0\0\0"),
            mp4_box(b"mdat", &audio()),
            moov,
        ]
        .concat()
    };
    let shot = |bytes: &[u8]| super::shot(&mut &bytes[..]);
    let head = |seconds: u32| {
        mp4_box(
            b"mvhd",
            &[&[0; 4][..], &seconds.to_be_bytes(), &[0; 92]].concat(),
        )
    };
    let said = [
        ("com.apple.quicktime.make", "Apple"),
        ("com.apple.quicktime.something", "else"),
        (
            "com.apple.quicktime.creationdate",
            "2026-06-14T18:40:11+0200",
        ),
        (
            "com.apple.quicktime.location.ISO6709",
            "+64.1466-021.9426+042.000/",
        ),
        ("com.apple.quicktime.model", "iPhone 17 Pro"),
    ];
    let name = |(name, _): &(&str, &str)| {
        [
            &(name.len() as u32 + 8).to_be_bytes()[..],
            b"mdta",
            name.as_bytes(),
        ]
        .concat()
    };
    let names: Vec<u8> = said.iter().flat_map(name).collect();
    let count = (said.len() as u32).to_be_bytes();
    let values = said
        .iter()
        .enumerate()
        .flat_map(|(n, (_, v))| mp4_box(&(n as u32 + 1).to_be_bytes(), &data(1, v.as_bytes())));
    let values: Vec<u8> = values.collect();
    let hdlr = mp4_box(b"hdlr", &[0; 25]);
    let meta = [
        hdlr,
        mp4_box(b"keys", &[&[0; 4][..], &count, &names].concat()),
        mp4_box(b"ilst", &values),
    ]
    .concat();
    // QuickTime's `meta`, and MP4's with four bytes more.
    for meta in [meta.clone(), [vec![0; 4], meta].concat()] {
        let bytes = file(&[head(0), mp4_box(b"meta", &meta)]);
        let of = shot(&bytes);
        assert_eq!(of.taken.as_deref(), Some("2026-06-14T18:40:11+0200"));
        assert_eq!((of.place, of.made), (Some((64.1466, -21.9426)), None));
        assert_eq!(
            (of.make.as_deref(), of.model.as_deref()),
            (Some("Apple"), Some("iPhone 17 Pro"))
        );
        // Cut off or damaged anywhere, it ends.
        for end in 0..bytes.len() {
            shot(&bytes[..end]);
            let mut bytes = bytes.clone();
            bytes[end] ^= 0xff;
            shot(&bytes);
        }
    }
    let old = |kind: &[u8; 4], text: &str| {
        mp4_box(
            kind,
            &[
                &(text.len() as u16).to_be_bytes()[..],
                &[0x15, 0xc7],
                text.as_bytes(),
            ]
            .concat(),
        )
    };
    let udta = [
        old(b"\xa9xyz", "+48.8584+002.2945/"),
        old(b"\xa9day", "2009"),
    ]
    .concat();
    let of = shot(&file(&[head(3_863_000_000), mp4_box(b"udta", &udta)]));
    assert_eq!(
        (of.place, of.made, of.taken),
        (Some((48.8584, 2.2945)), Some(1_780_155_200), None)
    );
    for place in ["", "+", "+1", "+91+0/", "+1+181/", "+a+b/", "++", "-"] {
        let udta = mp4_box(b"udta", &old(b"\xa9xyz", place));
        assert_eq!(shot(&file(&[udta])).place, None, "{place}");
    }
    assert_eq!(shot(&audio()), Shot::default());
}

/// The version makes FFmpeg skip the tag by its size, and a footer counts.
#[test]
fn an_id3_tag_is_one_thing_to_skip() {
    let mut tag = id3(4, 0x10, &[frame(4, "TIT2", b"\0Title")]);
    let len = tag.len();
    let footer = [&b"3DI"[..], &tag[3..10]].concat();
    tag.extend(footer);
    let file = [tag.clone(), audio()].concat();
    let seen = shown(&file).unwrap();
    assert_eq!(seen[..6], *b"ID3\x09\0\0");
    assert_eq!(seen[6..10], safe(len));
    assert_eq!(seen[10..], file[10..]);
    let claims = [&b"ID3\x03\0\0"[..], &safe(1 << 27), &audio()].concat();
    assert!(matches!(shown(&claims), Err(Refused::Malformed(_))));
    assert!(matches!(shown(b""), Err(Refused::Malformed(_))));
}

fn block(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = (body.len() as u32).to_be_bytes();
    [&[kind], &len[1..], body].concat()
}

fn picture_block() -> Vec<u8> {
    let n = |n: usize| (n as u32).to_be_bytes();
    let numbers = [n(1), n(1), n(24), n(0), n(PNG.len())].concat();
    [&n(3)[..], &n(9), b"image/png", &n(0), &numbers, PNG].concat()
}

fn comments(all: &[&str]) -> Vec<u8> {
    let n = |n: usize| (n as u32).to_le_bytes();
    let one = |c: &&str| [&n(c.len())[..], c.as_bytes()].concat();
    let body: Vec<u8> = all.iter().flat_map(one).collect();
    [&n(5)[..], b"maker", &n(all.len()), &body].concat()
}

const COMMENTS: [&str; 5] = [
    "TITLE=Song",
    "artist=First",
    "Artist=Second",
    "tracknumber=4",
    "TRACKTOTAL=9",
];

#[test]
fn flac() {
    let blocks = [
        block(0, &[7; 34]),
        block(4, &comments(&COMMENTS)),
        block(0x80 | 6, &picture_block()),
    ];
    let file = [&b"fLaC"[..], &blocks.concat(), &audio()].concat();
    let t = read_tags(&file);
    assert_eq!(t.joined(Field::Artist).as_deref(), Some("First, Second"));
    assert_eq!(first(&t, Field::Track), "4/9");
    assert_eq!(t.cover().unwrap().load(&mut &file[..], 1000).unwrap(), PNG);
    let seen = shown(&file).unwrap();
    let at = 4 + blocks[0].len() + blocks[1].len();
    assert_eq!(seen[at], 0x81, "the last block, and padding");
    assert_eq!(seen[..at], file[..at]);
    assert_eq!(seen[at + 1..], file[at + 1..]);

    let mut lies = file.clone();
    lies[at + 1] = 0xFF;
    assert!(matches!(shown(&lies), Err(Refused::Malformed(_))));
    assert_eq!(
        first(&read_tags(&lies), Field::Title),
        "Song",
        "what came before it counts"
    );
}

fn page(serial: u32, flags: u8, laces: &[u8], body: &[u8]) -> Vec<u8> {
    let mut head = b"OggS\0".to_vec();
    head.push(flags);
    head.extend([0; 8]);
    head.extend(serial.to_le_bytes());
    head.extend([0; 8]);
    head.push(laces.len() as u8);
    [&head, laces, body].concat()
}

/// The comments go on over several pages, with another stream's in between.
#[test]
fn ogg() {
    let encoded = "METADATA_BLOCK_PICTURE=".to_string() + &base64(&picture_block());
    let long = "COMMENT=".to_string() + &"x".repeat(300);
    let mut all = COMMENTS.to_vec();
    all.extend([long.as_str(), &encoded]);
    let makers: [(&[u8], &[u8]); 2] = [
        (b"\x01vorbis rest of it", b"\x03vorbis"),
        (b"OpusHead rest of", b"OpusTags"),
    ];
    for (ident, magic) in makers {
        let packet = [magic, &comments(&all)].concat();
        let (a, rest) = packet.split_at(255);
        let mut file = page(2, 2, &[8], b"fishead\0");
        file.extend(page(1, 2, &[ident.len() as u8], ident));
        file.extend(page(1, 0, &[255], a));
        file.extend(page(2, 0, &[3], b"xyz"));
        let mut laces = vec![255; rest.len() / 255];
        laces.push((rest.len() % 255) as u8);
        file.extend(page(1, 1, &laces, rest));
        let t = read_tags(&file);
        assert!(t.stopped.is_none(), "{:?}", t.stopped);
        assert_eq!(first(&t, Field::Title), "Song");
        assert_eq!(t.cover().unwrap().load(&mut &file[..], 1000).unwrap(), PNG);
        assert_eq!(shown(&file).unwrap(), file, "nothing in it can be hidden");
    }
}

fn base64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let three = |c: &[u8]| {
        let n = c.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - c.len()));
        let digit = |i| {
            if i <= c.len() {
                A[(n >> (18 - 6 * i)) as usize & 63]
            } else {
                b'='
            }
        };
        (0..4).map(|i| digit(i) as char).collect::<String>()
    };
    b.chunks(3).map(three).collect()
}

fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
}

fn data(kind: u32, value: &[u8]) -> Vec<u8> {
    mp4_box(b"data", &[&kind.to_be_bytes()[..], &[0; 4], value].concat())
}

fn mp4_file(table: &[u8]) -> Vec<u8> {
    let covers = [data(14, PNG), data(13, b"\xFF\xD8 a second")].concat();
    let gain = [
        mp4_box(b"mean", b"\0\0\0\0com.apple.iTunes"),
        mp4_box(b"name", b"\0\0\0\0replaygain_track_gain"),
        data(1, b"-3 dB"),
    ];
    let list = [
        mp4_box(b"\xA9nam", &data(1, "Títle".as_bytes())),
        mp4_box(b"trkn", &data(0, &[0, 0, 0, 5, 0, 12, 0, 0])),
        mp4_box(b"gnre", &data(0, &[0, 53])),
        mp4_box(b"covr", &covers),
        mp4_box(b"----", &gain.concat()),
    ];
    let meta = [
        &[0; 4][..],
        &mp4_box(b"hdlr", &[0; 25]),
        &mp4_box(b"ilst", &list.concat()),
    ];
    let udta = mp4_box(b"udta", &mp4_box(b"meta", &meta.concat()));
    let media = mp4_box(b"mdia", &mp4_box(b"minf", &mp4_box(b"stbl", table)));
    let moov = mp4_box(b"moov", &[mp4_box(b"trak", &media), udta].concat());
    [
        mp4_box(b"ftyp", b"M4A \0\0\0\0"),
        mp4_box(b"mdat", &audio()),
        moov,
    ]
    .concat()
}

#[test]
fn mp4() {
    let sizes = |claimed: u32| {
        let n = [0, 0, claimed, 100, 200, 300]
            .map(u32::to_be_bytes)
            .concat();
        mp4_box(b"stsz", &n)
    };
    let file = mp4_file(&sizes(3));
    let t = read_tags(&file);
    assert_eq!(first(&t, Field::Title), "Títle");
    assert_eq!(
        (first(&t, Field::Track), first(&t, Field::Genre)),
        ("5/12", "Electronic")
    );
    assert_eq!(first(&t, Field::TrackGain), "-3 dB");
    assert_eq!(t.pictures.len(), 2);
    assert_eq!(t.cover().unwrap().load(&mut &file[..], 1000).unwrap(), PNG);
    let seen = shown(&file).unwrap();
    let find = |b: &[u8], what: &[u8]| b.windows(what.len()).position(|w| w == what);
    let covr = find(&file, b"covr").unwrap();
    assert_eq!(
        seen[covr..covr + 20],
        *b"free\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0"
    );
    assert!(find(&seen, b"covr").is_none());
    assert_eq!(seen[..covr], file[..covr]);
    assert_eq!(seen[covr + 20..], file[covr + 20..]);

    let claims = mp4_file(&sizes(200_000_000));
    assert!(matches!(shown(&claims), Err(Refused::Malformed(_))));
    let no_index = &file[..file.len() - 10];
    assert!(matches!(shown(no_index), Err(Refused::Malformed(_))));
}

#[test]
fn wav_and_aiff() {
    let chunk = |big: bool, kind: &[u8; 4], body: &[u8]| {
        let n = body.len() as u32;
        let len = if big {
            n.to_be_bytes()
        } else {
            n.to_le_bytes()
        };
        [&kind[..], &len, body, &[0][..body.len() % 2]].concat()
    };
    let tag = id3(3, 0, &[frame(3, "TIT2", b"\0From ID3")]);
    for big in [false, true] {
        let id: &[u8; 4] = if big { b"ID3 " } else { b"id3 " };
        let info = [
            &b"INFO"[..],
            &chunk(false, b"INAM", b"Plain\0"),
            &chunk(false, b"IART", b"Me"),
        ];
        let mut body = if big {
            [chunk(true, b"NAME", b"Plain"), chunk(true, b"AUTH", b"Me")].concat()
        } else {
            chunk(false, b"LIST", &info.concat())
        };
        body.extend(chunk(big, b"data", &[1, 2, 3]));
        body.extend(chunk(big, id, &tag));
        let large = vec![b'x'; 2 * 1024 * 1024];
        body.extend(chunk(big, if big { b"ANNO" } else { b"LIST" }, &large));
        let head: &[u8] = if big {
            b"FORM\0\0\0\0AIFF"
        } else {
            b"RIFF\0\0\0\0WAVE"
        };
        let file = [head, &body].concat();
        let t = read_tags(&file);
        assert_eq!(
            (first(&t, Field::Title), first(&t, Field::Artist)),
            ("From ID3", "Me")
        );
        let seen = shown(&file).unwrap();
        let at = file.windows(4).position(|w| w == b"ID3\x03").unwrap();
        assert_eq!(seen[at..at + 4], *b"ID3\x09");
        let at = file.len() - large.len() - 8;
        assert_eq!(seen[at..at + 4], *b"JUNK");
    }
    let cut = [&b"RIFF\0\0\0\0WAVE"[..], b"data\xFF\xFF\xFF\xFF", &audio()].concat();
    assert_eq!(shown(&cut).unwrap(), cut, "a recording that was cut off");
}

fn ebml(id: &[u8], body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u32 | 0x1000_0000).to_be_bytes();
    [id, &size, body].concat()
}

const ATTACHED: [u8; 4] = [0x19, 0x41, 0xA4, 0x69];

/// Attachments before the audio, and after it if the index leads there.
#[test]
fn matroska() {
    let head = ebml(&[0x1A, 0x45, 0xDF, 0xA3], b"webm");
    let picture = ebml(&ATTACHED, &ebml(&[0x61, 0xA7], PNG));
    let cluster = ebml(&[0x1F, 0x43, 0xB6, 0x75], &audio());
    let entry = |to: usize| {
        let seek = [
            ebml(&[0x53, 0xAB], &ATTACHED),
            ebml(&[0x53, 0xAC], &[(to >> 8) as u8, to as u8]),
        ];
        ebml(
            &[0x11, 0x4D, 0x9B, 0x74],
            &ebml(&[0x4D, 0xBB], &seek.concat()),
        )
    };
    let index = entry(0).len();
    let to = index + picture.len() + cluster.len();
    let body = [entry(to), picture.clone(), cluster, picture.clone()].concat();
    let file = [head.clone(), ebml(&[0x18, 0x53, 0x80, 0x67], &body)].concat();
    let seen = shown(&file).unwrap();
    let zero = file.len() - body.len();
    for at in [index, to] {
        let part = &seen[zero + at..][..picture.len()];
        assert_eq!(part[0], 0xEC, "empty space");
        let size = u64::from_be_bytes([&[0][..], &part[1..8]].concat().try_into().unwrap());
        assert_eq!(size, (1 << 49 | (picture.len() as u64 - 8)));
        assert_eq!(part[8..], picture[8..]);
    }
    let same = seen.iter().zip(&file).filter(|(a, b)| a == b).count();
    assert!(file.len() - same <= 16);

    let mut lies = picture;
    lies[4] = 0x1F;
    let file = [head, ebml(&[0x18, 0x53, 0x80, 0x67], &lies)].concat();
    assert!(matches!(shown(&file), Err(Refused::Malformed(_))));
}

#[test]
fn asf() {
    let guid = |n: u8| [n; 16];
    let object =
        |id: &[u8], len: usize| [id, &(len as u64 + 24).to_le_bytes(), &vec![5; len]].concat();
    let ext: [u8; 16] = [
        0xB5, 0x03, 0xBF, 0x5F, 0x2E, 0xA9, 0xCF, 0x11, 0x8E, 0xE3, 0, 0xC0, 0x0C, 0x20, 0x53, 0x65,
    ];
    let large = object(&guid(9), 2 * 1024 * 1024);
    let inner = [
        &ext[..],
        &(46 + large.len() as u64).to_le_bytes(),
        &[1; 22],
        &large,
    ]
    .concat();
    let body = [object(&guid(8), 100), inner, object(&guid(7), 50)].concat();
    let id = [
        0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C,
    ];
    let len = (body.len() as u64 + 30).to_le_bytes();
    let file = [&id[..], &len, &[3, 0, 0, 0, 1, 2], &body, &audio()].concat();
    let seen = shown(&file).unwrap();
    let at = 30 + 124 + 46;
    assert_eq!(seen[at..at + 4], [0x74, 0xD4, 0x06, 0x18]);
    assert_eq!(seen[at + 16..], file[at + 16..]);
    assert_eq!(seen[..at], file[..at]);
}

fn utf16(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().chain([0]);
    units.flat_map(u16::to_le_bytes).collect()
}

/// All four places that Windows Media keeps tags in.
#[test]
fn asf_tags() {
    let object = |id: [u8; 16], body: &[u8]| {
        [&id[..], &(body.len() as u64 + 24).to_le_bytes(), body].concat()
    };
    let description: [u8; 16] = *b"\x33\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\0\xAA\0\x62\xCE\x6C";
    let extended: [u8; 16] = *b"\x40\xA4\xD0\xD2\x07\xE3\xD2\x11\x97\xF0\0\xA0\xC9\x5E\xA8\x50";
    let library: [u8; 16] = *b"\x94\x1C\x23\x44\x98\x94\xD1\x49\xA1\x41\x1D\x13\x4E\x45\x70\x54";
    let texts = ["City Lights", "Blaze Test Band", "©", "A note", ""].map(utf16);
    let lens = texts.iter().flat_map(|t| (t.len() as u16).to_le_bytes());
    let one = object(
        description,
        &[lens.collect::<Vec<_>>(), texts.concat()].concat(),
    );
    let picture = [
        &[3u8][..],
        &(PNG.len() as u32).to_le_bytes(),
        &utf16("image/png"),
        &utf16("Front"),
        PNG,
    ]
    .concat();
    let attributes: Vec<(&str, u16, Vec<u8>)> = vec![
        ("WM/AlbumTitle", 0, utf16("Night Drive")),
        ("WM/Track", 3, 6u32.to_le_bytes().into()),
        ("WM/Year", 0, utf16("2026")),
        ("WM/Something", 1, vec![1, 2, 3]),
        ("WM/PartOfSet", 0, utf16("1/2")),
    ];
    let count = |n: usize| (n as u16).to_le_bytes().to_vec();
    let mut two = count(attributes.len());
    for (name, kind, value) in &attributes {
        let name = utf16(name);
        two.extend(
            [
                count(name.len()),
                name,
                count((*kind).into()),
                count(value.len()),
                value.clone(),
            ]
            .concat(),
        );
    }
    let name = utf16("WM/Picture");
    let mut three = count(1);
    three.extend([vec![0; 4], count(name.len()), count(1)].concat());
    three.extend([&(picture.len() as u32).to_le_bytes()[..], &name, &picture].concat());
    let file = |old_track: bool| {
        let mut two = two.clone();
        if !old_track {
            // The new one counts from 1, whichever comes first.
            let n = count(attributes.len() + 1);
            two[..2].copy_from_slice(&n);
            let (name, value) = (utf16("WM/TrackNumber"), utf16("9"));
            two.extend([count(name.len()), name, count(0), count(value.len()), value].concat());
        }
        let body = [one.clone(), object(extended, &two), object(library, &three)].concat();
        let id = b"\x30\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\0\xAA\0\x62\xCE\x6C";
        let len = (body.len() as u64 + 30).to_le_bytes();
        [&id[..], &len, &[3, 0, 0, 0, 1, 2], &body, &audio()].concat()
    };
    let all = file(true);
    let t = tags(&mut &all[..]);
    let said = |t: &Tags, f| t.joined(f).unwrap_or_default();
    let fields = [
        (Field::Title, "City Lights"),
        (Field::Artist, "Blaze Test Band"),
        (Field::Comment, "A note"),
        (Field::Album, "Night Drive"),
        (Field::Track, "7"),
        (Field::Date, "2026"),
        (Field::Disc, "1/2"),
    ];
    for (field, value) in fields {
        assert_eq!(said(&t, field), value, "{field:?}");
    }
    assert_eq!((t.pictures.len(), t.pictures[0].kind), (1, 3));
    assert_eq!(t.pictures[0].load(&mut &all[..], 1000).unwrap(), PNG);
    assert!(t.stopped.is_none(), "{:?}", t.stopped);
    let all = file(false);
    assert_eq!(said(&tags(&mut &all[..]), Field::Track), "9");
    // Cut off anywhere, it ends.
    for end in (0..all.len()).step_by(7) {
        tags(&mut &all[..end]);
    }
}

/// What's about the song, what's about its album, and the cover among other attachments.
#[test]
fn matroska_tags() {
    let simple = |name: &str, value: &str| {
        let name = ebml(&[0x45, 0xA3], name.as_bytes());
        ebml(
            &[0x67, 0xC8],
            &[name, ebml(&[0x44, 0x87], value.as_bytes())].concat(),
        )
    };
    let tag = |level: Option<u8>, values: &[Vec<u8>]| {
        let level = level.map(|l| ebml(&[0x68, 0xCA], &[l])).unwrap_or_default();
        ebml(
            &[0x73, 0x73],
            &[ebml(&[0x63, 0xC0], &level), values.concat()].concat(),
        )
    };
    let attached = |name: &str, mime: &str, data: &[u8]| {
        let parts = [
            ebml(&[0x46, 0x6E], name.as_bytes()),
            ebml(&[0x46, 0x60], mime.as_bytes()),
            ebml(&[0x46, 0x5C], data),
        ];
        ebml(&[0x61, 0xA7], &parts.concat())
    };
    let file = |tags: &[Vec<u8>]| {
        let info = ebml(
            &[0x15, 0x49, 0xA9, 0x66],
            &ebml(&[0x7B, 0xA9], b"In the info"),
        );
        let tags = ebml(&[0x12, 0x54, 0xC3, 0x67], &tags.concat());
        let files = [
            attached("font.ttf", "font/ttf", b"no picture"),
            attached("small.png", "image/png", b"another one"),
            attached("cover.png", "image/png", PNG),
        ];
        let files = ebml(&ATTACHED, &files.concat());
        let cluster = ebml(&[0x1F, 0x43, 0xB6, 0x75], &audio());
        let body = [info, tags, files, cluster].concat();
        [
            ebml(&[0x1A, 0x45, 0xDF, 0xA3], b"webm"),
            ebml(&[0x18, 0x53, 0x80, 0x67], &body),
        ]
        .concat()
    };
    let said = |t: &Tags, f| t.joined(f).unwrap_or_default();

    // As mkvmerge's guide has it.
    let album = tag(
        Some(50),
        &[
            simple("TITLE", "Night Drive"),
            simple("ARTIST", "Various"),
            simple("PART_NUMBER", "2"),
        ],
    );
    let song = tag(
        Some(30),
        &[
            simple("TITLE", "City Lights"),
            simple("ARTIST", "Blaze Test Band"),
            simple("PART_NUMBER", "3"),
            simple("TOTAL_PARTS", "12"),
        ],
    );
    let all = file(&[album, song]);
    let t = tags(&mut &all[..]);
    let fields = [
        (Field::Title, "City Lights"),
        (Field::Artist, "Blaze Test Band"),
        (Field::AlbumArtist, "Various"),
        (Field::Album, "Night Drive"),
        (Field::Track, "3/12"),
        (Field::Disc, "2"),
    ];
    for (field, value) in fields {
        assert_eq!(said(&t, field), value, "{field:?}");
    }
    assert_eq!(t.cover().unwrap().load(&mut &all[..], 1000).unwrap(), PNG);
    assert_eq!(t.pictures.len(), 2);

    // As FFmpeg writes them.
    let all = file(&[tag(
        None,
        &[simple("ALBUM", "Night Drive"), simple("artist", "Someone")],
    )]);
    let t = tags(&mut &all[..]);
    assert_eq!(said(&t, Field::Title), "In the info");
    assert_eq!(
        (said(&t, Field::Album), said(&t, Field::Artist)),
        ("Night Drive".into(), "Someone".into())
    );
    for end in (0..all.len()).step_by(3) {
        tags(&mut &all[..end]);
    }
}

/// Found by the fuzzer: the wide size of a box, with its end before that.
#[test]
fn an_mp4_box_smaller_than_its_wide_header() {
    let ftyp = [&[0, 0, 0, 16][..], b"ftypM4A ", &[0; 4]].concat();
    let moov = [
        &[0, 0, 0, 20][..],
        b"moov",
        &[0, 0, 0, 1],
        b"udta",
        &[0, 0x61, 0x9E, 0x93],
    ]
    .concat();
    let file = [ftyp, moov, vec![0; 100]].concat();
    assert!(matches!(shown(&file), Err(Refused::Malformed(_))));
    assert!(tags(&mut &file[..]).stopped.is_some());
}

/// A tag at the end of one, in a chunk of the other. FFmpeg finds neither.
#[test]
fn dsd() {
    let frame = |id: &[u8; 4], body: &[u8]| {
        [&id[..], &(body.len() as u32).to_be_bytes(), &[0, 0], body].concat()
    };
    let art = [&b"\0image/png\0\x03\0"[..], PNG].concat();
    let tag = id3(
        3,
        0,
        &[frame(b"TIT2", b"\0City Lights"), frame(b"APIC", &art)],
    );
    let title = |file: &[u8]| tags(&mut &file[..]).joined(Field::Title);

    let head = [&b"DSD "[..], &28u64.to_le_bytes()].concat();
    let mut dsf = [&head[..], &[0; 16], &[0; 64], &[0x55; 400]].concat();
    let at = dsf.len() as u64;
    dsf[20..28].copy_from_slice(&at.to_le_bytes());
    dsf.extend(&tag);
    assert_eq!(title(&dsf).unwrap(), "City Lights");
    let t = tags(&mut &dsf[..]);
    assert_eq!(t.cover().unwrap().load(&mut &dsf[..], 1000).unwrap(), PNG);
    let seen = shown(&dsf).unwrap();
    assert_eq!(seen[20..28], [0; 8]);
    assert_eq!((&seen[..20], &seen[28..]), (&dsf[..20], &dsf[28..]));
    // One that points nowhere is a file without a tag.
    dsf[20..28].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(title(&dsf).is_none() && shown(&dsf).is_ok());

    let chunk = |id: &[u8; 4], body: &[u8]| {
        let pad = vec![0; body.len() & 1];
        [&id[..], &(body.len() as u64).to_be_bytes(), body, &pad].concat()
    };
    let named = |name: &str| [&(name.len() as u32).to_be_bytes()[..], name.as_bytes()].concat();
    let dff = |chunks: &[Vec<u8>]| {
        let body = [&b"DSD "[..], &chunks.concat()].concat();
        [&b"FRM8"[..], &(body.len() as u64).to_be_bytes(), &body].concat()
    };
    let prop = chunk(
        b"PROP",
        &[&b"SND "[..], &chunk(b"FS  ", &[0, 0x2B, 0x11, 0])].concat(),
    );
    let own = chunk(
        b"DIIN",
        &[
            chunk(b"DIAR", &named("Blaze Test Band")),
            chunk(b"DITI", &named("Its own")),
        ]
        .concat(),
    );
    let sound = chunk(b"DSD ", &[0x55; 101]);
    let file = dff(&[
        prop.clone(),
        own.clone(),
        sound.clone(),
        chunk(b"ID3 ", &tag),
    ]);
    let t = tags(&mut &file[..]);
    assert_eq!(
        t.joined(Field::Title).unwrap(),
        "City Lights",
        "the tag has more to say"
    );
    assert_eq!(t.joined(Field::Artist).unwrap(), "Blaze Test Band");
    let seen = shown(&file).unwrap();
    let changed: Vec<usize> = (0..file.len()).filter(|&i| seen[i] != file[i]).collect();
    let id = file.windows(4).position(|w| w == b"ID3 ").unwrap();
    assert!(changed.iter().all(|i| (id..id + 4).contains(i)) && !changed.is_empty());
    let file = dff(&[prop, own, sound]);
    assert_eq!(title(&file).unwrap(), "Its own");
    for end in 0..file.len() {
        tags(&mut &file[..end]);
        let _ = shown(&file[..end]);
    }
}

#[test]
fn caf() {
    let chunk = |id: &[u8; 4], len: i64, body: &[u8]| [&id[..], &len.to_be_bytes(), body].concat();
    let whole = |id: &[u8; 4], body: &[u8]| chunk(id, body.len() as i64, body);
    let info = b"\0\0\0\x02title\0City Lights\0track number\x003\0";
    let head = [
        &b"caff\0\x01\0\0"[..],
        &whole(b"desc", &[0; 32]),
        &whole(b"info", info),
    ]
    .concat();
    // The sound may have no size.
    let file = [&head[..], &chunk(b"data", -1, &audio())].concat();
    let t = tags(&mut &file[..]);
    assert_eq!(t.joined(Field::Title).unwrap(), "City Lights");
    assert_eq!(t.joined(Field::Track).unwrap(), "3");
    assert_eq!(shown(&file).unwrap(), file, "nothing to hide");
    let large = whole(b"kuki", &vec![0; 2_000_000]);
    let file = [&head[..], &large, &chunk(b"data", -1, &audio())].concat();
    assert!(matches!(shown(&file), Err(Refused::TooLarge(_))));
    let lie = chunk(b"kuki", 1 << 30, &[0; 50]);
    let file = [&head[..], &lie, &chunk(b"data", -1, &audio())].concat();
    assert!(matches!(shown(&file), Err(Refused::Malformed(_))));
    let art = whole(b"uuid", &vec![7; 2_000_000]);
    let file = [&head[..], &art, &chunk(b"data", -1, &audio())].concat();
    assert_eq!(shown(&file).unwrap()[head.len()..][..4], *b"free");
}

/// The reader's own reason comes back as it was, so a cancelled job isn't a damaged file.
#[test]
fn a_failing_reader_isnt_a_bad_file() {
    let picture = [&b"\0image/png\0\x03\0"[..], &vec![1; 3_000_000]].concat();
    let frames = [
        frame(3, "APIC", &picture),
        frame(3, "TIT2", b"\0After the picture"),
    ];
    let file = [id3(3, 0, &frames), audio()].concat();
    let mut src = Metered {
        bytes: &file,
        left: usize::MAX,
        read: 0,
    };
    assert_eq!(first(&tags(&mut src), Field::Title), "After the picture");
    assert!(src.read < 40_000, "the picture isn't read: {}", src.read);
    let mut src = Metered {
        bytes: &file,
        left: 0,
        read: 0,
    };
    let Err(Refused::Source(e)) = view(&mut src) else {
        panic!("it should fail")
    };
    assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    let mut src = Metered {
        bytes: &file,
        left: WINDOW,
        read: 0,
    };
    let t = tags(&mut src);
    assert!(matches!(t.stopped, Some(Refused::Source(_))));
    assert_eq!(t.pictures.len(), 1, "what was read before counts");
}

/// Which bytes were read, in order.
struct Order<'a>(&'a [u8], Vec<(u64, u64)>);

impl ReadAt for Order<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = ReadAt::read_at(&mut self.0, at, buf)?;
        self.1.push((at, at + n as u64));
        Ok(n)
    }
}

impl Order<'_> {
    fn jumps(&self) -> usize {
        self.1.windows(2).filter(|w| w[1].0 != w[0].1).count()
    }
}

/// Going on is one read after the other. Only what's skipped costs a jump.
#[test]
fn nothing_is_read_twice() {
    let long = "COMMENT=".to_string() + &"x".repeat(60_000);
    let packet = [&b"OpusTags"[..], &comments(&["TITLE=Song", &long])].concat();
    let mut file = page(1, 2, &[8], b"OpusHead");
    for part in packet.chunks(255 * 40) {
        let mut laces = vec![255; part.len() / 255];
        if part.len() % 255 > 0 {
            laces.push((part.len() % 255) as u8);
        }
        file.extend(page(1, 0, &laces, part));
    }
    let mut src = Order(&file, Vec::new());
    assert_eq!(first(&tags(&mut src), Field::Title), "Song");
    assert!(src.1.len() > 5);
    assert_eq!(src.jumps(), 0, "{:?}", src.1);

    // Over three pictures, to the end of the file, and back to the cover.
    let picture = [&b"\0image/png\0\x03\0"[..], &[1; 80_000]].concat();
    let picture = || frame(4, "APIC", &picture);
    let frames = [frame(4, "TIT2", b"\0Song"), picture(), picture(), picture()];
    let file = [id3(4, 0, &frames), vec![7; 50_000], v1("Song")].concat();
    let mut src = Order(&file, Vec::new());
    let found = tags(&mut src);
    assert_eq!(found.pictures.len(), 3);
    found.cover().unwrap().load(&mut src, 1 << 20).unwrap();
    assert_eq!(src.jumps(), 5, "{:?}", src.1);
}

/// Every file cut at every place, and with bytes changed: an answer, and no panic.
#[test]
fn damage_never_panics() {
    let sizes = [0, 0, 1, 100].map(u32::to_be_bytes).concat();
    let picture = [&b"\0image/png\0\x03\0"[..], PNG].concat();
    let chapter = [&b"c\0"[..], &[0; 16], &frame(4, "TIT2", b"\0One")].concat();
    let tag = [
        frame(4, "TIT2", b"\0T"),
        frame(4, "APIC", &picture),
        frame(4, "CHAP", &chapter),
    ];
    let blocks = [
        block(0, &[7; 34]),
        block(4, &comments(&COMMENTS)),
        block(0x86, &picture_block()),
    ];
    let packet = [&b"OpusTags"[..], &comments(&COMMENTS)].concat();
    let files = [
        [
            id3(4, 0, &tag),
            audio()[..200].to_vec(),
            ape(&[("Title", 0, b"x")]),
            v1("y"),
        ]
        .concat(),
        [&b"fLaC"[..], &blocks.concat()].concat(),
        [
            page(1, 2, &[8], b"OpusHead"),
            page(1, 0, &[packet.len() as u8], &packet),
        ]
        .concat(),
        mp4_file(&mp4_box(b"stsz", &sizes))[2024..].to_vec(),
        [
            ebml(&[0x1A, 0x45, 0xDF, 0xA3], b""),
            ebml(&[0x18, 0x53, 0x80, 0x67], &ATTACHED),
        ]
        .concat(),
    ];
    let look = |bytes: &[u8]| {
        let t = read_tags(bytes);
        for p in &t.pictures {
            let _ = p.load(&mut &bytes[..], 1 << 20);
        }
        let _ = shown(bytes);
    };
    let mut seed = 1u32;
    for file in files {
        (0..file.len()).for_each(|to| look(&file[..to]));
        for _ in 0..4000 {
            let mut bytes = file.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (seed >> 8) as usize % bytes.len();
                bytes[at] = [0, 0xFF, 0x7F, 0x80, seed as u8][seed as usize >> 4 & 3];
            }
            look(&bytes);
        }
    }
}

struct OnDisk(File, u64, u64);
impl ReadAt for OnDisk {
    fn len(&self) -> u64 {
        self.1
    }
    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.0.seek(SeekFrom::Start(at))?;
        let n = self.0.read(buf)?;
        self.2 += n as u64;
        Ok(n)
    }
}

/// The corpus against mutagen, a reader that's neither FFmpeg nor Blaze:
/// `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-tags -- --ignored corpus`
#[test]
#[ignore = "needs the audio corpus"]
fn corpus() {
    use sha2::{Digest, Sha256};
    let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
    let root = std::path::Path::new(&root);
    let manifest = std::fs::read(root.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    let (mut checked, mut wrong) = (0, Vec::new());
    // Copies of what FFmpeg would see, to try with FFmpeg itself.
    let copies = std::env::var("BLAZE_AUDIO_SHOWN").ok();
    let sha = |b: &[u8]| {
        Sha256::digest(b)[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    for f in manifest["files"].as_array().unwrap() {
        let name = f["file"].as_str().unwrap();
        let ext = name.rsplit('.').next().unwrap();
        let known = [
            "mp3", "mp2", "m4a", "m4b", "mp4", "aac", "flac", "ogg", "opus", "oga", "wav", "aiff",
            "ape", "wv", "mpc", "tak", "tta", "mka", "wma", "avi", "mkv", "webm", "mov", "dsf",
            "dff", "caf",
        ];
        if !known.contains(&ext) {
            continue;
        }
        let file = File::open(root.join(name)).unwrap();
        let len = file.metadata().unwrap().len();
        let mut src = OnDisk(file, len, 0);
        let t = tags(&mut src);
        let read = src.2;
        src.2 = 0;
        let v = view(&mut src);
        let looked = src.2;
        if let (Some(to), Ok(v)) = (&copies, &v) {
            let mut all = std::fs::read(root.join(name)).unwrap();
            all.truncate(v.len as usize);
            v.apply(0, &mut all);
            std::fs::write(format!("{to}/{}", name.replace('/', "@")), all).unwrap();
        }
        let pictures: Vec<_> = t
            .pictures
            .iter()
            .chain(t.chapters.iter().flat_map(|c| &c.picture))
            .collect();
        let hashes: Vec<String> = pictures
            .iter()
            .map(|p| p.load(&mut src, u64::MAX).map_or("?".into(), |b| sha(&b)))
            .collect();
        println!(
            "{name}: {:?} by {:?}, {} + {} KB read, {:?} {:?} {:?}",
            t.joined(Field::Title),
            t.joined(Field::Artist),
            read / 1024,
            looked / 1024,
            v.as_ref().map(|v| (v.format, v.patches.len(), len - v.len)),
            t.found,
            t.stopped
        );
        let m = &f["mutagen"];
        if m.is_null() || !m["error"].is_null() {
            continue;
        }
        checked += 1;
        let strings = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(Into::into))
                .collect()
        };
        let pairs = [
            ("title", Field::Title),
            ("artist", Field::Artist),
            ("album", Field::Album),
            ("albumartist", Field::AlbumArtist),
            ("tracknumber", Field::Track),
            ("track", Field::Track),
            ("date", Field::Date),
            ("year", Field::Date),
            ("genre", Field::Genre),
        ];
        for (key, field) in pairs {
            let theirs = strings(&m[key]);
            let ours: Vec<&str> = t.get(field).collect();
            // Mutagen leaves the number of tracks out where it's a comment of its own.
            let short = |v: &&str| v.split('/').next() == theirs.first().map(String::as_str);
            let same = theirs == ours || key == "tracknumber" && ours.iter().any(short);
            if !theirs.is_empty() && !same {
                wrong.push(format!("{name}: {key} {theirs:?}, not {ours:?}"));
            }
        }
        let hash = |p: &serde_json::Value| p["sha256"].as_str().unwrap_or("-").to_string();
        let mut theirs: Vec<String> = m["pictures"]
            .as_array()
            .into_iter()
            .flatten()
            .map(hash)
            .collect();
        let mut chapters: Vec<_> = m["chapters"].as_array().into_iter().flatten().collect();
        chapters.sort_by_key(|c| c["start_ms"].as_u64());
        // MP4's are FFmpeg's to read.
        if t.found.iter().any(|f| f.starts_with("ID3")) {
            theirs.extend(
                chapters
                    .iter()
                    .filter(|c| c["picture"].is_object())
                    .map(|c| hash(&c["picture"])),
            );
            let a: Vec<_> = chapters
                .iter()
                .map(|c| (c["start_ms"].as_u64(), c["title"].as_str()))
                .collect();
            let b: Vec<_> = t
                .chapters
                .iter()
                .map(|c| (Some(c.start_ms), c.title.as_deref()))
                .collect();
            if a != b {
                wrong.push(format!("{name}: chapters {a:?}, not {b:?}"));
            }
        }
        if theirs != hashes {
            wrong.push(format!("{name}: pictures {theirs:?}, not {hashes:?}"));
        }
    }
    println!("{checked} files compared");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// FFmpeg sees the header it needs. Texts, names and what's too large look like an index, which it
/// skips, and behind the film like nothing.
#[test]
fn avi() {
    let chunk = |id: &[u8; 4], body: &[u8]| {
        let pad = vec![0; body.len() & 1];
        [&id[..], &(body.len() as u32).to_le_bytes(), body, &pad].concat()
    };
    let list =
        |id: &[u8; 4], parts: &[Vec<u8>]| chunk(b"LIST", &[&id[..], &parts.concat()].concat());
    let strh = |kind: &[u8; 4]| chunk(b"strh", &[&kind[..], &[0; 44]].concat());
    let info = || {
        list(
            b"INFO",
            &[chunk(b"INAM", b"City Lights\0"), chunk(b"IART", b"Band")],
        )
    };
    let film = |strl: &[Vec<u8>], more: &[Vec<u8>]| {
        let header = list(b"hdrl", &[chunk(b"avih", &[0; 56]), list(b"strl", strl)]);
        let movi = list(b"movi", &[chunk(b"00wb", &audio())]);
        let parts = [&[header], more, &[movi, chunk(b"idx1", &[0; 32]), info()]]
            .concat()
            .concat();
        [
            &b"RIFF"[..],
            &(parts.len() as u32 + 4).to_le_bytes(),
            b"AVI ",
            &parts,
        ]
        .concat()
    };
    let strl = [
        strh(b"auds"),
        chunk(b"strf", &[0; 18]),
        chunk(b"strn", b"A name\0"),
    ];
    let file = film(&strl, &[info(), chunk(b"JUNK", &vec![0; 1_200_000])]);
    let t = tags(&mut &file[..]);
    assert_eq!(t.get(Field::Title).next().unwrap(), "City Lights");
    let seen = shown(&file).unwrap();
    let find = |all: &[u8], id: &[u8]| {
        let at = all.windows(id.len()).enumerate().filter(|(_, w)| *w == id);
        at.map(|(i, _)| i).collect::<Vec<_>>()
    };
    for id in [&b"strn"[..], b"JUNK\x80"] {
        let at = find(&file, id)[0];
        assert_eq!(seen[at..at + 4], *b"idx1");
    }
    let texts = find(&file, b"INFO");
    assert_eq!(seen[texts[0] - 8..][..4], *b"idx1");
    assert_eq!(seen[texts[1] - 8..][..4], *b"JUNK");
    let changed = (0..file.len()).filter(|&i| seen[i] != file[i]).count();
    assert!(changed <= 16, "{changed} bytes: only the names of the four");
    for id in [&b"avih"[..], b"strh", b"strf", b"movi"] {
        assert_eq!(find(&file, id), find(&seen, id));
    }

    for bad in [
        vec![strh(b"iavs")],
        vec![chunk(b"strh", b"auds"), chunk(b"strf", &[0; 18])],
        vec![strh(b"auds"), chunk(b"strf", &vec![0; 1_200_000])],
    ] {
        assert!(shown(&film(&bad, &[])).is_err());
    }
    for end in 0..2000 {
        let _ = shown(&file[..end]);
        tags(&mut &file[..end]);
    }
}

/// A podcast's pictures are in a film track that its sound names. Five pictures in chunks of two, two
/// and one, of which the third is an empty stretch.
#[test]
fn a_podcasts_pictures() {
    let b32 = |all: &[u32]| {
        all.iter()
            .flat_map(|n| n.to_be_bytes())
            .collect::<Vec<u8>>()
    };
    let sizes = [100_u32, 200, 2, 300, 50];
    let film = |format: &[u8; 4], wide: bool, starts: [u32; 3]| {
        let stco = if wide {
            let all = starts.map(|n| u64::from(n).to_be_bytes()).concat();
            mp4_box(b"co64", &[b32(&[0, 3]), all].concat())
        } else {
            mp4_box(b"stco", &[b32(&[0, 3]), b32(&starts)].concat())
        };
        let stbl = [
            mp4_box(
                b"stsd",
                &[b32(&[0, 1, 86]), format.to_vec(), vec![0; 78]].concat(),
            ),
            mp4_box(b"stts", &b32(&[0, 2, 1, 1200, 4, 600])),
            mp4_box(b"stsz", &[b32(&[0, 0, 5]), b32(&sizes)].concat()),
            mp4_box(b"stsc", &b32(&[0, 2, 1, 2, 1, 3, 1, 1])),
            stco,
        ];
        let mdia = [
            mp4_box(b"mdhd", &b32(&[0, 0, 0, 600, 3600, 0])),
            mp4_box(
                b"hdlr",
                &[b32(&[0, 0]), b"vide".to_vec(), vec![0; 13]].concat(),
            ),
            mp4_box(b"minf", &mp4_box(b"stbl", &stbl.concat())),
        ];
        let tkhd = mp4_box(b"tkhd", &b32(&[0, 0, 0, 7, 0]));
        mp4_box(b"trak", &[tkhd, mp4_box(b"mdia", &mdia.concat())].concat())
    };
    let sound = |names: &[u32]| {
        let hdlr = mp4_box(
            b"hdlr",
            &[b32(&[0, 0]), b"soun".to_vec(), vec![0; 13]].concat(),
        );
        let tref = mp4_box(b"tref", &mp4_box(b"chap", &b32(names)));
        mp4_box(b"trak", &[tref, mp4_box(b"mdia", &hdlr)].concat())
    };
    let file = |names: &[u32], format: &[u8; 4], wide: bool| {
        // The second chunk comes first.
        let pictures: Vec<u8> = (0..802_u32).map(|i| i as u8).collect();
        let starts = [16 + 8 + 400, 16 + 8, 16 + 8 + 700];
        let moov = [sound(names), film(format, wide, starts)].concat();
        let parts = [
            mp4_box(b"ftyp", b"M4A \0\0\0\0"),
            mp4_box(b"mdat", &pictures),
            mp4_box(b"moov", &moov),
        ];
        parts.concat()
    };
    for wide in [false, true] {
        let f = file(&[3, 7], if wide { b"png " } else { b"mjpg" }, wide);
        let t = tags(&mut &f[..]);
        assert!(t.stopped.is_none(), "{:?}", t.stopped);
        let times: Vec<_> = t
            .chapters
            .iter()
            .map(|c| (c.start_ms, c.end_ms.unwrap()))
            .collect();
        assert_eq!(times, [(0, 2000), (2000, 3000), (4000, 5000), (5000, 6000)]);
        let starts = [424, 524, 26, 724];
        for ((c, at), size) in t.chapters.iter().zip(starts).zip([100, 200, 300, 50]) {
            let bytes = c.picture.as_ref().unwrap().load(&mut &f[..], 1000).unwrap();
            assert_eq!(bytes, f[at..at + size]);
        }
        shown(&f).unwrap();
        for end in 0..f.len() {
            tags(&mut &f[..end]);
        }
    }
    let count = |f: &[u8]| tags(&mut &f[..]).chapters.len();
    assert_eq!(count(&file(&[3], b"jpeg", false)), 0, "nobody names it");
    assert_eq!(count(&file(&[7], b"avc1", false)), 0, "a film");
}
