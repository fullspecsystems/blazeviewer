//! What the Details panel says about an audio file (task #179), as in the approved mockup.
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use blaze_decode::audio_input::AudioFacts;
use blaze_decode::chapters::{self, Chapter};
use blaze_decode::SongCard;
#[cfg(feature = "ffprobe")]
use blaze_tags::rate_control;
use blaze_tags::{Field, RateControl, Tags};

use crate::cue_sheet;
use crate::panels::DetailRow;
use crate::song_file::SongFile;
use crate::video::format_video_duration;

/// A song's entry in the Details cache.
#[derive(Clone, Debug, Default)]
pub struct Track {
    pub rows: Vec<DetailRow>,
    /// `None` when the decoder couldn't open it.
    pub facts: Option<AudioFacts>,
    pub chapters: Arc<[Chapter]>,
    /// When there's a picture in place of the cover, by its start. Most belong to a chapter, but a
    /// podcast can have several in one.
    pub pictured: Arc<[Range<Duration>]>,
    /// A podcast or an audiobook, by its genre.
    pub spoken: bool,
    /// Which reading this is, for the chapter menu.
    pub generation: u64,
}

/// Whether a song is as long as it was `said` to be. Counting often finds a little more, such as the
/// end of a module fading out, and that's no reason for another number.
pub fn same_length(said: Option<Duration>, counted: Duration) -> bool {
    said.is_some_and(|d| d.abs_diff(counted) <= Duration::from_millis(500))
}

/// The length to show: what was counted, unless that's only the rounding of what the file says. The same before a song
/// plays and while it does, and on its card.
pub fn shown_length(said: Option<Duration>, counted: Option<Duration>) -> Option<Duration> {
    counted.filter(|&c| !same_length(said, c)).or(said)
}

impl Track {
    /// Replace a guess, or what the file says if that's wrong, with the length that was counted.
    /// Whether that changed anything.
    pub fn correct(&mut self, length: Duration) -> bool {
        let wrong = |f: &&mut AudioFacts| f.estimated || !same_length(f.duration, length);
        let Some(facts) = self.facts.as_mut().filter(wrong) else {
            return false;
        };
        facts.duration = Some(length);
        facts.estimated = false;
        for row in &mut self.rows {
            if let DetailRow::Pair { label, value } = row {
                if label == "Duration" {
                    *value = format_video_duration(length);
                }
            }
        }
        true
    }

    /// `beside` reads the list of tracks in the song's folder, if that's worth a look.
    pub fn new(
        tags: &Tags,
        shown: &AudioFacts,
        facts: Option<AudioFacts>,
        beside: impl FnOnce() -> Vec<Chapter>,
        generation: u64,
    ) -> Self {
        let chapters = marks(tags, facts.as_ref(), beside);
        Track {
            rows: rows(tags, Some(shown), &chapters),
            chapters: chapters.into(),
            pictured: pictured(tags),
            spoken: tags
                .joined(Field::Genre)
                .is_some_and(|g| crate::playback_speed::spoken_genre(&g)),
            facts,
            generation,
        }
    }
}

fn pictured(tags: &Tags) -> Arc<[Range<Duration>]> {
    let all = tags.chapters.iter().enumerate();
    let own = all.filter(|(_, c)| c.picture.is_some());
    let time = |(i, c): (usize, &blaze_tags::Chapter)| {
        let next = tags.chapters.get(i + 1).map(|n| n.start_ms);
        let end = c.end_ms.filter(|&end| end > c.start_ms).or(next);
        let end = end.map_or(Duration::MAX, Duration::from_millis);
        Duration::from_millis(c.start_ms)..end
    };
    own.map(time).collect()
}

