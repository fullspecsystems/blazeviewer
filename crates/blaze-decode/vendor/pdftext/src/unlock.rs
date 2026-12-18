//! Writing a document back out as a plain file: every object serialised, a fresh classic
//! cross-reference table, no encryption.

use std::io::Write;

use crate::lexer;
use crate::object::{Dictionary, Object};

/// Serialises `objects` (number, object) and the trailer entries into a complete PDF. Every object
/// is written at generation zero, and every reference is rewritten to match.
pub(crate) fn write_file(version: &str, objects: &[(u32, Object)], root: Object, info: Option<Object>, id: Option<Object>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(format!("%PDF-{version}\n").as_bytes());
    out.extend_from_slice(b"%\xE2\xE3\xCF\xD3\n");

    let size = objects.last().map_or(1, |(n, _)| n + 1);
    let mut offsets: Vec<Option<usize>> = vec![None; size as usize];
    for (number, object) in objects {
        offsets[*number as usize] = Some(out.len());
        let _ = writeln!(out, "{number} 0 obj");
        match object {
            Object::Stream(stream) => {
                let mut dict = stream.dict.clone();
                dict.set(b"Length", Object::Integer(stream.raw.len() as i64));
                write_dictionary(&mut out, &dict);
                out.extend_from_slice(b"\nstream\n");
                out.extend_from_slice(&stream.raw);
                out.extend_from_slice(b"\nendstream");
            }
            other => write_object(&mut out, other),
        }
        out.extend_from_slice(b"\nendobj\n");
    }

    let xref = out.len();
    let _ = write!(out, "xref\n0 {size}\n");
    for (number, offset) in offsets.iter().enumerate() {
        match offset {
            Some(o) => {
                let _ = writeln!(out, "{o:010} 00000 n ");
            }
            None if number == 0 => out.extend_from_slice(b"0000000000 65535 f \n"),
            None => out.extend_from_slice(b"0000000000 00000 f \n"),
        }
    }
    let mut trailer = Dictionary::default();
    trailer.set(b"Size", Object::Integer(i64::from(size)));
    trailer.set(b"Root", root);
    if let Some(info) = info {
        trailer.set(b"Info", info);
    }
    if let Some(id) = id {
        trailer.set(b"ID", id);
    }
    out.extend_from_slice(b"trailer\n");
    write_dictionary(&mut out, &trailer);
    let _ = write!(out, "\nstartxref\n{xref}\n%%EOF\n");
    out
}

fn write_dictionary(out: &mut Vec<u8>, dict: &Dictionary) {
    out.extend_from_slice(b"<<");
    for (key, value) in dict.iter() {
        write_name(out, key.as_bytes());
        out.push(b' ');
        write_object(out, value);
        out.push(b' ');
    }
    out.extend_from_slice(b">>");
}

fn write_name(out: &mut Vec<u8>, name: &[u8]) {
    out.push(b'/');
    for &b in name {
        if b == b'#' || !lexer::is_regular(b) || !(0x21..=0x7e).contains(&b) {
            let _ = write!(out, "#{b:02X}");
        } else {
            out.push(b);
        }
    }
}

fn write_object(out: &mut Vec<u8>, object: &Object) {
    match object {
        Object::Null | Object::Stream(_) => out.extend_from_slice(b"null"),
        Object::Boolean(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Integer(i) => {
            let _ = write!(out, "{i}");
        }
        Object::Real(r) => {
            if r.is_finite() {
                let text = format!("{r}");
                out.extend_from_slice(text.as_bytes());
                if !text.contains('.') {
                    out.extend_from_slice(b".0");
                }
            } else {
                out.extend_from_slice(b"0.0");
            }
        }
        Object::String(s) => {
            out.push(b'<');
            for b in s {
                let _ = write!(out, "{b:02X}");
            }
            out.push(b'>');
        }
        Object::Name(n) => write_name(out, n.as_bytes()),
        Object::Array(items) => {
            out.push(b'[');
            for item in items {
                write_object(out, item);
                out.push(b' ');
            }
            out.push(b']');
        }
        Object::Dictionary(d) => write_dictionary(out, d),
        Object::Reference(id) => {
            let _ = write!(out, "{} 0 R", id.number);
        }
    }
}
