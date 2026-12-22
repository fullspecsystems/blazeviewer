//! Pure ISOBMFF (HEIF/AVIF container) parsing shared by every HEVC/AV1 backend.
//!
//! These are plain byte-scanners — no platform, no decode — so the WIC backend
//! (Windows), the Image I/O backend (macOS), and the libheif backend all share one
//! tested implementation: brand sniffing (`isobmff_brand`), the source color
//! transform from the `colr` box (`color_from_colr_box`), and the HDR transfer
//! detection (`colr_transfer` + `is_hdr_transfer`).
//!
//! Rather than walk the full box tree we scan for the signature and validate the
//! candidate (an embedded ICC's own size header must match the box) — the same
//! pragmatic byte-scan style as the RAW JPEG-span finder.

// Only the `colr`-box color parser (Windows/libheif + tests) needs this; the brand
// and HDR-transfer sniffers are pure byte scans.
#[cfg(any(windows, heic_libheif, test))]
use crate::ColorTransform;

/// If `bytes` is an ISOBMFF (`ftyp`) image these backends handle — AVIF or
/// HEIC/HEIF — return its display codec label; else `None`. JXL's container opens
/// with a different box, so it never matches here.
pub(crate) fn isobmff_brand(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return None;
    }
    fn classify(b: &[u8]) -> Option<&'static str> {
        match b {
            b"avif" | b"avis" => Some("AVIF"),
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" => Some("HEIC"),
            _ => None,
        }
    }
    // Major brand first, then the compatible-brands list (offset 16, after the
    // 4-byte minor version), bounded by the ftyp box length.
    if let Some(c) = classify(&bytes[8..12]) {
        return Some(c);
    }
    let box_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = box_len.min(bytes.len());
    let mut heif = matches!(&bytes[8..12], b"mif1" | b"msf1");
    let mut i = 16;
    while i + 4 <= end {
        if let Some(c) = classify(&bytes[i..i + 4]) {
            return Some(c);
        }
        if matches!(&bytes[i..i + 4], b"mif1" | b"msf1" | b"miaf") {
            heif = true;
        }
        i += 4;
    }
    heif.then_some("HEIF")
}

/// Whether `bytes` is an ISOBMFF image **sequence** (animated): major or compatible
/// brand `avis` (AVIF image sequence) or `msf1` (HEVC/HEIC image sequence). A still
/// AVIF/HEIC (`avif`/`heic`/`mif1`) is *not* a sequence, so it stays on the still
/// path. Only the macOS Image I/O animation backend consumes this (the only decoder
/// that can play AV1/HEVC sequences), so it's gated to its real consumer (plus
/// `test`, so the brand test runs everywhere).
#[cfg(any(target_os = "macos", test))]
pub(crate) fn isobmff_is_sequence(bytes: &[u8]) -> bool {
    if bytes.len() < 16 || &bytes[4..8] != b"ftyp" {
        return false;
    }
    let is_seq = |b: &[u8]| matches!(b, b"avis" | b"msf1");
    if is_seq(&bytes[8..12]) {
        return true;
    }
    // Compatible-brands list (offset 16, after the 4-byte minor version), bounded by
    // the ftyp box length.
    let box_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let end = box_len.min(bytes.len());
    let mut i = 16;
    while i + 4 <= end {
        if is_seq(&bytes[i..i + 4]) {
            return true;
        }
        i += 4;
    }
    false
}

