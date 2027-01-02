//! Books and RTF files that were damaged at random: no reader may crash, and none may take long. Books come from anywhere.
//!
//! `cargo test` tries a few hundred. `DAMAGE=60 cargo test --release … damaged_at_random -- --ignored` goes on for a minute on all cores, and `DAMAGE_BOOKS=folder`
//! takes books from there as well. Nothing of a book is printed, only a number that makes the same damage again.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::epub::Epub;
use super::*;

/// Small, and the same on every computer.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Pieces that readers take seriously.
const WORDS: &[&[u8]] = &[
    b"<",
    b">",
    b"</",
    b"/>",
    b"&",
    b"&#x110000;",
    b"&amp",
    b"<![CDATA[",
    b"<!--",
    b"<table>",
    b"<tr><td>",
    b"</section>",
    b"<section>",
    b"<title>",
    b"<svg><image href=\"",
    b"{",
    b"}",
    b"\\",
    b"\\'",
    b"\\u-1 ",
    b"\\bin99 ",
    b"\\uc9",
    b"\\cell",
    b"\\row",
    b"\\*",
    b"id=\"",
    b"#",
    b"filepos=",
    b"recindex=",
    b"<mbp:pagebreak",
    b"kindle:pos:fid:VVVV:off:VVVVVVVVVV",
    b"\xff\xff\xff\xff",
    b"\0\0\0\0",
    b"\x7f\xff\xff\xff",
    b"\x80",
    b"INDX",
    b"TAGX",
];

fn damage(good: &[u8], dice: &mut Dice) -> Vec<u8> {
    let mut bad = good.to_vec();
    for _ in 0..=dice.below(6) {
        let at = dice.below(bad.len() + 1);
        let long = [1, 4, 40, 400, 4000][dice.below(5)];
        let end = (at + dice.below(long) + 1).min(bad.len());
        match dice.below(7) {
            0 if at < bad.len() => bad[at] = dice.next() as u8,
            1 if at < bad.len() => bad[at] ^= 1 << dice.below(8),
            2 => drop(bad.drain(at.min(end)..end)),
            3 => {
                let piece = bad[at.min(end)..end].to_vec();
                let to = dice.below(bad.len() + 1);
                bad.splice(to..to, piece);
            }
            4 => {
                let word = WORDS[dice.below(WORDS.len())];
                let times = [1, 1, 1, 300][dice.below(4)];
                bad.splice(at..at, word.repeat(times));
            }
            5 if dice.below(4) == 0 => bad.truncate(at),
            _ => {
                // A number in the front, where the headers are.
                let at = dice.below(bad.len().min(600) + 1);
                let to = (at + 4).min(bad.len());
                let word = (dice.next() as u32 >> dice.below(32)).to_be_bytes();
                bad[at..to].copy_from_slice(&word[..to - at]);
            }
        }
    }
    bad
}

/// The files of an EPUB, unpacked, so that the damage is in them and not in the ZIP.
#[derive(Clone)]
struct Files(HashMap<String, Vec<u8>>);

impl Container for Files {
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.0.keys().cloned().collect();
        names.sort();
        names
    }

    fn read(&mut self, name: &str, most: usize) -> Option<Got> {
        let bytes = self.0.get(name)?;
        let cut = bytes.len() > most;
        let bytes = bytes[..bytes.len().min(most)].to_vec();
        Some(Got { bytes, cut })
    }
}

fn unpacked(zip: &[u8]) -> Option<Files> {
    let mut zip = zip::ZipArchive::new(Cursor::new(zip)).ok()?;
    let mut files = HashMap::new();
    for n in 0..zip.len().min(300) {
        let file = zip.by_index(n).ok()?;
        let name = file.name().ok()?.to_string();
        let mut bytes = Vec::new();
        file.take(1 << 20).read_to_end(&mut bytes).ok()?;
        files.insert(name, bytes);
    }
    Some(Files(files))
}

fn read_all(book: Result<Box<dyn Volume>, Trouble>) {
    let Ok(mut book) = book else { return };
    let parts = book.book().parts.len();
    for part in (0..parts.min(6)).chain(parts.saturating_sub(2)..parts) {
        let Some((chapter, _)) = book.chapter(part) else {
            continue;
        };
        let pages = &chapter.pages;
        for (page, block) in chapter.places.values() {
            assert!(
                pages.get(*page).is_some_and(|p| *block < p.blocks.len()),
                "a place is nowhere"
            );
        }
        let runs = pages.iter().flat_map(|p| &p.blocks).flat_map(|b| &b.words);
        for run in runs.filter(|r| r.picture.starts_with(INSIDE)).take(5) {
            _ = book.picture(&run.picture, 1 << 20);
        }
    }
}

enum Sample {
    Whole(Vec<u8>),
    Epub(Files),
    Rtf(Vec<u8>),
}

