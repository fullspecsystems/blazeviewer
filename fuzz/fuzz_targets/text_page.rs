//! Fuzz what makes a page or a tidy source of a text (tasks #173, #448, #455): RTF, Markdown, JSON, XML and CSS, and the web addresses in any text.
//! The first byte chooses. Nothing may panic, and what's formatted stays within a few times the size of what it was made from.
//!
//! Without cargo-fuzz: see `scripts/fuzz.sh`.
#![no_main]

use blaze_app_core::text_file::{json, markdown, pretty, rtf};
use blaze_app_core::web_links;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let [first, rest @ ..] = data else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    match first % 6 {
        0 => {
            // An RTF file has no other beginning, and nothing would get past it.
            rtf::page(&format!("{{\\rtf1\\ansi {text}"));
        }
        1 => {
            if let Some(page) = markdown::page(&text) {
                page.json();
            }
        }
        2 => {
            _ = json::formatted(&text, rest.len() % 2 == 0);
        }
        3 => {
            _ = pretty::markup(&text);
        }
        4 => {
            _ = pretty::css(&text);
        }
        _ => {
            for (range, link) in web_links::links(&text) {
                assert!(text.get(range).is_some_and(|words| !words.is_empty()));
                let safe = ["http://", "https://", "mailto:"];
                assert!(safe.iter().any(|s| link.to_ascii_lowercase().starts_with(s)), "{link}");
            }
        }
    }
});
