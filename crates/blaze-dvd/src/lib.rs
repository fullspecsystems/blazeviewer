//! DVD-Video folders. Read a bounded, static title plan on the scan worker.
//! File offsets in the IFO are relative to *all* title VOBs in a set.
//! Menu VOBs (_0), commands, interleaved angles and stills are never played.
use oxideav_dvd::engine::plan_title_cells;
use oxideav_dvd::ifo::{
    AudioCodingMode, CellBlockType, DvdTitleEntry, PaletteEntry, TtSrpt, VideoAspectRatio, VmgIfo,
    VtsIfo, DVD_SECTOR,
};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

mod clock;
#[cfg(test)]
mod tests;

const SECTOR: u64 = DVD_SECTOR as u64;
const MAX_IFO: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Subtitle {
    pub id: u16,
    pub language: Option<String>,
    pub forced: bool,
}

#[derive(Debug, Clone)]
struct Extent {
    start: u64,
    file: usize,
    offset: u64,
    end: u64,
    // MPEG presentation and decode clock, in 90 kHz ticks. Zero unless
    // this extent follows a verified layer clock reset.
    pts_offset: u32,
}

#[derive(Debug, Clone)]
pub struct Title {
    pub number: usize,
    pub main: bool,
    pub duration: Duration,
    pub chapters: Vec<Duration>,
    pub languages: BTreeMap<u16, String>,
    pub subtitles: Vec<Subtitle>,
    pub canvas: (u16, u16),
    palette: [PaletteEntry; 16],
    files: Arc<Vec<PathBuf>>,
    extents: Vec<Extent>,
    len: u64,
    // Empty on a single clock. Only the top-level title owns child readers.
    clock_parts: Vec<(Duration, Arc<Title>)>,
}

impl Title {
    /// Fallback streams if the NAV packs cannot establish a continuous
    /// clock. Ordinary VOB splits and verified resets need no restart.
    pub fn clock_parts(&self) -> &[(Duration, Arc<Title>)] {
        &self.clock_parts
    }

    // Built once on the scan worker. Rebase logical byte and chapter
    // positions, leaving the file offsets and track metadata untouched.
    fn install_layer_break(&mut self, index: usize, start: Duration) {
        let mut a = self.clone();
        let mut b = self.clone();
        a.len = self.extents[index].start;
        a.duration = start;
        a.extents.truncate(index);
        a.chapters.retain(|t| *t < start);
        b.duration -= start;
        b.len -= a.len;
        b.extents.drain(..index);
        for e in &mut b.extents {
            e.start -= a.len;
            e.end -= a.len;
        }
        b.chapters.retain(|t| *t >= start);
        for t in &mut b.chapters {
            *t -= start;
        }
        self.clock_parts = vec![(Duration::ZERO, Arc::new(a)), (start, Arc::new(b))];
    }

    pub fn path(&self) -> &Path {
        &self.files[self.extents[0].file]
    }
    pub fn byte_len(&self) -> u64 {
        self.len
    }
    pub fn includes(&self, path: &Path) -> bool {
        self.extents.iter().any(|e| self.files[e.file] == path)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NotRecognized,
    Incomplete,
    Unsupported,
}

fn regular(path: &Path) -> Option<u64> {
    let m = path.symlink_metadata().ok()?;
    m.is_file().then_some(m.len())
}

fn index(path: &Path) -> Option<Vec<u8>> {
    let size = regular(path)?;
    if !(SECTOR..=MAX_IFO).contains(&size) {
        return None;
    }
    let mut bytes = Vec::with_capacity(size as usize);
    fs::File::open(path)
        .ok()?
        .take(size)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 == size).then_some(bytes)
}

// Keep the actual spelling returned by the directory, including lowercase
// folder copies on case-sensitive volumes. Only generated DVD names are looked
// up, never paths supplied by disc metadata.
struct Directory(BTreeMap<String, PathBuf>);

