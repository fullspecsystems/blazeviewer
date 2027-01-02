//! Made-up archives, as real ones stay out of the repository.

use std::io::{Cursor, Read, Seek, SeekFrom};

use crate::{crc, from_binhex, is_binhex, list, read, Archive, Error, Limits, Why};

/// A fork as an archive keeps it: how it's packed, its packed bytes, and what the header says of it.
#[derive(Clone, Default)]
struct Packed {
    method: u8,
    bytes: Vec<u8>,
    unpacked: u32,
    sum: u16,
}

/// As it is.
fn stored(bytes: &[u8]) -> Packed {
    Packed {
        method: 0,
        bytes: bytes.to_vec(),
        unpacked: bytes.len() as u32,
        sum: crc::sum(bytes),
    }
}

/// Run-length packed: a run of three or more becomes its byte, the mark, and how many there are in all.
fn runs(bytes: &[u8]) -> Packed {
    let mut packed = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let run = bytes[at..].iter().take_while(|&&b| b == byte).count();
        packed.push(byte);
        if byte == 0x90 {
            packed.push(0);
        }
        let mut left = run - 1;
        while left >= 2 {
            let more = left.min(254);
            packed.extend([0x90, more as u8 + 1]);
            left -= more;
        }
        for _ in 0..left {
            packed.push(byte);
            if byte == 0x90 {
                packed.push(0);
            }
        }
        at += run;
    }
    Packed {
        method: 1,
        bytes: packed,
        ..stored(bytes)
    }
}

/// An archive being written.
struct Sit {
    bytes: Vec<u8>,
    at_the_top: u16,
    depth: usize,
}

impl Sit {
    fn new(version: u8) -> Sit {
        let mut bytes = b"SIT!\0\0\0\0\0\0rLau".to_vec();
        bytes.push(version);
        bytes.extend([0u8; 7]);
        Sit {
            bytes,
            at_the_top: 0,
            depth: 0,
        }
    }

    /// A header of 112 bytes, with its sum.
    fn header(&mut self, first: [u8; 2], name: &[u8], kind: &[u8; 4], forks: [&Packed; 2]) {
        let mut header = vec![first[0], first[1], name.len() as u8];
        header.extend(name.iter().take(63));
        header.resize(66, 0);
        header.extend(kind);
        header.extend(b"ttxt");
        header.extend([0, 0]);
        header.extend(2_871_763_200u32.to_be_bytes());
        header.extend(2_871_849_600u32.to_be_bytes());
        let [resource, data] = forks;
        header.extend(resource.unpacked.to_be_bytes());
        header.extend(data.unpacked.to_be_bytes());
        header.extend((resource.bytes.len() as u32).to_be_bytes());
        header.extend((data.bytes.len() as u32).to_be_bytes());
        header.extend(resource.sum.to_be_bytes());
        header.extend(data.sum.to_be_bytes());
        header.extend([0u8; 6]);
        header.extend(crc::sum(&header).to_be_bytes());
        assert_eq!(header.len(), 112);
        self.bytes.extend(header);
        self.at_the_top += u16::from(self.depth == 0);
    }

    fn file(mut self, name: &[u8], kind: &[u8; 4], data: Packed, resource: Packed) -> Sit {
        self.header(
            [resource.method, data.method],
            name,
            kind,
            [&resource, &data],
        );
        self.bytes.extend(&resource.bytes);
        self.bytes.extend(&data.bytes);
        self
    }

    fn folder(mut self, name: &[u8]) -> Sit {
        self.header(
            [32, 32],
            name,
            &[0; 4],
            [&Packed::default(), &Packed::default()],
        );
        self.depth += 1;
        self
    }

    fn end(mut self) -> Sit {
        self.depth -= 1;
        self.header(
            [33, 33],
            b"",
            &[0; 4],
            [&Packed::default(), &Packed::default()],
        );
        self.at_the_top -= u16::from(self.depth == 0);
        self
    }

    fn done(mut self) -> Vec<u8> {
        let (count, length) = (self.at_the_top, self.bytes.len() as u32);
        self.bytes[4..6].copy_from_slice(&count.to_be_bytes());
        self.bytes[6..10].copy_from_slice(&length.to_be_bytes());
        self.bytes
    }
}

