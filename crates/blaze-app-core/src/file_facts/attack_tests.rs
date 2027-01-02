//! Files that are made to fill the memory or to keep the worker busy while it looks for facts (task #452). After the
//! pattern of `book/attack_tests.rs` and with its limits, two seconds and 400 MB, though this module's own are far
//! below: a megabyte here and there, and one second. They have to run alone, as all tests share one count of memory:
//!
//! `cargo test --release -p blaze-app-core --lib -- attack_facts_ --ignored --nocapture --test-threads=1`
//!
//! Every file is valid where it has to be to get as far as it does, and asks for a great deal with little.

use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::tests::{facts_of, zip_of};
use super::*;
use crate::old_formats_attack_tests::{measure, Over};

/// Looks into a file as the card does, measured. Says what was found, by its labels only.
fn looked(over: &mut Over, what: &str, name: &str, file: &[u8]) -> FileFacts {
    let facts = measure(over, what, file.len(), || facts_of(name, file));
    println!("       {facts:?}");
    facts
}

/// A ZIP with this many files of nothing, called `word/media/image<n>.png`, after one part with words.
fn zip_with_files(count: usize) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default();
    zip.start_file("docProps/core.xml", how).unwrap();
    zip.write_all(b"<dc:title>Plan</dc:title>").unwrap();
    for n in 0..count {
        zip.start_file(format!("word/media/image{n}.png"), how)
            .unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A list of very many files. The library would read all of it into memory before anything else can be asked.
#[test]
#[ignore]
fn attack_facts_01_a_list_of_very_many_files() {
    let mut over = Over::default();
    for count in [9_000usize, 10_001, 200_000, 1_000_000] {
        let file = zip_with_files(count);
        let facts = looked(
            &mut over,
            &format!("a package that lists {count} files"),
            "a.docx",
            &file,
        );
        assert_eq!(facts.rows.is_empty(), count > 10_000, "{count}");
        assert_eq!(facts.cut_short, count > 10_000, "{count}");
    }
    over.none();
}

/// A file that counts the bytes read from it.
struct Counted<'a>(Cursor<&'a [u8]>, u64);

impl Read for Counted<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let n = self.0.read(into)?;
        self.1 += n as u64;
        Ok(n)
    }
}

impl Seek for Counted<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

/// An end that says one thing to whoever checks it and another to whoever reads the list. The record at the end of a
/// ZIP may be followed by a comment, and a comment can look like such a record: the check finds the last one, which
/// says five files, and the library goes by the one that the comment belongs to, with 200,000. It's held to the bytes
/// that the check saw.
#[test]
#[ignore]
fn attack_facts_02_an_end_that_says_two_things() {
    let mut over = Over::default();
    let mut file = zip_with_files(200_000);
    let real = file.len() - 22;
    assert_eq!(&file[real..real + 4], b"PK\x05\x06");
    // The real record gets a comment of 22 bytes: a record that says five files in a list of a hundred bytes.
    file[real + 20..real + 22].copy_from_slice(&22u16.to_le_bytes());
    let mut second = b"PK\x05\x06\0\0\0\0".to_vec();
    second.extend([5, 0, 5, 0]);
    second.extend(100u32.to_le_bytes());
    second.extend(0u32.to_le_bytes());
    second.extend([0, 0]);
    file.extend(second);
    let stop = AtomicBool::new(false);
    let mut counted = Counted(Cursor::new(&file[..]), 0);
    let facts = measure(
        &mut over,
        "an end that says 5 files and 200,000",
        file.len(),
        || {
            read(
                "a.docx",
                file.len() as u64,
                &mut counted,
                &Limits::default(),
                &stop,
            )
        },
    );
    println!("       {facts:?}, {} bytes read", counted.1);
    // Whichever of the two the library believes: no more was read than the end of the file, twice, and the list that
    // the check saw.
    assert!(counted.1 <= 600_000, "{} bytes read", counted.1);
    // And the other way round: the last record is the real one, and an earlier one in front of it says little.
    let file = zip_with_files(200_000);
    let facts = looked(&mut over, "200,000 files, said plainly", "a.docx", &file);
    assert!(facts.rows.is_empty() && facts.cut_short);
    over.none();
}