impl Directory {
    fn open(dir: &Path, cancel: &impl Fn() -> bool) -> Option<Self> {
        let mut names = BTreeMap::new();
        for e in fs::read_dir(dir).ok()?.take(4096) {
            if cancel() {
                return None;
            }
            let Ok(e) = e else { continue };
            let name = e.file_name();
            let Some(name) = name.to_str().filter(|s| s.len() == 12) else {
                continue;
            };
            let name = name.to_ascii_uppercase();
            if name.starts_with("VTS_") || name.starts_with("VIDEO_TS.") {
                names.insert(name, e.path());
            }
        }
        Some(Self(names))
    }

    fn table<T>(&self, stem: &str, parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
        ["IFO", "BUP"].into_iter().find_map(|ext| {
            let bytes = index(self.0.get(&format!("{stem}.{ext}"))?)?;
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parse(&bytes))).ok()?
        })
    }
}

fn language(code: [u8; 2]) -> Option<String> {
    code.iter()
        .all(u8::is_ascii_alphabetic)
        .then(|| String::from_utf8_lossy(&code).to_ascii_lowercase())
}

struct Set {
    ifo: VtsIfo,
    files: Arc<Vec<PathBuf>>,
    ends: Vec<u64>,
}

// Some discs give a black end marker a chapter or even a title of
// its own. Check sector count as well as nominal time, before the NTSC
// conversion turns a one-second placeholder into a 1.001 s title.
fn navigation_marker(c: &oxideav_dvd::ifo::CellPlaybackInfo) -> bool {
    c.category().stc_discontinuity
        && c.playback_time.to_nanoseconds() <= 1_000_000_000
        && c.last_vobu_end_sector
            .checked_sub(c.first_vobu_start_sector)
            .is_some_and(|n| n < 5)
}

// A set of bonus clips may all reset to the same short closing card
// immediately before the marker. Require both ranges to match another
// programme chain. Never drop an arbitrary short movie segment.
fn shared_closing_card(vts: &VtsIfo, pgc: &oxideav_dvd::ifo::Pgc) -> bool {
    let [.., card, end] = &pgc.cells[..] else {
        return false;
    };
    navigation_marker(end)
        && card.category().stc_discontinuity
        && card.playback_time.to_nanoseconds() <= 3_000_000_000
        && card
            .last_vobu_end_sector
            .checked_sub(card.first_vobu_start_sector)
            .is_some_and(|n| n < 64)
        && card.last_vobu_end_sector.checked_add(1) == Some(end.first_vobu_start_sector)
        && vts.pgcs.iter().any(|other| {
            if std::ptr::eq(other, pgc) {
                return false;
            }
            let [.., a, b] = &other.cells[..] else {
                return false;
            };
            a.first_vobu_start_sector == card.first_vobu_start_sector
                && a.last_vobu_end_sector == card.last_vobu_end_sector
                && b.first_vobu_start_sector == end.first_vobu_start_sector
                && b.last_vobu_end_sector == end.last_vobu_end_sector
        })
}

fn clocks_touch(before: Option<(u32, u32)>, after: Option<(u32, u32)>) -> bool {
    matches!((before, after), (Some((a, b)), Some((c, d))) if a < b && b == c && c < d)
}

impl Set {
    // Read just one sector on the scan worker, only for a flagged layer
    // boundary or a terminal unit declared to be a single sector.
    fn nav_pack(&self, sector: u32) -> Option<oxideav_dvd::NavPack> {
        let pos = u64::from(sector) * SECTOR;
        let i = self.ends.partition_point(|&end| end <= pos);
        let path = self.files.get(i)?;
        regular(path)?;
        let mut f = fs::File::open(path).ok()?;
        let base = if i == 0 { 0 } else { self.ends[i - 1] };
        f.seek(SeekFrom::Start(pos - base)).ok()?;
        let mut bytes = [0; DVD_SECTOR];
        f.read_exact(&mut bytes).ok()?;
        oxideav_dvd::NavPack::parse(&bytes).ok()
    }

    fn nav_clock(&self, sector: u32) -> Option<(u32, u32)> {
        let pci = self.nav_pack(sector)?.pci;
        Some((pci.vobu_s_ptm, pci.vobu_e_ptm))
    }