/// Its chapters: the tags', which can have pictures, what the container says, or the tracks of a CD in
/// one file. A FLAC's own list of those has no titles, so one with titles is better.
fn marks(
    tags: &Tags,
    facts: Option<&AudioFacts>,
    beside: impl FnOnce() -> Vec<Chapter>,
) -> Vec<Chapter> {
    let one = |c: &blaze_tags::Chapter| {
        let title = c.title.as_deref().unwrap_or_default();
        Chapter::new(Duration::from_millis(c.start_ms), title)
    };
    let titled = |marks: &Vec<Chapter>| marks.iter().any(|m| !m.title.is_empty());
    let mut lists = vec![
        tags.chapters.iter().map(one).collect(),
        facts.map(|f| f.chapters.clone()).unwrap_or_default(),
        tags.get(Field::CueSheet)
            .next()
            .map(cue_sheet::inside)
            .unwrap_or_default(),
    ];
    if !lists.iter().any(titled) {
        lists.push(beside());
    }
    let best = lists.iter().position(titled);
    let best = best.or(lists.iter().position(|l| !l.is_empty()));
    let mut marks = best.map(|i| lists.swap_remove(i)).unwrap_or_default();
    // An estimated end is no reason to leave one out.
    let end = facts.filter(|f| !f.estimated).and_then(|f| f.duration);
    chapters::normalize(&mut marks, end);
    marks
}

/// What the decoder says about a file, in `container`. `None` if it can't be opened.
#[cfg(feature = "ffprobe")]
pub fn facts(
    song: SongFile<'_>,
    container: &str,
    cancel: Option<&AtomicBool>,
) -> Option<AudioFacts> {
    let mut facts = blaze_decode::audio_facts(&song.input().ok()?, cancel).ok()?;
    if facts.format == "PCM" {
        facts.format = container.into(); // "WAV" or "AIFF" says more
    }
    if container == crate::audio::AudioContainer::Mpeg.name() {
        let file = song.open(crate::metered::Budget::COVER_AND_TAGS, cancel);
        facts.coding = file.ok().and_then(|mut f| rate_control(f.as_mut()));
    }
    Some(facts)
}

#[cfg(not(feature = "ffprobe"))]
pub fn facts(_: SongFile<'_>, _: &str, _: Option<&AtomicBool>) -> Option<AudioFacts> {
    None
}

/// The card for a song without a cover, as in the approved mockup. `size` is the file's.
pub fn card(tags: &Tags, name: &str, size: u64, facts: &AudioFacts) -> SongCard {
    let text = |field| said(tags, Some(facts), field).map(|v| one_line(&v));
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    rows.extend(text(Field::Album).map(|v| ("Album", v)));
    rows.extend(text(Field::Track).map(|v| ("Track", of(v))));
    rows.extend(text(Field::Date).map(|v| ("Date", v)));
    let bare = rows.is_empty();
    let mut format = vec![facts.format.clone()];
    if let Some(module) = &facts.module {
        rows.insert(0, ("File", one_line(file)));
        format = vec![module.format.clone(), voices(module)];
    } else {
        format.extend(bit_rate(tags, facts).filter(|_| !goes_without_saying(facts)));
        format.extend(rate(facts));
        format.extend(channels(facts).map(|c| c.to_lowercase()));
    }
    rows.push(("Format", format.join(", ")));
    rows.extend(length(facts).map(|d| ("Duration", d)));
    // Nobody knows it for a file that isn't there any more.
    if bare && size > 0 {
        rows.push(("Size", crate::meta::human_bytes(size)));
    }
    if facts.module.is_none() {
        rows.push(("File", one_line(file)));
    }
    SongCard {
        format: match facts.format.as_str() {
            "Monkey's Audio" => "APE".into(),
            "Musepack" => "MPC".into(),
            other => other.split(' ').next().unwrap_or_default().into(),
        },
        title: text(Field::Title).unwrap_or_else(|| one_line(stem)),
        artist: text(Field::Artist).unwrap_or_default(),
        rows,
        opening: facts.module.as_ref().map(|m| m.opening.clone()),
        unread: false,
    }
}

/// What a tag says, or a tracker module about itself.
fn said(tags: &Tags, facts: Option<&AudioFacts>, field: Field) -> Option<String> {
    let module = facts.and_then(|f| f.module.as_ref());
    let own = module.map(|m| match field {
        Field::Title => m.title.clone(),
        Field::Artist => m.artist.clone(),
        Field::Date => m.date.split('T').next().unwrap_or_default().to_string(),
        _ => String::new(),
    });
    tags.joined(field).or(own.filter(|v| !v.trim().is_empty()))
}

