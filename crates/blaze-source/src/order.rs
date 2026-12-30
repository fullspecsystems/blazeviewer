//! The one order for names: folders on disk, archives, the folder tree and previews all use it,
//! so the next photo is the one listed next.
//!
//! Numbers count by value (`photo2` before `photo10`), and capitals don't matter, as in Finder
//! and Explorer. Nor do accents: `Äpfel` is beside `apfel`, and not after `zebra` (Fabio,
//! 2026-12-30). They only decide between names that are the same without them.

use std::borrow::Cow;
use std::cmp::Ordering;

use unicode_normalization::char::decompose_canonical;

/// Compare two names in one folder. Total: only equal names are equal.
///
/// The part before the extension decides first. So `beach.jpg` comes before `beach (2).jpg`, and
/// files that share a name stay next to each other, which the scan relies on to pair a Live
/// Photo with its movie.
pub fn name_cmp(a: &str, b: &str) -> Ordering {
    let ((stem_a, ext_a), (stem_b, ext_b)) = (split(a), split(b));
    natural(stem_a, stem_b)
        // `01` and `1` are the same number but different names.
        .then_with(|| letters(stem_a).cmp(letters(stem_b)))
        .then_with(|| natural(ext_a, ext_b))
        .then_with(|| a.cmp(b))
}

/// Compare two `/`-separated paths inside an archive: a folder's own files, then its subfolders,
/// as when browsing folders on disk.
pub fn entry_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        match (a.split_once('/'), b.split_once('/')) {
            (None, None) => return name_cmp(a, b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some((dir_a, rest_a)), Some((dir_b, rest_b))) => {
                let order = name_cmp(dir_a, dir_b);
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (rest_a, rest_b);
            }
        }
    }
}

/// The name and its extension. A leading dot doesn't start one, as in `Path::file_stem`.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot + 1..]),
        _ => (name, ""),
    }
}

fn letters(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

/// An accent that stands by itself, after its letter. Macs once wrote all names like that.
fn is_accent(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// Letters that a name is sorted by another way than by their number.
fn has_plain_form(c: char) -> bool {
    is_accent(c)
        || matches!(c, '\u{c0}'..='\u{24f}' | '\u{370}'..='\u{3ff}' | '\u{1e00}'..='\u{1fff}' | 'ё' | 'Ё')
}

/// Without accents, and in small letters. The same text where there's nothing to change.
fn plain(s: &str) -> Cow<'_, str> {
    if !s.contains(has_plain_form) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ß' | 'ẞ' => out += "ss",
            'æ' | 'Æ' => out += "ae",
            'œ' | 'Œ' => out += "oe",
            'ø' | 'Ø' => out.push('o'),
            'ł' | 'Ł' => out.push('l'),
            'đ' | 'Đ' | 'ð' | 'Ð' => out.push('d'),
            'ı' => out.push('i'),
            'ё' | 'Ё' => out.push('е'),
            c if has_plain_form(c) => decompose_canonical(c, |part| {
                if !is_accent(part) {
                    out.extend(part.to_lowercase());
                }
            }),
            c => out.extend(c.to_lowercase()),
        }
    }
    Cow::Owned(out)
}

/// Runs of digits by value, everything else by letter. Plain bytes where it can: a big folder
/// makes millions of these comparisons, and only names with accents need more than that.
fn natural(a: &str, b: &str) -> Ordering {
    walk(a, b, false)
}

/// `plain_now`: both are without accents already, as far as they can be.
fn walk(a: &str, b: &str, plain_now: bool) -> Ordering {
    let (x, y) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while let (Some(&c), Some(&d)) = (x.get(i), y.get(j)) {
        if c.is_ascii_digit() && d.is_ascii_digit() {
            let (m, n) = (number(&x[i..]), number(&y[j..]));
            let order = by_value(m, n);
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + m.len(), j + n.len());
        } else if c.is_ascii() && d.is_ascii() {
            let order = c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + 1, j + 1);
        } else {
            // Both indexes are at the start of a character: every step is a whole one.
            let special = |s: &str| !plain_now && s.contains(has_plain_form);
            if special(&a[i..]) || special(&b[j..]) {
                return walk(&plain(&a[i..]), &plain(&b[j..]), true);
            }
            let (Some(c), Some(d)) = (a[i..].chars().next(), b[j..].chars().next()) else {
                break;
            };
            let order = c.to_lowercase().cmp(d.to_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + c.len_utf8(), j + d.len_utf8());
        }
    }
    // The accent of the last letter that was the same is no letter more.
    let rest = |s: &str| s.trim_start_matches(is_accent).len().min(1);
    rest(&a[i..]).cmp(&rest(&b[j..]))
}