/// A file inside MacBinary II: the header with its sum, and the data fork filled up to a whole 128 bytes.
pub(crate) fn in_macbinary(name: &[u8], data: &[u8]) -> Vec<u8> {
    let mut file = vec![0, name.len() as u8];
    file.extend(name);
    file.resize(65, 0);
    file.extend(b"SITDSIT!");
    file.resize(83, 0);
    file.extend((data.len() as u32).to_be_bytes());
    file.resize(122, 0);
    file.extend([129, 129]);
    let sum = crc::xmodem(&file);
    file.extend(sum.to_be_bytes());
    file.resize(128, 0);
    file.extend(data);
    file.resize(128 + data.len().div_ceil(128) * 128, 0);
    file
}

fn listed(bytes: &[u8]) -> Archive {
    list(&mut Cursor::new(bytes), &Limits::default()).unwrap()
}

/// A small archive of everything: a text at the top, a folder with a picture and a folder in it, and a file after it.
pub(crate) fn small() -> Vec<u8> {
    Sit::new(2)
        .file(
            b"Read Me",
            b"TEXT",
            stored(b"Welcome to 1995."),
            Packed::default(),
        )
        .folder(b"Pictures")
        .file(
            b"Summer Drawing",
            b"PICT",
            runs(&[7u8; 600]),
            stored(b"its icon"),
        )
        .folder(b"Older")
        .file(
            b"Caf\x8E",
            b"JPEG",
            runs(b"aaaabbbbbb\x90\x90\x90c"),
            Packed::default(),
        )
        .end()
        .end()
        .file(
            b"4/5 of it: notes",
            b"TEXT",
            stored(b"done"),
            Packed::default(),
        )
        .done()
}

#[test]
fn an_archive_is_listed_with_its_folders() {
    let archive = listed(&small());
    assert_eq!(
        (
            archive.start,
            archive.version,
            archive.in_macbinary,
            archive.cut_short
        ),
        (0, 2, false, false)
    );
    let names: Vec<_> = archive
        .entries
        .iter()
        .map(|e| (&e.name[..], e.is_folder, e.parent))
        .collect();
    let expected = [
        ("Read Me", false, None),
        ("Pictures", true, None),
        ("Summer Drawing", false, Some(1)),
        ("Older", true, Some(1)),
        ("Café", false, Some(3)),
        ("4/5 of it: notes", false, None),
    ];
    assert_eq!(names, expected);
    assert_eq!(archive.folders_of(4), ["Pictures", "Older"]);
    assert!(archive.folders_of(0).is_empty() && archive.folders_of(99).is_empty());
    assert!(archive.entries.iter().all(|e| e.header_holds));
    // What the Mac knew about each: its type, which says what a file without an ending is, and its dates.
    let drawing = &archive.entries[2];
    assert_eq!(
        (&drawing.kind, &drawing.creator, drawing.ending_by_type()),
        (b"PICT", b"ttxt", Some("pict"))
    );
    assert_eq!(
        (drawing.created, drawing.modified),
        (2_871_763_200, 2_871_849_600)
    );
    assert_eq!(
        (
            drawing.data.unpacked,
            drawing.data.method,
            drawing.resource.unpacked
        ),
        (600, 1, 8)
    );
    assert!(drawing.data.packed < 20);
    assert_eq!(archive.entries[0].ending_by_type(), Some("txt"));
    assert_eq!(archive.entries[1].ending_by_type(), None);
}

#[test]
fn each_fork_is_read_by_itself() {
    let bytes = small();
    let (archive, limits) = (listed(&bytes), Limits::default());
    let mut file = Cursor::new(&bytes);
    let mut fork = |entry: usize, resource: bool| {
        let entry = &archive.entries[entry];
        let fork = if resource {
            &entry.resource
        } else {
            &entry.data
        };
        read(&mut file, &archive, fork, &limits).unwrap()
    };
    assert_eq!(fork(0, false).bytes, b"Welcome to 1995.");
    assert_eq!(fork(2, false).bytes, [7u8; 600]);
    assert_eq!(fork(2, true).bytes, b"its icon");
    assert_eq!(fork(4, false).bytes, b"aaaabbbbbb\x90\x90\x90c");
    assert_eq!(fork(5, false).bytes, b"done");
    assert!(fork(2, false).whole && fork(4, false).whole);
    // A fork with nothing in it is nothing, and that's whole.
    assert_eq!((fork(0, true).bytes.len(), fork(0, true).whole), (0, true));
}

