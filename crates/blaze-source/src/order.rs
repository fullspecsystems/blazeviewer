//! The one order for names: folders on disk, archives, the folder tree and previews all use it,
//! so the next photo is the one listed next.
//!
//! Numbers count by value (`photo2` before `photo10`), and capitals don't matter, as in Finder
//! and Explorer.

use std::cmp::Ordering;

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

/// Runs of digits by value, everything else by letter. No allocation, and plain bytes where it
/// can: a big folder makes millions of these comparisons.
fn natural(a: &str, b: &str) -> Ordering {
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
    (x.len() - i).cmp(&(y.len() - j))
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
                "Foo",
                "foo",
                "Screens",
                "Été.jpg",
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
            "", "a", "A", "1", "01", "10", "é", "É", ".", " ", "\u{212A}", "k",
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