/// Best-effort per-frame duration (seconds) of an ISOBMFF image **sequence**, from
/// its movie-track timing: the `mdhd` media timescale and the first `stts`
/// sample-delta. AVIF/HEIC sequences carry frame timing in the track (not the
/// still-image property dictionaries Image I/O surfaces), so this recovers the real
/// frame rate. Assumes constant frame rate (one `stts` entry — the overwhelmingly
/// common case); `None` if the boxes aren't found, and the caller falls back to a
/// default. Pragmatic byte-scan, the same style as the other parsers here.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn isobmff_sequence_frame_delay(bytes: &[u8]) -> Option<f64> {
    let timescale = find_box_u32(bytes, b"mdhd", |b, p| {
        // payload: version(1) flags(3), then v0: creation(4) modification(4)
        // timescale(4); v1: creation(8) modification(8) timescale(4).
        let ts_off = if *b.get(p)? == 1 { p + 20 } else { p + 12 };
        read_u32(b, ts_off)
    })?;
    let delta = find_box_u32(bytes, b"stts", |b, p| {
        // payload: version(1) flags(3) entry_count(4), then [sample_count(4)
        // sample_delta(4)]…; require ≥1 entry, take the first delta.
        if read_u32(b, p + 4)? == 0 {
            return None;
        }
        read_u32(b, p + 12)
    })?;
    (timescale != 0 && delta != 0).then(|| delta as f64 / timescale as f64)
}

/// Scan for the first `box_type` and apply `read` to it (`p` = the offset just past
/// the 4-byte type, i.e. the box payload start). `None` if the box isn't found or
/// `read` declines.
#[cfg(any(target_os = "macos", test))]
fn find_box_u32(
    b: &[u8],
    box_type: &[u8; 4],
    read: impl Fn(&[u8], usize) -> Option<u32>,
) -> Option<u32> {
    let mut i = 4usize;
    while i + 4 <= b.len() {
        if &b[i..i + 4] == box_type {
            if let Some(v) = read(b, i + 4) {
                return Some(v);
            }
        }
        i += 1;
    }
    None
}

/// Read a big-endian `u32` at `off`, or `None` if out of bounds.
#[cfg(any(target_os = "macos", test))]
fn read_u32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

/// Whether a CICP transfer characteristic is HDR (needs the float decode path):
/// 16 = SMPTE-2084 (PQ), 18 = ARIB STD-B67 (HLG).
pub(crate) fn is_hdr_transfer(transfer: u8) -> bool {
    matches!(transfer, 16 | 18)
}

/// The transfer characteristic from an `nclx` `colr` box, if present. (Embedded-ICC
/// `prof` HDR is rare and not detected here.) Same byte-scan as the color parse.
pub(crate) fn colr_transfer(bytes: &[u8]) -> Option<u8> {
    colr_primaries_transfer(bytes).map(|(_, transfer)| transfer)
}

/// The colour primaries and transfer from the same `nclx` box as [`colr_transfer`].
pub(crate) fn colr_primaries_transfer(bytes: &[u8]) -> Option<(u8, u8)> {
    let mut i = 4usize;
    while i + 12 <= bytes.len() {
        if &bytes[i..i + 4] == b"colr" && &bytes[i + 4..i + 8] == b"nclx" {
            // Two big-endian u16s, primaries then transfer: the low byte of each.
            return Some((bytes[i + 9], bytes[i + 11]));
        }
        i += 1;
    }
    None
}

/// Parse the source color transform from the ISOBMFF `colr` box (HEIF/AVIF). The
/// container decoders (WIC, Image I/O drawn into a matching space, libheif) hand
/// back source-native pixels, so this transform tells the shader how to convert
/// them to BT.709. Handles `prof`/`rICC` (embedded ICC — the common iPhone
/// Display-P3 case) and `nclx` (CICP code points).
///
/// **The primary image's own** `colr` (`pitm` → `ipma` → `ipco`), never a thumbnail's or the
/// alpha plane's. With both kinds on it, the profile is the colour and the nclx only adds the
/// YUV matrix (HEIF allows one of each; libavif's reading) — and a profile that says sRGB is an
/// answer (`Some`, disabled), not a reason to fall through to the nclx. A file whose `meta`
/// can't be walked falls back to the first usable `colr` anywhere, enabled ones only.
///
/// Only the WIC/libheif backends (Windows) consult this — the macOS Image I/O backend
/// lets CoreGraphics color-manage into a fixed Display-P3 space instead — so it's
/// gated to its real consumers (plus `test`, so the parser tests run everywhere).
#[cfg(any(windows, heic_libheif, test))]
pub(crate) fn color_from_colr_box(bytes: &[u8]) -> Option<ColorTransform> {
    if let Some(primary) = primary_colr_positions(bytes) {
        let pick = |want_icc: bool| {
            primary
                .iter()
                .filter(|&&p| is_icc_colr(bytes, p) == want_icc)
                .find_map(|&p| colr_transform_at(bytes, p))
        };
        return pick(true).or_else(|| pick(false));
    }
    colr_positions(bytes).find_map(|i| parse_colr_at(bytes, i))
}

