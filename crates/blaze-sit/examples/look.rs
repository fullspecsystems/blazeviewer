//! Lists StuffIt archives: a line for the archive, and one for each entry with its folders, its type, and how each fork is
//! packed. With `--read`, every fork that can be read is unpacked and checked, and nothing is written anywhere.
//!
//! ```sh
//! cargo run -p blaze-sit --example look -- [--read | --table] FILE...
//! ```
//!
//! `--table` reads every fork too, and prints a line of tab-separated fields for each: the archive, the entry's name, the
//! fork, its method and sizes, and what came of reading it. For comparing with another program's list.

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let table = args.peek().map(String::as_str) == Some("--table");
    let reads = table || args.peek().map(String::as_str) == Some("--read");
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
        let mut unwrapped = None;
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
                    if let Some(to) = std::env::var_os("SIT_UNWRAP_TO") {
                        // For looking at an archive's own bytes: what was inside BinHex, as a file in that folder.
                        let _ = std::fs::write(
                            std::path::Path::new(&to).join(format!("{name}.data")),
                            &inside.data,
                        );
                    }
                    unwrapped = Some(inside.clone());
                    std::io::Cursor::new(inside.data)
                }
                Err(why) => {
                    println!("{name}\tno\tBinHex: {why}");
                    continue;
                }
            },
            false => std::io::Cursor::new(bytes),
        };
        let listed = match &unwrapped {
            Some(inside) => blaze_sit::list_unwrapped(inside, &limits),
            None => blaze_sit::list(&mut file, &limits),
        };
        // What a look at the first bytes says has to be what the listing finds: a file without an ending is taken for an
        // archive by that look alone.
        if unwrapped.is_none() {
            let head = file.get_ref();
            let begins = blaze_sit::begins_as_archive(&head[..head.len().min(160)]);
            if begins != listed.is_ok() {
                println!(
                    "{name}\tBEGINS DIFFERS\tits first bytes say {begins}, the listing {}",
                    listed.is_ok()
                );
            }
        }
        let archive = match listed {
            Ok(archive) => archive,
            Err(e) => {
                println!("{name}\tno\t{e}");
                continue;
            }
        };
        if table {
            println!(
                "{name}\t\tARCHIVE\t\t\t\t{}",
                if archive.cut_short {
                    "cut short"
                } else {
                    "listed"
                }
            );
            for entry in archive.entries.iter().filter(|e| !e.is_folder) {
                for (which, fork) in [("data", &entry.data), ("resource", &entry.resource)] {
                    if fork.packed == 0 && fork.unpacked == 0 {
                        continue;
                    }
                    let came = match blaze_sit::read(&mut file, &archive, fork, &limits) {
                        Ok(unpacked) if unpacked.whole => "whole".to_string(),
                        Ok(_) => "sum differs".to_string(),
                        Err(blaze_sit::Why::Method(_)) => "method".to_string(),
                        Err(blaze_sit::Why::Locked) => "locked".to_string(),
                        Err(why) => format!("{why:?}"),
                    };
                    println!(
                        "{name}\t{}\t{which}\t{}\t{}\t{}\t{came}",
                        entry.name, fork.method, fork.packed, fork.unpacked
                    );
                }
            }
            continue;
        }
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