/// A tracker's channels each play one note at a time, and have nothing to do with speakers.
fn voices(module: &blaze_modules::Facts) -> String {
    match module.channels {
        1 => "1 channel".into(),
        n => format!("{n} channels"),
    }
}

/// Tags can hold anything, and as much of it as they like.
fn one_line(text: &str) -> String {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .collect();
    let words: Vec<&str> = words.into_iter().filter(|w| !w.is_empty()).collect();
    words.join(" ").chars().take(300).collect()
}

/// "3/12" is the third of twelve.
fn of(v: String) -> String {
    match v.split_once('/') {
        Some((n, all)) if !all.is_empty() => format!("{n} of {all}"),
        _ => v,
    }
}

fn rate(f: &AudioFacts) -> Option<String> {
    let kilohertz = f64::from(f.rate) / 1000.0;
    let bits = f.bits.map(|b| format!(", {b}-bit")).unwrap_or_default();
    let megahertz = f.rate >= 1_000_000; // DSD
    let (n, unit) = if megahertz {
        (kilohertz / 1000.0, "MHz")
    } else {
        (kilohertz, "kHz")
    };
    (f.rate > 0).then(|| format!("{n} {unit}{bits}"))
}

/// "128 kbps CBR", "245 kbps VBR" for an average, or "about 160 kbps VBR" when the file doesn't say.
fn bit_rate(tags: &Tags, f: &AudioFacts) -> Option<String> {
    let seconds = f.duration.unwrap_or_default().as_secs_f64();
    let pictures = if f.bitrate_of_file && seconds > 0.0 {
        let bytes: u64 = tags.pictures.iter().map(|p| p.stored_len()).sum();
        (bytes as f64 * 8.0 / seconds) as u64
    } else {
        0
    };
    let kilobits = (f.bitrate?.saturating_sub(pictures) + 500) / 1000;
    let coding = match f.coding {
        Some(RateControl::Constant) => " CBR",
        Some(RateControl::Average) => " ABR",
        Some(RateControl::Variable) => " VBR",
        None => "",
    };
    let kilobits_said = blaze_hud::hud::format_thousands(kilobits);
    // Without a header, FFmpeg takes the rate of the first frames, and the length from that. AC-3, DTS and AMR
    // say their rate in every frame.
    let varies = f.coding == Some(RateControl::Variable) || f.format == "AAC";
    let guessed = f.estimated && varies;
    let about = if guessed { "about " } else { "" };
    (kilobits > 0).then(|| format!("{about}{kilobits_said} kbps{coding}"))
}

/// A WAV's bit rate only repeats its sample rate, bits and channels. On the card there's no room for that.
fn goes_without_saying(f: &AudioFacts) -> bool {
    let each_second = u64::from(f.rate) * u64::from(f.channels);
    let plain = f.bits.map(|bits| each_second * u64::from(bits));
    // A little more is the file's own structure.
    plain.is_some_and(|plain| f.bitrate.is_some_and(|b| b.abs_diff(plain) * 100 <= plain))
}

fn channels(f: &AudioFacts) -> Option<String> {
    Some(match f.channels {
        0 => return None,
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} channels"),
    })
}

/// "4:12", or "about 4:12" when the file doesn't say.
pub fn length(facts: &AudioFacts) -> Option<String> {
    let about = if facts.estimated { "about " } else { "" };
    let length = format_video_duration(facts.duration?);
    Some(format!("{about}{length}"))
}

pub fn rows(tags: &Tags, facts: Option<&AudioFacts>, chapters: &[Chapter]) -> Vec<DetailRow> {
    let mut out = Vec::new();
    section(&mut out, "Track", track(tags, facts));
    section(&mut out, "Audio", audio(tags, facts));
    module(&mut out, facts);
    section(&mut out, "Pictures", pictures(tags));
    if !chapters.is_empty() {
        out.push(heading("Chapters"));
        out.extend(chapter_rows(chapters));
    }
    section(&mut out, "Tags", {
        let mut found = tags.found.clone();
        found.dedup();
        let kinds = (!found.is_empty()).then(|| ("Format", found.join(", ")));
        kinds.into_iter().collect()
    });
    if let Some(lyrics) = tags.joined(Field::Lyrics) {
        out.push(heading("Lyrics"));
        out.push(DetailRow::Body { text: lyrics });
    }
    out
}