/// An archive in MacBinary, as it came from a bulletin board or a web site: the archive is the data fork.
#[test]
fn an_archive_inside_macbinary_is_found() {
    let inside = small();
    let wrapped = in_macbinary(b"Summer.sit", &inside);
    let archive = listed(&wrapped);
    assert_eq!(
        (
            archive.start,
            archive.in_macbinary,
            archive.entries.len(),
            archive.cut_short
        ),
        (128, true, 6, false)
    );
    let text = read(
        &mut Cursor::new(&wrapped),
        &archive,
        &archive.entries[0].data,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(text.bytes, b"Welcome to 1995.");
    // 128 bytes of anything before something that isn't an archive: no archive.
    let mut nothing_inside = wrapped.clone();
    nothing_inside[128] = b'X';
    assert_eq!(
        list(&mut Cursor::new(&nothing_inside), &Limits::default()),
        Err(Error::NotStuffIt)
    );
}

/// A file as BinHex letters, written the plain way: every byte by itself, the mark doubled, 64 letters to a line.
fn in_binhex(name: &[u8], data: &[u8]) -> Vec<u8> {
    const LETTERS: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
    let mut stream = vec![name.len() as u8];
    stream.extend(name);
    stream.push(0);
    stream.extend(b"SITDSIT!\0\0");
    stream.extend((data.len() as u32).to_be_bytes());
    stream.extend(0u32.to_be_bytes());
    let sum = crc::xmodem(&stream);
    stream.extend(sum.to_be_bytes());
    stream.extend(data);
    stream.extend(crc::xmodem(data).to_be_bytes());
    stream.extend([0, 0]);
    // Runs: a byte that's the mark gets a nought after it, and four or more of a kind become a run.
    let mut packed = Vec::new();
    let mut at = 0;
    while at < stream.len() {
        let byte = stream[at];
        let run = stream[at..]
            .iter()
            .take_while(|&&b| b == byte)
            .count()
            .min(255);
        packed.push(byte);
        if byte == 0x90 {
            packed.push(0);
        }
        match run >= 4 {
            true => {
                packed.extend([0x90, run as u8]);
                at += run;
            }
            false => at += 1,
        }
    }
    let mut text =
        b"Some words from the mail before it.\r(This file must be converted with BinHex 4.0)\r:"
            .to_vec();
    let (mut bits, mut have, mut on_line) = (0u32, 0u32, 1);
    let mut letter = |six: u32, text: &mut Vec<u8>| {
        text.push(LETTERS[six as usize]);
        on_line += 1;
        if on_line == 64 {
            text.push(b'\r');
            on_line = 0;
        }
    };
    for byte in packed {
        bits = bits << 8 | u32::from(byte);
        have += 8;
        while have >= 6 {
            have -= 6;
            letter(bits >> have & 63, &mut text);
        }
    }
    if have > 0 {
        letter(bits << (6 - have) & 63, &mut text);
    }
    text.extend(b":\r");
    text
}

/// The made-up archive of one text, as the Mac's own `binhex encode` wrote it (a file made here, packed by the system).
const FROM_THE_SYSTEM: &str = "(This file must be converted with BinHex 4.0)\n\
:#'eKC'8ZFfPd!*!1T!#3\"'Uh8dP8)3!\"!*!$T(*-BA8\"!*!*\"e*PB@3J6@8!N$K\n\
849K8G(4iG!!!UbZK!+XVS3#3#\"i!N!FH!!#p4J#3\"ZDe5'9XE'mJCR*[E5\"K)'e\n\
KC'8YGA!JBA*MD'PfC5i0EPm!!!:\n";

/// An archive inside BinHex, which is how nearly all of them were passed around: unwrapped into memory, then listed and
/// read like any other.
#[test]
fn an_archive_inside_binhex_is_unwrapped() {
    assert!(is_binhex(FROM_THE_SYSTEM.as_bytes()) && !is_binhex(b"SIT!") && !is_binhex(b""));
    let file = from_binhex(FROM_THE_SYSTEM.as_bytes(), 1 << 20).unwrap();
    assert_eq!(
        (
            &file.name[..],
            file.data.len(),
            file.resource_length,
            file.whole
        ),
        ("made.sit", 164, 0, true)
    );
    let archive = listed(&file.data);
    assert_eq!(
        (archive.entries.len(), &archive.entries[0].name[..]),
        (1, "Read Me")
    );
    let text = read(
        &mut Cursor::new(&file.data),
        &archive,
        &archive.entries[0].data,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(
        (&text.bytes[..], text.whole),
        (&b"Hello from a made-up archive.\r"[..], true)
    );
    // One written here, with runs and marks in it, after lines that a mail program put first.
    let inside = small();
    let wrapped = in_binhex(b"Summer.sit", &inside);
    let file = from_binhex(&wrapped, 1 << 20).unwrap();
    assert_eq!(
        (&file.name[..], &file.kind, file.whole),
        ("Summer.sit", b"SITD", true)
    );
    assert_eq!(file.data, inside);
}

/// BinHex that's damaged, cut off, or larger than it may be.
/// What a BinHex file says it holds is read from its header, with nothing unwrapped.
#[test]
fn a_binhex_header_says_what_it_holds() {
    use crate::binhex_holds;
    let wrapped = in_binhex(b"a file", &[7u8; 5000]);
    assert_eq!(binhex_holds(&wrapped), Some(5000));
    // The header is in the first line of letters, so that much of the text is enough.
    let letters = wrapped.iter().position(|&byte| byte == b':').unwrap();
    assert_eq!(binhex_holds(&wrapped[..letters + 66]), Some(5000));
    assert_eq!(binhex_holds(&wrapped[..letters + 10]), None);
    assert_eq!(binhex_holds(b"no letters here"), None);
    assert_eq!(
        binhex_holds(FROM_THE_SYSTEM.as_bytes()),
        from_binhex(FROM_THE_SYSTEM.as_bytes(), 1 << 20)
            .ok()
            .map(|f| f.data.len() as u64)
    );
}

/// What a BinHex file holds gets its room once, as much as its header says and no more than the text can hold.
/// Grown as it came, the old room and the new were both there at every step: 250 MB took 386 (the second review,
/// 2027-01-02).
#[test]
fn what_binhex_holds_gets_its_room_once() {
    let room = |text: &[u8], most: u64| {
        let inside = from_binhex(text, most).unwrap();
        (inside.data.len(), inside.data.capacity())
    };
    // Two megabytes of one byte, in 31 KB of letters.
    let wrapped = in_binhex(b"a file", &[7u8; 2 << 20]);
    assert!(wrapped.len() < 40_000);
    assert_eq!(room(&wrapped, 4 << 20), (2 << 20, 2 << 20));
    // The densest there is: a byte, and then nothing but marks that each make its run 254 longer. A megabyte in
    // 11 KB of letters, which is 95 for one.
    const LETTERS: &[u8; 64] = b"!\"#$%&'()*+,-012345689@ABCDEFGHIJKLMNPQRSTUVXYZ[`abcdefhijklmpqr";
    let long = 1u32 << 20;
    let mut stream = vec![1, b'a', 0];
    stream.extend(b"TEXTttxt\0\0");
    stream.extend(long.to_be_bytes());
    stream.extend([0; 6]);
    stream.push(7);
    stream.extend([0x90, 0xFF].repeat(long as usize / 254 + 2));
    let mut dense = b"(This file must be converted with BinHex 4.0)\n:".to_vec();
    for three in stream.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        dense.extend((0..4).map(|i| LETTERS[(n >> (18 - 6 * i) & 63) as usize]));
    }
    dense.push(b':');
    assert!(dense.len() < 11_200 && long as usize / dense.len() >= 94);
    assert_eq!(room(&dense, 4 << 20), (1 << 20, 1 << 20));
    // A header that says 200 MB over 400 letters gets the room that 400 letters can hold, and no more.
    stream[13..17].copy_from_slice(&(200u32 << 20).to_be_bytes());
    let mut lying = b"(This file must be converted with BinHex 4.0)\n:".to_vec();
    for three in stream[..300].chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b));
        lying.extend((0..4).map(|i| LETTERS[(n >> (18 - 6 * i) & 63) as usize]));
    }
    assert_eq!(crate::binhex_holds(&lying), Some(200 << 20));
    let room = crate::binhex::room_set_aside(&lying, 400 << 20);
    assert!(room > 0 && room <= lying.len() * 96, "{room} bytes of room");
    assert!(from_binhex(&lying, 400 << 20).is_err());
}