    // A final navigation-only VOBU can reserve time after the last
    // playable frame. Require both the IFO and the pack to say it has
    // no payload. Never trim a whole cell or change the sector ranges.
    fn terminal_padding(&self, c: &oxideav_dvd::ifo::CellPlaybackInfo) -> Option<Duration> {
        let last = c.last_vobu_start_sector;
        if last != c.last_vobu_end_sector || last <= c.first_vobu_start_sector {
            return None;
        }
        let nav = self.nav_pack(last)?;
        let ticks = nav.pci.vobu_e_ptm.checked_sub(nav.pci.vobu_s_ptm)?;
        if nav.dsi.general_info.vobu_ea != 0 || !(1..=90_000).contains(&ticks) {
            return None;
        }
        Some(Duration::from_secs_f64(f64::from(ticks) / 90_000.))
    }

    fn load(dir: &Directory, number: u8, cancel: &impl Fn() -> bool) -> Option<Self> {
        let prefix = format!("VTS_{number:02}_");
        let ifo = dir.table(&format!("{prefix}0"), |data| {
            VtsIfo::parse(data, number).ok()
        })?;
        let mut files = vec![];
        let mut ends = vec![];
        let mut len = 0u64;
        for n in 1..=9 {
            if cancel() {
                return None;
            }
            let Some(path) = dir.0.get(&format!("{prefix}{n}.VOB")).cloned() else {
                break;
            };
            let Some(bytes) = regular(&path) else { break };
            // A write can stop partway through a sector. Keep complete
            // sectors for earlier titles, but never shift a later VOB into
            // the gap left by the unfinished file.
            let complete = bytes - bytes % SECTOR;
            if complete == 0 {
                break;
            }
            len = len.checked_add(complete)?;
            ends.push(len);
            files.push(path);
            if complete != bytes {
                break;
            }
        }
        Some(Self {
            ifo,
            files: Arc::new(files),
            ends,
        })
    }