/// The digits at the start.
fn number(s: &[u8]) -> &[u8] {
    let end = s.iter().position(|b| !b.is_ascii_digit());
    &s[..end.unwrap_or(s.len())]
}

/// Without leading zeros, more digits is a bigger number, however long it is.
fn by_value(m: &[u8], n: &[u8]) -> Ordering {
    let digits = |s: &[u8]| s.iter().position(|b| *b != b'0').unwrap_or(s.len());
    let (m, n) = (&m[digits(m)..], &n[digits(n)..]);
    m.len().cmp(&n.len()).then_with(|| m.cmp(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_order(cmp: fn(&str, &str) -> Ordering, names: &[&str]) {
        for (i, a) in names.iter().enumerate() {
            for (j, b) in names.iter().enumerate() {
                assert_eq!(cmp(a, b), i.cmp(&j), "{a} against {b}");
            }
        }
    }

    #[test]
    fn numbers_count_by_value() {
        assert_order(
            name_cmp,
            &[
                "1.jpg",
                "2.jpg",
                "10.jpg",
                "IMG_9.jpg",
                "img_10.jpg",
                "IMG_100.jpg",
                "Page 9.png",
                "page 10.png",
                "v1.2",
                "v1.10",
                "x99999999999999999999999998.jpg",
                "x99999999999999999999999999.jpg",
            ],
        );
    }

    #[test]
    fn capitals_accents_and_padding() {
        assert_order(
            name_cmp,
            &[
                "001.jpg",
                "01.jpg",
                "1.jpg",
                "apple",
                "Banana",
                "Été.jpg",
                "Foo",
                "foo",
                "Screens",
            ],
        );
    }

    /// As in Finder and Explorer. The accent decides when nothing else does, and a photo stays beside its movie.
    #[test]
    fn accents_are_beside_their_letters() {
        assert_order(
            name_cmp,
            &[
                "apfel.jpg",
                "apfel.mov",
                "Äpfel.jpg",
                "Äpfel.mov",
                "Äpfel 2.jpg",
                "Äpfel 10.jpg",
                "eau",
                "ete",
                "e\u{301}te\u{301}",
                "été",
                "ete 1",
                "été 2",
                "ô ciel",
                "quiche",
                "smørrebrød",
                "strand",
                "strasse",
                "straße",
                "straßen",
                "Zebra",
                "Ёлка",
                "жук",
                "あき",
                "秋",
            ],
        );
    }

    /// The original comes before its copies.
    #[test]
    fn the_name_decides_before_the_extension() {
        assert_order(
            name_cmp,
            &[
                "beach.HEIC",
                "beach.jpg",
                "beach (2).jpg",
                "beach-edited.jpg",
            ],
        );
    }

    /// `IMG_01` is the same number as `IMG_1`, and must not land between the photo and its movie.
    #[test]
    fn files_that_share_a_name_stay_together() {
        assert_order(
            name_cmp,
            &[
                "IMG_01.jpg",
                "IMG_1.HEIC",
                "img_1.jpg",
                "IMG_1.MOV",
                "IMG_1.1.jpg",
                "IMG_2.HEIC",
            ],
        );
    }

    /// A sort needs an order with no loops, whatever the names hold.
    #[test]
    fn any_three_names_agree() {
        let parts = [
            "ß", "ss", "s", "e", "e\u{301}", "\u{301}", "ü", "あ", "α", "ά", "þ", "", "a", "A",
            "1", "01", "10", "é", "É", ".", " ", "\u{212A}", "k",
        ];
        let names: Vec<String> = parts
            .iter()
            .flat_map(|a| parts.iter().map(move |b| format!("{a}{b}")))
            .collect();
        for a in &names {
            for b in &names {
                assert_eq!(name_cmp(a, b), name_cmp(b, a).reverse(), "{a:?} {b:?}");
                assert_eq!(name_cmp(a, b) == Ordering::Equal, a == b, "{a:?} {b:?}");
            }
        }
        let mut sorted = names.clone();
        sorted.sort_by(|a, b| name_cmp(a, b));
        for (i, a) in sorted.iter().enumerate() {
            for b in &sorted[i..] {
                assert_ne!(name_cmp(a, b), Ordering::Greater, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn an_archive_reads_like_a_folder() {
        assert_order(
            entry_cmp,
            &[
                "cover.jpg",
                "zebra.jpg",
                "ch 2/p1.jpg",
                "ch 2/p10.jpg",
                "ch 10/p2.jpg",
            ],
        );
    }
}