/// The container's real colour description for **export** (rung 0b): the primary image's
/// `colr` ICC bytes verbatim, or its nclx code points — not the display reduction
/// [`color_from_colr_box`] returns, and chosen the same way. `None` when there is no usable
/// `colr` box.
#[cfg(any(windows, heic_libheif, test))]
pub(crate) fn colr_desc(bytes: &[u8]) -> Option<blaze_encode::ColorDesc> {
    if let Some(primary) = primary_colr_positions(bytes) {
        let pick = |want_icc: bool| {
            primary
                .iter()
                .filter(|&&p| is_icc_colr(bytes, p) == want_icc)
                .find_map(|&p| colr_desc_at(bytes, p))
        };
        return pick(true).or_else(|| pick(false));
    }
    colr_positions(bytes).find_map(|i| colr_desc_at(bytes, i))
}

/// Where each `colr` type field sits (the box's 4-byte size precedes it) — the fallback
/// scan for a file whose `meta` can't be walked.
#[cfg(any(windows, heic_libheif, test))]
fn colr_positions(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    (4..bytes.len().saturating_sub(7)).filter(|&i| &bytes[i..i + 4] == b"colr")
}

#[cfg(any(windows, heic_libheif, test))]
fn is_icc_colr(bytes: &[u8], pos: usize) -> bool {
    matches!(bytes.get(pos + 4..pos + 8), Some(b"prof") | Some(b"rICC"))
}

/// A box: (start, end, type, header length).
#[cfg(any(windows, heic_libheif, test))]
type BoxSpan = (usize, usize, [u8; 4], usize);

/// The boxes laid end to end in `b[start..end]`.
#[cfg(any(windows, heic_libheif, test))]
fn child_boxes(b: &[u8], start: usize, end: usize) -> Option<Vec<BoxSpan>> {
    let mut out = Vec::new();
    let mut pos = start;
    while pos + 8 <= end {
        let size = u32::from_be_bytes(b.get(pos..pos + 4)?.try_into().ok()?) as usize;
        let typ: [u8; 4] = b.get(pos + 4..pos + 8)?.try_into().ok()?;
        let (size, hdr) = match size {
            0 => (end - pos, 8),
            1 => (
                usize::try_from(u64::from_be_bytes(
                    b.get(pos + 8..pos + 16)?.try_into().ok()?,
                ))
                .ok()?,
                16,
            ),
            n => (n, 8),
        };
        if size < hdr || pos.checked_add(size)? > end {
            return None;
        }
        out.push((pos, pos + size, typ, hdr));
        pos += size;
    }
    Some(out)
}