/// Parts that unpack into a great deal: every part that's looked for, as 64 MB of one letter, which is 64 KB packed.
#[test]
#[ignore]
fn attack_facts_03_parts_that_unpack_without_end() {
    let mut over = Over::default();
    let spaces = vec![b' '; 64 << 20];
    let mut title = b"<dc:title>".to_vec();
    title.resize(64 << 20, b'a');
    let mut picture = b"\x89PNG\r\n\x1a\n".to_vec();
    picture.resize(64 << 20, 0);
    let words = [
        "docProps/core.xml",
        "docProps/app.xml",
        "xl/workbook.xml",
        "meta.xml",
        "settings.xml",
        "content.xml",
        "meta.json",
        "mimetype",
    ];
    for (what, part) in [("spaces", &spaces), ("one long title", &title)] {
        let parts: Vec<(&str, &[u8])> = words.iter().map(|name| (*name, &part[..])).collect();
        let file = zip_of(&parts);
        let facts = looked(
            &mut over,
            &format!("8 parts of 64 MB of {what}"),
            "a.odp",
            &file,
        );
        assert!(facts.cut_short);
    }
    // Under every name that a picture is looked for.
    let pictures = super::zipped::PICTURES;
    let parts: Vec<(&str, &[u8])> = pictures.iter().map(|name| (*name, &picture[..])).collect();
    let file = zip_of(&parts);
    let what = format!("{} pictures of 64 MB each", pictures.len());
    let facts = looked(&mut over, &what, "a.key", &file);
    assert_eq!(facts.picture, None);
    // Together: the words and the pictures.
    let mut parts: Vec<(&str, &[u8])> = words.iter().map(|name| (*name, &title[..])).collect();
    parts.extend(pictures.iter().map(|name| (*name, &picture[..])));
    let file = zip_of(&parts);
    let what = format!("{} parts of 64 MB each", parts.len());
    looked(&mut over, &what, "a.docx", &file);
    over.none();
}

/// XML that has much in little: as many elements, attributes, signs and levels as fit into what's read of a part.
#[test]
#[ignore]
fn attack_facts_04_xml_with_much_in_little() {
    let mut over = Over::default();
    let most = 1 << 20;
    let fill = |one: &str| one.repeat(most / one.len());
    let cases = [
        ("elements", fill("<a/>")),
        ("levels", fill("<a>")),
        ("titles", fill("<dc:title>x</dc:title>")),
        ("titles that never end", fill("<dc:title>")),
        (
            "signs in a title",
            format!("<dc:title>{}</dc:title>", fill("&amp;")),
        ),
        (
            "signs nobody knows",
            format!("<dc:title>{}</dc:title>", fill("&x;")),
        ),
        (
            "attributes",
            format!("<dc:title {}>x</dc:title>", fill("a='1' ")),
        ),
        ("one attribute", format!("<sheet name='{}'/>", fill("a"))),
        (
            "sheets",
            fill("<sheet name='A sheet with a long name to gather'/>"),
        ),
        ("hidden sheets", fill("<sheet state='hidden' name='x'/>")),
        (
            "maps",
            format!(
                "<config-item-map-named name='Tables'>{}",
                fill("<config-item-map-named>")
            ),
        ),
        (
            "entries",
            format!(
                "<config-item-map-named name='Tables'>{}",
                fill("<config-item-map-entry name='x'/>")
            ),
        ),
        ("slides", fill("<draw:page/>")),
        ("comments", fill("<!-- -->")),
        ("what isn't XML", fill("<<<>>>&&&;;;\"\"\"'''")),
    ];
    for (what, text) in &cases {
        let text = text.as_bytes();
        for (name, package) in [
            (
                "a.xlsx",
                vec![
                    ("docProps/core.xml", text),
                    ("docProps/app.xml", text),
                    ("xl/workbook.xml", text),
                ],
            ),
            (
                "a.ods",
                vec![
                    (
                        "mimetype",
                        &b"application/vnd.oasis.opendocument.spreadsheet"[..],
                    ),
                    ("meta.xml", text),
                    ("settings.xml", text),
                ],
            ),
            (
                "a.odp",
                vec![
                    (
                        "mimetype",
                        &b"application/vnd.oasis.opendocument.presentation"[..],
                    ),
                    ("meta.xml", text),
                    ("content.xml", text),
                ],
            ),
        ] {
            let file = zip_of(&package);
            looked(
                &mut over,
                &format!("a megabyte of {what} in {name}"),
                name,
                &file,
            );
        }
    }
    over.none();
}