#[test]
fn damaged_binhex_says_so() {
    let wrapped = in_binhex(b"Summer.sit", &small());
    assert_eq!(from_binhex(&wrapped, 100), Err(Why::TooLarge));
    assert_eq!(
        from_binhex(&wrapped[..wrapped.len() / 2], 1 << 20),
        Err(Why::Damaged("it breaks off"))
    );
    assert_eq!(
        from_binhex(b"no letters here", 1 << 20),
        Err(Why::Damaged("it isn't BinHex"))
    );
    let letters = wrapped.iter().position(|&b| b == b':').unwrap();
    let mut bad_letter = wrapped.clone();
    bad_letter[letters + 40] = b'~';
    assert_eq!(
        from_binhex(&bad_letter, 1 << 20),
        Err(Why::Damaged("a letter that BinHex doesn't have"))
    );
    // A letter changed for another one: it's unwrapped, and isn't called whole.
    let mut changed = wrapped.clone();
    let at = wrapped.len() - 40;
    changed[at] = if changed[at] == b'!' { b'#' } else { b'!' };
    assert!(matches!(from_binhex(&changed, 1 << 20), Ok(file) if !file.whole));
    // Runs can't make it longer than its header says: it stops at the fork's end, whatever comes after.
    let mut bomb = wrapped[..wrapped.len() - 2].to_vec();
    bomb.extend(b"N!".repeat(4000));
    bomb.extend(b":\r");
    assert_eq!(
        from_binhex(&bomb, 1 << 20).map(|file| file.data.len()),
        Ok(small().len())
    );
}

