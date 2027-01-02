//! StuffIt 5's container, with archives built here: the layout is the one real archives from StuffIt 5 to 7 have, on the
//! Mac and on Windows, which the collection outside the repository was read with.

use std::io::Cursor;

use crate::{crc, list, read, Archive, Limits, Why};

enum Piece<'a> {
    File {
        name: &'a [u8],
        kind: &'a [u8; 4],
        data: &'a [u8],
        resource: &'a [u8],
        /// 1 as the Mac's StuffIt wrote entries, 3 as the one for Windows did. Their second parts differ in length.
        version: u8,
        locked: bool,
    },
    Folder {
        name: &'a [u8],
        version: u8,
        inside: Vec<Piece<'a>>,
    },
}

const KEY: [u8; 5] = [9, 8, 7, 6, 5];

fn filler(version: u8) -> usize {
    if version == 1 {
        22
    } else {
        18
    }
}

fn size(piece: &Piece) -> usize {
    match piece {
        Piece::File {
            name,
            data,
            resource,
            version,
            locked,
            ..
        } => {
            let key = if *locked { KEY.len() } else { 0 };
            let about_resource = if resource.is_empty() { 0 } else { 14 + key };
            48 + key
                + name.len()
                + 14
                + filler(*version)
                + about_resource
                + resource.len()
                + data.len()
        }
        Piece::Folder {
            name,
            version,
            inside,
        } => 48 + name.len() + 14 + filler(*version) + inside.iter().map(size).sum::<usize>() + 48,
    }
}

/// The first part of an entry's header, with the sum of itself that it keeps.
fn header(
    version: u8,
    flags: u8,
    [next, parent]: [usize; 2],
    name: &[u8],
    key: &[u8],
    (fields, sum): ([u32; 2], u16),
    last: [u8; 2],
) -> Vec<u8> {
    let mut h = vec![0xA5; 4];
    h.extend([version, 0]);
    h.extend(((48 + key.len() + name.len()) as u16).to_be_bytes());
    h.extend([0, flags]);
    h.extend(2_871_763_200u32.to_be_bytes());
    h.extend(2_871_763_260u32.to_be_bytes());
    h.extend(0u32.to_be_bytes());
    h.extend((next as u32).to_be_bytes());
    h.extend((parent as u32).to_be_bytes());
    h.extend((name.len() as u16).to_be_bytes());
    h.extend([0, 0]);
    h.extend(fields[0].to_be_bytes());
    h.extend(fields[1].to_be_bytes());
    h.extend(sum.to_be_bytes());
    h.extend([0, 0]);
    h.extend(last);
    h.extend(key);
    h.extend(name);
    let own = crc::sum(&h);
    h[32..34].copy_from_slice(&own.to_be_bytes());
    h
}

/// Lays `pieces` out one after another from `at`, each saying where the next one is.
fn lay(pieces: &[Piece], mut at: usize, parent: usize, out: &mut Vec<u8>) {
    for (i, piece) in pieces.iter().enumerate() {
        let next = if i + 1 < pieces.len() {
            at + size(piece)
        } else {
            0
        };
        match piece {
            Piece::File {
                name,
                kind,
                data,
                resource,
                version,
                locked,
            } => {
                let key: &[u8] = if *locked { &KEY } else { &[] };
                let flags = if *locked { 0x20 } else { 0 };
                let fields = [data.len() as u32, data.len() as u32];
                out.extend(header(
                    *version,
                    flags,
                    [next, parent],
                    name,
                    key,
                    (fields, crc::sum(data)),
                    [0, key.len() as u8],
                ));
                out.extend([0, u8::from(!resource.is_empty()), 0, 0]);
                out.extend(*kind);
                out.extend(b"ttxt");
                out.extend([0, 2]);
                out.extend(vec![0; filler(*version)]);
                if !resource.is_empty() {
                    out.extend((resource.len() as u32).to_be_bytes());
                    out.extend((resource.len() as u32).to_be_bytes());
                    out.extend(crc::sum(resource).to_be_bytes());
                    out.extend([0, 0, 0, key.len() as u8]);
                    out.extend(key);
                }
                out.extend(*resource);
                out.extend(*data);
            }
            Piece::Folder {
                name,
                version,
                inside,
            } => {
                let first = at + 48 + name.len() + 14 + filler(*version);
                let kids = (inside.len() as u16).to_be_bytes();
                out.extend(header(
                    *version,
                    0x40,
                    [next, parent],
                    name,
                    &[],
                    ([first as u32, 0], 0),
                    kids,
                ));
                out.extend(vec![0; 14 + filler(*version)]);
                lay(inside, first, at, out);
                out.extend(header(
                    *version,
                    0x40,
                    [0, at],
                    &[],
                    &[],
                    ([u32::MAX, 0], 0),
                    [0, 0],
                ));
            }
        }
        at += size(piece);
    }
}