/// The primary item's `colr` properties, in its association order, as the offsets of their
/// type fields (what [`colr_transform_at`] / [`colr_desc_at`] take). `None` when the `meta` →
/// `pitm` / `iprp` → `ipco` / `ipma` chain can't be walked.
#[cfg(any(windows, heic_libheif, test))]
fn primary_colr_positions(b: &[u8]) -> Option<Vec<usize>> {
    let find = |boxes: &[BoxSpan], t: &[u8; 4]| boxes.iter().copied().find(|bx| &bx.2 == t);
    let be = |at: usize, n: usize| -> Option<u32> {
        Some(
            b.get(at..at + n)?
                .iter()
                .fold(0u32, |a, &x| a << 8 | x as u32),
        )
    };
    let top = child_boxes(b, 0, b.len())?;
    let meta = find(&top, b"meta")?;
    let kids = child_boxes(b, meta.0 + meta.3 + 4, meta.1)?; // meta is a FullBox
    let pitm = find(&kids, b"pitm")?;
    let pitm_body = pitm.0 + pitm.3;
    let primary = if *b.get(pitm_body)? == 0 {
        be(pitm_body + 4, 2)?
    } else {
        be(pitm_body + 4, 4)?
    };
    let iprp = find(&kids, b"iprp")?;
    let iprp_kids = child_boxes(b, iprp.0 + iprp.3, iprp.1)?;
    let ipco = find(&iprp_kids, b"ipco")?;
    let props = child_boxes(b, ipco.0 + ipco.3, ipco.1)?;
    let mut out = Vec::new();
    // Several ipma boxes are allowed; an item's entry is in one of them.
    for ipma in iprp_kids.iter().filter(|bx| &bx.2 == b"ipma") {
        let body = ipma.0 + ipma.3;
        let (version, flags) = (*b.get(body)?, be(body + 1, 3)?);
        let mut at = body + 4;
        let count = be(at, 4)?;
        at += 4;
        for _ in 0..count {
            let id_len = if version < 1 { 2 } else { 4 };
            let id = be(at, id_len)?;
            at += id_len;
            let n = *b.get(at)? as usize;
            at += 1;
            for _ in 0..n {
                let index = if flags & 1 == 1 {
                    let v = be(at, 2)? & 0x7FFF;
                    at += 2;
                    v
                } else {
                    let v = be(at, 1)? & 0x7F;
                    at += 1;
                    v
                } as usize;
                if id == primary && index > 0 {
                    let (start, _, typ, _) = *props.get(index - 1)?;
                    if &typ == b"colr" {
                        out.push(start + 4);
                    }
                }
            }
            if at > ipma.1 {
                return None;
            }
        }
    }
    Some(out)
}

#[cfg(any(windows, heic_libheif, test))]
fn colr_desc_at(bytes: &[u8], pos: usize) -> Option<blaze_encode::ColorDesc> {
    let box_start = pos.checked_sub(4)?;
    let size = u32::from_be_bytes(bytes[box_start..pos].try_into().ok()?) as usize;
    if size < 12 || box_start + size > bytes.len() {
        return None;
    }
    let end = box_start + size;
    match &bytes[pos + 4..pos + 8] {
        b"prof" | b"rICC" => {
            let icc = &bytes[pos + 8..end];
            let icc_size = u32::from_be_bytes(icc.get(0..4)?.try_into().ok()?) as usize;
            (icc_size == icc.len()).then(|| blaze_encode::ColorDesc::Icc(std::sync::Arc::from(icc)))
        }
        b"nclx" => {
            let prim = u16::from_be_bytes(bytes.get(pos + 8..pos + 10)?.try_into().ok()?);
            let trc = u16::from_be_bytes(bytes.get(pos + 10..pos + 12)?.try_into().ok()?);
            let matx = u16::from_be_bytes(bytes.get(pos + 12..pos + 14)?.try_into().ok()?);
            let full = (*bytes.get(pos + 14)? & 0x80) != 0;
            Some(blaze_encode::ColorDesc::Cicp(blaze_encode::Cicp {
                primaries: prim as u8,
                transfer: trc as u8,
                matrix: matx as u8,
                full_range: full,
            }))
        }
        _ => None,
    }
}

/// Parse a `colr` box whose type field starts at `pos` (the 4-byte size precedes
/// it) into an *enabled* transform. `None` if it isn't a usable color box or says sRGB
/// (lets the fallback scan keep looking).
#[cfg(any(windows, heic_libheif, test))]
fn parse_colr_at(bytes: &[u8], pos: usize) -> Option<ColorTransform> {
    colr_transform_at(bytes, pos).filter(|t| t.enabled)
}