fn heading(title: &str) -> DetailRow {
    DetailRow::Span {
        text: title.into(),
        bold: true,
    }
}

fn section<L: Into<String>>(out: &mut Vec<DetailRow>, title: &str, pairs: Vec<(L, String)>) {
    if !pairs.is_empty() {
        out.push(heading(title));
    }
    out.extend(pairs.into_iter().map(|(label, value)| DetailRow::Pair {
        label: label.into(),
        value,
    }));
}

/// What the author of a tracker module left in it. The names of its samples and instruments are as
/// often a letter to the world as they're names, so every line of them is shown as it is.
fn module(out: &mut Vec<DetailRow>, facts: Option<&AudioFacts>) {
    let Some(module) = facts.and_then(|f| f.module.as_ref()) else {
        return;
    };
    let mut body = |title: &str, text: String| {
        if !text.trim().is_empty() {
            out.push(heading(title));
            out.push(DetailRow::Body { text });
        }
    };
    body("Message", module.message.clone());
    let list = |names: &[String]| {
        let line = |(i, name): (usize, &String)| format!("{:02}  {name}", i + 1);
        let lines = names.iter().enumerate().map(line);
        let lines: Vec<String> = lines.map(|l| l.trim_end().to_string()).collect();
        if names.iter().all(|n| n.trim().is_empty()) {
            String::new()
        } else {
            lines.join("\n")
        }
    };
    body("Instruments", list(&module.instruments));
    body("Samples", list(&module.samples));
}

fn track(tags: &Tags, facts: Option<&AudioFacts>) -> Vec<(&'static str, String)> {
    let all = [
        ("Title", Field::Title),
        ("Artist", Field::Artist),
        ("Album Artist", Field::AlbumArtist),
        ("Album", Field::Album),
        ("Track", Field::Track),
        ("Disc", Field::Disc),
        ("Date", Field::Date),
        ("Genre", Field::Genre),
        ("Composer", Field::Composer),
        ("Comment", Field::Comment),
    ];
    let same = tags.joined(Field::AlbumArtist) == tags.joined(Field::Artist);
    let all = all.into_iter().filter_map(|(label, field)| {
        let value = said(tags, facts, field)?;
        Some(match field {
            Field::AlbumArtist if same => return None,
            Field::Track | Field::Disc => (label, of(value)),
            _ => (label, value),
        })
    });
    all.collect()
}

fn audio(tags: &Tags, facts: Option<&AudioFacts>) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if let Some((f, m)) = facts.and_then(|f| Some((f, f.module.as_ref()?))) {
        out.push(("Format", m.format.clone()));
        let tracker = Some(&m.tracker).filter(|t| !t.is_empty());
        out.extend(tracker.map(|t| ("Tracker", t.clone())));
        out.push(("Channels", m.channels.to_string()));
        out.push(("Patterns", m.patterns.to_string()));
        out.extend(length(f).map(|d| ("Duration", d)));
    } else if let Some(f) = facts {
        out.push(("Format", f.format.clone()));
        out.extend(rate(f).map(|r| ("Sample Rate", r)));
        out.extend(channels(f).map(|c| ("Channels", c)));
        out.extend(bit_rate(tags, f).map(|b| ("Bitrate", b)));
        out.extend(length(f).map(|d| ("Duration", d)));
    }
    let gain = tags
        .joined(Field::TrackGain)
        .or(tags.joined(Field::AlbumGain));
    out.extend(gain.map(|g| ("ReplayGain", g.replacen('-', "\u{2212}", 1))));
    out
}

fn pictures(tags: &Tags) -> Vec<(&'static str, String)> {
    let mut names: Vec<&str> = tags.pictures.iter().map(|p| picture(p.kind)).collect();
    if names.is_empty() {
        return Vec::new();
    }
    names.dedup();
    let mut list = names.join(", ");
    if let Some(rest) = list.get(1..).map(str::to_lowercase) {
        list.replace_range(1.., &rest);
    }
    vec![("Embedded", list)]
}