fn five(pieces: &[Piece]) -> Vec<u8> {
    let mut bytes =
        b"StuffIt (c)1997-2001 Aladdin Systems, Inc., http://www.aladdinsys.com/StuffIt/\r\n"
            .to_vec();
    assert_eq!(bytes.len(), 80);
    bytes.extend([0x1A, 0, 5, 0]);
    let total = 100 + pieces.iter().map(size).sum::<usize>();
    bytes.extend((total as u32).to_be_bytes());
    bytes.extend(100u32.to_be_bytes());
    bytes.extend((pieces.len() as u16).to_be_bytes());
    bytes.extend(100u32.to_be_bytes());
    bytes.extend([0, 0]);
    lay(pieces, 100, 0, &mut bytes);
    assert_eq!(bytes.len(), total);
    bytes
}

fn file<'a>(name: &'a [u8], kind: &'a [u8; 4], data: &'a [u8], resource: &'a [u8]) -> Piece<'a> {
    Piece::File {
        name,
        kind,
        data,
        resource,
        version: 1,
        locked: false,
    }
}

fn trip() -> Vec<u8> {
    five(&[
        Piece::Folder {
            name: "Trip ƒ".as_bytes(),
            version: 1,
            inside: vec![
                file(
                    b"Read Me",
                    b"TEXT",
                    b"Three days by the lake.",
                    b"a resource fork",
                ),
                Piece::Folder {
                    name: b"Pictures",
                    version: 3,
                    inside: vec![
                        Piece::File {
                            name: b"one",
                            kind: b"PICT",
                            data: b"picture one",
                            resource: b"",
                            version: 3,
                            locked: false,
                        },
                        file(b"two", b"JPEG", b"picture two", b""),
                    ],
                },
                Piece::Folder {
                    name: b"Empty",
                    version: 1,
                    inside: vec![],
                },
                file(b"last in the folder", b"TEXT", b"", b"only a resource fork"),
            ],
        },
        file(b"Cover\xA5", b"TEXT", b"at the top", b""),
    ])
}

fn listed(bytes: &[u8]) -> Archive {
    list(&mut Cursor::new(bytes), &Limits::default()).expect("an archive")
}

fn names(archive: &Archive) -> Vec<String> {
    (0..archive.entries.len())
        .map(|i| {
            let mut path = archive.folders_of(i);
            path.push(&archive.entries[i].name);
            path.join(" > ")
        })
        .collect()
}