/// A `colr` box's transform, sRGB (disabled) included; `None` only if it isn't a valid box.
#[cfg(any(windows, heic_libheif, test))]
fn colr_transform_at(bytes: &[u8], pos: usize) -> Option<ColorTransform> {
    let box_start = pos.checked_sub(4)?;
    let size = u32::from_be_bytes(bytes[box_start..pos].try_into().ok()?) as usize;
    if size < 12 || box_start + size > bytes.len() {
        return None;
    }
    let end = box_start + size;
    match &bytes[pos + 4..pos + 8] {
        b"prof" | b"rICC" => {
            let icc = &bytes[pos + 8..end];
            // Validate against the ICC's own size header to reject false matches
            // (a stray "colr" in unrelated data won't have a self-consistent ICC).
            let icc_size = u32::from_be_bytes(icc.get(0..4)?.try_into().ok()?) as usize;
            if icc_size != icc.len() {
                return None;
            }
            Some(ColorTransform::from_icc(icc))
        }
        b"nclx" => {
            // primaries:u16, transfer:u16, matrix:u16, then full-range flag (bit 7).
            let prim = u16::from_be_bytes(bytes.get(pos + 8..pos + 10)?.try_into().ok()?);
            let trc = u16::from_be_bytes(bytes.get(pos + 10..pos + 12)?.try_into().ok()?);
            let matx = u16::from_be_bytes(bytes.get(pos + 12..pos + 14)?.try_into().ok()?);
            let full = (*bytes.get(pos + 14)? & 0x80) != 0;
            Some(ColorTransform::from_cicp(
                prim as u8, trc as u8, matx as u8, full,
            ))
        }
        _ => None,
    }
}

/// Whether the HEIF embeds a **real** thumbnail item (a `thmb` reference in the
/// `iref` box). When it does, a fast thumbnail decode is available. When it does
/// NOT (e.g. macOS-encoded Sony HEICs), a decoder may *synthesize* one by decoding
/// the whole HEVC grid — as slow as a full decode — so the libheif backend should
/// handle those itself rather than pay that twice.
///
/// Pragmatic byte-scan, bounded to the file head where `meta`/`iref` always live.
/// Only the libheif backend's Windows path consults this (to defer to WIC's fast
/// GetThumbnail); off Windows there's no WIC to prefer, so it's gated to that one
/// consumer to stay dead-code-free everywhere else.
#[cfg(all(windows, feature = "libheif"))]
pub(crate) fn has_thumbnail_ref(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(64 * 1024)];
    head.windows(4).any(|w| w == b"thmb")
}

#[cfg(test)]
mod tests {

    #[test]
    fn colr_desc_returns_nclx_code_points_and_icc_bytes_verbatim() {
        let file = colr_box(b"nclx", &[0, 12, 0, 13, 0, 0, 0x80]);
        assert_eq!(
            colr_desc(&file),
            Some(blaze_encode::ColorDesc::Cicp(blaze_encode::Cicp {
                primaries: 12,
                transfer: 13,
                matrix: 0,
                full_range: true
            }))
        );
        let mut icc = vec![0u8; 140];
        icc[0..4].copy_from_slice(&140u32.to_be_bytes());
        let file = colr_box(b"prof", &icc);
        assert_eq!(
            colr_desc(&file),
            Some(blaze_encode::ColorDesc::Icc(std::sync::Arc::from(icc)))
        );
        // A size that lies is rejected (a stray "colr" in unrelated data).
        let bad = colr_box(b"prof", &[0, 0, 9, 9, 1, 2]);
        assert_eq!(colr_desc(&bad), None);
    }

    use super::*;

    fn ftyp(major: &[u8; 4], compat: &[&[u8; 4]]) -> Vec<u8> {
        let len = 8 + 4 + 4 + 4 * compat.len();
        let mut v = (len as u32).to_be_bytes().to_vec();
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(major);
        v.extend_from_slice(&[0, 0, 0, 0]); // minor version
        for c in compat {
            v.extend_from_slice(*c);
        }
        v
    }

