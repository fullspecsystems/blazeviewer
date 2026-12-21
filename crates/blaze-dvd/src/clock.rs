//! Present a continuous MPEG program stream to FFmpeg across a DVD layer
//! clock reset. Translate only PES timestamps in the reader's output buffer.
//! Navigation, pack SCR, payload, file offsets and the VOBs stay untouched.
use super::{Duration, DVD_SECTOR, SECTOR};
use std::io::{self, Read, Seek, SeekFrom};

pub(super) fn reset_offset(
    first: Option<(u32, u32)>,
    before: Option<(u32, u32)>,
    after: Option<(u32, u32)>,
    at: Duration,
) -> Option<u32> {
    // Require plausible VOBU durations and agreement between the previous
    // clock and the title's IFO elapsed time, allowing two PAL frames.
    let valid = |&(s, e): &(u32, u32)| (1..=135_000).contains(&e.saturating_sub(s));
    let (origin, _) = first.filter(valid)?;
    let (_, end) = before.filter(valid)?;
    let (start, _) = after.filter(valid)?;
    let elapsed = u64::from(end.checked_sub(origin)?);
    if elapsed.abs_diff((at.as_secs_f64() * 90_000.).round() as u64) > 7200 {
        return None;
    }
    end.checked_sub(start)
}

// Each extent starts and ends on a full sector. An arbitrary byte seek
// might bisect even the five bytes of a timestamp. Only the two partial
// edges require scratch space. Bulk reads still go straight into the ring.
pub(super) fn read(
    file: &mut std::fs::File,
    offset: u64,
    mut dst: &mut [u8],
    ticks: u32,
) -> io::Result<()> {
    let skip = (offset % SECTOR) as usize;
    file.seek(SeekFrom::Start(offset - skip as u64))?;
    let mut edge = [0; DVD_SECTOR];
    if skip != 0 {
        file.read_exact(&mut edge)?;
        shift_pack(&mut edge, ticks);
        let n = dst.len().min(DVD_SECTOR - skip);
        dst[..n].copy_from_slice(&edge[skip..skip + n]);
        dst = &mut dst[n..];
    }
    let (whole, tail) = dst.split_at_mut(dst.len() / DVD_SECTOR * DVD_SECTOR);
    file.read_exact(whole)?;
    for sector in whole.chunks_exact_mut(DVD_SECTOR) {
        shift_pack(sector, ticks);
    }
    if !tail.is_empty() {
        file.read_exact(&mut edge)?;
        shift_pack(&mut edge, ticks);
        tail.copy_from_slice(&edge[..tail.len()]);
    }
    Ok(())
}

fn shift_pack(sector: &mut [u8], ticks: u32) {
    // DVD packs carry one media PES, possibly followed by padding. Never
    // search compressed payload for apparent headers or edit NAV packs.
    if !sector.starts_with(&[0, 0, 1, 0xba]) || sector[4] & 0xc0 != 0x40 {
        return;
    }
    let offset = 14 + usize::from(sector[13] & 7);
    let packet = &mut sector[offset..];
    if !packet.starts_with(&[0, 0, 1])
        || !matches!(packet[3], 0xbd | 0xc0..=0xef)
        || packet[6] & 0xf0 != 0x80
    {
        return;
    }
    let len = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    let header = usize::from(packet[8]);
    if len + 6 > packet.len() || header + 3 > len {
        return;
    }
    let prefix = packet[7] >> 6;
    let valid = |b: &[u8], tag: u8| b[0] & 0xf1 == (tag << 4) | 1 && b[2] & b[4] & 1 == 1;
    // Validate the entire pair before touching either timestamp.
    if prefix < 2 || header < 5 || !valid(&packet[9..14], prefix) {
        return;
    }
    if prefix == 3 {
        if header < 10 || !valid(&packet[14..19], 1) {
            return;
        }
        shift_stamp(&mut packet[14..19], ticks);
    }
    shift_stamp(&mut packet[9..14], ticks);
}

fn shift_stamp(bytes: &mut [u8], ticks: u32) {
    // 33 bits in three groups (3, 15, 15), each followed by a marker bit.
    let stamp = (u64::from(bytes[0] & 14) << 29)
        | (u64::from(u16::from_be_bytes([bytes[1], bytes[2]]) >> 1) << 15)
        | u64::from(u16::from_be_bytes([bytes[3], bytes[4]]) >> 1);
    let pts = stamp + u64::from(ticks);
    bytes[0] = (bytes[0] & 0xf1) | ((pts >> 29) as u8 & 14);
    bytes[1..3].copy_from_slice(&(((pts >> 14) as u16 & !1) | 1).to_be_bytes());
    bytes[3..5].copy_from_slice(&(((pts << 1) as u16) | 1).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_a_valid_reset_and_agreement_with_the_title() {
        let first = Some((5400, 65460));
        let end = Some((356506545, 356578617));
        let next = Some((7748, 85826));
        let elapsed = Duration::from_millis(3_961_925);
        assert_eq!(reset_offset(first, end, next, elapsed), Some(356570869));
        for bad in [None, Some((0, 0)), Some((1, 0)), Some((0, u32::MAX))] {
            assert_eq!(reset_offset(first, end, bad, elapsed), None);
            assert_eq!(reset_offset(first, bad, next, elapsed), None);
            assert_eq!(reset_offset(bad, end, next, elapsed), None);
        }
        assert_eq!(
            reset_offset(first, end, next, elapsed + Duration::from_secs(1)),
            None
        );
        assert_eq!(
            reset_offset(first, end, Some((356600000, 356660060)), elapsed),
            None
        );
    }

    #[test]
    fn never_partially_retime_a_damaged_packet_or_scan_the_payload() {
        let mut pack = [0; DVD_SECTOR];
        pack[..5].copy_from_slice(&[0, 0, 1, 0xba, 0x44]);
        pack[14..33].copy_from_slice(&[
            0, 0, 1, 0xe0, 7, 236, 128, 192, 10, 49, 0, 1, 60, 137, 17, 0, 1, 37, 19,
        ]);
        pack.copy_within(14..33, 64);
        for (index, value) in [
            (17, 0xbf),
            (18, 255),
            (20, 0),
            (22, 9),
            (23, 0),
            (30, 0),
            (32, 0),
        ] {
            let mut changed = pack;
            changed[index] = value;
            let original = changed;
            shift_pack(&mut changed, 1000);
            assert!(original == changed, "bad byte at {index}");
        }
        let mut changed = pack;
        shift_pack(&mut changed, 1000);
        assert_ne!(changed[23..33], pack[23..33]);
        assert_eq!(changed[33..], pack[33..]);
    }
}
