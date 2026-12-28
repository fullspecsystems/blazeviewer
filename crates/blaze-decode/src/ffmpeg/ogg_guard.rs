//! Metadata inside an Ogg stream (task #179, audio plan §5.4, "metadata in the stream").
//!
//! Nothing in an Ogg file can be hidden beforehand: comments and pictures are packets like the
//! audio. FFmpeg's Ogg buffer doubles as pages arrive and keeps completed packets in it until it
//! has been consumed entirely, which only happens after a page that ends exactly on a packet
//! boundary (`oggdec.c:304–315, 632–638`), and never after header packets (`oggdec.c:604`). So
//! this reader follows the pages as they pass and counts the chosen stream's payload since the
//! last page that let FFmpeg drain:
//! - from a stream's first page until its first audio packet, everything is one run;
//! - after that, a page that ends on a packet boundary starts a new run;
//! - a run may reach [`LIMIT`]. Over it before any audio, the file is refused; after audio,
//!   playback ends at that page ("the rest of this file can't be shown").
//!
//! **One logical stream per demuxer**: only the first stream's pages are delivered. Another
//! stream's pages read as zeros, which FFmpeg skips while it looks for the next page. A new
//! stream after the chosen one ended (a chained link) becomes the chosen one, with a fresh
//! count. (Phase 4 opens a fresh demuxer for every link, which frees what the last one kept.)
//!
//! Reads can come in any order (FFmpeg seeks to find the duration, then comes back). Pages are
//! parsed in file order in contiguous *regions*, each with its own count; a jump starts a new
//! region at the next page sync, and a region that runs into another takes over its frontier
//! rather than counting those pages twice.

use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use super::readahead::ByteSource;

/// The most payload a run may hold (plan §5.4: ordinary files stay under 125 KB).
pub const LIMIT: u64 = 8 << 20;
/// Longest possible page: 27-byte header, 255 lacing values, 255 × 255 payload.
const MAX_PAGE: u64 = 27 + 255 + 255 * 255;

/// What the guard decided, shared with whoever reports the outcome.
#[derive(Debug, Default)]
pub struct OggStatus(AtomicU8);

impl OggStatus {
    // 0 is fine.
    const REFUSED: u8 = 1;
    const ENDED: u8 = 2;

    /// Refused before any audio: its headers would need more than [`LIMIT`] held at once.
    pub fn refused(&self) -> bool {
        self.0.load(Ordering::Relaxed) == Self::REFUSED
    }

    /// Ended early after audio: the rest can't be shown.
    pub fn ended(&self) -> bool {
        self.0.load(Ordering::Relaxed) == Self::ENDED
    }
}

#[derive(Debug, Clone)]
struct Region {
    start: u64,
    /// The first page sync at or after `start`: what lies between is the tail of a page this
    /// region never parsed, hidden until a region that does parse that page delivers it.
    synced: u64,
    frontier: u64,
    run: u64,
    /// The stream this region delivers, as FFmpeg would know it reading here: a region
    /// started by a jump begins with a copy of the state it jumped from.
    chosen: Option<Chosen>,
}

/// The chosen stream's state.
#[derive(Debug, Clone, Copy)]
struct Chosen {
    serial: u32,
    headers_left: u32,
    audio: bool,
    ended: bool,
}

pub struct OggGuard<S: ByteSource> {
    src: S,
    regions: Vec<Region>,
    /// Bytes delivered as zeros: other streams' pages and resync gaps. Sorted, disjoint.
    hidden: Vec<Range<u64>>,
    /// Nothing at or past this is delivered.
    stop: Option<u64>,
    /// The region read last, whose state a jump starts from.
    last: usize,
    status: Arc<OggStatus>,
}

impl<S: ByteSource> OggGuard<S> {
    pub fn new(src: S) -> (OggGuard<S>, Arc<OggStatus>) {
        let status = Arc::new(OggStatus::default());
        let guard = OggGuard {
            src,
            regions: Vec::new(),
            hidden: Vec::new(),
            stop: None,
            last: 0,
            status: status.clone(),
        };
        (guard, status)
    }

    fn hide(&mut self, r: Range<u64>) {
        if r.is_empty() {
            return;
        }
        let i = self.hidden.partition_point(|h| h.end < r.start);
        // Merge with neighbours that touch or overlap.
        let mut merged = r;
        let mut j = i;
        while j < self.hidden.len() && self.hidden[j].start <= merged.end {
            merged.start = merged.start.min(self.hidden[j].start);
            merged.end = merged.end.max(self.hidden[j].end);
            j += 1;
        }
        self.hidden.splice(i..j, [merged]);
    }