    fn title(&self, entry: &DvdTitleEntry, number: usize) -> Result<Title, Unavailable> {
        use Unavailable::{Incomplete, Unsupported};
        let vts = &self.ifo;
        let t = entry.vts_title_number;
        let attrs = &vts.mat.title_attributes;
        let video = attrs.video.as_ref().ok_or(Unsupported)?;
        let wide = video.aspect_ratio == VideoAspectRatio::Ratio16x9;
        let canvas = (
            720,
            if video.standard == oxideav_dvd::ifo::VideoStandard::Pal {
                576
            } else {
                480
            },
        );
        if entry.angle_count > 1 || entry.chapter_count == 0 {
            return Err(Unsupported);
        }
        let title = vts
            .titles
            .iter()
            .find(|title| title.number == t)
            .ok_or(Unsupported)?;
        let cells = plan_title_cells(&vts.pgci_srp, &vts.pgcs, t, 1).ok_or(Unsupported)?;
        let first = cells.first().ok_or(Unsupported)?.pgcn;
        let pgc = vts.pgc(first).ok_or(Unsupported)?;
        let mut chapters = Vec::new();
        let mut marks = title.chapters.iter().peekable();
        let mut duration = Duration::ZERO;
        let mut extents = Vec::new();
        let mut len = 0u64;
        let mut layer_break = None;
        let mut end_marks = 0;
        for (index, cell) in cells.iter().enumerate() {
            let c = pgc
                .cells
                .get(usize::from(cell.cell).checked_sub(1).ok_or(Unsupported)?)
                .ok_or(Unsupported)?;
            let cat = c.category();
            if cell.pgcn != first
                || cat.interleaved
                || cat.block_type != CellBlockType::Normal
                || c.still_time != 0
                || cell.last_sector < cell.first_sector
            {
                return Err(Unsupported);
            }
            let chapter = marks
                .next_if(|m| m.pgcn == first && m.pgn == u16::from(cell.program))
                .is_some();
            let remaining = cells.len() - index;
            if remaining == 1 && navigation_marker(c) {
                end_marks += usize::from(chapter);
                break;
            }
            if len > 0 && cat.stc_discontinuity {
                if remaining == 2
                    && usize::from(cell.cell) + 1 == pgc.cells.len()
                    && cells[index + 1].cell == cell.cell.saturating_add(1)
                    && shared_closing_card(vts, pgc)
                {
                    end_marks += usize::from(chapter);
                    continue;
                }
                // DVD-9 may change clocks in the middle of a song. Only
                // accept one physical continuation of the same programme.
                // Separate episodes and jumps to other sectors stay out.
                let prev = &cells[index - 1];
                if layer_break.is_some()
                    || cell.program != prev.program
                    || prev.last_sector.checked_add(1) != Some(cell.first_sector)
                    || duration.is_zero()
                {
                    return Err(Unsupported);
                }
                let last_nav = pgc.cells[usize::from(prev.cell) - 1].last_vobu_start_sector;
                if !(prev.first_sector..=prev.last_sector).contains(&last_nav) {
                    return Err(Unsupported);
                }
                layer_break = Some((extents.len(), duration, last_nav, cell.first_sector));
            }
            if chapter {
                chapters.push(duration);
            }
            // NTSC counts nominal 30 fps frames. Playback timestamps run
            // at 30000/1001. Scaling just the fractional frames loses over
            // seven seconds across a two-hour programme.
            let mut ns = c.playback_time.to_nanoseconds();
            if c.playback_time.frame_rate == oxideav_dvd::ifo::FrameRate::Ntsc30 {
                ns += ns / 1000;
            }
            let mut span = Duration::from_nanos(ns);
            if remaining == 1 {
                if let Some(pad) = self.terminal_padding(c).filter(|pad| *pad < span) {
                    span -= pad;
                }
            }
            duration += span;
            let mut pos = u64::from(cell.first_sector) * SECTOR;
            let stop = (u64::from(cell.last_sector) + 1) * SECTOR;
            while pos < stop {
                let file = self.ends.partition_point(|&end| end <= pos);
                let next = stop.min(*self.ends.get(file).ok_or(Incomplete)?);
                let offset = pos - if file == 0 { 0 } else { self.ends[file - 1] };
                let end = len + (next - pos);
                extents.push(Extent {
                    start: len,
                    file,
                    offset,
                    end,
                    pts_offset: 0,
                });
                len = end;
                pos = next;
            }
        }
        if duration < Duration::from_secs(1)
            || marks.next().is_some()
            || chapters.len() + end_marks != usize::from(entry.chapter_count)
        {
            return Err(Unsupported);
        }
        let mut languages = BTreeMap::new();
        for (a, c) in attrs
            .audio_streams
            .iter()
            .zip(pgc.audio_stream_control)
            .filter(|(_, c)| c.available)
        {
            use AudioCodingMode::*;
            let base = match a.coding_mode {
                Ac3 => 0x80,
                Dts => 0x88,
                Lpcm => 0xa0,
                Mpeg1 | Mpeg2Ext => 0x1c0,
                _ => continue,
            };
            if let Some(lang) = language(a.language_code) {
                languages.insert(base + u16::from(c.stream_number), lang);
            }
        }
        let mut subtitles = Vec::new();
        for (s, c) in attrs
            .subpicture_streams
            .iter()
            .zip(pgc.subpicture_stream_control)
            .filter(|(_, c)| c.available)
        {
            let id = 0x20 + u16::from(if wide { c.stream_wide } else { c.stream_4x3 });
            if !subtitles.iter().any(|t: &Subtitle| t.id == id) {
                subtitles.push(Subtitle {
                    id,
                    language: language(s.language_code),
                    forced: s.code_extension == 9,
                });
            }
        }
        let mut title = Title {
            number,
            main: false,
            duration,
            chapters,
            languages,
            subtitles,
            canvas,
            palette: pgc.palette,
            files: self.files.clone(),
            extents,
            len,
            clock_parts: Vec::new(),
        };
        if let Some((index, at, last, next)) = layer_break {
            if at >= title.duration {
                return Err(Unsupported);
            }
            let before = self.nav_clock(last);
            let after = self.nav_clock(next);
            if !clocks_touch(before, after) {
                // Preserve decoder and audio queues across a layer break.
                // A NAV end is exclusive. Align the next NAV start with it
                // exactly, including any audio packet straddling the cut.
                let shift =
                    clock::reset_offset(self.nav_clock(cells[0].first_sector), before, after, at);
                if let Some(ticks) = shift {
                    for e in &mut title.extents[index..] {
                        e.pts_offset = ticks;
                    }
                } else {
                    title.install_layer_break(index, at);
                }
            }
        }
        Ok(title)
    }
}