    #[test]
    fn classifies_brands() {
        assert_eq!(isobmff_brand(&ftyp(b"avif", &[])), Some("AVIF"));
        assert_eq!(isobmff_brand(&ftyp(b"heic", &[])), Some("HEIC"));
        // major mif1 + compatible heic → HEIC wins over generic HEIF.
        assert_eq!(isobmff_brand(&ftyp(b"mif1", &[b"heic"])), Some("HEIC"));
        assert_eq!(isobmff_brand(&ftyp(b"mif1", &[b"miaf"])), Some("HEIF"));
        assert_eq!(isobmff_brand(b"\x89PNG\r\n\x1a\n____"), None);
        assert_eq!(isobmff_brand(&[0u8; 4]), None);
    }

    #[test]
    fn sequence_frame_delay_from_mdhd_timescale_and_stts_delta() {
        // Craft an `mdhd` (timescale 600) + `stts` (one entry, sample_delta 30) so
        // the per-frame duration is 30/600 = 0.05 s = 50 ms (20 fps).
        let mut v = vec![0u8; 8]; // padding so the boxes don't start at offset 0
        v.extend_from_slice(b"mdhd");
        v.push(0); // version 0
        v.extend_from_slice(&[0, 0, 0]); // flags
        v.extend_from_slice(&0u32.to_be_bytes()); // creation
        v.extend_from_slice(&0u32.to_be_bytes()); // modification
        v.extend_from_slice(&600u32.to_be_bytes()); // timescale
        v.extend_from_slice(&0u32.to_be_bytes()); // duration
        v.extend_from_slice(b"stts");
        v.push(0);
        v.extend_from_slice(&[0, 0, 0]); // version + flags
        v.extend_from_slice(&1u32.to_be_bytes()); // entry_count
        v.extend_from_slice(&26u32.to_be_bytes()); // sample_count
        v.extend_from_slice(&30u32.to_be_bytes()); // sample_delta

        let d = isobmff_sequence_frame_delay(&v).expect("should parse a frame delay");
        assert!((d - 0.05).abs() < 1e-9, "got {d}");

        // Missing boxes → None (the caller then falls back to a default).
        assert!(isobmff_sequence_frame_delay(b"not an isobmff file at all").is_none());
    }

    #[test]
    fn detects_image_sequences_by_brand() {
        // Sequence brands, in the major slot or the compatible list, are animated.
        assert!(isobmff_is_sequence(&ftyp(b"avis", &[])));
        assert!(isobmff_is_sequence(&ftyp(b"msf1", &[])));
        assert!(isobmff_is_sequence(&ftyp(b"avif", &[b"avis"])));
        // Stills are not sequences (so they keep the fast still path, no ▶ hint).
        assert!(!isobmff_is_sequence(&ftyp(b"avif", &[])));
        assert!(!isobmff_is_sequence(&ftyp(b"heic", &[])));
        assert!(!isobmff_is_sequence(&ftyp(b"mif1", &[b"heic"])));
        assert!(!isobmff_is_sequence(b"\x89PNG\r\n\x1a\n____"));
    }

    /// Wrap `colour_type` + `payload` in a `colr` box, prefixed by 8 bytes of
    /// padding so the box doesn't start at offset 0 (mirrors a real file, where
    /// the box's 4-byte size precedes the `colr` type).
    fn colr_box(colour_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = 4 + 4 + 4 + payload.len();
        let mut v = vec![0u8; 8]; // stand-in for the enclosing boxes
        v.extend_from_slice(&(size as u32).to_be_bytes());
        v.extend_from_slice(b"colr");
        v.extend_from_slice(colour_type);
        v.extend_from_slice(payload);
        v
    }

    #[test]
    fn colr_nclx_display_p3_is_detected() {
        // primaries=12 (SMPTE-432 / Display-P3), transfer=13 (sRGB), matrix=0.
        let payload = [0, 12, 0, 13, 0, 0, 0x80];
        let buf = colr_box(b"nclx", &payload);
        let t = color_from_colr_box(&buf).expect("nclx P3 should parse");
        assert!(t.enabled);
        assert!(
            t.matrix[1][0] < 0.0 && t.matrix[2][0] < 0.0,
            "P3 matrix {:?}",
            t.matrix
        );
    }