    fn unhide(&mut self, r: Range<u64>) {
        // There can be one for every other page, so only those that `r` meets are looked at.
        let from = self.hidden.partition_point(|h| h.end <= r.start);
        let meets = self.hidden[from..].iter().take_while(|h| h.start < r.end);
        let to = from + meets.count();
        let left = self.hidden[from..to].iter().flat_map(|h| {
            [
                h.start..r.start.min(h.end),
                r.end.max(h.start)..h.end, // what's before `r`, and what's after it
            ]
        });
        let left: Vec<_> = left.filter(|h| h.start < h.end).collect();
        self.hidden.splice(from..to, left);
    }

    fn read_exact_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        let mut got = 0;
        while got < buf.len() {
            let n = self.src.read_at(at + got as u64, &mut buf[got..])?;
            if n == 0 {
                break;
            }
            got += n;
        }
        Ok(got)
    }

    /// The next page sync at or after `from`, looking at most one page ahead. `None`: none
    /// there (the rest is hidden up to where it looked). With the version after it, or a file full of
    /// others would be read once more for each of them.
    fn resync(&mut self, from: u64) -> io::Result<Option<u64>> {
        let len = self.src.len();
        let span = MAX_PAGE.min(len.saturating_sub(from)) as usize;
        let mut buf = vec![0u8; span];
        let got = self.read_exact_at(from, &mut buf)?;
        Ok(buf[..got]
            .windows(5)
            .position(|w| w == b"OggS\0")
            .map(|i| from + i as u64))
    }

    /// Parse and judge the page at `region`'s frontier, moving the frontier past it.
    fn step(&mut self, ri: usize) -> io::Result<()> {
        let at = self.regions[ri].frontier;
        let len = self.src.len();
        let mut head = [0u8; 27];
        let got = self.read_exact_at(at, &mut head)?;
        if got < 27 || &head[..4] != b"OggS" || head[4] != 0 {
            if got < 27 {
                // A cut-off page at the end: FFmpeg sees it as it is.
                self.regions[ri].frontier = len;
                return Ok(());
            }
            let next = self.resync(at + 1)?;
            let to = next.unwrap_or_else(|| (at + MAX_PAGE).min(len));
            self.hide(at..to);
            self.regions[ri].frontier = to;
            return Ok(());
        }
        let flags = head[5];
        let serial = u32::from_le_bytes([head[14], head[15], head[16], head[17]]);
        let nseg = head[26] as usize;
        let mut lacing = [0u8; 255];
        let got = self.read_exact_at(at + 27, &mut lacing[..nseg])?;
        if got < nseg {
            self.regions[ri].frontier = len;
            return Ok(());
        }
        let lacing = &lacing[..nseg];
        let payload: u64 = lacing.iter().map(|&l| u64::from(l)).sum();
        let body = at + 27 + nseg as u64;
        let end = body + payload;
        let completed = lacing.iter().filter(|&&l| l < 255).count() as u32;
        let drains = lacing.last().is_some_and(|&l| l < 255);

        let bos = flags & 0x02 != 0;
        let eos = flags & 0x04 != 0;
        let mine = match self.regions[ri].chosen {
            None if bos => true,
            Some(c) if c.serial == serial => true,
            Some(c) if c.ended && bos => true,
            _ => false,
        };
        if !mine {
            self.hide(at..end.min(len));
            self.regions[ri].frontier = end;
            return Ok(());
        }
        // A region that started inside this page may have hidden its tail.
        self.unhide(at..end.min(len));
        if bos && self.regions[ri].chosen.is_none_or(|c| c.serial != serial) {
            let mut first = [0u8; 80];
            let n = self.read_exact_at(body, &mut first)?;
            self.regions[ri].chosen = Some(Chosen {
                serial,
                headers_left: header_packets(&first[..n]),
                audio: false,
                ended: false,
            });
            self.regions[ri].run = 0;
        }
        let mut c = self.regions[ri].chosen.expect("set above");
        // Check before releasing the page.
        let run = self.regions[ri].run + payload;
        if run > LIMIT {
            self.stop = Some(self.stop.map_or(at, |s| s.min(at)));
            let st = if c.audio {
                OggStatus::ENDED
            } else {
                OggStatus::REFUSED
            };
            self.status.0.store(st, Ordering::Relaxed);
            self.regions[ri].frontier = len;
            return Ok(());
        }
        self.regions[ri].run = run;
        let headers = completed.min(c.headers_left);
        c.headers_left -= headers;
        if completed > headers {
            c.audio = true;
        }
        if c.audio && drains {
            self.regions[ri].run = 0;
        }
        c.ended = eos;
        self.regions[ri].chosen = Some(c);
        self.regions[ri].frontier = end;
        Ok(())
    }

    /// The region `at` falls in, made if there is none: a new one starts at the next sync, with
    /// what lies before it hidden.
    fn region_for(&mut self, at: u64) -> io::Result<usize> {
        if let Some(i) = self
            .regions
            .iter()
            .position(|r| r.start <= at && at <= r.frontier)
        {
            return Ok(i);
        }
        let start = match self.resync(at)? {
            Some(s) => s,
            None => (at + MAX_PAGE).min(self.src.len()),
        };
        self.hide(at..start);
        let chosen = self.regions.get(self.last).and_then(|r| r.chosen);
        self.regions.push(Region {
            start: at,
            synced: start,
            frontier: start,
            run: 0,
            chosen,
        });
        Ok(self.regions.len() - 1)
    }

    /// Parse until `ri`'s frontier passes `end`. A region it runs into was parsed with a state
    /// that may not be the one reading on from here has (a chained link's pages, seen from the
    /// tail before its start was), so that region is dropped, what it hid is shown again and
    /// its pages are judged afresh.
    fn cover(&mut self, mut ri: usize, end: u64) -> io::Result<()> {
        let len = self.src.len();
        while self.regions[ri].frontier < end.min(len)
            && self.stop.is_none_or(|s| self.regions[ri].frontier < s)
        {
            let f = self.regions[ri].frontier;
            if let Some(j) = self
                .regions
                .iter()
                .enumerate()
                .position(|(k, r)| k != ri && r.synced <= f && f < r.frontier)
            {
                let other = self.regions.remove(j);
                if j < ri {
                    ri -= 1;
                }
                self.unhide(f..other.frontier);
                continue;
            }
            self.step(ri)?;
        }
        Ok(())
    }
}

