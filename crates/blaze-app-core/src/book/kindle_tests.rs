use super::*;
use crate::book::shelf::open_book;

fn open(bytes: Vec<u8>) -> Result<Kindle, Trouble> {
    Kindle::open(Box::new(std::io::Cursor::new(bytes)))
}

fn bytes(name: &str) -> Vec<u8> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/");
    std::fs::read(format!("{folder}{name}")).unwrap()
}

fn words(book: &mut dyn Volume) -> Vec<String> {
    let mut all = Vec::new();
    for part in 0..book.book().parts.len() {
        let (chapter, _) = book.chapter(part).unwrap_or_default();
        for block in chapter.pages.iter().flat_map(|p| &p.blocks) {
            let cells = block.rows.iter().flatten().map(|c| c.iter());
            let runs = cells.flatten().chain(&block.words);
            let text: String = runs.map(|r| &*r.text).collect::<Vec<_>>().join("");
            let signs = |c: char| !c.is_alphanumeric();
            all.extend(
                text.split(signs)
                    .filter(|w| !w.is_empty())
                    .map(str::to_string),
            );
        }
    }
    all
}

#[test]
fn an_old_book() {
    let mut book = open(bytes("old.mobi")).unwrap();
    let about = book.book().clone();
    assert!(about.format.starts_with("Mobipocket"), "{}", about.format);
    assert!(!about.title.is_empty() && about.cover.is_some());
    let cover = format!("{INSIDE}{}", about.cover.unwrap());
    let cover = Volume::picture(&mut book, &cover, MOST).unwrap();
    assert!(cover.starts_with(b"\x89PNG") || cover.starts_with(b"\xff\xd8"));
    // A picture by its number, and a link by its place.
    let (mut links, mut pictures) = (Vec::new(), Vec::new());
    for part in 0..about.parts.len() {
        let (chapter, _) = book.chapter(part).unwrap();
        for run in chapter
            .pages
            .iter()
            .flat_map(|p| &p.blocks)
            .flat_map(|b| &b.words)
        {
            links.extend(Some(&run.link).filter(|l| l.starts_with(INSIDE)).cloned());
            pictures.extend(Some(&run.picture).filter(|p| !p.is_empty()).cloned());
        }
    }
    assert!(pictures.len() > 1, "the cover, and one in the text");
    assert!(pictures
        .iter()
        .all(|p| Volume::picture(&mut book, p, MOST).is_some()));
    let (part, name) = links[0]
        .strip_prefix(INSIDE)
        .unwrap()
        .split_once('#')
        .unwrap();
    let (chapter, _) = book.chapter(part.parse().unwrap()).unwrap();
    assert!(chapter.places.contains_key(name), "{links:?}");
    // The same words when nothing is packed.
    let mut plain = open(bytes("old-not-compressed.mobi")).unwrap();
    assert!(!words(&mut plain).is_empty());
    assert_eq!(words(&mut plain), words(&mut book));
}

#[test]
fn a_text_from_before_there_were_books() {
    let mut text = open(bytes("palmdoc.prc")).unwrap();
    assert_eq!(text.book().format, "PalmDOC");
    assert!(!words(&mut text).is_empty());
}

#[test]
fn whats_wrong_has_its_message() {
    for (name, why) in [
        ("locked.mobi", Trouble::Locked),
        ("program.prc", Trouble::NoBook),
        ("unknown-compression.mobi", Trouble::Unknown),
    ] {
        assert_eq!(open(bytes(name)).err(), Some(why), "{name}");
        let file = Box::new(std::io::Cursor::new(bytes(name)));
        assert_eq!(open_book(file).err(), Some(why), "{name}");
    }
    for name in [
        "records-past-the-end.mobi",
        "says-4-GB-of-text.mobi",
        "looks-back-before-the-start.mobi",
    ] {
        match open(bytes(name)) {
            Ok(mut book) => assert!(words(&mut book).len() < 100_000, "{name}"),
            Err(why) => assert_eq!(why, Trouble::Damaged, "{name}"),
        }
    }
}

/// Any byte of a file can be wrong, and a file can end anywhere.
#[test]
fn damaged_files_dont_stop_blaze() {
    for name in ["old.mobi", "palmdoc.prc"] {
        let good = bytes(name);
        for n in 0..600 {
            let mut bad = good.clone();
            let at = (n * 7919) % bad.len().min(1200);
            bad[at] = [0, 255, 128, bad[at] ^ 64][n % 4];
            if n % 5 == 0 {
                bad.truncate((n * 104_729) % good.len());
            }
            if let Ok(mut book) = open(bad) {
                for part in 0..book.book().parts.len().min(20) {
                    _ = book.chapter(part);
                }
            }
        }
    }
}

#[test]
fn text_is_unpacked() {
    let mut text = Vec::new();
    // Plain letters, two that are taken as they are, a space and a letter in one, and three from five back.
    unpack(b"hello\x02\xff\xfe\xc1", &mut text);
    assert_eq!(text, b"hello\xff\xfe A");
    let back = (5u16 << 3) | 0x8000;
    unpack(&[&b"abcde"[..], &back.to_be_bytes()].concat(), &mut text);
    assert!(text.ends_with(b"abcdeabc"));
    // Not from the record before.
    let (long, mut text) = ((9u16 << 3) | 0x8000, b"before it".to_vec());
    unpack(&long.to_be_bytes(), &mut text);
    assert_eq!(text, b"before it");
    assert_eq!(without_trail(b"words\x81", 0b10), b"words");
    assert_eq!(without_trail(b"words\x01\x00", 0b1), b"words\x01");
}

/// `KINDLE=book.mobi EPUB=the-same.epub`: the same words in the same order. Prints numbers only.
#[test]
#[ignore = "needs two files of the same book"]
fn the_same_words_as_the_epub() {
    let file = |name| std::fs::File::open(std::env::var(name).unwrap()).unwrap();
    let mut kindle = open_book(Box::new(file("KINDLE"))).unwrap();
    let mut epub = open_book(Box::new(file("EPUB"))).unwrap();
    let (a, b) = (words(kindle.as_mut()), words(epub.as_mut()));
    let first = a.iter().zip(&b).position(|(a, b)| a != b);
    let book = kindle.book();
    let leads = book.contents.iter().filter(|l| l.part.is_some()).count();
    println!(
        "book {}: {} parts, {} lines of contents ({leads} lead somewhere), {} words, {} in the EPUB, the first difference at {first:?}",
        book.format, book.parts.len(), book.contents.len(), a.len(), b.len()
    );
    // Going along both, a few words that only one of them has are passed over.
    let (mut i, mut j, mut only_a, mut only_b) = (0, 0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let same = |i: usize, j: usize| (0..4).all(|n| a.get(i + n) == b.get(j + n));
        let steps = (1..2000usize).flat_map(|n| (0..=n).map(move |k| (k, n - k)));
        let Some((x, y)) = steps.into_iter().find(|(x, y)| same(i + x, j + y)) else {
            break;
        };
        (only_a, only_b) = (only_a + x, only_b + y);
        (i, j) = (i + x, j + y);
    }
    println!(
        "book: in order to {i} and {j}, {only_a} only in the Kindle's, {only_b} only in the other"
    );
}