/// Most archives that are called `.sit` are inside MacBinary, and many of those wrappers are sloppy: junk where noughts
/// should be, a sum that's wrong, no filling after the last fork, a length that's longer than the file. The Unarchiver
/// refuses such files. An archive's own first bytes right after the 128 of a header are enough to know them, and the
/// wrapper's length is used as far as it can be true.
#[test]
fn an_archive_in_a_sloppy_wrapper_is_found_too() {
    let inside = small();
    let wrapped = in_macbinary(b"Summer.sit", &inside);
    let mut junk = wrapped.clone();
    junk[99..122].fill(0x55);
    junk[30..60].fill(b'?');
    let mut no_filling = wrapped[..128 + inside.len()].to_vec();
    no_filling[124] ^= 0xFF;
    let mut too_long = wrapped.clone();
    too_long[83..87].copy_from_slice(&(inside.len() as u32 + 5000).to_be_bytes());
    for (what, file) in [
        ("junk", &junk),
        ("no filling", &no_filling),
        ("too long", &too_long),
    ] {
        let archive = list(&mut Cursor::new(file), &Limits::default())
            .unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(
            (archive.start, archive.in_macbinary, archive.entries.len()),
            (128, true, 6),
            "{what}"
        );
        assert!(!archive.cut_short, "{what}");
        let last = read(
            &mut Cursor::new(file),
            &archive,
            &archive.entries[5].data,
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(last.bytes, b"done", "{what}");
    }
    // An archive that begins at the file's start is that, whatever is 128 bytes into it.
    let mut stored_inside = Sit::new(2)
        .file(b"x", b"TEXT", stored(&[0u8; 6]), Packed::default())
        .done();
    assert_eq!(stored_inside.len(), 140);
    stored_inside.extend(&inside);
    let archive = listed(&stored_inside);
    assert_eq!((archive.start, archive.in_macbinary), (0, false));
}

/// An archive that stops in the middle of a header, or says it's longer than the file is, ended early, and says so.
#[test]
fn an_archive_that_stops_in_a_header_ended_early() {
    let whole = small();
    let in_a_header = &whole[..22 + 112 + 16 + 60];
    let archive = listed(in_a_header);
    assert!(archive.cut_short && archive.entries.len() == 1);
    let mut says_more = whole.clone();
    says_more[6..10].copy_from_slice(&u32::MAX.to_be_bytes());
    let archive = listed(&says_more);
    assert!(archive.cut_short && archive.entries.len() == 6);
    // One that says it's shorter than the file ends where it says, and that's whole: files get things appended.
    let mut with_a_tail = whole.clone();
    with_a_tail.extend([0u8; 500]);
    assert!(!listed(&with_a_tail).cut_short);
}

/// Listing reads the headers and steps over everything else: the same few hundred bytes for a fork of five megabytes.
#[test]
fn listing_reads_headers_and_nothing_else() {
    struct Counted<R>(R, u64);
    impl<R: Read> Read for Counted<R> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let count = self.0.read(buffer)?;
            self.1 += count as u64;
            Ok(count)
        }
    }
    impl<R: Seek> Seek for Counted<R> {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }
    let large = Sit::new(2)
        .file(
            b"Film",
            b"MooV",
            stored(&vec![1u8; 5 << 20]),
            Packed::default(),
        )
        .file(b"After it", b"TEXT", stored(b"x"), Packed::default())
        .done();
    let mut file = Counted(Cursor::new(&large), 0);
    let archive = list(&mut file, &Limits::default()).unwrap();
    assert_eq!(archive.entries.len(), 2);
    assert!(file.1 < 1000, "{} bytes read", file.1);
}

