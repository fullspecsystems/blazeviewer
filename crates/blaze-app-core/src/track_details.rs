//! What the Details panel says about an audio file (task #179), as in the approved mockup.
use std::time::Duration;

use blaze_tags::{Field, Tags};

use crate::panels::DetailRow;
use crate::video::format_video_duration;

/// What the decoder knows about the sound.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioFacts {
    /// "FLAC", "MP3".
    pub format: String,
    pub rate: u32,
    /// Only for formats that keep every sample.
    pub bits: Option<u32>,
    pub channels: u32,
    /// In bits per second.
    pub bitrate: Option<u64>,
    pub variable: bool,
    pub duration: Option<Duration>,
    /// The file doesn't say how long it is, so this is worked out from its size.
    pub estimated: bool,
}

pub fn rows(tags: &Tags, facts: Option<&AudioFacts>) -> Vec<DetailRow> {
    let mut out = Vec::new();
    section(&mut out, "Track", track(tags));
    section(&mut out, "Audio", audio(tags, facts));
    section(&mut out, "Pictures", pictures(tags));
    section(&mut out, "Chapters", chapters(tags));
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

fn track(tags: &Tags) -> Vec<(&'static str, String)> {
    // "3/12"
    let of = |v: String| match v.split_once('/') {
        Some((n, all)) if !all.is_empty() => format!("{n} of {all}"),
        _ => v,
    };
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
        let value = tags.joined(field)?;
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
    if let Some(f) = facts {
        out.push(("Format", f.format.clone()));
        if f.rate > 0 {
            let kilohertz = f64::from(f.rate) / 1000.0;
            let bits = f.bits.map(|b| format!(", {b}-bit")).unwrap_or_default();
            out.push(("Sample Rate", format!("{kilohertz} kHz{bits}")));
        }
        let channels = match f.channels {
            0 => String::new(),
            1 => "Mono".into(),
            2 => "Stereo".into(),
            6 => "5.1".into(),
            8 => "7.1".into(),
            n => format!("{n} channels"),
        };
        if !channels.is_empty() {
            out.push(("Channels", channels));
        }
        if let Some(b) = f.bitrate.filter(|b| *b > 0) {
            let b = blaze_hud::hud::format_thousands((b + 500) / 1000);
            let variable = if f.variable { ", variable" } else { "" };
            out.push(("Bitrate", format!("{b} kbps{variable}")));
        }
        if let Some(d) = f.duration {
            let about = if f.estimated { "about " } else { "" };
            out.push(("Duration", format!("{about}{}", format_video_duration(d))));
        }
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

fn chapters(tags: &Tags) -> Vec<(String, String)> {
    let one = |(i, c): (usize, &blaze_tags::Chapter)| {
        let title = c
            .title
            .clone()
            .unwrap_or_else(|| format!("Chapter {}", i + 1));
        let start = Duration::from_millis(c.start_ms);
        (format_video_duration(start), title)
    };
    tags.chapters.iter().enumerate().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(rows: &[DetailRow]) -> Vec<String> {
        let line = |r: &DetailRow| match r {
            DetailRow::Span { text, .. } => format!("# {text}"),
            DetailRow::Pair { label, value } => format!("{label}: {value}"),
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
            variable: false,
            duration: Some(Duration::from_secs(252)),
            estimated: false,
        };
        let rows = rows(&blaze_tags::tags(&mut &file[..]), Some(&facts));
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
    fn only_what_is_known() {
        assert!(rows(&Tags::default(), None).is_empty());
        let facts = AudioFacts {
            format: "MP3".into(),
            rate: 44_100,
            channels: 1,
            bitrate: Some(245_300),
            variable: true,
            duration: Some(Duration::from_secs(3_723)),
            estimated: true,
            ..Default::default()
        };
        assert_eq!(
            text(&rows(&Tags::default(), Some(&facts))),
            [
                "# Audio",
                "Format: MP3",
                "Sample Rate: 44.1 kHz",
                "Channels: Mono",
                "Bitrate: 245 kbps, variable",
                "Duration: about 1:02:03",
            ]
        );
    }
}