fn samples() -> Vec<Sample> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/books/").to_string();
    let more = std::env::var("DAMAGE_BOOKS").ok();
    let mut all = Vec::new();
    let files = [Some(folder), more]
        .into_iter()
        .flatten()
        .flat_map(std::fs::read_dir);
    let mut files: Vec<_> = files.flatten().flatten().map(|f| f.path()).collect();
    files.sort();
    for path in files {
        let name = path.to_string_lossy().to_lowercase();
        // These are made to be large.
        if name.contains("bomb") || name.contains("200000") || name.ends_with(".csv") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if name.ends_with(".epub") {
            all.extend(unpacked(&bytes).map(Sample::Epub));
        } else if name.ends_with(".rtf") {
            all.push(Sample::Rtf(bytes));
        } else if bytes.len() < 4 << 20 {
            all.push(Sample::Whole(bytes));
        }
    }
    let letter = r#"{\rtf1\ansi\ansicpg932{\fonttbl{\f0\fcharset128 A;}{\f1\fcharset204 B;}}{\stylesheet{\s1 heading 1;}}\pard\s1 T\par\pard\f0\'83A\f1\'cf \u-10179?\u-8704?
{\listtext\'b7\tab}one\par{\field{\*\fldinst{HYPERLINK "https://a.b/c"}}{\fldrslt d}}\trowd\intbl a\cell b\cell\row{\pict 00}\par}"#;
    all.push(Sample::Rtf(letter.as_bytes().to_vec()));
    all
}

/// Damages one of them and reads it. Returns how long that took.
fn one(samples: &[Sample], seed: u64) -> Duration {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..8 {
        dice.next();
    }
    match &samples[dice.below(samples.len())] {
        Sample::Whole(good) => {
            let bad = damage(good, &mut dice);
            let begun = Instant::now();
            read_all(shelf::open_book(Box::new(Cursor::new(bad))));
            begun.elapsed()
        }
        Sample::Epub(files) => {
            let mut bad = files.clone();
            let names = bad.names();
            for _ in 0..=dice.below(3) {
                let name = &names[dice.below(names.len())];
                let worse = damage(&bad.0[name], &mut dice);
                bad.0.insert(name.clone(), worse);
            }
            let begun = Instant::now();
            read_all(Epub::open(bad).map(|e| Box::new(e) as Box<dyn Volume>));
            begun.elapsed()
        }
        Sample::Rtf(good) => {
            let bad = damage(good, &mut dice);
            let text = String::from_utf8_lossy(&bad);
            let begun = Instant::now();
            _ = crate::text_file::rtf::page(&text);
            begun.elapsed()
        }
    }
}

#[test]
fn books_damaged_in_a_few_hundred_ways() {
    let samples = samples();
    for seed in 1..400 {
        let took = one(&samples, seed);
        assert!(
            took < Duration::from_secs(10),
            "damage {seed} took {took:?}"
        );
    }
}

#[test]
#[ignore = "goes on for DAMAGE seconds on all cores"]
fn books_damaged_at_random() {
    let seconds = std::env::var("DAMAGE").ok().and_then(|n| n.parse().ok());
    let until = Instant::now() + Duration::from_secs(seconds.unwrap_or(30));
    let (samples, next, longest) = (samples(), AtomicU64::new(1000), AtomicU64::new(0));
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..cores.saturating_sub(4).max(1) {
            scope.spawn(|| {
                while Instant::now() < until {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    let caught = std::panic::catch_unwind(|| one(&samples, seed));
                    let took = caught
                        .unwrap_or_else(|_| panic!("damage {seed}"))
                        .as_millis() as u64;
                    if longest.fetch_max(took, Ordering::Relaxed) < took && took > 500 {
                        println!("damage {seed} took {took} ms");
                    }
                }
            });
        }
    });
    let (tried, longest) = (next.into_inner() - 1000, longest.into_inner());
    println!(
        "{tried} books damaged, {} samples, the longest took {longest} ms",
        samples.len()
    );
}

/// `DAMAGE_SEED=5507`: that one alone, as many times as it takes to see where the time goes.
#[test]
#[ignore = "one damage by its number"]
fn one_damaged_book() {
    let seeds = std::env::var("DAMAGE_SEED").unwrap();
    let samples = samples();
    for seed in seeds.split(',').filter_map(|s| s.parse().ok()) {
        let mut dice = Dice(u64::wrapping_mul(seed, 0x9E37_79B9_7F4A_7C15) | 1);
        for _ in 0..8 {
            dice.next();
        }
        let n = dice.below(samples.len());
        let what = match &samples[n] {
            Sample::Whole(b) => format!("a file of {} bytes", b.len()),
            Sample::Epub(f) => {
                let longest = f.0.values().map(Vec::len).max();
                format!("an EPUB, the longest file {longest:?}")
            }
            Sample::Rtf(b) => format!("an RTF of {} bytes", b.len()),
        };
        println!(
            "damage {seed}: sample {n}, {what}: {:?}",
            one(&samples, seed)
        );
    }
}