/// How many header packets a stream starts with, from its first packet.
fn header_packets(first: &[u8]) -> u32 {
    if first.starts_with(b"\x01vorbis") || first.starts_with(b"\x80theora") {
        3
    } else if first.starts_with(b"OpusHead") {
        2
    } else if first.starts_with(b"\x7fFLAC") && first.len() >= 9 {
        // The mapping's own count of the header packets that follow; 0 means unknown.
        match u16::from_be_bytes([first[7], first[8]]) {
            0 => 3,
            n => 1 + u32::from(n),
        }
    } else if first.starts_with(b"Speex   ") && first.len() >= 72 {
        2 + u32::from_le_bytes([first[68], first[69], first[70], first[71]]).min(16)
    } else {
        1
    }
}

impl<S: ByteSource> ByteSource for OggGuard<S> {
    fn len(&self) -> u64 {
        self.src.len()
    }

    fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        let len = self.src.len();
        if buf.is_empty() || at >= len {
            return Ok(0);
        }
        if self.stop.is_some_and(|s| at >= s) {
            return self.stopped();
        }
        let want_end = (at + buf.len() as u64).min(len);
        let ri = self.region_for(at)?;
        self.cover(ri, want_end)?;
        // `cover` may have dropped a region before `ri`; find it again by position.
        self.last = self
            .regions
            .iter()
            .position(|r| r.start <= at && at <= r.frontier)
            .unwrap_or(0);
        let end = match self.stop {
            Some(s) if s <= at => return self.stopped(),
            Some(s) => want_end.min(s),
            None => want_end,
        };
        let n = self.read_exact_at(at, &mut buf[..(end - at) as usize])?;
        let got = at..at + n as u64;
        let first = self.hidden.partition_point(|h| h.end <= got.start);
        for h in self.hidden[first..]
            .iter()
            .take_while(|h| h.start < got.end)
        {
            let from = h.start.max(got.start) - at;
            let to = h.end.min(got.end) - at;
            buf[from as usize..to as usize].fill(0);
        }
        Ok(n)
    }
}

