//! How an MP3 spends its bits (task #304). The encoder says so in the first frame, which holds no sound:
//! `Xing` and `Info` are LAME's and most others', `VBRI` is Fraunhofer's. Without either, the frames
//! themselves show it.

use crate::ReadAt;

/// What an encoder keeps steady.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateControl {
    /// CBR: every moment gets as many bits.
    Constant,
    /// ABR: they vary, but come to a rate that was chosen.
    Average,
    /// VBR: as many as the sound needs.
    Variable,
}

/// Frames that have to agree before they count as constant.
const ENOUGH: usize = 16;
/// Where the first frame may begin after the tags, and what's compared.
const LOOK: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq)]
struct Frame {
    /// 3 is MPEG 1, 2 is MPEG 2 and 0 is MPEG 2.5.
    version: u8,
    /// 1 to 3.
    layer: u8,
    /// Samples a second.
    rate: u32,
    mono: bool,
    /// In kilobits a second.
    bits: u32,
    /// In bytes.
    length: usize,
}

impl Frame {
    fn read(head: &[u8]) -> Option<Frame> {
        let &[a, b, c, d, ..] = head else {
            return None;
        };
        if a != 0xFF || b & 0xE0 != 0xE0 {
            return None;
        }
        let (version, layer) = (b >> 3 & 3, 4 - (b >> 1 & 3));
        if version == 1 || layer == 4 {
            return None;
        }
        #[rustfmt::skip]
        let table: [u32; 14] = match (version, layer) {
            (3, 1) => [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
            (3, 2) => [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
            (3, _) => [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
            (_, 1) => [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
            _ => [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
        };
        // The first is "free", which says nothing about the length, and the last isn't allowed.
        let bits = *table.get(usize::from(c >> 4).checked_sub(1)?)?;
        let rate = *[44_100, 48_000, 32_000].get(usize::from(c >> 2 & 3))?;
        let rate = match version {
            3 => rate,
            2 => rate / 2,
            _ => rate / 4,
        };
        let pad = u32::from(c >> 1 & 1);
        let length = match (layer, version) {
            (1, _) => (12_000 * bits / rate + pad) * 4,
            (3, 0 | 2) => 72_000 * bits / rate + pad,
            _ => 144_000 * bits / rate + pad,
        };
        Some(Frame {
            version,
            layer,
            rate,
            mono: d >> 6 == 3,
            bits,
            length: length as usize,
        })
    }

    /// Whether `next` can be from the same recording.
    fn goes_with(&self, next: &Frame) -> bool {
        (self.version, self.layer, self.rate) == (next.version, next.layer, next.rate)
    }
}

/// `None` for what isn't an MPEG audio file, and where it can't be told.
pub fn rate_control(file: &mut dyn ReadAt) -> Option<RateControl> {
    let mut from = 0;
    // One after another isn't allowed, but exists.
    for _ in 0..4 {
        let mut tag = [0; 10];
        if fill(file, from, &mut tag) < 10 || &tag[..3] != b"ID3" {
            break;
        }
        let size = tag[6..].iter().fold(0, |n, b| n << 7 | u64::from(b & 0x7F));
        from += 10 + size + if tag[5] & 0x10 != 0 { 10 } else { 0 };
    }
    let mut head = vec![0; LOOK];
    let got = fill(file, from, &mut head);
    head.truncate(got);
    // Two in a row, since a single one can be chance.
    let (at, first) = (0..head.len()).find_map(|at| {
        let frame = Frame::read(&head[at..])?;
        let next = Frame::read(head.get(at + frame.length..)?)?;
        frame.goes_with(&next).then_some((at, frame))
    })?;
    let sound = &head[at..];
    if let Some(told) = told(&sound[..first.length], &first) {
        return Some(told);
    }
    let (mut at, mut count) = (0, 0);
    while let Some(frame) = sound.get(at..).and_then(Frame::read) {
        if !first.goes_with(&frame) {
            break;
        }
        if frame.bits != first.bits {
            return Some(RateControl::Variable);
        }
        at += frame.length;
        count += 1;
    }
    (count >= ENOUGH).then_some(RateControl::Constant)
}

/// The encoder's own word, in the first frame.
fn told(frame: &[u8], head: &Frame) -> Option<RateControl> {
    if head.layer != 3 {
        return None;
    }
    if frame.get(36..40) == Some(b"VBRI") {
        return Some(RateControl::Variable);
    }
    // After what a frame with sound says about its two halves.
    let at = match (head.version, head.mono) {
        (3, false) => 36,
        (3, true) | (_, false) => 21,
        _ => 13,
    };
    let note = frame.get(at..)?;
    let by_name = match note.get(..4)? {
        b"Xing" => RateControl::Variable,
        b"Info" => RateControl::Constant,
        _ => return None,
    };
    // Four parts that may each be there, and then LAME's own: its name, and how it was set.
    let parts = [(1, 4), (2, 4), (4, 100), (8, 4)];
    let has = note.get(7).copied().unwrap_or_default();
    let used: usize = parts.iter().filter(|p| has & p.0 != 0).map(|p| p.1).sum();
    let lame = note.get(8 + used..).unwrap_or_default();
    let method = lame.get(9).filter(|_| lame.starts_with(b"LAME"));
    Some(match method.map(|m| m & 15) {
        Some(1 | 8) => RateControl::Constant,
        Some(2 | 9) => RateControl::Average,
        Some(3..=7) => RateControl::Variable,
        _ => by_name,
    })
}

/// How much could be read. What can't be read is as good as missing here.
fn fill(file: &mut dyn ReadAt, at: u64, buf: &mut [u8]) -> usize {
    let mut got = 0;
    while got < buf.len() {
        match file.read_at(at + got as u64, &mut buf[got..]) {
            Ok(n) if n > 0 => got += n,
            _ => break,
        }
    }
    got
}

#[cfg(test)]
mod tests {
    use super::*;
    use RateControl::*;

    /// An MPEG 1 layer 3 frame at 44.1 kHz in stereo, with `note` where an encoder writes.
    fn frame(index: u8, note: &[u8]) -> Vec<u8> {
        let head = [0xFF, 0xFB, index << 4, 0];
        let mut all = vec![0; Frame::read(&head).unwrap().length];
        all[..4].copy_from_slice(&head);
        all[36..36 + note.len()].copy_from_slice(note);
        all
    }

    fn lame(name: &[u8; 4], method: u8) -> Vec<u8> {
        let mut note = [name.as_slice(), &[0, 0, 0, 15], &[0; 112]].concat();
        note.extend(b"LAME3.100");
        note.push(method);
        note
    }

    fn told_by(frames: &[Vec<u8>]) -> Option<RateControl> {
        rate_control(&mut frames.concat().as_slice())
    }

    #[test]
    fn lengths_as_in_the_standard() {
        let length = |head: [u8; 4]| Frame::read(&head).map(|f| (f.bits, f.rate, f.length));
        assert_eq!(length([0xFF, 0xFB, 0x90, 0]), Some((128, 44_100, 417)));
        assert_eq!(length([0xFF, 0xFB, 0x92, 0]), Some((128, 44_100, 418)));
        assert_eq!(length([0xFF, 0xFB, 0xE4, 0]), Some((320, 48_000, 960)));
        assert_eq!(length([0xFF, 0xFD, 0xA0, 0]), Some((192, 44_100, 626))); // layer 2
        assert_eq!(length([0xFF, 0xF3, 0x80, 0]), Some((64, 22_050, 208))); // MPEG 2
        assert_eq!(length([0xFF, 0xE3, 0x40, 0]), Some((32, 11_025, 208))); // MPEG 2.5
        for bad in [
            [0xFF, 0xFB, 0x00, 0],
            [0xFF, 0xFB, 0xF0, 0],
            [0xFF, 0xFB, 0x9C, 0],
            [0xFF, 0xEB, 0x90, 0],
            [0xFF, 0xF9, 0x90, 0],
        ] {
            assert_eq!(length(bad), None, "{bad:x?}");
        }
    }

    #[test]
    fn what_the_encoder_says() {
        let all = |note: &[u8]| {
            let mut frames = vec![frame(9, note)];
            frames.extend((0..40).map(|_| frame(9, &[])));
            told_by(&frames)
        };
        assert_eq!(all(b"Xing"), Some(Variable));
        assert_eq!(all(b"Info"), Some(Constant));
        assert_eq!(all(b"VBRI"), Some(Variable));
        assert_eq!(all(&lame(b"Info", 0x01)), Some(Constant));
        assert_eq!(all(&lame(b"Xing", 0x02)), Some(Average));
        assert_eq!(all(&lame(b"Xing", 0x04)), Some(Variable));
        assert_eq!(all(&lame(b"Xing", 0x00)), Some(Variable), "not said");
    }

    #[test]
    fn frames_without_a_word_are_compared() {
        let same = |n: usize| (0..n).map(|_| frame(9, &[])).collect::<Vec<_>>();
        assert_eq!(told_by(&same(40)), Some(Constant));
        assert_eq!(told_by(&same(5)), None, "too few to say");
        let mut other = same(30);
        other.push(frame(11, &[]));
        assert_eq!(told_by(&other), Some(Variable));
    }

    #[test]
    fn past_tags_and_what_an_editor_left_there() {
        let mut file = b"ID3\x04\0\0\0\0\x02\x00".to_vec(); // 256 bytes
        file.extend([0xFF; 256]);
        file.extend(b"ID3\x03\0\0\0\0\0\x05hello");
        file.extend([0; 700]);
        file.extend(frame(9, b"Info"));
        (0..3).for_each(|_| file.extend(frame(9, &[])));
        assert_eq!(rate_control(&mut file.as_slice()), Some(Constant));
    }

    #[test]
    fn what_isnt_an_mp3() {
        for file in [&b""[..], b"ID3", b"RIFF", &[0xFF; 5000], &[0; 70_000]] {
            assert_eq!(rate_control(&mut &file[..]), None);
        }
        // Every cut of a real one ends somewhere, and never in a panic.
        let whole = [frame(9, &lame(b"Xing", 4)), frame(9, &[])].concat();
        for end in 0..whole.len() {
            rate_control(&mut &whole[..end]);
        }
    }
}
