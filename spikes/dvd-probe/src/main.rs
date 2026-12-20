//! Read-only experiment for ordinary, unencrypted DVD-Video folders.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use oxideav_dvd::engine::{PlannedCell, plan_title_cells};
use oxideav_dvd::ifo::{
    DVD_SECTOR, DvdTitleEntry, TtSrpt, VideoAspectRatio, VideoStandard, VmgIfo, VtsIfo,
};

#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Title {
    set: u8,
    angles: u8,
    video: Option<(VideoStandard, VideoAspectRatio)>,
    cells: Vec<PlannedCell>,
    chapters_ms: Vec<u64>,
    duration_ms: u64,
    audio: Vec<[u8; 2]>,
    subtitles: Vec<[u8; 2]>,
    #[cfg(test)]
    palette: [oxideav_dvd::ifo::PaletteEntry; 16],
}

fn read_ifo(path: &Path) -> Result<Vec<u8>> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err("expected a regular IFO file up to 8 MiB".into());
    }
    Ok(fs::read(path)?)
}

fn describe(entry: &DvdTitleEntry, vts: &VtsIfo) -> Result<Title> {
    let number = entry.vts_title_number;
    let title = vts
        .titles
        .iter()
        .find(|t| t.number == number)
        .ok_or("missing title")?;
    let attrs = &vts.mat.title_attributes;
    let cells =
        plan_title_cells(&vts.pgci_srp, &vts.pgcs, number, 1).ok_or("no static title plan")?;
    let first = vts
        .pgc(cells.first().ok_or("empty plan")?.pgcn)
        .ok_or("missing PGC")?;
    let audio = attrs
        .audio_streams
        .iter()
        .zip(first.audio_stream_control)
        .filter(|(_, control)| control.available)
        .map(|(a, _)| a.language_code)
        .collect();
    let subtitles = attrs
        .subpicture_streams
        .iter()
        .zip(first.subpicture_stream_control)
        .filter(|(_, control)| control.available)
        .map(|(s, _)| s.language_code)
        .collect();

    // The crate's chapter playback_time is the entire PGC's duration.
    // Match chapter boundaries against the selected angle's cell walk instead.
    let mut chapters = title.chapters.iter().peekable();
    let mut chapters_ms = Vec::new();
    let mut ns = 0u64;
    for cell in &cells {
        if chapters
            .next_if(|ch| ch.pgcn == cell.pgcn && ch.pgn == u16::from(cell.program))
            .is_some()
        {
            chapters_ms.push(ns / 1_000_000);
        }
        let info = vts
            .pgc(cell.pgcn)
            .and_then(|p| p.cells.get(usize::from(cell.cell).checked_sub(1)?))
            .ok_or("missing cell")?;
        ns = ns
            .checked_add(info.playback_time.to_nanoseconds())
            .ok_or("time overflow")?;
    }
    if chapters_ms.len() != usize::from(entry.chapter_count) || chapters.next().is_some() {
        return Err("static plan did not cover all chapters".into());
    }
    Ok(Title {
        set: entry.vts_number,
        angles: entry.angle_count,
        video: attrs.video.as_ref().map(|v| (v.standard, v.aspect_ratio)),
        cells,
        chapters_ms,
        duration_ms: ns / 1_000_000,
        audio,
        subtitles,
        #[cfg(test)]
        palette: first.palette,
    })
}

fn scan(root: &Path) -> Result<Vec<Title>> {
    let dir = if root.join("VIDEO_TS.IFO").is_file() {
        root.to_owned()
    } else {
        root.join("VIDEO_TS")
    };
    let bytes = read_ifo(&dir.join("VIDEO_TS.IFO"))?;
    let vmg = VmgIfo::parse(&bytes)?;
    let offset = usize::try_from(vmg.tt_srpt_sector)?
        .checked_mul(DVD_SECTOR)
        .ok_or("sector overflow")?;
    let table = TtSrpt::parse(bytes.get(offset..).ok_or("missing title table")?)?;
    let mut sets = BTreeMap::new();
    let mut titles = Vec::new();
    for entry in &table.entries {
        let set = entry.vts_number;
        if let std::collections::btree_map::Entry::Vacant(slot) = sets.entry(set) {
            let data = read_ifo(&dir.join(format!("VTS_{set:02}_0.IFO")))?;
            slot.insert(VtsIfo::parse(&data, set)?);
        }
        titles.push(describe(entry, &sets[&set])?);
    }
    Ok(titles)
}

fn languages(codes: &[[u8; 2]]) -> Vec<&str> {
    codes
        .iter()
        .map(|c| std::str::from_utf8(c).unwrap_or("??"))
        .collect()
}

fn main() -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: dvd-probe DISC_OR_VIDEO_TS_DIRECTORY")?;
    for (i, t) in scan(Path::new(&path))?.iter().enumerate() {
        println!(
            "Title {} · set {} · {:?} · {} ms · {} cells · {} angle(s) · chapter starts (ms) {:?} · audio {:?} · subtitles {:?}",
            i + 1,
            t.set,
            t.video,
            t.duration_ms,
            t.cells.len(),
            t.angles,
            t.chapters_ms,
            languages(&t.audio),
            languages(&t.subtitles)
        );
    }
    Ok(())
}
