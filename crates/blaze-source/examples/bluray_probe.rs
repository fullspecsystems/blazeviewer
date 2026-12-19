//! Read-only report using the viewer's Blu-ray folder scanner.
//! cargo run -p blaze-source --example bluray_probe -- <disc root or BDMV>
//! cargo run -p blaze-source --example bluray_probe -- --playlists-only <directory of .mpls files>
//! No playback, recursion, disc code, stream reads or generated files.

use blaze_source::bluray;
use std::{io, path::Path};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args
        .next()
        .ok_or_else(|| invalid("provide a disc root or BDMV folder"))?;
    let playlists = first == "--playlists-only";
    let path = if playlists {
        args.next()
            .ok_or_else(|| invalid("provide a folder of .mpls files"))?
    } else {
        first
    };
    bluray::report(Path::new(&path), playlists, &mut io::stdout().lock())
}
