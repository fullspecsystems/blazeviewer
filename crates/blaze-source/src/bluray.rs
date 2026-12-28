//! Bounded, read-only detection of unencrypted Blu-ray movie folders.
//! Disc metadata is data only. No menus, script execution or online lookups.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

const SECOND: u64 = 45_000;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Segment {
    clip: u32,
    stc: u8,
    start: u32,
    end: u32,
    angles: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Subpaths {
    None,
    Auxiliary,
    Other,
}

#[derive(Debug)]
struct Title {
    ids: Vec<u32>,
    segments: Vec<Segment>,
    chapters: Vec<u64>,
    subpaths: Subpaths,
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
// chapter positions remain available for inspection under their own IDs.
fn group(mut titles: Vec<Title>) -> Vec<Title> {
    titles.sort_by_key(|t| t.ids[0]);
    let mut groups = BTreeMap::new();
    for title in titles {
        // Subpaths can describe alternate presentations we haven't parsed.
        let id = (title.subpaths != Subpaths::None).then_some((title.ids[0], title.subpaths));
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
            subpaths: id.map_or(Subpaths::None, |(_, kind)| kind),
        })
        .collect();
    result.sort_by_key(|t| (std::cmp::Reverse(t.ticks()), t.ids[0]));
    result
}

// Deliberately conservative selection for movie discs. Never let the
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

// UHD type 10 describes a Dolby Vision enhancement layer. We can play
// the base video independently when every sub-playitem mirrors its
// primary clip in the same transport stream. Accept only this simple
// one-to-one layout, with no repeats, extra clips or separate clocks.
fn mirrored_enhancement(sub: &[u8], segments: &[Segment]) -> bool {
    let Some(header) = sub.get(..6) else {
        return false;
    };
    if header[..5] != [0, 10, 0, 0, 0]
        || usize::from(header[5]) != segments.len()
        || sub.len() != 6 + 30 * segments.len()
    {
        return false;
    }
    sub[6..]
        .chunks_exact(30)
        .zip(segments)
        .enumerate()
        .all(|(i, (item, clip))| {
            word(item) == Some(28)
                && number(&item[2..7]) == Some(clip.clip)
                && &item[7..11] == b"M2TS"
                && dword(&item[11..]) == Some(2)
                && item[15] == clip.stc
                && dword(&item[16..]) == Some(clip.start)
                && dword(&item[20..]) == Some(clip.end)
                && word(&item[24..]) == Some(i)
                && dword(&item[26..]) == Some(clip.start)
        })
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
    let sub_count = word(list.get(4..)?)?;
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
            stc: item[11],
            start,
            end,
            angles,
        });
    }
    // Ignore independent menu graphics (type 3) and verified enhancement
    // layers only. Never open or execute anything a subpath references.
    let mut subpaths = Subpaths::None;
    for _ in 0..sub_count {
        let sub = section(items)?;
        if sub.len() < 6 {
            return None;
        }
        let auxiliary =
            sub[1] == 3 || (&data[..8] == b"MPLS0300" && mirrored_enhancement(sub, &segments));
        if !auxiliary {
            subpaths = Subpaths::Other;
        } else if subpaths == Subpaths::None {
            subpaths = Subpaths::Auxiliary;
        }
        items = items.get(4 + sub.len()..)?;
    }
    let marks = section(data.get(marks_at..)?)?;
    let mut offset = 0u64;
    let offsets: Vec<_> = segments
        .iter()
        .map(|s| {
            let at = offset;
            offset += u64::from(s.end - s.start);
            at
        })
        .collect();
    let mut chapters = Vec::new();
    for mark in marks.get(2..2 + word(marks)? * 14)?.chunks_exact(14) {
        let index = word(&mark[2..])?;
        let clip = segments.get(index)?;
        let at = dword(&mark[4..])?;
        if mark[1] == 1 && (clip.start..clip.end).contains(&at) {
            chapters.push(offsets[index] + u64::from(at - clip.start));
        }
    }
    chapters.sort_unstable();
    chapters.dedup();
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

fn read_playlists(folder: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<Vec<Title>> {
    let mut titles = Vec::new();
    let mut budget = 16 * 1024 * 1024_u64;
    let mut data = Vec::new();
    for (id, file) in numbered_files(folder, "mpls")? {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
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

struct Disc {
    bd: PathBuf,
    titles: Vec<Title>,
    streams: BTreeMap<u32, (PathBuf, u64)>,
}

fn scan(folder: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<Disc> {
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
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let len = file.metadata()?.len();
        if len > 0 {
            streams.insert(id, (file.path(), len));
        }
    }
    let titles = read_playlists(&bd.join("PLAYLIST"), cancelled)?;
    for title in &titles {
        // Refuse a partial catalogue. Never silently promote a bonus feature.
        for s in &title.segments {
            if !streams.contains_key(&s.clip) || s.angles.iter().any(|id| !streams.contains_key(id))
            {
                return Err(invalid("missing stream"));
            }
        }
    }
    Ok(Disc {
        bd,
        titles,
        streams,
    })
}

// Only direct children count. A disc may also name its internal menus.
fn disc_name(info: roxmltree::Node<'_, '_>) -> Option<String> {
    let title = info.children().find(|n| n.has_tag_name("title"))?;
    let node = title.children().find(|n| n.has_tag_name("name"))?;
    let name = node.text()?.trim();
    let name = name
        .strip_suffix(" - Blu-ray™")
        .or_else(|| name.strip_suffix(" - Blu-ray"))
        .unwrap_or(name)
        .trim();
    if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
        return None;
    }
    Some(name.to_owned())
}

/// Encoded artwork shared with the deck. The decode pool chooses by actual
/// pixel size and can try another JPEG if the preferred image is damaged.
#[derive(Default)]
pub struct DiscArtwork {
    pub jpegs: Vec<Vec<u8>>,
}

impl std::fmt::Debug for DiscArtwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscArtwork")
            .field("count", &self.jpegs.len())
            .finish()
    }
}

const MAX_COVERS: usize = 4;