fn picture(kind: u8) -> &'static str {
    match kind {
        1 | 2 => "Icon",
        3 => "Front cover",
        4 => "Back cover",
        5 => "Booklet",
        6 => "Disc",
        7 | 8 => "Artist",
        9 => "Conductor",
        10 => "Band",
        11 => "Composer",
        12 => "Lyricist",
        13 => "Recording location",
        14 => "Recording session",
        15 => "Performance",
        18 => "Illustration",
        19 => "Band logo",
        20 => "Publisher logo",
        _ => "Other",
    }
}

fn chapter_rows(marks: &[Chapter]) -> impl Iterator<Item = DetailRow> + '_ {
    marks.iter().enumerate().map(|(row, c)| DetailRow::Chapter {
        row,
        time: format_video_duration(c.start),
        title: match c.title.as_str() {
            "" => format!("Chapter {}", row + 1),
            title => title.into(),
        },
    })
}

#[cfg(test)]
mod tests {

    /// A module counted at 61.6 s and said to be 61.4 s showed 1:02 on the bar until it played, then 1:01, as its card
    /// did (Windows, 0.11.1 review).
    #[test]
    fn a_length_is_shown_the_same_before_and_while_it_plays() {
        let s = |ms| Some(Duration::from_millis(ms));
        assert_eq!(
            shown_length(s(61_400), s(61_600)),
            s(61_400),
            "only the rounding"
        );
        assert_eq!(
            shown_length(s(61_400), s(70_000)),
            s(70_000),
            "the file is wrong"
        );
        assert_eq!(shown_length(None, s(61_600)), s(61_600));
        assert_eq!(shown_length(s(61_400), None), s(61_400));
        assert_eq!(shown_length(None, None), None);
    }

    use super::*;

    fn text(rows: &[DetailRow]) -> Vec<String> {
        let line = |r: &DetailRow| match r {
            DetailRow::Span { text, .. } => format!("# {text}"),
            DetailRow::Pair { label, value } => format!("{label}: {value}"),
            DetailRow::Chapter { .. } => r.line(),
            DetailRow::Body { text } => text.clone(),
            other => panic!("{other:?}"),
        };
        rows.iter().map(line).collect()
    }

    fn id3(frames: &[(&str, &[u8])]) -> Vec<u8> {
        let one = |(id, body): &(&str, &[u8])| {
            let len = (body.len() as u32).to_be_bytes();
            [id.as_bytes(), &len, &[0, 0], body].concat()
        };
        let body: Vec<u8> = frames.iter().flat_map(one).collect();
        let n = body.len();
        [
            &b"ID3\x03\0\0\0\0"[..],
            &[(n >> 7) as u8, n as u8 & 127],
            &body,
            &[0; 200],
        ]
        .concat()
    }

    #[test]
    fn a_song_as_in_the_mockup() {
        let file = id3(&[
            ("TIT2", b"\0City Lights"),
            ("TPE1", b"\0Blaze Test Band"),
            ("TPE2", b"\0Blaze Test Band"),
            ("TALB", b"\0Night Drive"),
            ("TRCK", b"\x003/12"),
            ("TPOS", b"\x001"),
            ("TXXX", b"\0replaygain_track_gain\0-6.20 dB"),
            ("APIC", b"\0image/png\0\x03\0x"),
            ("APIC", b"\0image/png\0\x04\0y"),
            (
                "CHAP",
                b"a\0\0\0\0\0\0\0\x27\x10\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF",
            ),
            ("USLT", b"\0eng\0Street lamps blur into a line"),
        ]);
        let facts = AudioFacts {
            format: "FLAC".into(),
            rate: 96_000,
            bits: Some(24),
            channels: 2,
            bitrate: Some(2_210_000),
            duration: Some(Duration::from_secs(252)),
            ..Default::default()
        };
        let tags = blaze_tags::tags(&mut &file[..]);
        let rows = rows(&tags, Some(&facts), &marks(&tags, Some(&facts), Vec::new));
        assert_eq!(
            text(&rows),
            [
                "# Track",
                "Title: City Lights",
                "Artist: Blaze Test Band",
                "Album: Night Drive",
                "Track: 3 of 12",
                "Disc: 1",
                "# Audio",
                "Format: FLAC",
                "Sample Rate: 96 kHz, 24-bit",
                "Channels: Stereo",
                "Bitrate: 2,210 kbps",
                "Duration: 4:12",
                "ReplayGain: \u{2212}6.20 dB",
                "# Pictures",
                "Embedded: Front cover, back cover",
                "# Chapters",
                "0:00: Chapter 1",
                "# Tags",
                "Format: ID3v2.3",
                "# Lyrics",
                "Street lamps blur into a line",
            ]
        );
    }

