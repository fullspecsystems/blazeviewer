use super::*;
use crate::transcription::text::Page as Text;

fn sung(at: &[f64], text: &str, screen: usize) -> SungLine {
    let words = text.split(' ').zip(at).map(|(text, at)| SungWord {
        at: Duration::from_secs_f64(*at),
        text: text.into(),
    });
    let words: Vec<SungWord> = words.collect();
    SungLine {
        end: words.last().unwrap().at + Duration::from_millis(500),
        words,
        screen,
    }
}

/// Each line on a line of its own, verses apart, and every word leads to its moment.
#[test]
fn a_page_of_verses() {
    let page = Text::of_lyrics(&[
        sung(&[10.0, 10.5, 11.0], "One two three", 0),
        sung(&[12.0, 12.5], "Four five", 0),
        // The next screen is another verse.
        sung(&[14.0, 14.5], "Six seven", 1),
        // On this disc one line after the other is replaced, and that's no reason for a new verse.
        sung(&[16.0], "Eight", 2),
        // A long pause is one.
        sung(&[60.0], "Nine", 2),
    ]);
    let texts: Vec<String> = page.paragraphs.iter().map(|p| p.text()).collect();
    assert_eq!(
        texts,
        ["One two three\nFour five", "Six seven\nEight", "Nine"]
    );
    let first = &page.paragraphs[0];
    let at = |what: &str| {
        first
            .time_at(first.text().find(what).unwrap())
            .as_secs_f64()
    };
    assert_eq!(
        [at("One"), at("three"), at("Four"), at("five")],
        [10.0, 11.0, 12.0, 12.5]
    );
    assert_eq!(page.at(Duration::from_secs_f64(12.6)), Some((0, 1)));
    assert_eq!(page.find("five six").len(), 0);
    assert_eq!(page.find("seven").len(), 1);
}

/// What the crate's own reader says, and what's left out of it: a song it knows too little of, and lines with a letter it couldn't read.
#[test]
fn only_what_was_read_well_is_shown() {
    let word = |text: &str, start| blaze_cdg::LyricWord {
        text: text.into(),
        start,
        end: start + 0.4,
    };
    let line = |words: &[(&str, f64)]| blaze_cdg::LyricLine {
        words: words.iter().map(|&(t, at)| word(t, at)).collect(),
    };
    let read = |share_read| blaze_cdg::Lyrics {
        lines: vec![
            line(&[("One", 10.0), ("two", 10.5)]),
            line(&[("thr□e", 12.0), ("four", 12.5)]),
            line(&[("Five", 21.0)]),
        ],
        share_read,
        is_timed: true,
    };
    let screens = [9.0, 20.0];
    let good = shapes(read(0.96), &screens);
    let lines: Vec<_> = good
        .lines
        .iter()
        .map(|l| (l.words.len(), l.screen))
        .collect();
    assert_eq!(
        (lines, good.all, good.timed),
        (vec![(2, 1), (1, 2)], true, true)
    );
    assert_eq!(good.lines[0].words[1].at, Duration::from_millis(10_500));
    let bad = shapes(read(0.94), &screens);
    assert!(bad.lines.is_empty() && bad.all);
}

#[test]
fn a_picture_gets_larger_without_squares() {
    // Black and white side by side.
    let small = [0, 0, 0, 255, 255, 255, 255, 255];
    let big = enlarged(&small, 2, 1, 3);
    let red: Vec<u8> = big.chunks(4).map(|p| p[0]).take(6).collect();
    assert_eq!((red[0], red[5]), (0, 255));
    assert!(red.is_sorted() && red[2] > 0 && red[3] < 255, "{red:?}");
    assert_eq!(big.len(), 6 * 3 * 4);
}

/// With the system's own reader, for whoever changes something about it: `PB_KARAOKE=song.cdg cargo test ... reads_a_real_song -- --ignored --nocapture`. It says how much was read and how
/// long that took, and the words only with `PB_KARAOKE_WORDS=1`, since they're mostly somebody's.
#[test]
#[ignore = "needs a song, and a system with a text reader"]
fn reads_a_real_song() {
    let path = std::env::var("PB_KARAOKE").expect("PB_KARAOKE");
    let song = Song::from_bytes(&std::fs::read(path).unwrap());
    let begun = std::time::Instant::now();
    let (mut first, mut all) = (None, Vec::new());
    if std::env::var_os("PB_KARAOKE_SHAPES").is_some() {
        all = read_shapes(&song).lines.to_vec();
    } else {
        read(&song, crate::image_text::lines_in, |lyrics| {
            if !lyrics.lines.is_empty() {
                first.get_or_insert_with(|| begun.elapsed());
            }
            all = lyrics.lines.to_vec();
            true
        });
    }
    let words: usize = all.iter().map(|l| l.words.len()).sum();
    let page = Text::of_lyrics(&all);
    println!(
        "{} lines, {words} words, {} verses, the first after {first:?}, all after {:?}",
        all.len(),
        page.paragraphs.len(),
        begun.elapsed()
    );
    let early = |l: &SungLine| l.words.windows(2).any(|w| w[1].at < w[0].at);
    assert!(!all.iter().any(early) && all.is_sorted_by_key(SungLine::start));
    if std::env::var_os("PB_KARAOKE_WORDS").is_some() {
        for line in &all {
            let words = line
                .words
                .iter()
                .map(|w| format!("{:.2} {}", w.at.as_secs_f64(), w.text));
            println!("{}", words.collect::<Vec<_>>().join(" | "));
        }
    }
}