#[test]
fn a_stuffit_5_archive_is_listed_with_its_folders() {
    let bytes = trip();
    let archive = listed(&bytes);
    assert_eq!(
        (archive.version, archive.start, archive.cut_short),
        (5, 0, false)
    );
    assert_eq!(
        names(&archive),
        [
            "Trip ƒ",
            "Trip ƒ > Read Me",
            "Trip ƒ > Pictures",
            "Trip ƒ > Pictures > one",
            "Trip ƒ > Pictures > two",
            "Trip ƒ > Empty",
            "Trip ƒ > last in the folder",
            // Not UTF-8, so it's Mac Roman, where this byte is a bullet.
            "Cover•",
        ]
    );
    assert!(archive.entries.iter().all(|e| e.header_holds));
    assert_eq!(archive.entries.iter().filter(|e| e.is_folder).count(), 3);
    let one = &archive.entries[3];
    assert_eq!(
        (&one.kind, &one.creator, one.ending_by_type()),
        (b"PICT", b"ttxt", Some("pict"))
    );
    assert_eq!((one.created, one.modified), (2_871_763_200, 2_871_763_260));
    // Every fork comes out as it went in: the resource fork lies before the data fork.
    let mut file = Cursor::new(&bytes);
    let mut fork = |entry: usize, resource: bool| {
        let entry = &archive.entries[entry];
        let fork = if resource {
            &entry.resource
        } else {
            &entry.data
        };
        let unpacked = read(&mut file, &archive, fork, &Limits::default()).unwrap();
        assert!(unpacked.whole);
        unpacked.bytes
    };
    assert_eq!(fork(1, false), b"Three days by the lake.");
    assert_eq!(fork(1, true), b"a resource fork");
    assert_eq!(fork(3, false), b"picture one");
    assert_eq!(fork(4, false), b"picture two");
    assert_eq!(fork(6, true), b"only a resource fork");
    assert_eq!(fork(7, false), b"at the top");
    assert!(archive.entries[6].data.is_empty() && archive.entries[3].resource.is_empty());
}

