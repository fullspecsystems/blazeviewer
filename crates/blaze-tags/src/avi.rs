//! What FFmpeg may see of an AVI. Its texts are read with WAV's code (`riff.rs`).
//!
//! FFmpeg walks the header's chunks one after the other and goes into every list on the way, without
//! keeping where a list ends. It takes the memory for a text as soon as its size is known. So only
//! what a film or a song needs to play passes, with the sizes FFmpeg expects. If it left a chunk
//! anywhere else than this walk does, it would read on in the middle of something.
use crate::view::{View, MAX_INDEX};
use crate::{Cur, Refused, Res};

/// FFmpeg takes any larger chunk it doesn't know for the start of the film, except an index.
const LARGE: u64 = 1_000_000;

pub(crate) fn hide(cur: &mut Cur, start: u64, v: &mut View) -> Res<()> {
    let mut at = header(cur, start + 12, v)?;
    // FFmpeg looks for an index behind the film.
    while at + 8 <= cur.len {
        cur.step()?;
        let (kind, len) = chunk(cur, at)?;
        let texts = &kind == b"LIST" && cur.some(at + 8, 4)? == b"INFO";
        if texts || &kind == b"idx1" && len > MAX_INDEX {
            v.patch(at, b"JUNK".to_vec());
        }
        at += 8 + len + (len & 1);
    }
    Ok(())
}

fn chunk(cur: &mut Cur, at: u64) -> Res<([u8; 4], u64)> {
    Ok((cur.get(at)?, cur.u32_le(at + 4)?.into()))
}

/// Up to the film. Says where that ends.
fn header(cur: &mut Cur, mut at: u64, v: &mut View) -> Res<u64> {
    let mut list_end = 0;
    loop {
        cur.step()?;
        if at + 12 > cur.len {
            return Err(Refused::Malformed("an AVI without its film"));
        }
        let (kind, len) = chunk(cur, at)?;
        let body = at + 8;
        let end = body + len + (len & 1);
        if &kind == b"LIST" {
            match &cur.get(body)? {
                b"movi" => return Ok(if len == 0 { cur.len } else { end }),
                b"INFO" | b"ncdt" => {}
                _ => {
                    list_end = body + len;
                    at = body + 4;
                    continue;
                }
            }
        }
        if end > cur.len {
            return Err(Refused::Malformed(
                "an AVI chunk runs past the end of the file",
            ));
        }
        let even = len & 1 == 0;
        let passes = match &kind {
            b"avih" if even && len >= 40 => true,
            b"strh" if even && len >= 48 => {
                if matches!(&cur.get(body)?, b"iavs" | b"ivas") {
                    return Err(Refused::NotHandled("DV in an AVI"));
                }
                true
            }
            b"strf" if len <= LARGE && (body >= list_end || body + len <= list_end) => true,
            b"avih" | b"strh" | b"strf" | b"amvh" => {
                return Err(Refused::Malformed("an AVI header of the wrong size"))
            }
            b"vprp" => even && len >= 36,
            b"dmlh" | b"IDIT" | b"JUNK" => len <= LARGE,
            b"idx1" => true,
            _ => false,
        };
        if !passes {
            v.patch(at, b"idx1".to_vec());
        }
        at = end;
    }
}