    #[test]
    fn colr_nclx_srgb_yields_no_transform() {
        // primaries=1 (BT.709), transfer=13 (sRGB) → plain sRGB → no conversion.
        let buf = colr_box(b"nclx", &[0, 1, 0, 13, 0, 0, 0x80]);
        assert!(color_from_colr_box(&buf).is_none());
    }

    #[test]
    fn colr_prof_embedded_p3_icc_is_detected() {
        // A real Display-P3 ICC (emitted by moxcms) wrapped in a `colr`/`prof` box.
        let icc = moxcms::ColorProfile::new_display_p3()
            .encode()
            .expect("encode P3 ICC");
        let buf = colr_box(b"prof", &icc);
        let t = color_from_colr_box(&buf).expect("prof P3 should parse");
        assert!(t.enabled);
        assert!(t.matrix[1][0] < 0.0, "P3 matrix {:?}", t.matrix);
    }

    #[test]
    fn colr_prof_with_inconsistent_icc_size_is_rejected() {
        // ICC whose own size header doesn't match the box payload → false match.
        let mut bogus = vec![0u8; 40];
        bogus[0..4].copy_from_slice(&9999u32.to_be_bytes()); // lies about its size
        let buf = colr_box(b"prof", &bogus);
        assert!(color_from_colr_box(&buf).is_none());
    }