#[test]
fn a_stuffit_5_archive_inside_macbinary_is_found() {
    let inside = trip();
    let wrapped = crate::tests::in_macbinary(b"Trip.sit", &inside);
    let archive = listed(&wrapped);
    assert_eq!(
        (
            archive.version,
            archive.start,
            archive.in_macbinary,
            archive.entries.len()
        ),
        (5, 128, true, 8)
    );
    let text = read(
        &mut Cursor::new(&wrapped),
        &archive,
        &archive.entries[1].data,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(text.bytes, b"Three days by the lake.");
}

/// StuffIt puts a file that's added later at the archive's end and first in its list (a return receipt is such a
/// file). So the list leads backwards, and a reader that only goes forwards loses everything but that file.
#[test]
fn a_file_added_later_is_first_in_the_list_and_last_in_the_archive() {
    let mut bytes = five(&[
        file(b"first", b"TEXT", b"one", b""),
        file(b"second", b"TEXT", b"two", b""),
    ]);
    let at = bytes.len();
    let mut added = Vec::new();
    lay(
        &[file(b"Receipt", b"TEXT", b"added later", b"")],
        at,
        0,
        &mut added,
    );
    // It says that the old first entry comes after it, and the archive says that it's the first.
    added[22..26].copy_from_slice(&100u32.to_be_bytes());
    added[32..34].fill(0);
    let sum = crc::sum(&added[..48 + 7]);
    added[32..34].copy_from_slice(&sum.to_be_bytes());
    bytes.extend(&added);
    let total = bytes.len() as u32;
    bytes[84..88].copy_from_slice(&total.to_be_bytes());
    bytes[88..92].copy_from_slice(&(at as u32).to_be_bytes());
    let archive = listed(&bytes);
    assert_eq!(names(&archive), ["Receipt", "first", "second"]);
    assert!(!archive.cut_short && archive.entries.iter().all(|e| e.header_holds));
    let receipt = read(
        &mut Cursor::new(&bytes),
        &archive,
        &archive.entries[0].data,
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(receipt.bytes, b"added later");
}

/// Links that lead round: no place is read twice, and the archive says that it ended early.
#[test]
fn links_that_go_round_end() {
    let mut bytes = five(&[
        file(b"first", b"TEXT", b"one", b""),
        file(b"second", b"TEXT", b"two", b""),
    ]);
    // The second says the first comes after it.
    let second = 100 + size(&file(b"first", b"TEXT", b"one", b""));
    bytes[second + 22..second + 26].copy_from_slice(&100u32.to_be_bytes());
    let archive = listed(&bytes);
    assert_eq!(archive.entries.len(), 2);
    assert!(archive.cut_short);
    // One that says it comes after itself.
    bytes[100 + 22..100 + 26].copy_from_slice(&100u32.to_be_bytes());
    let archive = listed(&bytes);
    assert_eq!(archive.entries.len(), 1);
    assert!(archive.cut_short);
    // A folder whose first entry is the folder.
    let mut folder = five(&[Piece::Folder {
        name: b"In itself",
        version: 1,
        inside: vec![file(b"x", b"TEXT", b"x", b"")],
    }]);
    folder[100 + 34..100 + 38].copy_from_slice(&100u32.to_be_bytes());
    let archive = listed(&folder);
    assert_eq!(archive.entries.len(), 1);
    assert!(archive.cut_short);
}

#[test]
fn a_locked_entry_says_so_and_the_ones_after_it_are_found() {
    let bytes = five(&[
        Piece::File {
            name: b"Secret",
            kind: b"TEXT",
            data: b"hidden",
            resource: b"more",
            version: 1,
            locked: true,
        },
        file(b"Open", b"TEXT", b"plain", b""),
    ]);
    let archive = listed(&bytes);
    assert_eq!(names(&archive), ["Secret", "Open"]);
    assert!(!archive.cut_short);
    let limits = Limits::default();
    assert_eq!(
        archive.entries[0].data.can_be_read(&limits),
        Err(Why::Locked)
    );
    assert_eq!(
        archive.entries[0].resource.can_be_read(&limits),
        Err(Why::Locked)
    );
    assert_eq!(
        read(
            &mut Cursor::new(&bytes),
            &archive,
            &archive.entries[1].data,
            &limits
        )
        .unwrap()
        .bytes,
        b"plain"
    );
}

/// Cut off anywhere, and with any byte changed, listing ends and reading ends, with no more entries than headers.
#[test]
fn a_damaged_stuffit_5_archive_is_listed_as_far_as_it_holds() {
    let whole = trip();
    let limits = Limits::default();
    for cut in 0..whole.len() {
        if let Ok(archive) = list(&mut Cursor::new(&whole[..cut]), &limits) {
            assert!(archive.entries.len() <= 8, "cut at {cut}");
            assert!(
                archive.cut_short || cut >= whole.len(),
                "cut at {cut} and nothing said"
            );
        }
    }
    let mut seed = 0x5EED_1234_ABCD_0001u64;
    for round in 0..4000 {
        let mut bytes = whole.clone();
        for _ in 0..1 + round % 3 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            // Mostly in the headers, where a changed byte sends the reader somewhere else.
            let at = 80 + (seed >> 8) as usize % (bytes.len() - 80);
            bytes[at] = seed as u8;
        }
        let Ok(archive) = list(&mut Cursor::new(&bytes), &limits) else {
            continue;
        };
        // The archive has eleven headers: eight entries, and three that end a folder, which a changed byte can turn into
        // an entry. No place is read twice, so there are never more.
        assert!(archive.entries.len() <= 11, "round {round}");
        for entry in &archive.entries {
            for fork in [&entry.data, &entry.resource] {
                if let Ok(unpacked) = read(&mut Cursor::new(&bytes), &archive, fork, &limits) {
                    assert_eq!(unpacked.bytes.len() as u64, fork.unpacked);
                }
            }
        }
    }
    // A header that was changed says so.
    let mut changed = whole.clone();
    changed[100 + 11] ^= 1;
    assert!(!listed(&changed).entries[0].header_holds);
}

#[test]
fn folders_in_folders_end_at_the_limits() {
    fn deep(levels: usize) -> Piece<'static> {
        match levels {
            0 => file(b"bottom", b"TEXT", b"x", b""),
            _ => Piece::Folder {
                name: b"Down",
                version: 1,
                inside: vec![deep(levels - 1)],
            },
        }
    }
    let bytes = five(&[deep(40)]);
    assert_eq!(listed(&bytes).entries.len(), 41);
    let shallow = Limits {
        max_depth: 10,
        ..Limits::default()
    };
    let archive = list(&mut Cursor::new(&bytes), &shallow).unwrap();
    assert_eq!(archive.entries.len(), 10);
    assert!(archive.cut_short);
    let few = Limits {
        max_entries: 5,
        ..Limits::default()
    };
    let archive = list(&mut Cursor::new(&bytes), &few).unwrap();
    assert_eq!(archive.entries.len(), 5);
    assert!(archive.cut_short);
}

