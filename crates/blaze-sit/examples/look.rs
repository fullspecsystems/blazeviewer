//! Lists StuffIt archives: a line for the archive, and one for each entry with its folders, its type, and how each fork is
//! packed. With `--read`, every fork that can be read is unpacked and checked, and nothing is written anywhere.
//!
//! ```sh
//! cargo run -p blaze-sit --example look -- [--read] FILE...
//! ```

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let reads = args.peek().map(String::as_str) == Some("--read");
    if reads {
        args.next();
    }
    let limits = blaze_sit::Limits::default();
    for path in args {
        let name = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) => {
                println!("{name}\tunreadable\t{e}");
                continue;
            }
        };
        // Inside BinHex it's unwrapped first, into memory.
        let mut file = match blaze_sit::is_binhex(&bytes[..bytes.len().min(8192)]) {
            true => match blaze_sit::from_binhex(&bytes, 256 << 20) {
                Ok(inside) => {
                    let kind = String::from_utf8_lossy(&inside.kind).into_owned();
                    println!(
                        "{name}\tbinhex\t{:?} {kind:?} {} bytes, whole {}",
                        inside.name,
                        inside.data.len(),
                        inside.whole
                    );
                    std::io::Cursor::new(inside.data)
                }
                Err(why) => {
                    println!("{name}\tno\tBinHex: {why}");
                    continue;
                }
            },
            false => std::io::Cursor::new(bytes),
        };
        let archive = match blaze_sit::list(&mut file, &limits) {
            Ok(archive) => archive,
            Err(e) => {
                println!("{name}\tno\t{e}");
                continue;
            }
        };
        println!(
            "{name}\tarchive\tversion {} entries {} macbinary {} cut short {}",
            archive.version,
            archive.entries.len(),
            archive.in_macbinary,
            archive.cut_short
        );
        for (i, entry) in archive.entries.iter().enumerate() {
            let mut line = format!(
                "  {}",
                archive
                    .folders_of(i)
                    .iter()
                    .map(|f| format!("{f} ▸ "))
                    .collect::<String>()
            );
            line.push_str(&entry.name);
            if entry.is_folder {
                println!("{line} (folder)");
                continue;
            }
            let kind = String::from_utf8_lossy(&entry.kind).into_owned();
            line.push_str(&format!(
                "\t{kind:?} → {:?}",
                entry.ending_by_type().unwrap_or("")
            ));
            for (which, fork) in [("data", &entry.data), ("resource", &entry.resource)] {
                if fork.is_empty() {
                    continue;
                }
                line.push_str(&format!(
                    "\t{which}: method {} {} → {}",
                    fork.method, fork.packed, fork.unpacked
                ));
                match fork.can_be_read(&limits) {
                    Err(why) => line.push_str(&format!(" [{why}]")),
                    Ok(()) if reads => match blaze_sit::read(&mut file, &archive, fork, &limits) {
                        Ok(unpacked) if unpacked.whole => line.push_str(" [whole]"),
                        Ok(_) => line.push_str(" [SUM DIFFERS]"),
                        Err(why) => line.push_str(&format!(" [{why}]")),
                    },
                    Ok(()) => {}
                }
            }
            if !entry.header_holds {
                line.push_str("\t(header's sum differs)");
            }
            println!("{line}");
        }
    }
}
