/// Profile 7 remuxes wrap the original HEVC NAL (including its
/// header and emulation-prevention bytes) in an UNSPEC63 NAL.
/// Validate the full length-prefixed packet before passing anything
/// on. The original packet, including the RPU, stays with the base.
pub(super) fn unpack(mut src: &[u8], len: usize, out: &mut Vec<u8>) -> Option<()> {
    out.clear();
    if !(1..=4).contains(&len) || src.len() > 16 * 1024 * 1024 {
        return None;
    }
    for _ in 0..4096 {
        if src.is_empty() {
            return (!out.is_empty()).then_some(());
        }
        let (size, rest) = src.split_at_checked(len)?;
        let n = size.iter().fold(0usize, |v, &b| (v << 8) | b as usize);
        let (nal, tail) = rest.split_at_checked(n)?;
        if nal.len() < 2 {
            return None;
        }
        if nal[0] >> 1 == 63 {
            let nested = nal.get(2..)?;
            if nested.len() < 3 || nested[0] & 0x80 != 0 || nested[1] & 7 == 0 {
                return None;
            }
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(nested);
        }
        src = tail;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::unpack;
    #[test]
    fn dovi_embedded_el_skips_base_and_rpu_and_preserves_escape_bytes() {
        let mut out = Vec::new();
        let bytes = [
            0, 3, 0x26, 1, 0xff, 0, 7, 0x7e, 1, 0x40, 1, 0, 0, 3, 0, 3, 0x7c, 1, 0x11, 0, 5, 0x7e,
            1, 0x28, 1, 0x55,
        ];
        assert_eq!(unpack(&bytes, 2, &mut out), Some(()));
        assert_eq!(
            out,
            [0, 0, 0, 1, 0x40, 1, 0, 0, 3, 0, 0, 0, 1, 0x28, 1, 0x55]
        );
        for invalid in [
            &bytes[..bytes.len() - 1],
            &[0, 3, 0x7e, 1, 0x26],
            &[0, 2, 0x7e, 1],
            &[0, 0],
            &[0xff, 0xff, 1, 0],
            &[0, 3, 0x26, 1, 0x33],
        ] {
            assert!(unpack(invalid, 2, &mut out).is_none());
        }
        assert!(unpack(&bytes, 0, &mut out).is_none());
        assert!(unpack(&bytes, 5, &mut out).is_none());
    }
}