/// Counts what a listing reads.
struct Counted<R> {
    inner: R,
    read: u64,
}

impl<R: std::io::Read> std::io::Read for Counted<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.read += count as u64;
        Ok(count)
    }
}

impl<R: std::io::Seek> std::io::Seek for Counted<R> {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

/// Entries that begin every 48 bytes, each saying that its header is 65,000 bytes long, so that every header lies over
/// the next thousand. Each byte of the archive was read a thousand times and more, and with names as long as the headers
/// a megabyte of archive took gigabytes of memory (found by a reviewer who attacked the reader, 2027-01-01).
#[test]
fn headers_that_lie_over_each_other_end_the_listing() {
    let made = |entries: usize, name: u16| {
        let mut bytes =
            b"StuffIt (c)1997-2001 Aladdin Systems, Inc., http://www.aladdinsys.com/StuffIt/\r\n"
                .to_vec();
        bytes.resize(100, 0);
        bytes[88..92].copy_from_slice(&100u32.to_be_bytes());
        for n in 0..entries {
            let mut entry = [0u8; 48];
            entry[..4].fill(0xA5);
            entry[4] = 1;
            entry[6..8].copy_from_slice(&65_000u16.to_be_bytes());
            let next = if n + 1 == entries {
                0
            } else {
                100 + 48 * (n + 1) as u32
            };
            entry[22..26].copy_from_slice(&next.to_be_bytes());
            entry[30..32].copy_from_slice(&name.to_be_bytes());
            bytes.extend(entry);
        }
        bytes.extend(vec![0; 66_000]);
        bytes
    };
    for name in [10u16, 60_000] {
        let bytes = made(3000, name);
        let mut file = Counted {
            inner: Cursor::new(&bytes),
            read: 0,
        };
        let archive = list(&mut file, &Limits::default()).unwrap();
        assert!(archive.cut_short, "names of {name}");
        assert!(
            archive.entries.len() <= 1,
            "names of {name}: {} entries",
            archive.entries.len()
        );
        assert!(
            file.read <= bytes.len() as u64,
            "names of {name}: {} bytes read of an archive of {}",
            file.read,
            bytes.len()
        );
        let names: usize = archive.entries.iter().map(|e| e.name.len()).sum();
        assert!(
            names <= 1024,
            "names of {name}: {names} bytes of names kept"
        );
    }
    // Entries that lie side by side are all listed, however many: what's read is no more than what's there.
    let many: Vec<Piece> = (0..2000)
        .map(|_| file(b"one of many", b"TEXT", b"x", b""))
        .collect();
    let bytes = five(&many);
    let mut counted = Counted {
        inner: Cursor::new(&bytes),
        read: 0,
    };
    let archive = list(&mut counted, &Limits::default()).unwrap();
    assert_eq!((archive.entries.len(), archive.cut_short), (2000, false));
    assert!(
        counted.read <= 6 * bytes.len() as u64,
        "{} bytes read of {}",
        counted.read,
        bytes.len()
    );
}

/// What a look at a file's first bytes says: an archive of either kind, by itself or inside MacBinary, and nothing else.
#[test]
fn the_first_bytes_say_whether_it_is_an_archive() {
    use crate::begins_as_archive;
    let five = trip();
    let classic = crate::tests::small();
    for archive in [&five, &classic] {
        assert!(begins_as_archive(&archive[..160]));
        assert!(begins_as_archive(
            &crate::tests::in_macbinary(b"Trip.sit", archive)[..160]
        ));
        // Too little to say.
        assert!(!begins_as_archive(&archive[..10]));
    }
    assert!(!begins_as_archive(b""));
    assert!(!begins_as_archive(&[0u8; 300]));
    assert!(!begins_as_archive(b"StuffIt! is another format, and so is a letter that begins with the word StuffIt and goes on for a while, until there are enough bytes to look at, here and a hundred and twenty-eight bytes further on."));
}