    fn bx(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((8 + payload.len()) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(typ);
        v.extend_from_slice(payload);
        v
    }

    /// A minimal HEIF: `props` in `ipco`, and `assoc` as (item, 1-based property indices).
    fn heif(primary: u16, props: &[Vec<u8>], assoc: &[(u16, &[u8])]) -> Vec<u8> {
        let pitm = bx(
            b"pitm",
            &[&[0u8, 0, 0, 0][..], &primary.to_be_bytes()].concat(),
        );
        let ipco = bx(b"ipco", &props.concat());
        let mut ipma = vec![0u8, 0, 0, 0];
        ipma.extend_from_slice(&(assoc.len() as u32).to_be_bytes());
        for (item, idx) in assoc {
            ipma.extend_from_slice(&item.to_be_bytes());
            ipma.push(idx.len() as u8);
            ipma.extend_from_slice(idx);
        }
        let iprp = bx(b"iprp", &[ipco, bx(b"ipma", &ipma)].concat());
        let meta = bx(b"meta", &[&[0u8, 0, 0, 0][..], &pitm, &iprp].concat());
        [ftyp(b"heic", &[b"mif1"]), meta].concat()
    }

    fn colr(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        bx(b"colr", &[&kind[..], payload].concat())
    }

    /// Review finding: the profile must be the **primary image's**. A thumbnail's Adobe RGB
    /// profile (or an alpha plane's colour box) never colours the photo, and a primary whose
    /// own profile says sRGB is sRGB, whatever an nclx says.
    #[test]
    fn only_the_primary_items_colour_counts() {
        let adobe = {
            let mut p = moxcms::ColorProfile::new_srgb();
            p.cicp = None;
            p.red_colorant = moxcms::Xyzd {
                x: 0.6097,
                y: 0.3111,
                z: 0.0195,
            };
            p.encode().unwrap()
        };
        let p3_nclx = colr(b"nclx", &[0, 12, 0, 13, 0, 6, 0x80]);
        // Item 1 (primary): P3 by code points. Item 2 (a thumbnail): an ICC.
        let file = heif(
            1,
            &[p3_nclx.clone(), colr(b"prof", &adobe)],
            &[(1, &[1]), (2, &[2])],
        );
        assert_eq!(
            colr_desc(&file),
            Some(blaze_encode::ColorDesc::Cicp(blaze_encode::Cicp {
                primaries: 12,
                transfer: 13,
                matrix: 6,
                full_range: true
            })),
            "the thumbnail's profile never wins"
        );
        assert!(color_from_colr_box(&file).unwrap().matrix[1][0] < 0.0, "P3");
        // The primary's own sRGB profile is an answer, not a reason to use its nclx.
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let file = heif(1, &[p3_nclx, colr(b"prof", &srgb)], &[(1, &[1, 2])]);
        assert!(
            !color_from_colr_box(&file).unwrap().enabled,
            "sRGB: no conversion"
        );
        assert!(matches!(
            colr_desc(&file),
            Some(blaze_encode::ColorDesc::Icc(_))
        ));
        // A primary with no colr at all: nothing (the caller's fallback), not another item's.
        let file = heif(1, &[colr(b"prof", &adobe)], &[(1, &[]), (2, &[1])]);
        assert_eq!(colr_desc(&file), None);
        assert!(color_from_colr_box(&file).is_none());
    }

    /// Blaze's own AVIF export (P3, with an alpha item) resolves to its profile through the
    /// primary item — the path a re-export takes on Windows.
    #[test]
    fn blazes_avif_export_resolves_to_its_profile() {
        let p3 = blaze_encode::icc::display_p3_profile();
        let img = blaze_encode::ExportImage {
            width: 16,
            height: 16,
            channels: blaze_encode::Channels::Rgba,
            samples: blaze_encode::Samples::U8([200, 30, 40, 128].repeat(256)),
            color: blaze_encode::OutputColor::Icc(p3.clone()),
            notes: Vec::new(),
            metadata: Default::default(),
        };
        let avif = blaze_encode::avif::encode_avif(&img, 80).unwrap();
        assert!(primary_colr_positions(&avif).is_some_and(|p| p.len() == 1));
        assert_eq!(
            colr_desc(&avif),
            Some(blaze_encode::ColorDesc::Icc(std::sync::Arc::from(p3)))
        );
    }

    /// A file with both (libavif writes both when given a profile; so does Blaze's AVIF
    /// export): the profile describes the colour, the nclx only the YUV matrix — whichever
    /// comes first.
    #[test]
    fn a_profile_outranks_an_nclx_in_the_same_file() {
        let icc = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        for nclx_first in [true, false] {
            let nclx = colr(b"nclx", &[0, 2, 0, 2, 0, 6, 0x80]);
            let prof = colr(b"prof", &icc);
            let (props, order): (Vec<Vec<u8>>, &[u8]) = if nclx_first {
                (vec![nclx, prof], &[1, 2])
            } else {
                (vec![prof, nclx], &[1, 2])
            };
            let file = heif(1, &props, &[(1, order)]);
            assert_eq!(
                colr_desc(&file),
                Some(blaze_encode::ColorDesc::Icc(std::sync::Arc::from(
                    icc.clone()
                ))),
                "nclx first: {nclx_first}"
            );
            let t = color_from_colr_box(&file).expect("the P3 profile");
            assert!(t.matrix[1][0] < 0.0, "P3, not unspecified: {:?}", t.matrix);
        }
    }

    #[test]
    fn stray_colr_bytes_are_ignored() {
        // The literal "colr" with no valid box around it must not be mistaken.
        let buf = b"....colr????....".to_vec();
        assert!(color_from_colr_box(&buf).is_none());
    }

    #[test]
    fn detects_hdr_transfer_from_nclx() {
        assert!(is_hdr_transfer(16)); // PQ
        assert!(is_hdr_transfer(18)); // HLG
        assert!(!is_hdr_transfer(13)); // sRGB
        assert!(!is_hdr_transfer(1)); // BT.709

        // PQ Display-P3 nclx: primaries=12, transfer=16.
        let pq = colr_box(b"nclx", &[0, 12, 0, 16, 0, 0, 0x80]);
        assert_eq!(colr_transfer(&pq), Some(16));
        assert!(colr_transfer(&pq).is_some_and(is_hdr_transfer));

        // SDR Display-P3 nclx: transfer=13 → not HDR.
        let sdr = colr_box(b"nclx", &[0, 12, 0, 13, 0, 0, 0x80]);
        assert_eq!(colr_transfer(&sdr), Some(13));
        assert!(!colr_transfer(&sdr).is_some_and(is_hdr_transfer));
    }
}
