//! Read-only #198 feasibility probe, never linked into the viewer.
//! cargo run -p blaze-source --example bluray_probe -- <disc root or BDMV>
//! cargo run -p blaze-source --example bluray_probe -- --playlists-only <directory of .mpls files>
//! No playback, recursion, disc code, stream reads or generated files.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::Path,
};

const SECOND: u64 = 45_000;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Segment {
    clip: u32,
    start: u32,
    end: u32,
    angles: Vec<u32>,
}

#[derive(Debug)]
struct Title {
    ids: Vec<u32>,
    segments: Vec<Segment>,
    chapters: usize,
    subpaths: bool,
}

#[derive(Debug, PartialEq)]
enum Choice {
    None,
    Ambiguous,
    Feature(u32),
}

impl Title {
    fn ticks(&self) -> u64 {
        self.segments
            .iter()
            .map(|s| u64::from(s.end - s.start))
            .sum()
    }

    fn repeated_loop(&self) -> bool {
        self.segments.len() >= 3 && self.segments.iter().all(|s| s == &self.segments[0])
    }
}

// Group only identical main-video timelines. Secondary paths and different
// chapter counts remain available for inspection under their own IDs.
fn group(mut titles: Vec<Title>) -> Vec<Title> {
    titles.sort_by_key(|t| t.ids[0]);
    let mut groups = BTreeMap::new();
    for title in titles {
        // Subpaths can describe alternate presentations we haven't parsed.
        let id = title.subpaths.then_some(title.ids[0]);
        groups
            .entry((title.segments, title.chapters, id))
            .or_insert_with(Vec::new)
            .extend(title.ids);
    }
    let mut result: Vec<_> = groups
        .into_iter()
        .map(|((segments, chapters, id), ids)| Title {
            ids,
            segments,
            chapters,
            subpaths: id.is_some(),
        })
        .collect();
    result.sort_by_key(|t| (std::cmp::Reverse(t.ticks()), t.ids[0]));
    result
}

// Deliberately conservative experiment for movie discs. Never let the
// absence of a playable stream resolve ambiguity between different edits.
fn choose(titles: &[Title]) -> Choice {
    let mut candidates = titles
        .iter()
        .filter(|t| !t.repeated_loop() && t.ticks() >= 20 * 60 * SECOND);
    match (candidates.next(), candidates.next()) {
        (None, _) => Choice::None,
        (Some(t), None) if t.ticks() >= 30 * 60 * SECOND => {
            // A play-all playlist may be the only long title on an episode disc.
            let tracks: BTreeSet<_> = titles
                .iter()
                .filter(|other| other.segments.len() == 1 && other.ticks() >= 5 * 60 * SECOND)
                .map(|other| &other.segments[0])
                .collect();
            if t.segments
                .iter()
                .filter(|s| tracks.contains(s))
                .nth(1)
                .is_some()
            {
                Choice::Ambiguous
            } else {
                Choice::Feature(t.ids[0])
            }
        }
        _ => Choice::Ambiguous,
    }
}

fn number(s: &[u8]) -> Option<u32> {
    (s.len() == 5 && s.iter().all(u8::is_ascii_digit)).then_some(())?;
    std::str::from_utf8(s).ok()?.parse().ok()
}

fn word(b: &[u8]) -> Option<usize> {
    Some(u16::from_be_bytes(*b.first_chunk()?) as usize)
}

fn dword(b: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(*b.first_chunk()?))
}

