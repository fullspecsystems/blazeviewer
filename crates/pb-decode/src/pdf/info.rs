//! Document facts and printed page labels. Only paper size varies from page to page.
use super::{paper_size, Document, PdfDoc, PdfError};
use chrono::{FixedOffset, Local, NaiveDate, TimeZone};

/// The Info dictionary's entries, and what the Details panel calls them.
#[cfg(any(
    target_os = "macos",
    windows,
    all(target_os = "linux", feature = "linux-pdf"),
    feature = "fuzz-internals"
))]
pub(super) const ENTRIES: [(&std::ffi::CStr, &str); 8] = [
    (c"Title", "Title"),
    (c"Author", "Author"),
    (c"Subject", "Subject"),
    (c"Keywords", "Keywords"),
    (c"CreationDate", "Created"),
    (c"ModDate", "Modified"),
    (c"Creator", "Created with"),
    (c"Producer", "PDF producer"),
];

/// The Security row: whether it takes a password to open, and what the author allows.
#[cfg(any(
    target_os = "macos",
    windows,
    all(target_os = "linux", feature = "linux-pdf"),
    feature = "fuzz-internals"
))]
pub(super) fn security(password: bool, printing: bool, copying: bool) -> String {
    let limits = match (printing, copying) {
        (false, false) => Some("Printing and copying restricted"),
        (true, false) => Some("Copying restricted"),
        (false, true) => Some("Printing restricted"),
        (true, true) => None,
    };
    let parts: Vec<_> = password
        .then_some("Password to open")
        .into_iter()
        .chain(limits)
        .collect();
    if parts.is_empty() {
        "None".into()
    } else {
        parts.join(", ")
    }
}