    #[test]
    fn the_card_of_a_song() {
        let file = id3(&[
            ("TIT2", &b"\0City\nLights"[..]),
            ("TPE1", b"\0Blaze Test Band"),
            ("TALB", b"\0Night Drive"),
            ("TRCK", b"\x003/12"),
        ]);
        let mut facts = AudioFacts {
            format: "FLAC".into(),
            rate: 96_000,
            bits: Some(24),
            channels: 2,
            duration: Some(Duration::from_secs(252)),
            ..Default::default()
        };
        let tags = blaze_tags::tags(&mut &file[..]);
        let said = |c: &SongCard| {
            let rows = c.rows.iter().map(|(k, v)| format!("{k}: {v}"));
            rows.collect::<Vec<_>>().join("; ")
        };
        let one = card(&tags, "music/03 City Lights.flac", 47_100_000, &facts);
        assert_eq!(
            (&*one.title, &*one.artist),
            ("City Lights", "Blaze Test Band")
        );
        assert_eq!(
            (&*one.format, &*said(&one)),
            (
                "FLAC",
                "Album: Night Drive; Track: 3 of 12; Format: FLAC, 96 kHz, 24-bit, stereo; \
                 Duration: 4:12; File: 03 City Lights.flac"
            )
        );
        // Nothing but a name.
        facts = AudioFacts {
            format: "Musepack".into(),
            ..Default::default()
        };
        let one = card(&Tags::default(), "Voice memo.mpc", 1_300_000, &facts);
        assert_eq!(
            (&*one.title, &*one.artist, &*one.format),
            ("Voice memo", "", "MPC")
        );
        assert_eq!(
            said(&one),
            "Format: Musepack; Size: 1 MB; File: Voice memo.mpc"
        );
    }

    /// The owner, 2026-12-25: "MP3 44.1 kHz stereo" says what they all are.
    #[test]
    fn the_card_says_how_a_song_is_encoded() {
        let format = |facts: AudioFacts| {
            let card = card(&Tags::default(), "song.x", 1, &facts);
            let row = card.rows.into_iter().find(|r| r.0 == "Format");
            row.unwrap().1
        };
        let facts = |format: &str, bitrate, coding, bits| AudioFacts {
            format: format.into(),
            rate: 44_100,
            channels: 2,
            bitrate,
            coding,
            bits,
            ..Default::default()
        };
        use RateControl::*;
        for (given, said) in [
            (
                facts("MP3", Some(128_000), Some(Constant), None),
                "MP3, 128 kbps CBR, 44.1 kHz, stereo",
            ),
            (
                facts("MP3", Some(192_400), Some(Average), None),
                "MP3, 192 kbps ABR, 44.1 kHz, stereo",
            ),
            (
                facts("Opus", Some(96_000), Some(Variable), None),
                "Opus, 96 kbps VBR, 44.1 kHz, stereo",
            ),
            (
                facts("AAC", Some(256_000), None, None),
                "AAC, 256 kbps, 44.1 kHz, stereo",
            ),
            (
                facts("FLAC", Some(912_000), None, Some(16)),
                "FLAC, 912 kbps, 44.1 kHz, 16-bit, stereo",
            ),
            (
                facts("WAV", Some(1_411_400), None, Some(16)),
                "WAV, 44.1 kHz, 16-bit, stereo",
            ),
            (facts("AC-3", None, None, None), "AC-3, 44.1 kHz, stereo"),
        ] {
            assert_eq!(format(given), said);
        }
    }

    /// FFmpeg divides the size of the file by its length, and a cover isn't sound.
    #[test]
    fn a_cover_is_not_part_of_the_bit_rate() {
        let picture = [&b"\0image/jpeg\0\x03\0"[..], &[7; 100]].concat();
        let file = id3(&[("APIC", &picture)]);
        let tags = blaze_tags::tags(&mut &file[..]);
        assert_eq!(tags.pictures.len(), 1);
        let mut facts = AudioFacts {
            bitrate: Some(300_000),
            bitrate_of_file: true,
            duration: Some(Duration::from_millis(4)),
            ..Default::default()
        };
        assert_eq!(bit_rate(&tags, &facts).unwrap(), "100 kbps");
        facts.bitrate_of_file = false;
        assert_eq!(bit_rate(&tags, &facts).unwrap(), "300 kbps");
    }