/// Sketch's note is read into a tree: levels without end, and as many names as fit.
#[test]
#[ignore]
fn attack_facts_05_a_note_of_levels_and_names() {
    let mut over = Over::default();
    let most = 256 << 10;
    let names: String = (0..most / 12)
        .map(|n| format!("\"{n:07}\":{{}},"))
        .collect();
    let pages: String = (0..most / 24)
        .map(|n| format!("\"{n:07}\":{{\"name\":\"p\"}},"))
        .collect();
    let cases = [
        ("levels of lists", "[".repeat(most)),
        ("levels of things", "{\"a\":".repeat(most / 5)),
        ("names", format!("{{\"app\":\"sketch\",{}\"z\":1}}", names)),
        (
            "pages",
            format!(
                "{{\"app\":\"sketch\",\"pagesAndArtboards\":{{{}\"z\":{{}}}}}}",
                pages
            ),
        ),
        (
            "one long name",
            format!(
                "{{\"app\":\"sketch\",\"appVersion\":\"{}\"}}",
                "7".repeat(most - 40)
            ),
        ),
    ];
    for (what, text) in &cases {
        let file = zip_of(&[("meta.json", text.as_bytes())]);
        looked(&mut over, &format!("a note of {what}"), "a.sketch", &file);
    }
    over.none();
}

/// The formats read from their first bytes, with numbers that point far away or go on for long.
#[test]
#[ignore]
fn attack_facts_06_first_bytes_that_point_far_away() {
    let mut over = Over::default();
    let begins = |colours: u32, notes: u32| {
        let mut file = b"8BPS\0\x02\0\0\0\0\0\0\0\x03".to_vec();
        file.extend(30_000u32.to_be_bytes());
        file.extend(40_000u32.to_be_bytes());
        file.extend([0, 8, 0, 3]);
        file.extend(colours.to_be_bytes());
        file.extend(notes.to_be_bytes());
        file
    };
    // As many notes as fit into 8 MB, none of them the small picture: each is found by a seek and two reads.
    let mut file = begins(0, u32::MAX);
    for _ in 0..600_000 {
        file.extend(b"8BIM\x03\xED\0\0\0\0\0\0");
    }
    looked(
        &mut over,
        "a Photoshop document of 600,000 empty notes",
        "a.psb",
        &file,
    );
    // Notes that each say they're 4 GB long, a table of colours that's 4 GB long, and a small picture of 4 GB.
    let mut file = begins(0, u32::MAX);
    file.extend(b"8BIM\x03\xED\0\0\xFF\xFF\xFF\xFF");
    file.resize(1 << 20, 0);
    looked(&mut over, "a note of 4 GB", "a.psb", &file);
    let mut file = begins(u32::MAX, 0);
    file.resize(1 << 20, 0);
    looked(&mut over, "a table of colours of 4 GB", "a.psb", &file);
    let mut file = begins(0, u32::MAX);
    file.extend(b"8BIM\x04\x0C\0\0\xFF\xFF\xFF\xFF");
    file.resize(16 << 20, 0xFF);
    looked(&mut over, "a small picture of 4 GB", "a.psb", &file);
    // One that's as large as a picture may be, and one byte larger: in a file of 16 MB.
    for extra in [0u32, 1] {
        let mut file = begins(0, u32::MAX);
        file.extend(b"8BIM\x04\x0C\0\0");
        file.extend((28 + MOST_IN_A_PICTURE as u32 + extra).to_be_bytes());
        file.extend([0u8; 28]);
        file.extend([0xFF, 0xD8, 0xFF]);
        file.resize(16 << 20, 7);
        let facts = looked(
            &mut over,
            &format!("a small picture of 4 MB and {extra}"),
            "a.psb",
            &file,
        );
        assert_eq!(facts.picture.is_some(), extra == 0);
    }
    // Flash: edges of 31 bits each, and a packed body that unpacks without end.
    let mut file =
        b"FWS\x08\0\0\0\0\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF"
            .to_vec();
    file.resize(1 << 20, 0xFF);
    looked(
        &mut over,
        "a Flash movie with edges of 31 bits",
        "a.swf",
        &file,
    );
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    zlib.write_all(&vec![0xFFu8; 256 << 20]).unwrap();
    let mut file = b"CWS\x08\0\0\0\0".to_vec();
    file.extend(zlib.finish().unwrap());
    looked(
        &mut over,
        "a Flash movie that unpacks into 256 MB",
        "a.swf",
        &file,
    );
    // dBASE: as many columns as a header can have, and records without end.
    let mut file = vec![0x03, 99, 12, 31, 0, 0, 0, 0, 0xFF, 0xFF, 1, 0];
    file.resize(32, 0);
    file.resize(0xFFFF, b'A');
    looked(&mut over, "a table of 2,000 columns", "a.dbf", &file);
    over.none();
}

/// A file that takes its time with every read, like a share on a slow network, and counts them.
struct Slow<'a>(Cursor<&'a [u8]>, Duration, u64);

impl Read for Slow<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        std::thread::sleep(self.1);
        self.2 += 1;
        self.0.read(into)
    }
}

impl Seek for Slow<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