#[derive(Default)]
pub(super) struct RawInfo {
    pub fields: Vec<(&'static str, String)>,
    pub bookmarks: bool,
    pub forms: bool,
    pub attachments: usize,
    pub script: bool,
    pub comments: bool,
}

pub(super) fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(1000)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Keep unzoned dates in the author's wall time. Explicit offsets convert to local time.
pub(super) fn date(raw: &str) -> Option<String> {
    let s = raw.trim().strip_prefix("D:").unwrap_or(raw.trim());
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    let (value, zone) = s.split_at(digits);
    if !(4..=14).contains(&digits) || !digits.is_multiple_of(2) {
        return None;
    }
    let part = |n: usize, default: u32| {
        value
            .get(n..n + 2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(default)
    };
    let t = NaiveDate::from_ymd_opt(value[..4].parse().ok()?, part(4, 1), part(6, 1))?
        .and_hms_opt(part(8, 0), part(10, 0), part(12, 0))?;
    let format = match digits {
        4 => "%Y",
        6 => "%Y-%m",
        8 => "%Y-%m-%d",
        10 | 12 => "%Y-%m-%d %H:%M",
        _ => "%Y-%m-%d %H:%M:%S",
    };
    if zone.is_empty() {
        return Some(t.format(format).to_string());
    }
    let offset = match zone.as_bytes()[0] {
        b'Z' => 0,
        sign @ (b'+' | b'-') => {
            let z = zone[1..].replace(['\'', ':'], "");
            if !matches!(z.len(), 2 | 4) || !z.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let hour: i32 = z[..2].parse().ok()?;
            let min: i32 = if z.len() == 4 {
                z[2..].parse().ok()?
            } else {
                0
            };
            if hour > 23 || min > 59 {
                return None;
            }
            (hour * 3600 + min * 60) * if sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    let time = FixedOffset::east_opt(offset)?
        .from_local_datetime(&t)
        .single()?;
    Some(time.with_timezone(&Local).format(format).to_string())
}

/// Data shared by all pages of an open deck. When the label parser has
/// already loaded the original document's object tree, keep its facts too.
#[derive(Default)]
pub struct PageIndex {
    pub labels: Labels,
    pub fields: Option<Vec<(String, String)>>,
}

#[derive(Default)]
pub struct Labels(pub(super) Vec<Label>);
pub(super) struct Label {
    pub start: u32,
    pub style: u8,
    pub first: u32,
    pub prefix: String,
}
impl Labels {
    pub fn get(&self, index: u32) -> Option<String> {
        let range = self
            .0
            .partition_point(|r| r.start <= index)
            .checked_sub(1)?;
        let rule = &self.0[range];
        let n = rule.first.checked_add(index - rule.start)?;
        let mut suffix = match rule.style {
            b'D' => n.to_string(),
            b'R' | b'r' if (1..=3999).contains(&n) => {
                let mut s = String::new();
                let mut rest = n;
                for (value, symbol) in [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ] {
                    while rest >= value {
                        s.push_str(symbol);
                        rest -= value;
                    }
                }
                s
            }
            b'A' | b'a' if (1..=676).contains(&n) => char::from(b'A' + ((n - 1) % 26) as u8)
                .to_string()
                .repeat(((n - 1) / 26 + 1) as usize),
            0 => String::new(),
            _ => return None,
        };
        if rule.style.is_ascii_lowercase() {
            suffix.make_ascii_lowercase();
        }
        let label = format!("{}{suffix}", rule.prefix);
        (!label.is_empty() && label != index.saturating_add(1).to_string()).then_some(label)
    }
}

impl Document {
    /// Read once on the open worker with the password used to open the file.
    pub fn page_index(&self, password: Option<&str>) -> PageIndex {
        self.0.page_index(password)
    }

    /// A page's geometry comes from the same bytes used for drawing. The
    /// document fields always describe the original, even after decryption.
    pub fn page_details(
        &self,
        index: u32,
        fields: &[(String, String)],
    ) -> Result<Vec<(String, String)>, PdfError> {
        let (w, h) = self.0.page(index)?.size();
        let mut rows = Vec::with_capacity(1 + fields.len());
        rows.push(("Page size".into(), paper_size(w, h)));
        rows.extend_from_slice(fields);
        Ok(rows)
    }

    /// What the Details panel says about page `index`, or about the whole document when it is
    /// the `face`. `password` is the one the document was opened with.
    pub fn details(
        &self,
        index: u32,
        face: bool,
        password: Option<&str>,
    ) -> Result<Vec<(String, String)>, PdfError> {
        let size = self.0.page(index)?.size();
        let mut paper = paper_size(size.0, size.1);
        if face
            // Bound the on-demand scan even when a damaged document declares millions of pages.
            && (1..self.page_count().min(1000)).any(|i| {
                self.0.page(i).is_ok_and(|g| {
                    let other = g.size();
                    (size.0 - other.0).abs() > 2. || (size.1 - other.1).abs() > 2.
                })
            })
        {
            paper.push_str(" (pages vary)");
        }
        let mut rows = vec![("Page size".into(), paper)];
        rows.extend(self.0.info(password).rows());
        Ok(rows)
    }
}

impl RawInfo {
    pub(super) fn rows(self) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        for (name, value) in self.fields {
            let value = clean(&value);
            if value.is_empty() {
                continue;
            }
            let value = if matches!(name, "Created" | "Modified") {
                let Some(time) = date(&value) else {
                    continue;
                };
                time
            } else {
                value
            };
            rows.push((name.into(), value));
        }
        let mut facts = Vec::new();
        if self.bookmarks {
            facts.push("Bookmarks".into());
        }
        if self.forms {
            facts.push("form fields".into());
        }
        if self.attachments > 0 {
            facts.push(format!(
                "{} attachment{}",
                self.attachments,
                if self.attachments == 1 { "" } else { "s" }
            ));
        }
        if self.script {
            facts.push("JavaScript (Blaze doesn’t run it)".into());
        }
        if self.comments {
            facts.push("comments".into());
        }
        if !facts.is_empty() {
            rows.push(("Contains".into(), facts.join(", ")));
        }
        rows
    }
}