fn parse_disc_metadata(xml: &str) -> Option<(Option<String>, Vec<String>)> {
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 4096,
            ..Default::default()
        },
    )
    .ok()?;
    let root = doc.root_element();
    if !root.has_tag_name("disclib") {
        return None;
    }
    let info = root.children().find(|n| n.has_tag_name("discinfo"))?;
    let covers = info
        .children()
        .filter(|n| n.has_tag_name("description"))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("thumbnail"))
        .filter_map(|n| n.attribute("href"))
        .map(|s| s.strip_prefix("./").unwrap_or(s))
        .filter(|s| !s.contains(['/', '\\', ':']))
        .take(MAX_COVERS)
        .map(str::to_ascii_lowercase)
        .collect();
    Some((disc_name(info), covers))
}

#[derive(Default)]
struct DiscMetadata {
    title: Option<String>,
    artwork: DiscArtwork,
}

// Scan worker only. An href can select a regular file from this directory
// listing. It is never used as a path, a URL or a reason to enter a subfolder.
fn disc_metadata(bd: &Path, cancelled: &impl Fn() -> bool) -> DiscMetadata {
    let mut out = DiscMetadata::default();
    let meta = bd.join("META");
    let dir = meta.join("DL");
    if !meta.symlink_metadata().is_ok_and(|t| t.is_dir())
        || !dir.symlink_metadata().is_ok_and(|t| t.is_dir())
    {
        return out;
    }
    let mut candidates = Vec::new();
    let mut images = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.take(128).flatten() {
        if cancelled() {
            return out;
        }
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.len() == 12 && name.starts_with("bdmt_") && name.ends_with(".xml") {
            candidates.push((name != "bdmt_eng.xml", name, entry.path()));
        } else if name.ends_with(".jpg") || name.ends_with(".jpeg") {
            images.insert(name, entry.path());
        }
    }
    candidates.sort();
    const XML_LIMIT: u64 = 128 * 1024;
    let mut artwork = Vec::new();
    for (_, _, path) in candidates.into_iter().take(4) {
        if cancelled() {
            break;
        }
        let mut xml = String::new();
        let Ok(file) = fs::File::open(path) else {
            continue;
        };
        if file.take(XML_LIMIT + 1).read_to_string(&mut xml).is_err()
            || xml.len() as u64 > XML_LIMIT
        {
            continue;
        }
        let Some((title, covers)) = parse_disc_metadata(&xml) else {
            continue;
        };
        out.title = out.title.or(title);
        if artwork.is_empty() {
            artwork.extend(covers.into_iter().filter_map(|name| images.remove(&name)));
        }
        if out.title.is_some() && (images.is_empty() || !artwork.is_empty()) {
            break;
        }
    }
    // Use a single language's set of covers. Both the reference count and
    // bytes read are bounded, including unsuccessful reads.
    const IMAGE_LIMIT: u64 = 2 * 1024 * 1024;
    let mut budget = 4 * 1024 * 1024;
    for path in artwork {
        if cancelled() || budget == 0 {
            break;
        }
        let limit = IMAGE_LIMIT.min(budget);
        let Ok(file) = fs::File::open(path) else {
            continue;
        };
        let mut bytes = Vec::new();
        let result = file.take(limit + 1).read_to_end(&mut bytes);
        budget = budget.saturating_sub(bytes.len() as u64);
        if result.is_ok() && bytes.len() as u64 <= limit && bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            out.artwork.jpegs.push(bytes);
        }
    }
    out
}

/// Each part starts on the movie clock and decodes from its own local zero.
#[derive(Debug)]
pub struct FeaturePart {
    pub path: PathBuf,
    pub start: Duration,
    pub has_audio: bool,
    pub has_pgs: bool,
}

/// A read-only title. The representative stream is used for catalog
/// metadata and poster fallback even if the movie starts with a silent logo.
#[derive(Debug)]
pub struct MainFeature {
    /// Authored playlist number for a selectable Blu-ray title other than
    /// the single main feature. DVD titles have their own number.
    pub playlist: Option<u32>,
    pub dvd: Option<std::sync::Arc<blaze_dvd::Title>>,
    /// Empty on an ordinary single-clip title.
    pub parts: Vec<FeaturePart>,
    pub artwork: DiscArtwork,
    pub title: Option<String>,
    pub path: PathBuf,
    pub duration: Duration,
    pub chapters: Vec<Duration>,
    /// ISO 639-2 tags by transport packet ID. A TrueHD stream and its
    /// AC-3 core can be two menu rows with the same ID.
    pub stream_languages: std::sync::Arc<BTreeMap<u16, String>>,
}

impl MainFeature {
    pub fn from_dvd(title: blaze_dvd::Title) -> Self {
        Self {
            playlist: None,
            path: title.path().to_owned(),
            chapters: title.chapters.clone(),
            duration: title.duration,
            stream_languages: Default::default(),
            title: None,
            parts: title
                .clock_parts()
                .iter()
                .map(|(start, part)| FeaturePart {
                    path: part.path().to_owned(),
                    start: *start,
                    has_audio: true,
                    has_pgs: !part.subtitles.is_empty(),
                })
                .collect(),
            artwork: DiscArtwork::default(),
            dvd: Some(std::sync::Arc::new(title)),
        }
    }

    pub fn is_main(&self) -> bool {
        self.playlist.is_none() && self.dvd.as_ref().is_none_or(|t| t.main)
    }

    pub fn part_at(&self, position: Duration) -> Option<usize> {
        self.parts
            .partition_point(|part| part.start <= position)
            .checked_sub(1)
    }

    pub fn includes(&self, path: &Path) -> bool {
        self.dvd.as_ref().is_some_and(|dvd| dvd.includes(path))
            || self.path == path
            || self.parts.iter().any(|part| part.path == path)
    }

    pub fn disc_root(&self) -> Option<&Path> {
        let streams = self.path.parent()?;
        if self.dvd.is_some() {
            return streams.parent();
        }
        let bd = streams.parent()?;
        if !streams.file_name()?.eq_ignore_ascii_case("STREAM")
            || !bd.file_name()?.eq_ignore_ascii_case("BDMV")
        {
            return None;
        }
        bd.parent()
    }