/// A slow disk: every read takes a twentieth of a second. The time that's allowed ends it, one read late at most.
#[test]
#[ignore]
fn attack_facts_07_a_slow_disk() {
    let mut over = Over::default();
    let package = zip_with_files(9_000);
    let mut document = b"8BPS\0\x02\0\0\0\0\0\0\0\x03".to_vec();
    document.extend([
        0, 0, 0x75, 0x30, 0, 0, 0x9C, 0x40, 0, 8, 0, 3, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF,
    ]);
    for _ in 0..100_000 {
        document.extend(b"8BIM\x03\xED\0\0\0\0\0\0");
    }
    let stop = AtomicBool::new(false);
    for (what, name, file) in [
        ("a package of 9,000 files", "a.docx", &package),
        ("a Photoshop document of 100,000 notes", "a.psb", &document),
    ] {
        for (longest, pause) in [(1000, 50), (200, 50), (1000, 300)] {
            let limits = Limits {
                longest: Duration::from_millis(longest),
                ..Limits::default()
            };
            let mut slow = Slow(Cursor::new(&file[..]), Duration::from_millis(pause), 0);
            let began = std::time::Instant::now();
            let what = format!("{what}, {pause} ms a read, {longest} ms allowed");
            let facts = measure(&mut over, &what, file.len(), || {
                read(name, file.len() as u64, &mut slow, &limits, &stop)
            });
            let took = began.elapsed();
            println!("       {facts:?}, {} reads", slow.2);
            // The time that's allowed, and the one read that was under way when it ended.
            assert!(
                took <= Duration::from_millis(longest + pause + 100),
                "{what}: {took:?}"
            );
            // It was cut short, or it had all it wanted in a few reads and well within its time.
            assert!(
                facts.cut_short || took < Duration::from_millis(longest),
                "{what}"
            );
        }
    }
    over.none();
}

/// A document of Office before 2007 whose container leads in circles: each of its chains and its tree, and a
/// directory in which every entry is the stream that's looked for.
#[test]
#[ignore]
fn attack_facts_08_a_container_that_goes_in_circles() {
    use super::tests::{container, properties, said};
    let mut over = Over::default();
    let summary = properties(&[(2, said(b"Plan"))]);
    let good = container(&[
        ("WordDocument", &[7; 5000]),
        ("\u{5}SummaryInformation", &summary),
    ]);
    assert_eq!(facts_of("a.doc", &good).rows.len(), 1);
    // The table is the sector after the header, four bytes for each sector. The directory follows it, 128 bytes
    // an entry, and then the small streams' table.
    let put =
        |file: &mut Vec<u8>, at: usize, n: u32| file[at..at + 4].copy_from_slice(&n.to_le_bytes());
    for (what, at, n) in [
        ("the directory follows itself", 512 + 4, 1u32),
        ("the small streams' table follows itself", 512 + 8, 2),
        ("the small streams' sectors follow themselves", 512 + 12, 3),
        (
            "the large stream's sectors go back to its first",
            512 + 4 * 6,
            4,
        ),
        (
            "the table's own sectors are named by a sector that names itself",
            0x44,
            3,
        ),
        (
            "the first stream has itself to its right",
            1024 + 128 + 0x48,
            1,
        ),
        (
            "the first stream has the root to its left",
            1024 + 128 + 0x44,
            0,
        ),
        ("the root's first child is the root", 1024 + 0x4C, 0),
        ("a small stream's pieces follow themselves", 1536, 0),
        (
            "the summary says it's 4 GB long",
            1024 + 2 * 128 + 0x78,
            u32::MAX,
        ),
        (
            "the root says its stream begins 4 billion sectors in",
            1024 + 0x74,
            0xFFFF_FFF0,
        ),
    ] {
        let mut file = good.clone();
        put(&mut file, at, n);
        looked(&mut over, what, "a.doc", &file);
    }
    // 2,047 streams, each called as the one that's looked for and each a megabyte long: the directory's own
    // sectors, 512 of them, as their bytes. Five sectors of the table come first.
    let mut file = good[..512].to_vec();
    for (at, n) in [(44, 5u32), (0x30, 5), (0x3C, 0xFFFF_FFFE)] {
        put(&mut file, at, n);
    }
    for sector in 0..5 {
        put(&mut file, 0x4C + sector * 4, sector as u32);
    }
    let mut table = vec![0xFFFF_FFFDu32; 5];
    table.extend(6..517);
    table.push(0xFFFF_FFFE);
    table.resize(640, u32::MAX);
    file.extend(table.iter().flat_map(|n| n.to_le_bytes()));
    let named = &good[1024 + 2 * 128..1024 + 3 * 128];
    let mut directory = good[1024..1024 + 128].to_vec();
    for id in 1..2048u32 {
        let mut entry = named.to_vec();
        put(&mut entry, 0x48, if id < 2047 { id + 1 } else { u32::MAX });
        put(&mut entry, 0x74, 5);
        put(&mut entry, 0x78, 1 << 20);
        directory.extend(entry);
    }
    file.extend(directory);
    looked(
        &mut over,
        "2,047 streams of a megabyte, all called as the one looked for",
        "a.doc",
        &file,
    );
    over.none();
}

