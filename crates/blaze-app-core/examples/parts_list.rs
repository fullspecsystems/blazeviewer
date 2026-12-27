//! Makes and checks the signed list of downloadable parts (task #308). `scripts/parts-list.sh` calls it and keeps the key
//! in the keychain, so the key only ever comes in and goes out here through a pipe.
//!
//! ```text
//! parts_list new-key                          a new private key on stdout
//! parts_list public < KEY                     its public half, as Blaze has it compiled in
//! parts_list sign LIST.json [--takes-back] < KEY    the signed list on stdout, after a look at the one on our server
//! parts_list show FILE                        check a signed list with the key that's compiled in
//! parts_list release                          whether this Blaze knows at least what the list on our server says
//! ```

use std::io::{Read, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use blaze_app_core::parts_list::{on_server, open, sealed, signed_text, List, BUILT_IN, KEY};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["new-key"] => new_key(),
        ["public"] => public(),
        ["sign", list] => sign(list, false),
        ["sign", list, "--takes-back"] => sign(list, true),
        ["show", file] => show(file),
        ["release"] => release(),
        _ => Err("see the top of examples/parts_list.rs".into()),
    };
    if let Err(why) = done {
        eprintln!("parts_list: {why}");
        std::process::exit(1);
    }
}

fn new_key() -> Result<(), String> {
    let pair = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).map_err(|e| e.to_string())?;
    println!("{}", STANDARD.encode(pair.as_ref()));
    Ok(())
}

/// The key from stdin.
fn pair() -> Result<(Ed25519KeyPair, [u8; 32]), String> {
    let mut key = String::new();
    let read = std::io::stdin().read_to_string(&mut key);
    read.map_err(|e| e.to_string())?;
    let key = STANDARD.decode(key.trim()).map_err(|_| "that's no key")?;
    let pair = Ed25519KeyPair::from_pkcs8(&key).map_err(|_| "that's no key")?;
    let public = pair.public_key().as_ref().try_into().expect("32 bytes");
    Ok((pair, public))
}

fn public() -> Result<(), String> {
    println!("pub const KEY: Option<[u8; 32]> = Some({:?});", pair()?.1);
    Ok(())
}

fn sign(path: &str, takes_back: bool) -> Result<(), String> {
    let json = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let list: List = serde_json::from_slice(&json).map_err(|e| format!("{path}: {e}"))?;
    let (pair, public) = pair()?;
    if KEY.is_some_and(|ours| ours != public) {
        return Err("this isn't the key that Blaze has compiled in".into());
    }
    let mut faults = list.faults();
    let last = on_server().map_err(|e| format!("the list on our server: {e}"))?;
    if let Some(last) = &last {
        faults.extend(list.faults_after(last, takes_back));
    }
    if faults.is_empty() {
        // What's new has to be on the server, and be what the list says.
        let folder = std::env::temp_dir().join(format!("blaze-parts-{}", std::process::id()));
        for part in &list.parts {
            if last.as_ref().is_some_and(|l| l.parts.contains(part)) {
                continue;
            }
            eprintln!("trying {} from {}", part.id, part.address);
            faults.extend(part.try_out(&folder).err());
            let _ = std::fs::remove_dir_all(&folder);
        }
    }
    if !faults.is_empty() {
        return Err(format!("not signed:\n  {}", faults.join("\n  ")));
    }
    let file = sealed(&json, pair.sign(&signed_text(&json)).as_ref());
    open(&file, &public)?;
    let written = std::io::stdout().write_all(&file);
    written.map_err(|e| e.to_string())
}

/// A list with a higher number counts instead of what a new release has compiled in.
fn release() -> Result<(), String> {
    let on_server = on_server().map_err(|e| format!("the list of parts on our server: {e}"))?;
    match on_server {
        Some(list) if list.number > BUILT_IN => Err(format!(
            "the list of parts on our server is number {}, and this Blaze has {BUILT_IN}. Put what the list says into the \
             compiled-in tables, and its number into BUILT_IN in crates/blaze-app-core/src/parts_list.rs",
            list.number
        )),
        _ => Ok(()),
    }
}

fn show(path: &str) -> Result<(), String> {
    let key = KEY.ok_or("Blaze has no key compiled in yet")?;
    let list = open(
        &std::fs::read(path).map_err(|e| format!("{path}: {e}"))?,
        &key,
    )?;
    println!("number {}, signed by us", list.number);
    for part in &list.parts {
        let size: u64 = part.files.iter().map(|f| f.size).sum();
        println!(
            "{} for {}: {} files, {} KB, from {}",
            part.id,
            part.platform,
            part.files.len(),
            size / 1000,
            part.address
        );
    }
    match list.faults()[..] {
        [] => Ok(()),
        ref faults => Err(faults.join("\n  ")),
    }
}