/// What can't be read is listed all the same, and says why in one plain sentence.
#[test]
fn what_cant_be_read_says_why() {
    let by = |method: u8| Packed {
        method,
        ..stored(b"whatever")
    };
    let bytes = Sit::new(1)
        .file(b"Secret", b"TEXT", by(16), Packed::default())
        .file(b"Also secret", b"TEXT", by(128 | 1), Packed::default())
        .file(b"Newer", b"TEXT", by(14), Packed::default())
        .file(b"Rare", b"TEXT", by(6), Packed::default())
        .done();
    let (archive, limits) = (listed(&bytes), Limits::default());
    let why: Vec<_> = archive
        .entries
        .iter()
        .map(|e| e.data.can_be_read(&limits).unwrap_err())
        .collect();
    assert_eq!(
        why,
        [Why::Locked, Why::Locked, Why::Method(14), Why::Method(6)]
    );
    assert_eq!(
        why[0].to_string(),
        "This file is locked with a password, and Blaze doesn't open locked StuffIt archives."
    );
    assert_eq!(
        why[3].to_string(),
        "This file is packed in a way that Blaze doesn't read (StuffIt's method 6)."
    );
    assert_eq!(
        read(
            &mut Cursor::new(&bytes),
            &archive,
            &archive.entries[2].data,
            &limits
        ),
        Err(Why::Method(14))
    );
    let small = Limits {
        max_unpacked: 4,
        ..limits
    };
    assert_eq!(archive.entries[0].resource.can_be_read(&small), Ok(()));
    assert_eq!(
        listed(&self::small()).entries[0].data.can_be_read(&small),
        Err(Why::TooLarge)
    );
}

