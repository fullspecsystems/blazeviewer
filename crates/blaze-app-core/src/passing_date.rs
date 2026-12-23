//! How the dates going by are written (tasks #268, #273 and #274). Every part of a date has the
//! same place and width in all of them, so only what changes seems to move.
//!
//! The rules are the Mac's `PassingDateFormat` (`mac/Sources/BlazeViewerMac/PassingDate.swift`).
//! This one reads the system's patterns of both the Mac (Unicode: `M/d/yy`, `h:mm a`) and Windows
//! (`M/d/yyyy`, `h:mm tt`). The host draws digits at one width, a month's name in the room of the
//! widest one and AM or PM in the room of the wider one.

use crate::settings::PassingDate;

/// The months' names, which don't follow the language of the system (the app is in US English).
pub const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
pub const HALVES: [&str; 2] = ["AM", "PM"];
/// A space as wide as a digit, in place of a zero in front.
pub const FIGURE_SPACE: char = '\u{2007}';

/// A date in up to three pieces. Only the name of a month is wider or narrower than the next.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    pub before: String,
    pub month: String,
    pub after: String,
    /// "14:05", or "\u{2007}2:05" with AM or PM.
    pub time: String,
    pub half: String,
}

impl Written {
    pub fn text(&self) -> String {
        format!("{}{}{}", self.before, self.month, self.after)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Year,
    Month,
    Name,
    Day,
    DayWithoutZero,
    Mark(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassingFormat {
    parts: Vec<Part>,
    whole_day: bool,
}

impl PassingFormat {
    /// `date` and `time` are the system's own short patterns, such as "M/d/yy" and "h:mm a", or
    /// on Windows "M/d/yyyy" and "h:mm tt". Empty ones write 2019-08-24 and 24 hours.
    pub fn new(style: PassingDate, date: &str, time: &str) -> Self {
        use Part::*;
        let iso = || vec![Year, Mark("-".into()), Month, Mark("-".into()), Day];
        let parts = match style {
            PassingDate::Off | PassingDate::Iso => iso(),
            PassingDate::System => read(date).unwrap_or_else(iso),
            PassingDate::MonthFirst => vec![
                Name,
                Mark(" ".into()),
                DayWithoutZero,
                Mark(", ".into()),
                Year,
            ],
            PassingDate::DayFirst => vec![
                DayWithoutZero,
                Mark(" ".into()),
                Name,
                Mark(" ".into()),
                Year,
            ],
        };
        let time = unquoted(time);
        let whole_day = !time.contains(['a', 't', 'h']);
        Self { parts, whole_day }
    }

    /// `stamp` is what the core says: "2019-08-24 14:05".
    pub fn write(&self, stamp: &str) -> Option<Written> {
        let numbers: Vec<&str> = stamp
            .split(|c: char| !c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .collect();
        let [year, month, day, hour, minute] = numbers[..] else {
            return None;
        };
        let (m, h): (usize, usize) = (month.parse().ok()?, hour.parse().ok()?);
        let name = *MONTHS.get(m.checked_sub(1)?)?;
        if h > 23 || month.len() != 2 || day.len() != 2 || hour.len() != 2 {
            return None;
        }
        let mut written = Written::default();
        let mut text = String::new();
        for part in &self.parts {
            match part {
                Part::Year => text += year,
                Part::Month => text += month,
                Part::Day => text += day,
                Part::DayWithoutZero => text += &padded(day),
                Part::Mark(mark) => text += mark,
                Part::Name => {
                    written.before = std::mem::take(&mut text);
                    written.month = name.into();
                }
            }
        }
        if written.month.is_empty() {
            written.before = text;
        } else {
            written.after = text;
        }
        if self.whole_day {
            written.time = format!("{hour}:{minute}");
        } else {
            let twelve = (h + 11) % 12 + 1;
            written.time = format!("{}:{minute}", padded(&format!("{twelve:02}")));
            written.half = HALVES[h / 12].into();
        }
        Some(written)
    }

    /// For the list in Settings.
    pub fn example(&self) -> String {
        self.write("2019-08-24 14:05")
            .map(|w| w.text())
            .unwrap_or_default()
    }
}

/// A figure space in place of a zero in front.
fn padded(two: &str) -> String {
    match two.strip_prefix('0') {
        Some(rest) => format!("{FIGURE_SPACE}{rest}"),
        None => two.into(),
    }
}

/// A pattern without what's quoted in it, such as the "h" in Canadian French "HH 'h' mm".
fn unquoted(pattern: &str) -> String {
    let mut quoted = false;
    pattern
        .chars()
        .filter(|&c| {
            if c == '\'' {
                quoted = !quoted;
            }
            !quoted && c != '\''
        })
        .collect()
}

/// The order and the marks of a pattern. Years always have four digits here, and months and days
/// two, or they'd take less room now and then. `None` when it isn't one year, month and day.
fn read(pattern: &str) -> Option<Vec<Part>> {
    let mut parts: Vec<Part> = Vec::new();
    let mut mark = String::new();
    let chars: Vec<char> = unquoted(pattern).chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|&&d| d == c).count();
        i += run;
        if !(c.is_ascii_alphabetic()) {
            // Arabic patterns have invisible marks for the direction.
            if c != '\u{200E}' && c != '\u{200F}' {
                mark.extend(std::iter::repeat_n(c, run));
            }
            continue;
        }
        let part = match c {
            'y' | 'u' => Part::Year,
            // Three letters are a name.
            'M' | 'L' if run >= 3 => Part::Name,
            'M' | 'L' => Part::Month,
            // On Windows "ddd" is the name of the day, which is left out, as "EEE" is on a Mac.
            'd' if run <= 2 => Part::Day,
            _ => continue,
        };
        if !parts.is_empty() {
            parts.push(Part::Mark(std::mem::take(&mut mark)));
        }
        mark.clear();
        parts.push(part);
    }
    // "04.08.2019.", but not what goes with a word that was left out.
    let end: String = mark.chars().take_while(|c| !c.is_whitespace()).collect();
    if !end.is_empty() {
        parts.push(Part::Mark(end));
    }
    let count = |f: fn(&Part) -> bool| parts.iter().filter(|p| f(p)).count();
    let one_each = count(|p| *p == Part::Year) == 1
        && count(|p| matches!(p, Part::Month | Part::Name)) == 1
        && count(|p| *p == Part::Day) == 1;
    one_each.then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(date: &str) -> String {
        PassingFormat::new(PassingDate::System, date, "h:mm a")
            .write("2019-08-04 14:05")
            .unwrap()
            .text()
    }

    /// The system's short dates of many regions, as macOS 27 gives them. The same cases as the
    /// Mac's `PassingDateTests`.
    #[test]
    fn the_systems_order_and_marks_with_fixed_widths() {
        for (pattern, text) in [
            ("M/d/yy", "08/04/2019"),
            ("y-MM-dd", "2019-08-04"),
            ("dd/MM/y", "04/08/2019"),
            ("dd.MM.yy", "04.08.2019"),
            ("y. M. d.", "2019. 08. 04."),
            ("d.M.y", "04.08.2019"),
            ("d\u{200F}/M\u{200F}/y", "04/08/2019"),
            ("dd.MM.y.", "04.08.2019."),
            ("d.MM.yy 'г'.", "04.08.2019"),
            ("d MMM y", "04 Aug 2019"),
            ("EEE d/M/y", "04/08/2019"),
            // Not a whole date.
            ("", "2019-08-04"),
            ("M/yy", "2019-08-04"),
            ("d/M/y d", "2019-08-04"),
        ] {
            assert_eq!(written(pattern), text, "{pattern}");
        }
    }

    /// Windows' own short dates (`LOCALE_SSHORTDATE`), including ones someone made up.
    #[test]
    fn windows_patterns() {
        for (pattern, text) in [
            ("M/d/yyyy", "08/04/2019"),
            ("yyyy-MM-dd", "2019-08-04"),
            ("dd-MMM-yy", "04-Aug-2019"),
            ("ddd, M/d/yyyy", "08/04/2019"),
            ("yyyy/MM/dd", "2019/08/04"),
            ("d. M. yyyy", "04. 08. 2019"),
            ("gg y/M/d", "2019/08/04"),
            ("dddd d MMMM yyyy", "04 Aug 2019"),
        ] {
            assert_eq!(written(pattern), text, "{pattern}");
        }
    }

    #[test]
    fn the_time_follows_the_systems_clock() {
        let time = |stamp: &str, pattern: &str| {
            let w = PassingFormat::new(PassingDate::Iso, "", pattern)
                .write(&format!("2019-08-24 {stamp}"))
                .unwrap();
            [w.time, w.half]
        };
        let pair = |a: &str, b: &str| [a.to_string(), b.to_string()];
        assert_eq!(time("14:05", "HH:mm"), pair("14:05", ""));
        assert_eq!(time("04:05", "H:mm"), pair("04:05", ""));
        assert_eq!(time("14:05", "h:mm a"), pair("\u{2007}2:05", "PM"));
        assert_eq!(time("00:30", "a h:mm"), pair("12:30", "AM"));
        assert_eq!(time("12:30", "h:mm a"), pair("12:30", "PM"));
        // Windows.
        assert_eq!(time("14:05", "h:mm tt"), pair("\u{2007}2:05", "PM"));
        assert_eq!(time("09:05", "tt hh:mm"), pair("\u{2007}9:05", "AM"));
        assert_eq!(time("14:05", "HH 'h' mm"), pair("14:05", ""));
        let iso = PassingFormat::new(PassingDate::Iso, "", "");
        assert_eq!(iso.write("yesterday"), None);
        assert_eq!(iso.write(""), None, "a photo without a date");
        assert_eq!(iso.write("2019-13-01 10:00"), None);
    }

    #[test]
    fn the_list_in_settings() {
        let examples = [
            PassingDate::Iso,
            PassingDate::MonthFirst,
            PassingDate::DayFirst,
        ]
        .map(|s| PassingFormat::new(s, "", "").example());
        assert_eq!(examples, ["2019-08-24", "Aug 24, 2019", "24 Aug 2019"]);
    }

    /// The point of it all: no part of a date changes its number of characters, digits stay
    /// digits (or figure spaces), and everything else stays the same.
    #[test]
    fn everything_stays_where_it_is() {
        let shape = |s: &str| -> String {
            s.chars()
                .map(|c| {
                    if c.is_ascii_digit() || c == FIGURE_SPACE {
                        '0'
                    } else {
                        c
                    }
                })
                .collect()
        };
        for style in [
            PassingDate::System,
            PassingDate::Iso,
            PassingDate::MonthFirst,
            PassingDate::DayFirst,
        ] {
            for (date, time) in [
                ("M/d/yy", "h:mm a"),
                ("d.M.y", "HH:mm"),
                ("dd-MMM-yy", "h:mm tt"),
            ] {
                let format = PassingFormat::new(style, date, time);
                let mut shapes = std::collections::HashSet::new();
                for month in 1..=12 {
                    for day in [1, 9, 10, 28] {
                        for hour in [0, 9, 10, 11, 12, 13, 23] {
                            let stamp =
                                format!("{}-{month:02}-{day:02} {hour:02}:11", 1999 + month);
                            let w = format.write(&stamp).unwrap();
                            assert!(MONTHS.contains(&w.month.as_str()) || w.month.is_empty());
                            assert!(HALVES.contains(&w.half.as_str()) || w.half.is_empty());
                            shapes.insert([shape(&w.before), shape(&w.after), shape(&w.time)]);
                        }
                    }
                }
                assert_eq!(shapes.len(), 1, "{style:?} {date} {shapes:?}");
            }
        }
    }
}