fn dominant(longest: u64, second: u64) -> bool {
    second == 0 || longest > second * 2
}

pub struct Disc {
    pub titles: Vec<Title>,
    pub incomplete: bool,
}

/// Scan only an explicitly opened VIDEO_TS directory. Skip unsupported titles.
/// An incomplete feature must never result in an extra being promoted instead.
pub fn scan(dir: &Path, cancel: impl Fn() -> bool) -> Result<Disc, Unavailable> {
    use Unavailable::*;
    if cancel() || !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(NotRecognized);
    }
    let dir = Directory::open(dir, &cancel).ok_or(NotRecognized)?;
    if dir.0.is_empty() {
        return Err(NotRecognized);
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let table = dir
            .table("VIDEO_TS", |data| {
                let vmg = VmgIfo::parse(data).ok()?;
                let offset = (vmg.tt_srpt_sector as usize).checked_mul(DVD_SECTOR)?;
                TtSrpt::parse(data.get(offset..)?).ok()
            })
            .ok_or(Incomplete)?;
        if table.entries.len() > 99 {
            return Err(Unsupported);
        }
        let mut list = Vec::new();
        let mut sets = BTreeMap::new();
        let mut uncertain = false;
        let mut incomplete = false;
        for (i, entry) in table.entries.iter().enumerate() {
            if cancel() {
                return Err(NotRecognized);
            }
            sets.entry(entry.vts_number)
                .or_insert_with(Vec::new)
                .push((i + 1, entry));
        }
        for (number, entries) in sets {
            if cancel() {
                return Err(NotRecognized);
            }
            let Some(set) = Set::load(&dir, number, &cancel) else {
                incomplete = true;
                continue;
            };
            for (i, entry) in entries {
                match set.title(entry, i) {
                    Ok(title) => list.push(title),
                    Err(Unsupported) => {
                        // Zero-duration navigation placeholders are common.
                        if set
                            .ifo
                            .entry_pgcn_for_title(entry.vts_title_number)
                            .and_then(|p| set.ifo.pgc(p))
                            .is_none_or(|p| p.playback_time.total_seconds() >= 60)
                        {
                            uncertain = true;
                        }
                    }
                    Err(Incomplete) => incomplete = true,
                    Err(e) => return Err(e),
                }
            }
        }
        if cancel() {
            return Err(NotRecognized);
        }
        if list.is_empty() {
            return Err(if incomplete { Incomplete } else { Unsupported });
        }
        list.sort_by_key(|t| t.number);
        let mut ranks: Vec<_> = list
            .iter()
            .enumerate()
            .map(|(i, t)| (t.duration.as_secs(), i))
            .collect();
        ranks.sort_unstable_by(|a, b| b.cmp(a));
        if !incomplete && !uncertain && dominant(ranks[0].0, ranks.get(1).map_or(0, |r| r.0)) {
            let i = ranks[0].1;
            list[i].main = true;
            list[..=i].rotate_right(1);
        }
        Ok(Disc {
            titles: list,
            incomplete,
        })
    }))
    .unwrap_or(Err(Unsupported))
}

/// One independently positioned reader per media worker. Open parts lazily
/// and never continue into another title or return a short read as clean EOF.
pub struct Reader {
    title: Arc<Title>,
    current: Option<(usize, fs::File)>,
}

impl Reader {
    pub fn open(title: Arc<Title>) -> io::Result<Self> {
        let mut result = Self {
            title,
            current: None,
        };
        result.file(result.title.extents[0].file)?;
        Ok(result)
    }