/// The other formats under the name say what they are, and anything else isn't an archive.
#[test]
fn other_things_arent_classic_archives() {
    let open = |bytes: &[u8]| list(&mut Cursor::new(bytes), &Limits::default());
    let five =
        b"StuffIt (c)1997-1998 Aladdin Systems, Inc., http://www.aladdinsys.com/StuffIt/\r\n";
    // StuffIt 5 is read (`tests5`). Its first line alone is an archive that ended before it began.
    let begun = open(five).unwrap();
    assert!(begun.cut_short && begun.entries.is_empty() && begun.version == 5);
    assert_eq!(
        open(b"StuffIt!\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap_err(),
        Error::StuffItX
    );
    assert_eq!(
        Error::StuffItX.to_string(),
        "This is a StuffIt X archive. Blaze reads the older StuffIt archives, not this kind."
    );
    for other in [
        &b""[..],
        b"SIT!",
        b"PK\x03\x04 and so on and so on and so on",
        &[0u8; 300],
        b"SIT!\0\0\0\0\0\0nope\x01\0\0\0\0\0\0\0",
    ] {
        assert_eq!(open(other), Err(Error::NotStuffIt));
    }
}

/// The other packers of that time say what they are. An old `.sea` is more often Compact Pro than StuffIt, and a person
/// who is told "this isn't an archive" of one would think Blaze is wrong.
#[test]
fn the_other_packers_of_the_time_are_named() {
    let open = |bytes: &[u8]| list(&mut Cursor::new(bytes), &Limits::default());
    // A Compact Pro archive that unpacks itself, inside MacBinary: a program made by `EXTR`, whose data begins 1, 1.
    let mut compact = in_macbinary(b"Notes.sea", &[1, 1, 0x7C, 0xB4, 0, 0, 0, 40, 9, 9, 9, 9]);
    compact[65..73].copy_from_slice(b"APPLEXTR");
    assert_eq!(open(&compact), Err(Error::CompactPro));
    compact[65..73].copy_from_slice(b"PACTCPCT");
    assert_eq!(open(&compact), Err(Error::CompactPro));
    // By itself: 1, 1, and a place for its list that's inside the file.
    let mut bare = vec![1, 1, 0x3E, 0xD4, 0, 0, 0, 30];
    bare.resize(60, 7);
    assert_eq!(open(&bare), Err(Error::CompactPro));
    bare[4..8].copy_from_slice(&5000u32.to_be_bytes());
    assert_eq!(open(&bare), Err(Error::NotStuffIt));
    // DiskDoubler, by its own first letters, with or without a wrapper.
    let mut doubler = in_macbinary(
        b"Folder.sea",
        b"DDAR and so on, for a while, to be long enough",
    );
    doubler[65..73].copy_from_slice(b"APPLDSEA");
    assert_eq!(open(&doubler), Err(Error::DiskDoubler));
    assert_eq!(
        open(b"DDAR and so on, for a while, to be long enough"),
        Err(Error::DiskDoubler)
    );
    assert_eq!(
        Error::CompactPro.to_string(),
        "This is a Compact Pro archive, which Blaze doesn't read."
    );
    assert_eq!(
        Error::DiskDoubler.to_string(),
        "This is a DiskDoubler archive, which Blaze doesn't read."
    );
    // And from BinHex, where the wrapper says what kind of file it was.
    let mut wrapped = in_binhex(b"Notes.sea", &[1, 1, 0x7C, 0xB4, 0, 0, 0, 10, 9, 9, 9, 9]);
    let file = from_binhex(&wrapped, 1 << 20).unwrap();
    assert_eq!(
        crate::list_unwrapped(&file, &Limits::default()),
        Err(Error::CompactPro)
    );
    wrapped = in_binhex(b"Summer.sit", &small());
    let file = from_binhex(&wrapped, 1 << 20).unwrap();
    assert_eq!(
        crate::list_unwrapped(&file, &Limits::default()).map(|a| a.entries.len()),
        Ok(6)
    );
}

/// A damaged archive gives what's whole of it, and says that it ended early.
#[test]
fn a_damaged_archive_is_listed_as_far_as_it_holds() {
    let whole = small();
    // Cut off in the middle of the second file's data.
    let cut = &whole[..whole.len() - 150];
    let archive = listed(cut);
    assert!(archive.cut_short && archive.entries.len() < 6 && archive.entries[0].name == "Read Me");
    // A name longer than a name can be, a folder that ends without having begun, and one that never ends.
    let mut long_name = whole.clone();
    long_name[22 + 2] = 200;
    assert!(listed(&long_name).cut_short && listed(&long_name).entries.is_empty());
    let stray_end = Sit {
        depth: 1,
        ..Sit::new(2)
    }
    .end()
    .file(b"After", b"TEXT", stored(b"x"), Packed::default());
    assert!(listed(&stray_end.done()).cut_short);
    let never_ends =
        Sit::new(2)
            .folder(b"Open")
            .file(b"In it", b"TEXT", stored(b"x"), Packed::default());
    let archive = listed(&never_ends.done());
    assert!(archive.cut_short && archive.entries.len() == 2);
    // A byte of a fork has changed: what comes out is given, and isn't called whole.
    let mut changed = whole.clone();
    let (archive, limits) = (listed(&whole), Limits::default());
    changed[archive.entries[0].data.offset as usize] ^= 1;
    let text = read(
        &mut Cursor::new(&changed),
        &archive,
        &archive.entries[0].data,
        &limits,
    )
    .unwrap();
    assert_eq!((text.bytes.len(), text.whole), (16, false));
    // A header with a changed byte is known by its sum.
    let mut header = whole.clone();
    header[22 + 80] ^= 1;
    assert!(!listed(&header).entries[0].header_holds);
}

/// A header can promise anything. Nothing is allocated by it, and nothing comes out past it.
#[test]
fn a_header_cant_ask_for_more_than_is_there() {
    let lying = |fork: Packed, unpacked: u32| Packed { unpacked, ..fork };
    let bytes = Sit::new(2)
        .file(
            b"A gigabyte of ten bytes",
            b"TEXT",
            lying(stored(b"ten bytes."), 1 << 30),
            Packed::default(),
        )
        .file(
            b"A run too many",
            b"TEXT",
            lying(runs(&[b'a'; 5000]), 100),
            Packed::default(),
        )
        .file(
            b"A run too few",
            b"TEXT",
            lying(runs(&[b'a'; 5000]), 6000),
            Packed::default(),
        )
        .done();
    let (archive, limits) = (listed(&bytes), Limits::default());
    let mut file = Cursor::new(&bytes);
    let mut of = |entry: usize| {
        read(&mut file, &archive, &archive.entries[entry].data, &limits).unwrap_err()
    };
    assert_eq!(of(0), Why::Damaged("fewer bytes than its header says"));
    assert_eq!(of(1), Why::Damaged("more bytes than its header says"));
    assert_eq!(of(2), Why::Damaged("fewer bytes than its header says"));
    // A fork that says it's longer than the archive isn't listed, and the listing says it ended early.
    let mut past_the_end = small();
    let at = 22 + 96;
    past_the_end[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    let archive = listed(&past_the_end);
    assert!(archive.cut_short && archive.entries.is_empty());
}

/// Only so many entries, and only so many folders deep.
#[test]
fn an_archive_of_folders_in_folders_ends_at_the_limits() {
    let mut deep = Sit::new(2);
    for _ in 0..200 {
        deep = deep.folder(b"down");
    }
    let bytes = deep.done();
    let archive = listed(&bytes);
    assert!(archive.cut_short && archive.entries.len() == 64);
    assert_eq!(archive.folders_of(63).len(), 63);
    let few = Limits {
        max_entries: 3,
        ..Limits::default()
    };
    let archive = list(&mut Cursor::new(&small()), &few).unwrap();
    assert!(archive.cut_short && archive.entries.len() == 3);
}

mod any_bytes {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(300))]

        /// Run-length packing and unpacking give back what went in.
        #[test]
        fn runs_come_back_as_they_were(bytes in proptest::collection::vec(prop_oneof![Just(0x90u8), Just(7u8), any::<u8>()], 0..2000)) {
            let packed = runs(&bytes);
            let archive_bytes = Sit::new(2).file(b"x", b"TEXT", packed, Packed::default()).done();
            let archive = listed(&archive_bytes);
            let back = read(&mut Cursor::new(&archive_bytes), &archive, &archive.entries[0].data, &Limits::default()).unwrap();
            prop_assert!(back.whole);
            prop_assert_eq!(back.bytes, bytes);
        }

        /// BinHex gives back what went in, and any letters at all end with an answer.
        #[test]
        fn binhex_comes_back_as_it_was(
            bytes in proptest::collection::vec(prop_oneof![Just(0x90u8), Just(0u8), any::<u8>()], 0..1500),
            noise in proptest::collection::vec(any::<u8>(), 0..300),
        ) {
            let back = from_binhex(&in_binhex(b"a file", &bytes), 1 << 20).unwrap();
            prop_assert!(back.whole);
            prop_assert_eq!(back.data, bytes);
            let mut letters = b"(This file must be converted with BinHex 4.0)\r:".to_vec();
            letters.extend(noise);
            let _ = from_binhex(&letters, 1 << 16);
        }

        /// Whatever follows an archive's first bytes, and whatever is changed in a real one: listing ends, and so does the
        /// reading of every fork it lists.
        #[test]
        fn any_archive_is_listed_and_read_to_an_end(
            rest in proptest::collection::vec(any::<u8>(), 0..600),
            changes in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..6),
            wrap in any::<bool>(),
        ) {
            let mut made_up = Sit::new(2).bytes;
            made_up.extend(rest);
            let mut damaged = small();
            for (at, value) in changes {
                let at = at % damaged.len();
                damaged[at] = value;
            }
            for bytes in [made_up, damaged] {
                let bytes = if wrap { in_macbinary(b"a.sit", &bytes) } else { bytes };
                let limits = Limits { max_unpacked: 1 << 20, ..Limits::default() };
                if let Ok(archive) = list(&mut Cursor::new(&bytes), &limits) {
                    for entry in &archive.entries {
                        for fork in [&entry.data, &entry.resource] {
                            if let Ok(unpacked) = read(&mut Cursor::new(&bytes), &archive, fork, &limits) {
                                prop_assert_eq!(unpacked.bytes.len() as u64, fork.unpacked);
                            }
                        }
                    }
                }
            }
        }
    }
}