    #[test]
    fn only_what_is_known() {
        assert!(rows(&Tags::default(), None, &[]).is_empty());
        let facts = AudioFacts {
            format: "MP3".into(),
            rate: 44_100,
            channels: 1,
            bitrate: Some(245_300),
            coding: Some(RateControl::Variable),
            duration: Some(Duration::from_secs(3_723)),
            estimated: true,
            ..Default::default()
        };
        assert_eq!(
            text(&rows(&Tags::default(), Some(&facts), &[])),
            [
                "# Audio",
                "Format: MP3",
                "Sample Rate: 44.1 kHz",
                "Channels: Mono",
                "Bitrate: about 245 kbps VBR",
                "Duration: about 1:02:03",
            ]
        );
    }
}

#[cfg(all(test, feature = "ffprobe"))]
mod module_tests {
    use crate::audio::{container_of, AudioContainer};
    use crate::panels::DetailRow;

    #[test]
    fn a_module_is_a_song() {
        let _on = crate::audio::force(true);
        for name in ["a.xm", "A.MOD", "mod.axel f", "zip/dir/tune.it"] {
            assert_eq!(container_of(name), Some(AudioContainer::Module), "{name}");
        }
        // Only what has no other kind: the Amiga put it first.
        for other in [
            "mod.photo.jpg",
            "MOD.lbx",
            "mod.parts.zip",
            "mod.manual.pdf",
        ] {
            assert_eq!(container_of(other), None, "{other}");
        }
        assert_eq!(container_of("go.mod"), None);
        assert_eq!(container_of("a.mp3"), Some(AudioContainer::Mpeg));
        let _off = crate::audio::force(false);
        assert_eq!(container_of("mod.axel f"), None);
    }

    /// From the folder to the greetings in Details, and its sound.
    #[test]
    fn a_modules_details_and_sound() {
        let _on = crate::audio::force(true);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mod.city lights");
        std::fs::write(&file, blaze_modules::greetings()).unwrap();
        let source = blaze_source::FsSource::new(vec![file]);
        let details = crate::media_details::probe_job(&source, 0, 1);
        let track = details.track.unwrap();
        let line = |r: &DetailRow| match r {
            DetailRow::Span { text, .. } => format!("# {text}"),
            DetailRow::Pair { label, value } => format!("{label}: {value}"),
            DetailRow::Body { text } => text.clone(),
            other => panic!("{other:?}"),
        };
        let lines: Vec<String> = track.rows.iter().map(line).collect();
        let names = "01  square wave\n02\n03  greetings to\n04    everybody\n05  at the party";
        assert_eq!(
            lines,
            [
                "# Track",
                "Title: city lights",
                "# Audio",
                "Format: ProTracker MOD (M.K.)",
                "Tracker: Generic ProTracker or compatible",
                "Channels: 4",
                "Patterns: 1",
                "Duration: 0:08",
                "# Samples",
                names
            ]
        );
        let song = crate::song_file::SongFile::new(&source, 0);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let shown = crate::track_picture::on_screen(song, "Module", None, &cancel).unwrap();
        let card = shown.song.unwrap();
        assert_eq!(
            (card.title.as_str(), card.format.as_str()),
            ("city lights", "MOD")
        );
        assert_eq!(
            card.rows[..2],
            [
                ("File", "mod.city lights".into()),
                ("Format", "ProTracker MOD (M.K.), 4 channels".into())
            ]
        );

        let mut song = blaze_decode::SoundDecoder::open_audio(&song.input().unwrap(), 2).unwrap();
        song.seek(std::time::Duration::from_millis(7000)).unwrap();
        let mut frames = 0;
        while !song.at_eof() {
            frames += song.read(4800).unwrap().len() / 2;
        }
        assert!((28_000..40_000).contains(&frames), "{frames}");
    }
}