    pub(crate) fn label(&self) -> String {
        let s = self.duration.as_secs_f64().round() as u64;
        let name = self
            .title
            .as_deref()
            .or_else(|| self.disc_root()?.file_name()?.to_str());
        let prefix = name.map_or_else(String::new, |name| format!("{name} · "));
        let format = match &self.dvd {
            Some(t) if t.main => "DVD · Main Feature".to_owned(),
            Some(t) => format!("DVD · Title {}", t.number),
            None => self.playlist.map_or_else(
                || "Blu-ray".to_owned(),
                |id| format!("Blu-ray · Playlist {id:05}"),
            ),
        };
        let mut label = format!(
            "{prefix}{format} · {}:{:02}:{:02}",
            s / 3600,
            s / 60 % 60,
            s % 60
        );
        match self.chapters.len() {
            0 => (),
            1 => label.push_str(" · 1 chapter"),
            count => label.push_str(&format!(" · {count} chapters")),
        }
        label
    }
}

// Only a single, uninterrupted STC starting at packet zero can be played by
// opening the raw stream. Check the CLPI packet count too (partial copies).
fn whole_clip(info: &[u8], segment: &Segment, bytes: u64) -> bool {
    let Some(header) = info.get(..60) else {
        return false;
    };
    if !matches!(&header[..8], b"HDMV0100" | b"HDMV0200" | b"HDMV0300")
        || dword(&header[56..]).map(|n| u64::from(n) * 192) != Some(bytes)
    {
        return false;
    }
    let offset = dword(&header[8..]).unwrap() as usize;
    let Some(seq) = info.get(offset..).and_then(|b| b.get(..26)) else {
        return false;
    };
    offset >= 60
        && dword(seq) == Some(22)
        && seq[5] == 1
        && dword(&seq[6..]) == Some(0)
        && seq[10] == 1
        && seq[11] == segment.stc
        && dword(&seq[14..]) == Some(0)
        && dword(&seq[18..]) == Some(segment.start)
        && dword(&seq[22..]) == Some(segment.end)
}

/// Used only by the directory worker. Some STREAM entries are interactive
/// graphics. Limit the extra metadata reads to small candidates, and keep
/// everything unless the matching program positively identifies only IG.
pub fn menu_graphics_only(path: &Path) -> bool {
    fn check(path: &Path) -> Option<bool> {
        if !path.extension()?.eq_ignore_ascii_case("m2ts") {
            return None;
        }
        let dir = path.parent()?;
        let bd = dir.parent()?;
        if !dir.file_name()?.eq_ignore_ascii_case("STREAM")
            || !bd.file_name()?.eq_ignore_ascii_case("BDMV")
        {
            return None;
        }
        let id = number(path.file_stem()?.to_str()?.as_bytes())?;
        let bytes = path.symlink_metadata().ok()?.len();
        if bytes == 0 || bytes > 256 * 1024 {
            return None;
        }
        let folder = bd.join("CLIPINF");
        let clpi = folder.join(format!("{id:05}.clpi"));
        if !folder.symlink_metadata().ok()?.is_dir() || !clpi.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let mut info = Vec::new();
        fs::File::open(clpi)
            .ok()?
            .take(8192)
            .read_to_end(&mut info)
            .ok()?;
        if !matches!(info.get(..8)?, b"HDMV0100" | b"HDMV0200" | b"HDMV0300")
            || u64::from(dword(info.get(56..)?)?) * 192 != bytes
        {
            return None;
        }
        let mut only_ig = true;
        let count = visit_streams(&info, |pid, coding| {
            only_ig &= (0x1400..=0x141f).contains(&pid) && coding.len() >= 4 && coding[0] == 0x91;
            Some(())
        })?;
        Some(count > 0 && only_ig)
    }
    check(path) == Some(true)
}

// CLPI ProgramInfo is optional for playback. Only use one coherent
// program for the entire clip, never mix IDs across program changes.
fn visit_streams(info: &[u8], mut visit: impl FnMut(u16, &[u8]) -> Option<()>) -> Option<u8> {
    let offset = dword(info.get(12..)?)? as usize;
    let section = info.get(offset..)?;
    let program = section.get(4..)?.get(..dword(section)? as usize)?;
    if offset < 60 || *program.get(1)? != 1 || dword(program.get(2..)?)? != 0 {
        return None;
    }
    let mut entries = program.get(10..)?;
    for _ in 0..program[8] {
        let pid = word(entries)? as u16;
        let len = usize::from(*entries.get(2)?);
        let coding = entries.get(3..3 + len)?;
        entries = &entries[3 + len..];
        visit(pid, coding)?;
    }
    Some(program[8])
}

fn stream_languages(info: &[u8]) -> Option<BTreeMap<u16, String>> {
    let mut languages = BTreeMap::new();
    visit_streams(info, |pid, coding| {
        if !(1..0x1fff).contains(&pid) {
            return Some(());
        }
        let tag = match coding.first() {
            Some(0x80..=0x86) => coding.get(2..5)?, // Primary audio
            Some(0x90) => coding.get(1..4)?,        // Presentation graphics
            _ => return Some(()),
        };
        if tag.iter().all(u8::is_ascii_alphabetic) {
            let code = std::str::from_utf8(tag).ok()?.to_ascii_lowercase();
            if languages.insert(pid, code).is_some() {
                return None;
            }
        }
        Some(())
    })?;
    Some(languages)
}

fn seconds(ticks: u64) -> Duration {
    Duration::from_secs_f64(ticks as f64 / SECOND as f64)
}

/// Keep an ordinary folder (including an incomplete copy) quiet. Only a
/// positively identified disc gets an explanation of unavailable playback.
#[derive(Debug, PartialEq, Eq)]
pub enum Unavailable {
    NotRecognized,
    Ambiguous,
    Unsupported,
}