/// What a program wrote down, with numbers that point far away, and a small picture that isn't what it says.
#[test]
#[ignore]
fn attack_facts_09_properties_and_pictures_that_lie() {
    use super::tests::{bitmap, container, metafile, properties, said, small_picture};
    let mut over = Over::default();
    let look = |over: &mut Over, what: &str, summary: &[u8]| {
        let file = container(&[("\u{5}SummaryInformation", summary)]);
        looked(over, what, "a.ppt", &file)
    };
    // 256 properties that are each 4,096 letters, all of them the title and the author in turn.
    let long = said(&[b'a'; 4096]);
    let many: Vec<(u32, Vec<u8>)> = (0..256).map(|n| (2 + n % 2 * 2, long.clone())).collect();
    look(
        &mut over,
        "256 properties of 4,096 letters",
        &properties(&many),
    );
    // A set that says it has four billion properties, and one that begins 4 GB into the stream.
    let mut stream = properties(&[(2, said(b"Plan"))]);
    stream[52..56].copy_from_slice(&u32::MAX.to_le_bytes());
    stream.resize(1 << 20, 0xFF);
    look(
        &mut over,
        "a set of four billion properties, a megabyte of them",
        &stream,
    );
    let mut stream = properties(&[(2, said(b"Plan"))]);
    stream[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
    look(&mut over, "a set that begins 4 GB in", &stream);
    // Words that say they're 4 GB long, in every encoding that's known and in one that isn't.
    for page in [1252u16, 932, 936, 949, 950, 1200, 10_000, 65_001, 7] {
        let mut words = said(&[0xE9; 4000]);
        words[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        let encoded = [&2u32.to_le_bytes()[..], &page.to_le_bytes(), &[0, 0]].concat();
        let stream = properties(&[(1, encoded), (2, words.clone()), (4, words)]);
        look(
            &mut over,
            &format!("words of 4 GB in encoding {page}"),
            &stream,
        );
    }
    // A metafile of 100,000 records that do nothing, and one whose records say they have no length.
    let nothing = vec![(0x0213u16, &[0u8, 0, 0, 0][..]); 100_000];
    look(
        &mut over,
        "a picture of 100,000 records that do nothing",
        &properties(&[(17, small_picture(3, &metafile(&nothing)))]),
    );
    let mut endless = metafile(&[(0x0213, &[0; 4000])]);
    endless[26..30].copy_from_slice(&0u32.to_le_bytes());
    look(
        &mut over,
        "a picture whose records have no length",
        &properties(&[(17, small_picture(3, &endless))]),
    );
    // Bitmaps that say they're larger than anything: two billion pixels each way, and a table of four billion
    // colours. And one that's a megabyte, which is more than is read of what a program wrote down.
    for (what, at, bits) in [
        ("two billion pixels wide and high", 4, 24u8),
        ("as wide as that, 1 bit a pixel", 4, 1),
    ] {
        let mut large = bitmap(64, 48);
        large[at..at + 4].copy_from_slice(&i32::MAX.to_le_bytes());
        large[8..12].copy_from_slice(&i32::MAX.to_le_bytes());
        large[14] = bits;
        let facts = look(
            &mut over,
            &format!("a bitmap {what}"),
            &properties(&[(17, small_picture(8, &large))]),
        );
        assert_eq!(facts.picture, None);
    }
    let mut colours = bitmap(64, 48);
    colours[14] = 8;
    colours[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    let facts = look(
        &mut over,
        "a bitmap with four billion colours",
        &properties(&[(17, small_picture(8, &colours))]),
    );
    assert_eq!(facts.picture, None);
    let facts = look(
        &mut over,
        "a bitmap of 2 MB",
        &properties(&[(17, small_picture(8, &bitmap(1000, 700)))]),
    );
    assert_eq!(facts.picture, None);
    let facts = look(
        &mut over,
        "a bitmap of 900 KB",
        &properties(&[(17, small_picture(8, &bitmap(640, 468)))]),
    );
    assert!(facts.picture.is_some_and(|picture| picture.len() > 800_000));
    over.none();
}