    fn file(&mut self, index: usize) -> io::Result<&mut fs::File> {
        if self.current.as_ref().is_none_or(|(n, _)| *n != index) {
            let path = &self.title.files[index];
            if regular(path).is_none() {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            self.current = Some((index, fs::File::open(path)?));
        }
        Ok(&mut self.current.as_mut().unwrap().1)
    }

    pub fn len_bytes(&self) -> u64 {
        self.title.len
    }

    pub fn read_at(&mut self, mut pos: u64, mut data: &mut [u8]) -> io::Result<usize> {
        let initial = data.len();
        while !data.is_empty() && pos < self.title.len {
            let i = self.title.extents.partition_point(|e| e.end <= pos);
            let e = &self.title.extents[i];
            let offset = e.offset + (pos - e.start);
            let count = data.len().min((e.end - pos) as usize);
            let ticks = e.pts_offset;
            let file = self.file(e.file)?;
            if ticks == 0 {
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut data[..count])?;
            } else {
                clock::read(file, offset, &mut data[..count], ticks)?;
            }
            data = &mut data[count..];
            pos += count as u64;
        }
        Ok(initial - data.len())
    }
}

pub struct Caption {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub start_ms: u64,
    pub stop_ms: u64,
}

impl Caption {
    // Some discs encode a full screen for a single line of text. The player
    // scales and lifts the visible artwork, so preserve its position but
    // remove transparent margins before handing the cue to the queue.
    fn trim(mut self) -> Option<Self> {
        let (mut left, mut top, mut right, mut bottom) = (self.width, self.height, 0, 0);
        for (y, row) in self.rgba.chunks_exact(self.width * 4).enumerate() {
            let mut pixels = row.chunks_exact(4);
            if let Some(x) = pixels.position(|p| p[3] != 0) {
                left = left.min(x);
                top = top.min(y);
                right = right.max(pixels.rposition(|p| p[3] != 0).map_or(x + 1, |i| i + x + 2));
                bottom = y + 1;
            }
        }
        if right == 0 {
            return None;
        }
        let width = right - left;
        let height = bottom - top;
        for y in 0..height {
            let at = ((y + top) * self.width + left) * 4;
            self.rgba.copy_within(at..at + width * 4, y * width * 4);
        }
        self.rgba.truncate(width * height * 4);
        self.rgba.shrink_to_fit();
        self.x += left;
        self.y += top;
        self.width = width;
        self.height = height;
        Some(self)
    }
}

impl Title {
    /// Decode one assembled SPU. Coordinates refer to DVD pixels before
    /// anamorphic stretching. The presenter expects premultiplied sRGB.
    pub fn caption(&self, packet: &[u8], forced_only: bool) -> Option<Caption> {
        use oxideav_dvd::spu::{spdcsq_stm_to_ms, SpuCommand, SubPictureUnit};
        std::panic::catch_unwind(|| {
            let unit = SubPictureUnit::parse(packet).ok()?;
            let (w, h) = unit.display_dimensions()?;
            if w == 0 || h == 0 || w > self.canvas.0 || h > self.canvas.1 {
                return None;
            }
            let mut start = None;
            let mut stop = None;
            for seq in &unit.control_sequences {
                let ms = u64::from(spdcsq_stm_to_ms(seq.start_time));
                for command in &seq.commands {
                    match command {
                        SpuCommand::ForcedStartDisplay => start = Some(ms),
                        SpuCommand::StartDisplay if !forced_only => start = Some(ms),
                        SpuCommand::StopDisplay => stop = Some(ms),
                        _ => (),
                    }
                }
            }
            let start_ms = start?;
            let stop_ms = stop.unwrap_or(start_ms + 10_000);
            if stop_ms <= start_ms {
                return None;
            }
            let mut b = unit.composite(packet, &self.palette).ok()??;
            if b.x.checked_add(b.width)? > self.canvas.0
                || b.y.checked_add(b.height)? > self.canvas.1
            {
                return None;
            }
            for pixel in b.rgba.chunks_exact_mut(4) {
                let alpha = u16::from(pixel[3]);
                for c in &mut pixel[..3] {
                    *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
                }
            }
            Caption {
                x: b.x.into(),
                y: b.y.into(),
                width: w.into(),
                height: h.into(),
                rgba: b.rgba,
                start_ms,
                stop_ms,
            }
            .trim()
        })
        .ok()?
    }
}