/// Called only on the scan worker, for an explicitly opened folder. Reject
/// ambiguity before considering which titles the player could handle.
pub fn main_feature(bd: &Path, cancelled: impl Fn() -> bool) -> Result<MainFeature, Unavailable> {
    if cancelled() {
        return Err(Unavailable::NotRecognized);
    }
    let disc = scan(bd, &cancelled).map_err(|_| Unavailable::NotRecognized)?;
    movie(&disc, &cancelled)
}

fn movie(disc: &Disc, cancelled: &impl Fn() -> bool) -> Result<MainFeature, Unavailable> {
    let Choice::Feature(id) = choose(&disc.titles) else {
        return Err(Unavailable::Ambiguous);
    };
    let title = disc
        .titles
        .iter()
        .find(|t| t.ids[0] == id)
        .ok_or(Unavailable::Unsupported)?;
    if title.subpaths == Subpaths::Other || title.segments.len() > 256 {
        return Err(Unavailable::Unsupported);
    }
    verify_whole_movie(disc, title, cancelled).ok_or(Unavailable::Unsupported)
}

/// A run of comparable, independently playable titles, never a movie
/// and its extras. Use this only for grouping and opt-in continuation.
/// The actual labels always use authored numbers.
fn episode_run(seconds: impl Iterator<Item = u64>) -> usize {
    let mut times = seconds.peekable();
    let Some(&first) = times.peek() else {
        return 0;
    };
    let (mut lo, mut hi) = (first, first);
    let count = times
        .take_while(|&s| {
            lo = lo.min(s);
            hi = hi.max(s);
            (600..=4500).contains(&s) && lo * 5 >= hi * 4
        })
        .count();
    if count >= 3 {
        count
    } else {
        0
    }
}

pub fn episode_count(features: &[std::sync::Arc<MainFeature>]) -> usize {
    if features.iter().any(|f| f.is_main()) {
        return 0;
    }
    episode_run(features.iter().map(|f| f.duration.as_secs()))
}

/// Explicit disc opens only. A collection of distinct, complete episode
/// streams can be browsed even when there is no single movie. Never infer
/// episodes from alternative cuts, permutations or a play-all playlist.
pub fn disc_titles(
    bd: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<MainFeature>, Unavailable> {
    if cancelled() {
        return Err(Unavailable::NotRecognized);
    }
    let disc = scan(bd, &cancelled).map_err(|_| Unavailable::NotRecognized)?;
    match movie(&disc, &cancelled) {
        Ok(main) => {
            // Keep the original movie first. Promote only self-contained
            // extras. Leave menus, short bumpers and trims in the normal
            // asset browser. Bound additional CLPI reads on large discs.
            let mut movies = vec![main];
            let mut used = BTreeSet::new();
            let candidates = disc.titles.iter().filter(|title| {
                title.segments.len() == 1
                    && title.subpaths != Subpaths::Other
                    && title.ticks() >= 60 * SECOND
                    && title.ticks() < 20 * 60 * SECOND
            });
            for title in candidates.take(32) {
                if cancelled() {
                    return Err(Unavailable::NotRecognized);
                }
                let id = title.segments[0].clip;
                let Some((path, _)) = disc.streams.get(&id) else {
                    continue;
                };
                if used.contains(&id) || movies[0].includes(path) {
                    continue;
                }
                if let Some(mut extra) = verify_clips(&disc, title, &cancelled) {
                    extra.playlist = Some(title.ids[0]);
                    used.insert(id);
                    movies.push(extra);
                }
            }
            movies[1..].sort_by_key(|m| m.playlist);
            return Ok(movies);
        }
        Err(Unavailable::Ambiguous) => {}
        Err(e) => return Err(e),
    }
    let mut titles: Vec<_> = disc
        .titles
        .iter()
        .filter(|t| t.ticks() >= 600 * SECOND)
        .collect();
    if !(3..=64).contains(&titles.len())
        || episode_run(titles.iter().map(|t| t.ticks() / SECOND)) != titles.len()
    {
        return Err(Unavailable::Ambiguous);
    }
    let mut used = BTreeSet::new();
    if titles.iter().any(|t| {
        t.subpaths == Subpaths::Other || t.segments.len() != 1 || !used.insert(t.segments[0].clip)
    }) {
        return Err(Unavailable::Ambiguous);
    }
    titles.sort_by_key(|t| t.ids[0]);
    titles
        .into_iter()
        .map(|title| {
            let mut f = verify_clips(&disc, title, &cancelled).ok_or(Unavailable::Unsupported)?;
            f.playlist = Some(title.ids[0]);
            Ok(f)
        })
        .collect()
}

fn verify_whole_movie(
    disc: &Disc,
    title: &Title,
    cancelled: &impl Fn() -> bool,
) -> Option<MainFeature> {
    let mut f = verify_clips(disc, title, cancelled)?;
    let metadata = disc_metadata(&disc.bd, cancelled);
    f.title = metadata.title;
    f.artwork = metadata.artwork;
    Some(f)
}

fn verify_clips(disc: &Disc, title: &Title, cancelled: &impl Fn() -> bool) -> Option<MainFeature> {
    let folder = disc.bd.join("CLIPINF");
    if !folder.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let split = title.segments.len() > 1;
    let mut parts = Vec::new();
    let mut offset = 0;
    let mut primary = None;
    let mut longest = 0;
    let mut layout = None;
    let mut languages = BTreeMap::new();
    for clip in &title.segments {
        if cancelled() || !clip.angles.is_empty() {
            return None;
        }
        let (path, bytes) = disc.streams.get(&clip.clip)?;
        let clpi = folder.join(format!("{:05}.clpi", clip.clip));
        if !clpi.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let mut info = Vec::new();
        fs::File::open(clpi)
            .ok()?
            .take(1024 * 1024)
            .read_to_end(&mut info)
            .ok()?;
        if !whole_clip(&info, clip, *bytes) {
            return None;
        }
        let ticks = u64::from(clip.end - clip.start);
        if split {
            // The picker and selected stream indices describe one catalog.
            // Require the same program on every sound-bearing part. Silent
            // video-only leaders and tails have no selectable streams.
            let mut streams = Vec::new();
            let mut audio = false;
            let mut pgs = false;
            let mut video = false;
            visit_streams(&info, |pid, coding| {
                let kind = *coding.first()?;
                video |= pid == 0x1011 && matches!(kind, 0x02 | 0x1b | 0x24 | 0xea);
                audio |= matches!(kind, 0x80..=0x86);
                pgs |= kind == 0x90;
                streams.push((pid, kind));
                Some(())
            })?;
            if !video {
                return None;
            }
            if audio || pgs {
                let signature = (streams, stream_languages(&info)?);
                if layout.as_ref().is_some_and(|l| *l != signature) {
                    return None;
                }
                layout = Some(signature);
            }
            parts.push(FeaturePart {
                path: path.clone(),
                start: seconds(offset),
                has_audio: audio,
                has_pgs: pgs,
            });
        }
        offset += ticks;
        if ticks > longest {
            longest = ticks;
            primary = Some(path);
            languages = stream_languages(&info).unwrap_or_default();
        }
    }
    let path = primary?;
    if layout.is_some()
        && !parts
            .iter()
            .any(|p| &p.path == path && (p.has_audio || p.has_pgs))
    {
        return None;
    }
    Some(MainFeature {
        playlist: None,
        dvd: None,
        parts,
        title: None,
        artwork: Default::default(),
        path: path.clone(),
        duration: seconds(title.ticks()),
        chapters: title.chapters.iter().copied().map(seconds).collect(),
        stream_languages: std::sync::Arc::new(languages),
    })
}

/// Developer probe. No movie content is opened.
pub fn report(folder: &Path, playlists_only: bool, out: &mut dyn io::Write) -> io::Result<()> {
    let titles = if playlists_only {
        writeln!(
            out,
            "Playlist metadata only. Stream files and playback not checked."
        )?;
        read_playlists(folder, &|| false)?
    } else {
        let disc = scan(folder, &|| false)?;
        if let Choice::Feature(id) = choose(&disc.titles) {
            let movie = disc
                .titles
                .iter()
                .find(|t| t.ids[0] == id && t.subpaths != Subpaths::Other)
                .and_then(|title| verify_whole_movie(&disc, title, &|| false));
            if let Some(movie) = movie {
                writeln!(
                    out,
                    "Verified for playback, {:.3} s",
                    movie.duration.as_secs_f64()
                )?;
                for part in movie.parts {
                    writeln!(
                        out,
                        "  {:.3} s  {}  audio={}  PGS={}",
                        part.start.as_secs_f64(),
                        part.path.file_name().unwrap_or_default().to_string_lossy(),
                        part.has_audio,
                        part.has_pgs
                    )?;
                }
            } else {
                writeln!(out, "Incomplete or unsupported movie, browse clips")?;
            }
        }
        if let Some((largest, _)) = disc.streams.iter().max_by_key(|(_, (_, len))| *len) {
            writeln!(out, "Largest stream {largest:05}.m2ts")?;
        }
        disc.titles
    };
    let count: usize = titles.iter().map(|t| t.ids.len()).sum();
    writeln!(out, "{count} playlists, {} groups", titles.len())?;
    match choose(&titles) {
        Choice::None => writeln!(out, "No feature-length candidate"),
        Choice::Ambiguous => writeln!(out, "Choose Title... No clear single movie"),
        Choice::Feature(id) => {
            writeln!(
                out,
                "Likely feature {id:05}.mpls (only long non-looping title)"
            )
        }
    }?;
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
        writeln!(
            out,
            "{ids}  {}:{:02}:{:02}  {} chapter marks  {kind}{}",
            total / 3600,
            total / 60 % 60,
            total % 60,
            t.chapters.len(),
            if t.subpaths != Subpaths::None {
                " + subpaths"
            } else {
                ""
            }
        )?;
        if total >= 20 * 60 {
            let show = if t.repeated_loop() {
                1
            } else {
                t.segments.len()
            };
            for s in &t.segments[..show] {
                writeln!(
                    out,
                    "    {:05}.m2ts  {:.3} to {:.3} s",
                    s.clip,
                    s.start as f64 / SECOND as f64,
                    s.end as f64 / SECOND as f64
                )?;
            }
        }
    }
    Ok(())
}