// MPLS timestamps use a 45 kHz clock. This reads only the main play items
// and chapter marks. No filesystem access depends on strings from the disc.
fn parse(id: u32, data: &[u8]) -> Option<Title> {
    if !matches!(data.get(..8)?, b"MPLS0100" | b"MPLS0200" | b"MPLS0300") {
        return None;
    }
    let start = dword(&data[8..])? as usize;
    let marks_at = dword(data.get(12..)?)? as usize;
    if start < 40 || marks_at <= start {
        return None;
    }
    fn section(buf: &[u8]) -> Option<&[u8]> {
        let len = dword(buf)? as usize;
        buf.get(4..)?.get(..len)
    }
    let list = section(data.get(start..marks_at)?)?;
    let count = word(list.get(2..)?)?;
    if !(1..=4096).contains(&count) {
        return None;
    }
    let subpaths = word(list.get(4..)?)? > 0;
    let mut items = list.get(6..)?;
    let mut segments = Vec::new();
    for _ in 0..count {
        let size = word(items)?;
        let item = items.get(2..2 + size)?;
        items = &items[2 + size..];
        if item.len() < 32 || &item[5..9] != b"M2TS" {
            return None;
        }
        let clip = number(&item[..5])?;
        let start = dword(&item[12..])?;
        let end = dword(&item[16..])?;
        if end <= start {
            return None;
        }
        let mut angles = Vec::new();
        if item[10] & 0x10 != 0 {
            let n = *item.get(32)? as usize;
            if !(1..=9).contains(&n) {
                return None;
            }
            for other in item.get(34..34 + (n - 1) * 10)?.chunks_exact(10) {
                if &other[5..9] != b"M2TS" {
                    return None;
                }
                angles.push(number(&other[..5])?);
            }
        }
        segments.push(Segment {
            clip,
            start,
            end,
            angles,
        });
    }
    let marks = section(data.get(marks_at..)?)?;
    let mut chapters = 0;
    for mark in marks.get(2..2 + word(marks)? * 14)?.chunks_exact(14) {
        segments.get(word(&mark[2..])?)?;
        if mark[1] == 1 {
            chapters += 1;
        }
    }
    Some(Title {
        ids: vec![id],
        segments,
        chapters,
        subpaths,
    })
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn numbered_files(dir: &Path, extension: &str) -> io::Result<BTreeMap<u32, fs::DirEntry>> {
    if !dir.symlink_metadata()?.is_dir() {
        return Err(invalid("missing disc directory"));
    }
    let mut files = BTreeMap::new();
    for (i, entry) in fs::read_dir(dir)?.enumerate() {
        if i >= 8192 {
            return Err(invalid("too many directory entries"));
        }
        let entry = entry?;
        let name = entry.file_name();
        let path = Path::new(&name);
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(extension))
        {
            continue;
        }
        let id = path
            .file_stem()
            .and_then(|s| number(s.as_encoded_bytes()))
            .ok_or_else(|| invalid("unexpected file name"))?;
        if !entry.file_type()?.is_file() || files.insert(id, entry).is_some() {
            return Err(invalid("unsafe or duplicate file"));
        }
    }
    Ok(files)
}

fn read_playlists(folder: &Path) -> io::Result<Vec<Title>> {
    let mut titles = Vec::new();
    let mut budget = 16 * 1024 * 1024_u64;
    let mut data = Vec::new();
    for (id, file) in numbered_files(folder, "mpls")? {
        let limit = budget.min(1024 * 1024);
        data.clear();
        fs::File::open(file.path())?
            .take(limit + 1)
            .read_to_end(&mut data)?;
        if data.len() as u64 > limit {
            return Err(invalid("playlist metadata limit exceeded"));
        }
        budget -= data.len() as u64;
        let title = parse(id, &data)
            .ok_or_else(|| invalid(&format!("unsupported or incomplete playlist {id:05}")))?;
        titles.push(title);
    }
    if titles.is_empty() {
        return Err(invalid("no playlists found"));
    }
    Ok(group(titles))
}

