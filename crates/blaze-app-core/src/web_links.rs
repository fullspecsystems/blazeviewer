//! The web addresses in the words of a picture, its caption or its QR code, for the Text tab (task #455). Somebody sees the whole address, as it's in the words, and
//! nothing is looked up before they click it. Phone numbers stay words: in old files they belong to somebody else by now.

use std::ops::Range;

use crate::text_file::markdown::addresses;

/// Where each address is in `text`, and where it leads. `www.` without more leads to `https://`.
pub fn links(text: &str) -> Vec<(Range<usize>, String)> {
    let mut all: Vec<_> = addresses(text)
        .into_iter()
        .map(|r| (r.clone(), text[r].to_string()))
        .collect();
    let mut from = 0;
    while let Some(at) = text[from..]
        .find(|c: char| c.eq_ignore_ascii_case(&'w'))
        .map(|n| from + n)
    {
        from = at + 1;
        let word = &text[at..];
        if !word
            .get(..4)
            .is_some_and(|w| w.eq_ignore_ascii_case("www."))
        {
            continue;
        }
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| !c.is_whitespace() && !"(\"'<[".contains(c)) {
            continue;
        }
        // The same rule for where it ends, as if it had the beginning that it lacks.
        let end = word.find(char::is_whitespace).unwrap_or(word.len());
        // As there, nothing is looked for a second time in a word that's read already.
        from = at + end;
        let whole = format!("https://{}", &word[..end]);
        let Some(found) = addresses(&whole)
            .into_iter()
            .next()
            .filter(|r| r.start == 0)
        else {
            continue;
        };
        let address = &whole[found];
        // "www." and a name with a dot in it.
        let name = address.get("https://www.".len()..).unwrap_or_default();
        if name
            .split('/')
            .next()
            .is_some_and(|name| name.contains('.'))
        {
            let length = address.len() - "https://".len();
            all.push((at..at + length, address.to_string()));
        }
    }
    all.sort_by_key(|(range, _)| range.start);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<(&str, String)> {
        links(text)
            .into_iter()
            .map(|(range, to)| (&text[range], to))
            .collect()
    }

    #[test]
    fn addresses_in_words() {
        let text = "Tickets: www.example.com/a?b=1, or (https://example.org/x). WWW.Example.net!";
        let want = [
            ("www.example.com/a?b=1", "https://www.example.com/a?b=1"),
            ("https://example.org/x", "https://example.org/x"),
            ("WWW.Example.net", "https://WWW.Example.net"),
        ];
        assert_eq!(found(text), want.map(|(a, b)| (a, b.to_string())));
    }

    #[test]
    fn nothing_else_is_one() {
        for text in [
            "",
            "www.",
            "www. example",
            "www.example",
            "awww.example.com",
            "w",
            "wwé.com",
            "example.com",
            "555-1234",
            "file:///c:/x.exe",
            "javascript:alert(1)",
            "https://",
            "www.-.",
            "\u{1F600}www",
        ] {
            assert!(found(text).is_empty(), "{text}: {:?}", found(text));
        }
        // One address isn't found twice.
        assert_eq!(found("https://www.example.com").len(), 1);
    }
}