impl<S: ByteSource> OggGuard<S> {
    fn stopped(&self) -> io::Result<usize> {
        if self.status.refused() {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "its Ogg headers are too large to show",
            ))
        } else {
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>);
    impl ByteSource for Mem {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
            let from = self.0.get(at as usize..).unwrap_or_default();
            let n = from.len().min(buf.len());
            buf[..n].copy_from_slice(&from[..n]);
            Ok(n)
        }
    }

    /// One page: `segs` lacing values, payload filled with `fill` (or `first` at its start).
    fn page(serial: u32, flags: u8, segs: &[u8], first: &[u8]) -> Vec<u8> {
        let mut v = b"OggS\0".to_vec();
        v.push(flags);
        v.extend_from_slice(&[0; 8]);
        v.extend_from_slice(&serial.to_le_bytes());
        v.extend_from_slice(&[0; 8]);
        v.push(segs.len() as u8);
        v.extend_from_slice(segs);
        let payload: usize = segs.iter().map(|&s| s as usize).sum();
        let mut body = first.to_vec();
        body.resize(payload, 0x55);
        v.extend_from_slice(&body);
        v
    }

    fn read_all(g: &mut OggGuard<Mem>, chunk: usize) -> (Vec<u8>, Option<io::Error>) {
        let mut out = Vec::new();
        let mut at = 0u64;
        loop {
            let mut buf = vec![0u8; chunk];
            match g.read_at(at, &mut buf) {
                Ok(0) => return (out, None),
                Ok(n) => {
                    out.extend_from_slice(&buf[..n]);
                    at += n as u64;
                }
                Err(e) => return (out, Some(e)),
            }
        }
    }

    /// An Opus stream: head, tags, then `data` audio pages of `per` full packets each.
    fn opus(serial: u32, data: usize) -> Vec<u8> {
        let mut v = page(serial, 0x02, &[19], b"OpusHead");
        v.extend(page(serial, 0, &[30], b"OpusTags"));
        for _ in 0..data {
            v.extend(page(serial, 0, &[200, 200, 200], b""));
        }
        v
    }

    #[test]
    fn an_ordinary_stream_passes_untouched() {
        let file = opus(7, 50);
        let (mut g, status) = OggGuard::new(Mem(file.clone()));
        for chunk in [1, 100, 4096, 1 << 20] {
            let (out, err) = read_all(&mut g, chunk);
            assert!(err.is_none());
            assert_eq!(out, file, "chunk {chunk}");
        }
        assert!(!status.refused() && !status.ended());
    }

    #[test]
    fn headers_over_the_limit_are_refused() {
        // A comment packet of 9 MB before any audio: pages of 255 × 255, never ending a packet.
        let mut file = page(1, 0x02, &[19], b"OpusHead");
        let full = [255u8; 255];
        for _ in 0..(9 << 20) / (255 * 255) + 1 {
            file.extend(page(1, 0, &full, b""));
        }
        let (mut g, status) = OggGuard::new(Mem(file));
        let (out, err) = read_all(&mut g, 32 * 1024);
        assert!(err.is_some(), "an error, so FFmpeg's open fails");
        assert!(status.refused());
        assert!(
            (out.len() as u64) < LIMIT + MAX_PAGE,
            "stopped before the page that went over"
        );
    }

    #[test]
    fn audio_that_never_drains_ends_at_the_limit() {
        let mut file = opus(1, 2);
        // Audio pages that each end inside a packet.
        for _ in 0..(10 << 20) / (255 * 255) {
            file.extend(page(1, 0, &[100, 255, 255], b""));
            file.extend(page(1, 0, &[255; 255], b""));
        }
        let (mut g, status) = OggGuard::new(Mem(file.clone()));
        let (out, err) = read_all(&mut g, 64 * 1024);
        assert!(err.is_none(), "after audio, it just ends");
        assert!(status.ended() && !status.refused());
        assert!(out.len() < file.len());
        assert!(out.len() as u64 > LIMIT / 2, "what was heard stays heard");
    }

    #[test]
    fn a_second_stream_is_never_delivered() {
        let a = opus(1, 4);
        let b = opus(2, 4);
        // Both BOS pages first, then their pages interleaved.
        let pages = |f: &[u8]| {
            let mut out = Vec::new();
            let mut i = 0;
            while i < f.len() {
                let n = f[i + 26] as usize;
                let payload: usize = f[i + 27..i + 27 + n].iter().map(|&s| s as usize).sum();
                out.push(f[i..i + 27 + n + payload].to_vec());
                i += 27 + n + payload;
            }
            out
        };
        let (pa, pb) = (pages(&a), pages(&b));
        let mut file = Vec::new();
        let mut b_ranges = Vec::new();
        for (x, y) in pa.iter().zip(&pb) {
            file.extend_from_slice(x);
            let s = file.len();
            file.extend_from_slice(y);
            b_ranges.push(s..file.len());
        }
        let (mut g, _) = OggGuard::new(Mem(file.clone()));
        let (out, err) = read_all(&mut g, 4096);
        assert!(err.is_none());
        for r in b_ranges {
            assert!(out[r.clone()].iter().all(|&b| b == 0), "stream 2 at {r:?}");
        }
        assert_eq!(&out[..pa[0].len()], &pa[0][..], "stream 1 as it is");
    }

    /// A chained file: link 2's pages, first seen from the tail (FFmpeg's duration search)
    /// while link 1 was the stream, are delivered once reading reaches them in order.
    #[test]
    fn a_chained_link_seen_from_the_tail_first_still_plays() {
        let mut file = opus(1, 20);
        file.extend(page(1, 0x04, &[10], b""));
        let link2 = file.len();
        file.extend(opus(2, 20));
        let (mut g, _) = OggGuard::new(Mem(file.clone()));
        let mut buf = vec![0u8; 4096];
        g.read_at(0, &mut buf).unwrap();
        g.read_at(file.len() as u64 - 2000, &mut buf).unwrap();
        let (out, err) = read_all(&mut g, 4096);
        assert!(err.is_none());
        assert_eq!(&out[link2..], &file[link2..], "link 2 as it is");
    }

    #[test]
    fn a_jump_and_back_counts_nothing_twice() {
        let file = opus(3, 200);
        let (mut g, status) = OggGuard::new(Mem(file.clone()));
        let mut buf = vec![0u8; 4096];
        g.read_at(0, &mut buf).unwrap();
        // The duration search near the end, starting mid-page.
        let tail = file.len() as u64 - 3000;
        let n = g.read_at(tail, &mut buf).unwrap();
        assert!(n > 0);
        // Back where it was, and on to the end.
        let (out, err) = read_all(&mut g, 4096);
        assert!(err.is_none() && !status.refused());
        assert_eq!(out, file);
    }

    #[test]
    fn header_counts_by_codec() {
        assert_eq!(header_packets(b"\x01vorbis..."), 3);
        assert_eq!(header_packets(b"OpusHead..."), 2);
        assert_eq!(header_packets(b"\x7fFLAC\x01\x00\x01\x2c"), 301);
        assert_eq!(header_packets(b"something"), 1);
    }

    /// Small pages by the hundred thousand, and what only looks like pages. The time and the reading go by the size.
    #[test]
    fn many_tiny_pages_take_no_longer_than_large_ones() {
        struct Counted(Mem, u64);
        impl ByteSource for Counted {
            fn len(&self) -> u64 {
                self.0.len()
            }
            fn read_at(&mut self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read_at(at, buf)?;
                self.1 += n as u64;
                Ok(n)
            }
        }
        let start = page(1, 2, &[30], b"\x01vorbis");
        let turns: Vec<u8> = (0..150_000)
            .flat_map(|i| page(1 + i % 2, 0, &[], b""))
            .collect();
        let alike = b"OggSx".repeat(800_000);
        for rest in [turns, alike] {
            let file = [start.clone(), rest].concat();
            let len = file.len();
            let since = std::time::Instant::now();
            let (mut guard, _) = OggGuard::new(Counted(Mem(file), 0));
            let (mut at, mut buf) = (0, vec![0; 1 << 16]);
            loop {
                match guard.read_at(at, &mut buf).unwrap() {
                    0 => break,
                    n => at += n as u64,
                }
            }
            assert_eq!(at as usize, len);
            assert!(guard.src.1 < 20 * len as u64, "{} of {len}", guard.src.1);
            assert!(since.elapsed().as_secs() < 5, "{:?}", since.elapsed());
        }
    }

    #[test]
    fn whats_shown_again_is_cut_out() {
        let (mut guard, _) = OggGuard::new(Mem(vec![]));
        for r in [10..20, 30..40, 50..60, 70..80] {
            guard.hide(r);
        }
        guard.unhide(35..55);
        assert_eq!(guard.hidden, [10..20, 30..35, 55..60, 70..80]);
        guard.unhide(12..14);
        assert_eq!(guard.hidden, [10..12, 14..20, 30..35, 55..60, 70..80]);
        guard.unhide(20..30);
        guard.unhide(0..12);
        guard.unhide(56..100);
        assert_eq!(guard.hidden, [14..20, 30..35, 55..56]);
    }
}