fn scan(folder: &Path) -> io::Result<(Vec<Title>, u32)> {
    let bd = if folder
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("BDMV"))
    {
        folder.to_owned()
    } else {
        folder.join("BDMV")
    };
    if !bd.symlink_metadata()?.is_dir() {
        return Err(invalid("expected a BDMV directory"));
    }
    let root = bd.parent().ok_or_else(|| invalid("no disc root"))?;
    for marker in ["AACS", "AACS2", "BDSVM"] {
        let marker = root.join(marker).symlink_metadata();
        if !matches!(marker, Err(e) if e.kind() == io::ErrorKind::NotFound) {
            return Err(invalid("only unprotected folder copies are supported"));
        }
    }
    let index = bd.join("index.bdmv");
    if !index.symlink_metadata()?.is_file() {
        return Err(invalid("expected a disc index"));
    }
    let mut header = [0; 8];
    fs::File::open(index)?.read_exact(&mut header)?;
    if !matches!(&header, b"INDX0100" | b"INDX0200" | b"INDX0300") {
        return Err(invalid("unknown disc index"));
    }
    let files = numbered_files(&bd.join("STREAM"), "m2ts")?;
    let mut streams = BTreeMap::new();
    for (id, file) in files {
        let len = file.metadata()?.len();
        if len > 0 {
            streams.insert(id, len);
        }
    }
    let largest = streams
        .iter()
        .max_by_key(|(_, len)| *len)
        .map(|(&id, _)| id)
        .ok_or_else(|| invalid("no streams"))?;
    let titles = read_playlists(&bd.join("PLAYLIST"))?;
    for title in &titles {
        // Refuse a partial catalogue. Never silently promote a bonus feature.
        for s in &title.segments {
            if !streams.contains_key(&s.clip) || s.angles.iter().any(|id| !streams.contains_key(id))
            {
                return Err(invalid("missing stream"));
            }
        }
    }
    Ok((titles, largest))
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args
        .next()
        .ok_or_else(|| invalid("provide a disc root or BDMV folder"))?;
    let titles = if first == "--playlists-only" {
        let folder = args
            .next()
            .ok_or_else(|| invalid("provide a folder of .mpls files"))?;
        println!("Playlist metadata only. Stream files and playback not checked.");
        read_playlists(Path::new(&folder))?
    } else {
        let (titles, largest) = scan(Path::new(&first))?;
        println!("Largest stream {largest:05}.m2ts");
        titles
    };
    let count: usize = titles.iter().map(|t| t.ids.len()).sum();
    println!("{count} playlists, {} groups", titles.len());
    match choose(&titles) {
        Choice::None => println!("No feature-length candidate"),
        Choice::Ambiguous => println!("Choose Title... No clear single movie"),
        Choice::Feature(id) => {
            println!("Likely feature {id:05}.mpls (only long non-looping title)")
        }
    }
    for t in titles {
        let total = t.ticks() / SECOND;
        let ids = t
            .ids
            .iter()
            .map(|id| format!("{id:05}"))
            .collect::<Vec<_>>()
            .join("/");
        let kind = if t.repeated_loop() {
            format!("one range repeated {} times", t.segments.len())
        } else if t.segments.len() > 1 {
            format!("{} clips", t.segments.len())
        } else {
            "single clip".to_owned()
        };
        println!(
            "{ids}  {}:{:02}:{:02}  {} chapter marks  {kind}{}",
            total / 3600,
            total / 60 % 60,
            total % 60,
            t.chapters,
            if t.subpaths { " + subpaths" } else { "" }
        );
        if total >= 20 * 60 {
            let show = if t.repeated_loop() {
                1
            } else {
                t.segments.len()
            };
            for s in &t.segments[..show] {
                println!(
                    "    {:05}.m2ts  {:.3} to {:.3} s",
                    s.clip,
                    s.start as f64 / SECOND as f64,
                    s.end as f64 / SECOND as f64
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(id: u32, clips: &[u32], seconds: u32) -> Title {
        Title {
            ids: vec![id],
            segments: clips
                .iter()
                .map(|&clip| Segment {
                    clip,
                    start: 0,
                    end: seconds * SECOND as u32,
                    angles: vec![],
                })
                .collect(),
            chapters: 12,
            subpaths: false,
        }
    }

    #[test]
    fn repeated_loop_does_not_compete_with_a_real_feature() {
        let titles = group(vec![
            title(99, &[1; 100], 70),
            title(1, &[11], 6492),
            title(4, &[5], 780),
        ]);
        assert_eq!(choose(&titles), Choice::Feature(1));
        assert_eq!(choose(&[title(99, &[1; 100], 70)]), Choice::None);
    }

    #[test]
    fn collapse_identical_sequences_but_preserve_every_playlist_number() {
        let v = group(vec![title(8, &[1, 2], 3000), title(3, &[1, 2], 3000)]);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].ids, [3, 8]);
        assert_eq!(choose(&v), Choice::Feature(3));
    }

    #[test]
    fn reordered_decoys_stay_ambiguous_even_with_a_longer_cut() {
        let mut v = vec![title(500, &[1, 2, 3, 4, 5, 6], 1000)];
        for i in 0..6 {
            for j in i + 1..6 {
                let mut clips = [1, 2, 3, 4, 5, 6];
                clips.swap(i, j);
                v.push(title(10 * i as u32 + j as u32, &clips, 1000));
            }
        }
        v[1].segments[0].end += SECOND as u32;
        let v = group(v);
        assert_eq!(v.len(), 16);
        assert_eq!(choose(&v), Choice::Ambiguous);
    }

    #[test]
    fn different_edits_angles_and_play_all_are_not_hidden() {
        let mut trimmed = title(2, &[1], 5400);
        trimmed.segments[0].start = 1;
        let mut alternate = title(3, &[1], 5400);
        alternate.segments[0].angles.push(2);
        let v = group(vec![title(1, &[1], 5400), trimmed, alternate]);
        assert_eq!(v.len(), 3);
        assert_eq!(choose(&v), Choice::Ambiguous);
        assert_eq!(
            choose(&[
                title(1, &[1, 2, 3], 1250),
                title(2, &[1], 1250),
                title(3, &[2], 1250)
            ]),
            Choice::Ambiguous
        );
        assert_eq!(choose(&[title(2, &[1], 180)]), Choice::None);
    }

    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 116];
        data[..8].copy_from_slice(b"MPLS0200");
        data[8..12].copy_from_slice(&40_u32.to_be_bytes());
        data[12..16].copy_from_slice(&96_u32.to_be_bytes());
        data[40..44].copy_from_slice(&52_u32.to_be_bytes());
        data[47] = 1;
        data[51] = 44;
        data[52..61].copy_from_slice(b"00011M2TS");
        data[61] = 1;
        data[64..68].copy_from_slice(&90000_u32.to_be_bytes());
        data[68..72].copy_from_slice(&180000_u32.to_be_bytes());
        data[96..100].copy_from_slice(&16_u32.to_be_bytes());
        data[101] = 1;
        data[103] = 1;
        data[106..110].copy_from_slice(&90000_u32.to_be_bytes());
        data
    }

    #[test]
    fn reads_times_and_chapters_and_rejects_incomplete_metadata() {
        let mut data = fixture();
        let t = parse(7, &data).unwrap();
        assert_eq!(
            (
                t.segments[0].clip,
                t.segments[0].start,
                t.segments[0].end,
                t.chapters
            ),
            (11, 90000, 180000, 1)
        );
        for end in 0..data.len() {
            assert!(parse(7, &data[..end]).is_none());
        }
        data[52..57].copy_from_slice(b"../01");
        assert!(parse(7, &data).is_none());
        let mut data = fixture();
        data[8..12].fill(255);
        assert!(parse(7, &data).is_none());
        let mut data = fixture();
        data[68..72].fill(0);
        assert!(parse(7, &data).is_none());
    }

    #[test]
    fn a_compilation_of_short_episodes_is_not_a_clear_movie() {
        assert_eq!(
            choose(&[
                title(1, &[1, 2, 3, 4], 600),
                title(2, &[1], 600),
                title(3, &[2], 600)
            ]),
            Choice::Ambiguous
        );
    }

    #[test]
    fn playlists_alone_can_be_inspected_but_do_not_prove_playability() {
        let dir = std::env::temp_dir().join(format!("blaze-playlists-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        assert!(read_playlists(&dir).is_err());
        fs::write(dir.join("00042.mpls"), fixture()).unwrap();
        let result = read_playlists(&dir);
        assert!(scan(&dir).is_err());
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap()[0].ids, [42]);
    }

    #[test]
    fn probe_only_accepts_explicit_complete_disc_layouts() {
        let root = std::env::temp_dir().join(format!("blaze-bd-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let bd = root.join("BDMV");
        fs::create_dir(&bd).unwrap();
        assert!(scan(&root).is_err());
        fs::write(bd.join("index.bdmv"), b"INDX0200").unwrap();
        fs::create_dir(bd.join("PLAYLIST")).unwrap();
        fs::create_dir(bd.join("STREAM")).unwrap();
        let pl = bd.join("PLAYLIST/00003.mpls");
        fs::write(&pl, fixture()).unwrap();
        assert!(scan(&bd).is_err());
        fs::write(bd.join("STREAM/00011.m2ts"), [1]).unwrap();
        let (titles, largest) = scan(&root).unwrap();
        assert_eq!(titles[0].ids, [3]);
        assert_eq!(largest, 11);
        assert!(scan(&bd).is_ok());
        assert!(scan(&bd.join("STREAM")).is_err());
        fs::create_dir(root.join("AACS")).unwrap();
        assert!(scan(&bd).is_err());
        fs::remove_dir(root.join("AACS")).unwrap();
        fs::write(&pl, b"oops").unwrap();
        assert!(scan(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