/// Why nothing in a transport stream can be read, whatever plays it. Players blame the container then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// It's still encrypted (AACS), and the key is on the disc.
    Encrypted,
    /// Its size is right, but there's nothing in it: a copy that was begun and never written (#255).
    Blank,
}

/// Looks at the first 6 KB.
pub fn unreadable(path: &Path) -> Option<Unreadable> {
    let mut unit = Vec::with_capacity(UNIT);
    let file = fs::File::open(path).ok()?;
    file.take(UNIT as u64).read_to_end(&mut unit).ok()?;
    if unit.len() == UNIT && unit.iter().all(|&b| b == 0) {
        return Some(Unreadable::Blank);
    }
    unit_is_encrypted(&unit).then_some(Unreadable::Encrypted)
}

/// 32 packets of 192 bytes, each with its time in front of it.
const UNIT: usize = 32 * 192;

/// Of each 6,144 bytes only the first 16 are readable then, and the first two bits say that it's so.
fn unit_is_encrypted(unit: &[u8]) -> bool {
    let sync = |packet: &[u8]| packet[4] == 0x47;
    let mut packets = unit.chunks_exact(192);
    let marked = packets.next().is_some_and(|p| p[0] & 0xc0 != 0 && sync(p));
    // Some of the others have the right byte by chance.
    marked && packets.len() == 31 && packets.filter(|p| sync(p)).count() < 16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_encrypted_stream_is_told_from_a_plain_one() {
        let mut plain = vec![0x5a; UNIT];
        plain.chunks_mut(192).for_each(|p| (p[0], p[4]) = (0, 0x47));
        assert!(!unit_is_encrypted(&plain));
        // Marked as protected, but it can be read: a decrypted copy.
        plain[0] = 0xc0;
        assert!(!unit_is_encrypted(&plain));
        let mut locked = plain.clone();
        let mut noise = 7u32;
        for byte in &mut locked[16..] {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *byte = (noise >> 24) as u8;
        }
        assert!(unit_is_encrypted(&locked));
        // Without the mark it's just a broken file. A short or an empty one is, too.
        assert!(!unit_is_encrypted(&locked[..UNIT - 192]) && !unit_is_encrypted(&[]));
        locked[0] = 0;
        assert!(!unit_is_encrypted(&locked));
    }

    fn title(id: u32, clips: &[u32], seconds: u32) -> Title {
        Title {
            ids: vec![id],
            segments: clips
                .iter()
                .map(|&clip| Segment {
                    clip,
                    stc: 0,
                    start: 0,
                    end: seconds * SECOND as u32,
                    angles: vec![],
                })
                .collect(),
            chapters: vec![0],
            subpaths: Subpaths::None,
        }
    }

    #[test]
    fn disc_name_is_bounded_and_does_not_mistake_a_menu_for_the_movie() {
        let xml = r#"<disclib xmlns:di="urn:BDA:bdmv;discinfo"><di:discinfo>
            <di:title><di:name> A &amp; B - Blu-ray™ </di:name></di:title>
            <di:description><di:titleName>Menu</di:titleName></di:description>
            </di:discinfo></disclib>"#;
        let parse_disc_name = |xml: &str| parse_disc_metadata(xml)?.0;
        assert_eq!(parse_disc_name(xml).as_deref(), Some("A & B"));
        assert_eq!(parse_disc_name(&xml.replace("di:name", "di:other")), None);
        assert_eq!(
            parse_disc_name(&xml.replace("A &amp; B", &"X".repeat(700))),
            None
        );
        assert_eq!(parse_disc_name("<disclib>"), None);
        assert_eq!(
            parse_disc_name(&format!("<!DOCTYPE disclib [<!ENTITY a 'b'>]>{xml}")),
            None
        );
    }

    #[test]
    fn disc_art_comes_only_from_listed_local_jpegs_and_is_bounded() {
        let bd = std::env::temp_dir().join(format!("blaze-disc-art-{}", std::process::id()));
        let dl = bd.join("META/DL");
        fs::create_dir_all(&dl).unwrap();
        let jpeg = b"\xff\xd8\xff\xe0";
        fs::write(dl.join("real.jpg"), jpeg).unwrap();
        fs::write(dl.join("extra.jpg"), jpeg).unwrap();
        fs::write(dl.join("bad.jpg"), b"not a jpeg").unwrap();
        fs::write(dl.join("else.png"), jpeg).unwrap();
        fs::write(bd.join("META/out.jpg"), jpeg).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dl.join("real.jpg"), dl.join("link.jpg")).unwrap();
        let mut huge = fs::File::create(dl.join("huge.jpg")).unwrap();
        std::io::Write::write_all(&mut huge, jpeg).unwrap();
        huge.set_len(2 * 1024 * 1024 + 1).unwrap();
        drop(huge);
        let xml = dl.join("bdmt_eng.xml");
        let write = |href: &str| {
            fs::write(
                &xml,
                format!(
                    r#"<disclib><discinfo>
            <description><thumbnail href="{href}"/></description>
            <thumbnail href="extra.jpg"/></discinfo></disclib>"#
                ),
            )
            .unwrap()
        };
        for href in [
            "../out.jpg",
            r"..\out.jpg",
            "/real.jpg",
            "https://host/real.jpg",
            "else.png",
            "bad.jpg",
            "huge.jpg",
            "link.jpg",
            "missing.jpg",
        ] {
            write(href);
            assert!(
                disc_metadata(&bd, &|| false).artwork.jpegs.is_empty(),
                "{href}"
            );
        }
        write("./real.jpg");
        assert_eq!(
            disc_metadata(&bd, &|| false).artwork.jpegs,
            vec![jpeg.to_vec()]
        );
        assert!(disc_metadata(&bd, &|| true).artwork.jpegs.is_empty());
        fs::remove_dir_all(bd).unwrap();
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
                t.chapters.len()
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
        assert!(read_playlists(&dir, &|| false).is_err());
        fs::write(dir.join("00042.mpls"), fixture()).unwrap();
        let result = read_playlists(&dir, &|| false);
        assert!(scan(&dir, &|| false).is_err());
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(result.unwrap()[0].ids, [42]);
    }

    fn disc_fixture(tag: &str) -> (std::path::PathBuf, Vec<u8>, Vec<u8>) {
        let root = std::env::temp_dir().join(format!("blaze-whole-{tag}-{}", std::process::id()));
        let bd = root.join("BDMV");
        for dir in ["PLAYLIST", "CLIPINF", "STREAM"] {
            fs::create_dir_all(bd.join(dir)).unwrap();
        }
        fs::write(bd.join("index.bdmv"), b"INDX0200").unwrap();
        fs::write(bd.join("STREAM/00011.m2ts"), [0; 192]).unwrap();
        let mut data = fixture();
        data[68..72].copy_from_slice(&(3602_u32 * 45000).to_be_bytes());
        data[106..110].copy_from_slice(&135000_u32.to_be_bytes());
        fs::write(bd.join("PLAYLIST/00001.mpls"), &data).unwrap();
        let mut info = vec![0u8; 106];
        info[..8].copy_from_slice(b"HDMV0200");
        info[11] = 80;
        info[59] = 1;
        info[83] = 22;
        info[85] = 1;
        info[90] = 1;
        info[98..106].copy_from_slice(&data[64..72]);
        fs::write(bd.join("CLIPINF/00011.clpi"), &info).unwrap();
        (root, data, info)
    }

    #[test]
    fn uhd_can_play_the_base_movie_only_when_the_enhancement_mirrors_it() {
        let (root, mut data, _) = disc_fixture("uhd");
        let bd = root.join("BDMV");
        let list = bd.join("PLAYLIST/00001.mpls");
        // An in-mux type 10 subpath, locked to the same clip and clock.
        let mut sub = vec![0, 0, 0, 36, 0, 10, 0, 0, 0, 1, 0, 28];
        sub.extend_from_slice(b"00011M2TS");
        sub.extend_from_slice(&[0, 0, 0, 2, 0]);
        sub.extend_from_slice(&data[64..72]);
        sub.extend_from_slice(&[0, 0]);
        sub.extend_from_slice(&data[64..68]);
        data[..8].copy_from_slice(b"MPLS0300");
        data[15] = 136;
        data[43] = 92;
        data[49] = 1;
        data.splice(96..96, sub);
        fs::write(&list, &data).unwrap();
        let valid = disc_titles(&bd, || false);
        for pos in [101, 105, 107, 112, 120, 121, 125, 129, 131, 135] {
            data[pos] ^= 1;
            fs::write(&list, &data).unwrap();
            assert!(disc_titles(&bd, || false).is_err(), "changed byte {pos}");
            data[pos] ^= 1;
        }
        fs::remove_dir_all(root).unwrap();
        let titles = valid.unwrap();
        assert_eq!(titles.len(), 1);
        assert!(titles[0].is_main());
        assert_eq!(titles[0].duration, Duration::from_secs(3600));
        assert_eq!(titles[0].chapters, [Duration::from_secs(1)]);
    }

    #[test]
    fn disc_titles_preserve_playlist_numbers_without_promoting_a_movie() {
        let (root, mut data, mut info) = disc_fixture("episodes");
        let bd = root.join("BDMV");
        for (playlist, clip, secs) in [(1, 11, 1296), (4, 12, 1254), (7, 13, 1296), (9, 14, 12)] {
            data[52..57].copy_from_slice(format!("{clip:05}").as_bytes());
            data[68..72].copy_from_slice(&((secs + 2u32) * 45000).to_be_bytes());
            info[98..106].copy_from_slice(&data[64..72]);
            fs::write(bd.join(format!("PLAYLIST/{playlist:05}.mpls")), &data).unwrap();
            fs::write(bd.join(format!("CLIPINF/{clip:05}.clpi")), &info).unwrap();
            fs::write(bd.join(format!("STREAM/{clip:05}.m2ts")), [0; 192]).unwrap();
        }
        assert!(matches!(
            main_feature(&bd, || false),
            Err(Unavailable::Ambiguous)
        ));
        let movies = disc_titles(&bd, || false).unwrap();
        assert_eq!(
            movies.iter().map(|m| m.playlist).collect::<Vec<_>>(),
            [Some(1), Some(4), Some(7)]
        );
        assert!(movies.iter().all(|m| !m.is_main()));
        assert!(disc_titles(&bd, || true).is_err());
        fs::write(bd.join("CLIPINF/00012.clpi"), []).unwrap();
        assert!(disc_titles(&bd, || false).is_err());
        fs::remove_dir_all(root).ok();
    }
    #[test]
    fn disc_titles_include_whole_bonus_clips_once_and_skip_trims() {
        let (root, mut data, mut info) = disc_fixture("extras");
        let bd = root.join("BDMV");
        data[52..57].copy_from_slice(b"00012");
        data[68..72].copy_from_slice(&(122_u32 * 45000).to_be_bytes());
        info[98..106].copy_from_slice(&data[64..72]);
        for id in [5, 6] {
            fs::write(bd.join(format!("PLAYLIST/{id:05}.mpls")), &data).unwrap();
        }
        fs::write(bd.join("CLIPINF/00012.clpi"), &info).unwrap();
        fs::write(bd.join("STREAM/00012.m2ts"), [0; 192]).unwrap();
        let all = disc_titles(&bd, || false).unwrap();
        assert_eq!(all.len(), 2);
        assert!(all[0].is_main());
        assert_eq!(all[1].playlist, Some(5));
        info[104] ^= 1;
        fs::write(bd.join("CLIPINF/00012.clpi"), &info).unwrap();
        assert_eq!(disc_titles(&bd, || false).unwrap().len(), 1);
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn disc_menu_assets_require_positive_graphics_only_evidence() {
        let (root, _, mut info) = disc_fixture("menu");
        let bd = root.join("BDMV");
        let path = bd.join("STREAM/00011.m2ts");
        let clpi = bd.join("CLIPINF/00011.clpi");
        assert!(!menu_graphics_only(&path));
        info[15] = 106;
        info.extend_from_slice(&[
            0, 0, 0, 17, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0x14, 0, 4, 0x91, b'e', b'n', b'g',
        ]);
        fs::write(&clpi, &info).unwrap();
        assert!(menu_graphics_only(&path));
        fs::write(&clpi, &info[..info.len() - 1]).unwrap();
        assert!(!menu_graphics_only(&path));
        info[123] = 0x1b; // Tiny video extras still count.
        fs::write(&clpi, &info).unwrap();
        assert!(!menu_graphics_only(&path));
        info[123] = 0x91;
        info[59] = 2;
        fs::write(&clpi, &info).unwrap();
        assert!(!menu_graphics_only(&path));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clip_languages_follow_packet_ids_and_ignore_truncated_tables() {
        let mut info = vec![0u8; 106];
        info[15] = 106;
        // One program, five streams. Entries have different lengths. PGS has a
        // shorter header. Ignore the malformed audio language.
        let mut program = vec![0, 1, 0, 0, 0, 0, 1, 0, 5, 0];
        program.extend_from_slice(&[0x10, 0x11, 3, 0x1b, 0x61, 0x30]);
        program.extend_from_slice(b"\x11\x02\x05\x81\x61spa");
        program.extend_from_slice(b"\x12\x00\x04\x90fra");
        program.extend_from_slice(b"\x11\x01\x05\x83\x61x\x00x");
        program.extend_from_slice(b"\x11\x00\x06\x83\x61ENG\x00");
        info.extend_from_slice(&(program.len() as u32).to_be_bytes());
        info.extend_from_slice(&program);
        assert_eq!(
            stream_languages(&info).unwrap(),
            BTreeMap::from([
                (0x1100, "eng".to_owned()),
                (0x1102, "spa".to_owned()),
                (0x1200, "fra".to_owned())
            ])
        );
        for end in 0..info.len() {
            assert!(stream_languages(&info[..end]).is_none());
        }
        let mut duplicate = info.clone();
        let last = duplicate.len() - 8;
        duplicate[last] = 2;
        assert!(stream_languages(&duplicate).is_none());
        info[111] = 2;
        assert!(stream_languages(&info).is_none());
    }

    #[test]
    fn split_movie_validates_every_clip_and_maps_absolute_chapters() {
        let (root, mut data, mut info) = disc_fixture("split");
        let bd = root.join("BDMV");
        let list = bd.join("PLAYLIST/00001.mpls");
        // Place a 2s silent intro ahead of the main clip. The mark stays
        // one second into play item #2 and is now at 3s on the movie clock.
        let mut leader = data[50..96].to_vec();
        leader[2..7].copy_from_slice(b"00012");
        leader[18..22].copy_from_slice(&180000u32.to_be_bytes());
        data.splice(50..50, leader.clone());
        data[47] = 2;
        data[15] += 46;
        data[43] += 46;
        data[151] = 1;
        fs::write(&list, &data).unwrap();
        let write = |id, info: &[u8]| {
            fs::write(bd.join(format!("CLIPINF/{id:05}.clpi")), info).unwrap();
            fs::write(bd.join(format!("STREAM/{id:05}.m2ts")), [0; 192]).unwrap();
        };
        info[15] = 106;
        info.extend_from_slice(&[
            0, 0, 0, 16, 0, 1, 0, 0, 0, 0, 1, 0, 1, 0, 0x10, 0x11, 3, 0x1b, 0x61, 0x30,
        ]);
        write(11, &info);
        assert!(main_feature(&bd, || false).is_err());
        write(12, &info);
        assert!(main_feature(&bd, || false).is_err(), "trimmed intro");
        info[98..106].copy_from_slice(&leader[14..22]);
        write(12, &info);
        let movie = main_feature(&bd, || false).unwrap();
        assert_eq!(movie.path, bd.join("STREAM/00011.m2ts"));
        assert_eq!(movie.duration, Duration::from_secs(3602));
        assert_eq!(movie.chapters, [Duration::from_secs(3)]);
        assert_eq!(movie.parts.len(), 2);
        assert_eq!(movie.part_at(Duration::from_millis(1999)), Some(0));
        assert_eq!(movie.part_at(Duration::from_secs(2)), Some(1));
        assert_eq!(movie.part_at(movie.duration), Some(1));
        assert_eq!(movie.parts[0].path, bd.join("STREAM/00012.m2ts"));
        // The main path is still playable with a separate IG menu.
        let mut ig = vec![0, 0, 0, 36, 0, 3, 0, 0, 0, 1, 0, 28];
        ig.extend_from_slice(b"00006M2TS");
        ig.resize(40, 0);
        data.splice(142..142, ig);
        data[49] = 1;
        data[15] += 40;
        data[43] += 40;
        fs::write(&list, &data).unwrap();
        assert!(main_feature(&bd, || false).is_ok());
        data[147] = 7;
        fs::write(&list, &data).unwrap();
        assert!(
            main_feature(&bd, || false).is_err(),
            "unknown secondary presentation"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn feature_requires_a_whole_file_and_rebases_the_disc_clock() {
        let (root, mut data, info) = disc_fixture("movie");
        let bd = root.join("BDMV");
        let mut movie = main_feature(&bd, || false).unwrap();
        assert_eq!(movie.path, bd.join("STREAM/00011.m2ts"));
        assert_eq!(movie.duration.as_secs(), 3600);
        movie.duration = Duration::from_millis(3_599_750);
        assert!(movie.label().contains("1:00:00"));
        assert_eq!(movie.chapters, [std::time::Duration::from_secs(1)]);
        assert!(main_feature(&bd, || true).is_err());
        for end in 0..info.len() {
            assert!(!whole_clip(
                &info[..end],
                &parse(1, &data).unwrap().segments[0],
                192
            ));
        }
        let list = bd.join("PLAYLIST/00001.mpls");
        let variant = bd.join("PLAYLIST/00002.mpls");
        let mut trimmed = data.clone();
        trimmed[67] += 1;
        fs::write(&variant, trimmed).unwrap();
        assert!(matches!(
            main_feature(&bd, || false),
            Err(Unavailable::Ambiguous)
        ));
        fs::remove_file(&variant).unwrap();
        data[67] += 1;
        fs::write(&list, &data).unwrap();
        assert!(main_feature(&bd, || false).is_err(), "trimmed");
        data[67] -= 1;
        data[63] = 1;
        fs::write(&list, &data).unwrap();
        assert!(main_feature(&bd, || false).is_err(), "different clock");
        data[63] = 0;
        fs::write(&list, &data).unwrap();
        fs::write(bd.join("STREAM/00011.m2ts"), [0; 191]).unwrap();
        assert!(main_feature(&bd, || false).is_err(), "partial transfer");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn probe_only_accepts_explicit_complete_disc_layouts() {
        let root = std::env::temp_dir().join(format!("blaze-bd-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let bd = root.join("BDMV");
        fs::create_dir(&bd).unwrap();
        assert!(scan(&root, &|| false).is_err());
        fs::write(bd.join("index.bdmv"), b"INDX0200").unwrap();
        fs::create_dir(bd.join("PLAYLIST")).unwrap();
        fs::create_dir(bd.join("STREAM")).unwrap();
        let pl = bd.join("PLAYLIST/00003.mpls");
        fs::write(&pl, fixture()).unwrap();
        assert!(scan(&bd, &|| false).is_err());
        fs::write(bd.join("STREAM/00011.m2ts"), [1]).unwrap();
        let disc = scan(&root, &|| false).unwrap();
        assert_eq!(disc.titles[0].ids, [3]);
        assert!(disc.streams.contains_key(&11));
        assert!(scan(&bd, &|| false).is_ok());
        assert!(scan(&bd.join("STREAM"), &|| false).is_err());
        fs::create_dir(root.join("AACS")).unwrap();
        assert!(scan(&bd, &|| false).is_err());
        fs::remove_dir(root.join("AACS")).unwrap();
        fs::write(&pl, b"oops").unwrap();
        assert!(scan(&root, &|| false).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
