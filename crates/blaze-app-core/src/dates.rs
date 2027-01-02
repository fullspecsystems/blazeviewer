//! Dates in a list of photos (task #267): what someone means by "2019-08", and which photo that
//! leads to.
//!
//! Finding and going are apart on purpose. A date is only the first thing to look for: names and
//! captions can be the next (task #205), and land on a photo the same way.
//!
//! Times are seconds since 1970. A span is a from and a to, without the to itself.

use std::time::{Duration, Instant};

const DAY: i64 = 86_400;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub type Span = (i64, i64);

/// The year, month and day that many days after 1970 began. Howard Hinnant's `civil_from_days`:
/// years start in March, so a leap day comes last.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, day) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let d = day - (153 * month + 2) / 5 + 1;
    let m = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + i64::from(m <= 2), m, d)
}

/// The other way. The month may be 13, for the January after.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let (y, m) = (y + (m - 1).div_euclid(12), (m - 1).rem_euclid(12) + 1);
    let y = y - i64::from(m <= 2);
    let (era, year) = (y.div_euclid(400), y.rem_euclid(400));
    let day = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468
}

/// How many seconds the clock here is ahead of UTC at that time, with its summer time. 0 when the system doesn't know.
#[cfg(unix)]
pub fn local_offset(utc: i64) -> i64 {
    // SAFETY: a plain structure for which all zeros is a value, and two references that outlive the call.
    unsafe {
        let mut out: libc::tm = std::mem::zeroed();
        let at = utc as libc::time_t;
        match libc::localtime_r(&at, &mut out).is_null() {
            true => 0,
            false => out.tm_gmtoff as i64,
        }
    }
}

#[cfg(windows)]
pub fn local_offset(utc: i64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };
    const SINCE_1601: i64 = 11_644_473_600;
    const TICKS: i64 = 10_000_000;
    let ticks = ((utc + SINCE_1601).max(0) * TICKS) as u64;
    let at = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut there, mut here, mut local) = (
        SYSTEMTIME::default(),
        SYSTEMTIME::default(),
        FILETIME::default(),
    );
    // SAFETY: structures of the right kind that outlive the calls.
    let known = unsafe {
        FileTimeToSystemTime(&at, &mut there).is_ok()
            && SystemTimeToTzSpecificLocalTime(None, &there, &mut here).is_ok()
            && SystemTimeToFileTime(&here, &mut local).is_ok()
    };
    let local = i64::from(local.dwHighDateTime) << 32 | i64::from(local.dwLowDateTime);
    match known {
        true => (local - ticks as i64) / TICKS,
        false => 0,
    }
}

/// "2025-08-07 08:12", from a time on the local clock. Short enough for the label of a thumbnail,
/// and it reads the same everywhere.
pub fn stamp(local: i64) -> String {
    let (y, m, d) = civil(local.div_euclid(DAY));
    let secs = local.rem_euclid(DAY);
    let (hours, minutes) = (secs / 3600, secs / 60 % 60);
    format!("{y:04}-{m:02}-{d:02} {hours:02}:{minutes:02}")
}

/// "March 3, 1998".
pub fn day(local: i64) -> String {
    let (y, m, d) = civil(local.div_euclid(DAY));
    format!("{} {d}, {y}", MONTHS[(m as usize - 1) % 12])
}

pub fn year_of(local: i64) -> i64 {
    civil(local.div_euclid(DAY)).0
}

/// Some days in a row, such as a month, or a time of one day, with what people call them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct When {
    from: i64,
    to: i64,
    /// US English, for a message.
    pub text: String,
    /// It's one minute of a day. Then the closest photo is what someone wants: there's hardly ever one
    /// from that very minute.
    pub moment: bool,
}

/// A time of day, or a part of it: from and to in seconds since midnight, and how it's said after
/// the day.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Clock {
    from: i64,
    to: i64,
    text: String,
}

/// The parts of a day, in hours.
const PARTS: [(&str, i64, i64); 4] = [
    ("morning", 5, 12),
    ("afternoon", 12, 17),
    ("evening", 17, 21),
    ("night", 21, 24),
];

impl Clock {
    /// `half` is the a or p after a time on a twelve hour clock.
    fn at(hour: i64, minute: i64, half: Option<char>) -> Option<Self> {
        let hour = match half {
            None => hour,
            Some(_) if !(1..=12).contains(&hour) => return None,
            Some('a') => hour % 12,
            Some(_) => hour % 12 + 12,
        };
        if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
            return None;
        }
        let from = 3600 * hour + 60 * minute;
        let (twelve, half) = ((hour + 11) % 12 + 1, if hour < 12 { "AM" } else { "PM" });
        Some(Self {
            from,
            to: from + 60,
            text: format!(" at {twelve}:{minute:02} {half}"),
        })
    }

    fn word(word: &str) -> Option<Self> {
        if word == "noon" {
            return Self::at(12, 0, None);
        }
        let &(name, from, to) = PARTS.iter().find(|p| p.0 == word)?;
        Some(Self {
            from: 3600 * from,
            to: 3600 * to,
            text: format!(", {name}"),
        })
    }
}

/// Spring starts in March and winter in December, as on the northern half of the earth.
const SEASONS: [&str; 4] = ["Spring", "Summer", "Fall", "Winter"];

/// Days that people remember photos by, with how they're typed.
const HOLIDAYS: [(&str, i64, i64); 11] = [
    ("christmas", 12, 25),
    ("xmas", 12, 25),
    ("christmas eve", 12, 24),
    ("new years", 1, 1),
    ("new year", 1, 1),
    ("new years eve", 12, 31),
    ("halloween", 10, 31),
    ("valentines", 2, 14),
    ("valentine", 2, 14),
    ("canada", 7, 1),
    ("boxing", 12, 26),
];

/// English, French and Spanish. Any longer form of these counts.
const MONTH_WORDS: [(&str, i64); 25] = [
    ("jan", 1),
    ("ene", 1),
    ("feb", 2),
    ("fév", 2),
    ("fev", 2),
    ("mar", 3),
    ("apr", 4),
    ("avr", 4),
    ("abr", 4),
    ("may", 5),
    ("mai", 5),
    ("jun", 6),
    ("juin", 6),
    ("jul", 7),
    ("juil", 7),
    ("aug", 8),
    ("août", 8),
    ("aout", 8),
    ("ago", 8),
    ("sep", 9),
    ("oct", 10),
    ("nov", 11),
    ("dec", 12),
    ("déc", 12),
    ("dic", 12),
];

const WEEKDAYS: [&str; 19] = [
    "mon", "tue", "wed", "thu", "fri", "sat", "sun", "lun", "mardi", "martes", "mer", "mié", "mie",
    "jeu", "jue", "ven", "vie", "sam", "dim",
];

const FILLERS: [&str; 16] = [
    "the", "of", "in", "on", "at", "à", "and", "a", "day", "de", "du", "del", "le", "la", "el", "s",
];

/// A number someone typed, and whether it can only be a year: `'19`, `19年`.
#[derive(Debug, Clone, Copy)]
struct Number {
    n: i64,
    digits: usize,
    year: bool,
}

impl Number {
    fn is_year(&self) -> bool {
        self.year || self.n > 31
    }
}

impl When {
    fn day(y: i64, m: i64, d: i64) -> Option<Self> {
        let from = days(y, m, d);
        // The 30th of February comes out as the 1st or 2nd of March.
        let real = (1..=12).contains(&m) && (1..=31).contains(&d) && civil(from) == (y, m, d);
        real.then(|| Self {
            moment: false,
            from: from * DAY,
            to: (from + 1) * DAY,
            text: format!("{} {d}, {y}", MONTHS[m as usize - 1]),
        })
    }

    fn month(y: i64, m: i64) -> Option<Self> {
        (1..=12).contains(&m).then(|| Self {
            moment: false,
            from: days(y, m, 1) * DAY,
            to: days(y, m + 1, 1) * DAY,
            text: format!("{} {y}", MONTHS[m as usize - 1]),
        })
    }

    fn year(y: i64) -> Self {
        Self {
            moment: false,
            from: days(y, 1, 1) * DAY,
            to: days(y + 1, 1, 1) * DAY,
            text: y.to_string(),
        }
    }

    fn season(y: i64, i: usize) -> Self {
        let m = 3 + 3 * i as i64;
        Self {
            moment: false,
            from: days(y, m, 1) * DAY,
            to: days(y, m + 3, 1) * DAY,
            text: format!("{} {y}", SEASONS[i]),
        }
    }

    /// What someone typed, on a day whose clock says `now`. Whole years, months and seasons as well
    /// as days: "2019", "Aug 2019", "8/24/19", "24 août 2019", "summer 2019", "last christmas",
    /// "2 years ago", "2019年8月". Without a year it's the latest one that has come, because photos are
    /// from the past.
    ///
    /// The rules for days are those of the owner's own `parseDate` (@jdlien/validator-utils): a month
    /// comes before its day unless it can't.
    ///
    /// A time goes with a day: "aug 24 2019 3pm", "yesterday evening". On its own it's of the day
    /// `here`, which is when the photo on screen was taken.
    pub fn parse(text: &str, now: i64, here: Option<i64>) -> Option<Self> {
        let (numbers, words, clock) = read(text)?;
        let when = match (&clock, here) {
            (Some(_), Some(here)) if numbers.is_empty() && words.is_empty() => {
                let (y, m, d) = civil(here.div_euclid(DAY));
                Self::day(y, m, d)?
            }
            // Last night.
            (Some(_), _) if numbers.is_empty() && matches!(&*words, [last] if last == "last") => {
                let (y, m, d) = civil(now.div_euclid(DAY) - 1);
                Self::day(y, m, d)?
            }
            _ => Self::understand(&numbers, &words, now)?,
        };
        // Nobody took a photo before that.
        if when.from < days(1800, 1, 1) * DAY {
            return None;
        }
        let Some(clock) = clock else {
            return Some(when);
        };
        // Not every day of a month at three.
        (when.to - when.from == DAY).then(|| Self {
            from: when.from + clock.from,
            to: when.from + clock.to,
            text: when.text + &clock.text,
            moment: clock.to - clock.from == 60,
        })
    }

    fn understand(numbers: &[Number], words: &[String], now: i64) -> Option<Self> {
        let today = now.div_euclid(DAY);
        let (this_year, this_month, _) = civil(today);
        let full = |n: Number| match n.n {
            y if n.digits > 2 => y,
            y if 2000 + y <= this_year => 2000 + y,
            y => 1900 + y,
        };
        let last = words
            .first()
            .is_some_and(|w| w == "last" || w == "previous");
        // The latest that has begun, or with "last" the one before if that's still going on.
        let latest = |of: &dyn Fn(i64) -> Option<Self>| {
            let midnight = today * DAY;
            let begun = |w: &Self| w.from <= midnight && !(last && midnight < w.to);
            // Eight years back there's a February 29 for sure, even around 1900.
            (0..=8).filter_map(|back| of(this_year - back)).find(begun)
        };
        let words: Vec<_> = words.iter().map(|w| &**w).collect();
        let phrase = words[usize::from(last)..].join(" ");
        let month = MONTH_WORDS.iter().find(|(m, _)| phrase.starts_with(m));
        let month = month.map(|&(_, m)| m);
        let year = || match *numbers {
            [] => Some(None),
            [n] if n.is_year() || n.digits == 2 => Some(Some(full(n))),
            _ => None,
        };

        match (&*phrase, numbers) {
            ("", []) => return None,
            ("today" | "now", []) => {
                let (y, m, d) = civil(today);
                return Self::day(y, m, d);
            }
            ("yesterday", []) => {
                let (y, m, d) = civil(today - 1);
                return Self::day(y, m, d);
            }
            ("year", []) if last => return Some(Self::year(this_year - 1)),
            ("this year", []) => return Some(Self::year(this_year)),
            ("month", []) if last => {
                let (y, m, _) = civil(days(this_year, this_month - 1, 1));
                return Self::month(y, m);
            }
            ("this month", []) => return Self::month(this_year, this_month),
            _ => {}
        }
        if let [unit, "ago"] | [_, unit, "ago"] = *words.as_slice() {
            let n = match (numbers, words.len()) {
                ([n], 2) => n.n,
                ([], 2) => 1,
                ([], 3) => 1 + COUNT.iter().position(|w| *w == words[0])? as i64,
                _ => return None,
            };
            if !(0..=1000).contains(&n) {
                return None;
            }
            let (y, m, d) = match unit.trim_end_matches('s') {
                "day" => civil(today - n),
                "week" => civil(today - 7 * n),
                "month" => {
                    let (y, m, _) = civil(days(this_year, this_month - n, 1));
                    return Self::month(y, m);
                }
                "year" => return Self::month(this_year - n, this_month),
                _ => return None,
            };
            return Self::day(y, m, d);
        }
        let name = phrase.strip_prefix("this ").unwrap_or(&phrase);
        let season = match name {
            "spring" => Some(0),
            "summer" => Some(1),
            "fall" | "autumn" => Some(2),
            "winter" => Some(3),
            _ => None,
        };
        if let Some(i) = season {
            return match year()? {
                Some(y) => Some(Self::season(y, i)),
                None => latest(&|y| Some(Self::season(y, i))),
            };
        }
        if let Some(&(_, m, d)) = HOLIDAYS.iter().find(|h| h.0 == name) {
            return match year()? {
                Some(y) => Self::day(y, m, d),
                None => latest(&|y| Self::day(y, m, d)),
            };
        }
        if let Some(m) = month {
            // One word, or it's something else that only starts like a month.
            if phrase.contains(' ') {
                return None;
            }
            return match *numbers {
                [] => latest(&|y| Self::month(y, m)),
                [n] if n.is_year() => Self::month(full(n), m),
                [d] => latest(&|y| Self::day(y, m, d.n)),
                [y, d] if y.is_year() => Self::day(full(y), m, d.n),
                [d, y] => Self::day(full(y), m, d.n),
                _ => None,
            };
        }
        if !phrase.is_empty() || last {
            return None;
        }
        match *numbers {
            [n] if n.digits == 8 => Self::day(n.n / 10_000, n.n / 100 % 100, n.n % 100),
            [n] if n.digits == 6 => {
                let (y, rest) = (n.n / 100, n.n % 100);
                if (1800..=this_year).contains(&y) {
                    return Self::month(y, rest);
                }
                let y = Number {
                    n: n.n / 10_000,
                    digits: 2,
                    year: true,
                };
                Self::day(full(y), n.n / 100 % 100, rest)
            }
            [y] if y.year || y.digits == 4 => Some(Self::year(full(y))),
            [y, m] if y.is_year() => Self::month(full(y), m.n),
            [m, y] if y.is_year() => Self::month(full(y), m.n),
            [d, m] if d.n > 12 => latest(&|y| Self::day(y, m.n, d.n)),
            [m, d] => latest(&|y| Self::day(y, m.n, d.n)),
            [y, m, d] if y.is_year() => Self::day(full(y), m.n, d.n),
            [d, m, y] if d.n > 12 => Self::day(full(y), m.n, d.n),
            [m, d, y] => Self::day(full(y), m.n, d.n),
            _ => None,
        }
    }

    /// The month a time on the local clock is in.
    pub fn month_of(local: i64) -> Self {
        let (y, m, _) = civil(local.div_euclid(DAY));
        Self::month(y, m).expect("a month of the calendar")
    }

    /// From its first second to its last, on the local clock.
    pub fn span(&self) -> Span {
        (self.from, self.to)
    }
}

const COUNT: [&str; 12] = [
    "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
    "twelve",
];

/// The numbers, the words and the time of day in `text`, without what says nothing: the weekday,
/// "the" and "of". `None` when a number is too long to be one, or a time isn't any.
fn read(text: &str) -> Option<(Vec<Number>, Vec<String>, Option<Clock>)> {
    let text: Vec<char> = text.to_lowercase().replace('’', "'").chars().collect();
    let (mut numbers, mut words, mut clock) = (Vec::new(), Vec::new(), None);
    let mut i = 0;
    let run = |from: usize, is: &dyn Fn(char) -> bool| {
        text[from..].iter().take_while(|&&c| is(c)).count()
    };
    while i < text.len() {
        let c = text[i];
        if c.is_ascii_digit() {
            let digits = run(i, &|c| c.is_ascii_digit());
            let n = text[i..i + digits].iter().collect::<String>();
            let quoted = i > 0 && text[i - 1] == '\'' && digits == 2;
            i += digits;
            // 14:05, 14:05:09, 2:05 pm, 2pm, 2p, 14h, 14h05. Not the 3a of 3 août.
            let colon = matches!(text.get(i), Some(':' | 'h')) && digits <= 2;
            let mut end = i;
            let mut minute = 0;
            if colon {
                let two = run(i + 1, &|c| c.is_ascii_digit());
                if two > 0 || text[i] == 'h' {
                    let m = text[i + 1..i + 1 + two].iter().collect::<String>();
                    minute = if two == 0 { 0 } else { m.parse().ok()? };
                    end = i + 1 + two;
                    end += run(end, &|c| c == ':' || c.is_ascii_digit()); // seconds
                }
            }
            let space = run(end, &char::is_whitespace);
            let half = text
                .get(end + space)
                .copied()
                .filter(|c| matches!(c, 'a' | 'p'));
            let after = &text[(end + space + 1).min(text.len())..];
            let dotted = after
                .iter()
                .filter(|c| **c != '.')
                .take(2)
                .collect::<Vec<_>>();
            let half = half.filter(|_| match dotted.as_slice() {
                [] => true,
                [c, ..] if !c.is_alphanumeric() => true,
                [&'m', rest @ ..] => rest.first().is_none_or(|c| !c.is_alphanumeric()),
                _ => false,
            });
            if digits <= 2 && (end > i || half.is_some()) {
                if half.is_some() {
                    end += space + 1;
                    end += run(end, &|c| c == '.' || c == 'm');
                }
                if clock.is_some() {
                    return None;
                }
                clock = Some(Clock::at(n.parse().ok()?, minute, half)?);
                i = end;
                continue;
            }
            let space = run(i, &char::is_whitespace);
            let unit = text.get(i + space);
            let year = quoted || matches!(unit, Some('年' | '년'));
            if matches!(unit, Some('年' | '년' | '月' | '월' | '日' | '일')) {
                i += space + 1;
            }
            numbers.push(Number {
                n: n.parse().ok().filter(|_| digits <= 8)?,
                digits,
                year,
            });
        } else if c.is_alphabetic() {
            let letters = run(i, &|c| c.is_alphabetic() || c == '\'');
            let word: String = text[i..i + letters]
                .iter()
                .filter(|c| **c != '\'')
                .collect();
            let after_number = i > 0 && text[i - 1].is_ascii_digit();
            i += letters;
            let ordinal = after_number && matches!(&*word, "st" | "nd" | "rd" | "th" | "er");
            let time = after_number && word == "t";
            if let (Some(part), None) = (Clock::word(&word), &clock) {
                clock = Some(part);
                continue;
            }
            // "mar" is March, "mardi" and "martes" are Tuesdays.
            let weekday =
                WEEKDAYS.iter().any(|d| word.starts_with(d)) && !word.starts_with("month");
            if !(ordinal || time || weekday || FILLERS.contains(&&*word)) {
                words.push(word);
            }
        } else {
            i += 1;
        }
    }
    Some((numbers, words, clock))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The first photo in the list from then. Going on from there leads through all the others,
    /// whichever way the list is sorted.
    Here(usize),
    /// There are none. This one is closest in time.
    Nearest(usize),
}

/// Look for photos from `span`. `taken` is when each photo in the list was taken, if that's known.
pub fn find(taken: impl Iterator<Item = Option<i64>>, (from, to): Span) -> Option<Found> {
    let mut nearest: Option<(i64, usize)> = None;
    for (i, taken) in taken.enumerate() {
        let Some(t) = taken else {
            continue;
        };
        let away = (from - t).max(t - (to - 1)).max(0);
        if away == 0 {
            return Some(Found::Here(i));
        }
        if nearest.is_none_or(|(least, _)| away < least) {
            nearest = Some((away, i));
        }
    }
    nearest.map(|(_, i)| Found::Nearest(i))
}

/// The newest photo. Of several from the same second, the one furthest to the end where the newest
/// are.
pub fn newest(taken: impl Iterator<Item = Option<i64>>, newest_first: bool) -> Option<usize> {
    let dated = taken.enumerate().filter_map(|(i, t)| Some((t?, i)));
    let key = |&(t, i): &(i64, usize)| (t, if newest_first { usize::MAX - i } else { i });
    dated.max_by_key(key).map(|(_, i)| i)
}

/// The oldest one. Of several from the same second, the one furthest to the end where the oldest are.
pub fn oldest(taken: impl Iterator<Item = Option<i64>>, newest_first: bool) -> Option<usize> {
    let dated = taken.enumerate().filter_map(|(i, t)| Some((t?, i)));
    let key = |&(t, i): &(i64, usize)| (t, if newest_first { usize::MAX - i } else { i });
    dated.min_by_key(key).map(|(_, i)| i)
}

/// The first photo of the next month in the list, or of the one before. A month without photos isn't
/// in the list, and photos without a date are passed over.
///
/// `month` numbers the month each photo is from. `newest_first` is how the list is sorted, if it is.
/// Even then the days needn't run in order: someone who flies west has the same evening twice.
pub fn step_month(
    len: usize,
    at: usize,
    forward: bool,
    newest_first: Option<bool>,
    month: impl Fn(usize) -> Option<i64>,
) -> Option<usize> {
    let here = month(at);
    let beyond = |&i: &usize| match (month(i), here, newest_first) {
        (Some(m), Some(h), Some(newest_first)) if forward == newest_first => m < h,
        (Some(m), Some(h), Some(_)) => m > h,
        (Some(m), Some(h), None) => m != h,
        (m, _, _) => m.is_some(),
    };
    if forward {
        return (at + 1..len).find(beyond);
    }
    let last = (0..at).rev().find(beyond)?;
    let theirs = |&i: &usize| month(i) == month(last);
    match newest_first {
        Some(_) => (0..=last).find(theirs),
        None => (0..=last).rev().take_while(theirs).last(),
    }
}

/// A number for the month a local time is in. The next month's is one more.
pub fn month_number(local: i64) -> i64 {
    let (y, m, _) = civil(local.div_euclid(DAY));
    12 * y + m - 1
}

/// Whether two clocks can disagree about which side of an edge of `span` a time is on.
pub fn near_an_edge(local: i64, (from, to): Span) -> bool {
    // The clocks of the world are at most 26 hours apart, and summer time comes on top.
    let near = |edge: i64| (local - edge).abs() <= 30 * 3600;
    near(from) || near(to)
}

/// "Rome time", for `Europe/Rome`.
pub fn clock_name(zone: &str) -> String {
    let city = zone.rsplit('/').next().unwrap_or(zone);
    format!("{} time", city.replace('_', " "))
}

/// Whether someone is moving really fast, for the dates going by (tasks #268 and #274): too fast to see
/// more of a photo than that it was there.
#[derive(Default)]
pub struct Passing {
    seen: Option<usize>,
    /// When the last few photos came up, latest first.
    changes: [Option<Instant>; Passing::STEPS + 1],
    /// Since when they've come that fast.
    fast_since: Option<Instant>,
    /// The date stays up until then.
    pub until: Option<Instant>,
    /// One of them had a date. Until then there's nothing to show.
    pub dated: bool,
}

impl Passing {
    /// The pace is that of the last few steps. One photo that takes longer to load changes little.
    const STEPS: usize = 4;
    /// Photos a second that bring the date up (the owner, 2026-12-24: "more than 7 photos a second or
    /// something like that"; it was annoying while paging).
    const FAST: f64 = 7.0;
    /// And that keep it there, so it doesn't come and go at the limit.
    const STILL_FAST: f64 = 5.0;
    /// How long it has to go on. A few quick taps aren't enough.
    const LASTING: Duration = Duration::from_millis(400);
    /// How long the date stays after the last fast step.
    const LINGER: Duration = Duration::from_secs(1);

    /// `item` is on screen. Whether a key is held, tapped, or slides rush by makes no difference.
    pub fn look(&mut self, item: Option<usize>, now: Instant) {
        if self.seen == item {
            return;
        }
        self.seen = item;
        self.changes.rotate_right(1);
        self.changes[0] = Some(now);
        let up = self.is_up(now);
        let pace = if up { Self::STILL_FAST } else { Self::FAST };
        let took = self.changes[Self::STEPS].map(|t| now.saturating_duration_since(t));
        if took.is_none_or(|t| t.as_secs_f64() * pace >= Self::STEPS as f64) {
            self.fast_since = None;
            return;
        }
        let since = *self.fast_since.get_or_insert(now);
        if up || now.saturating_duration_since(since) >= Self::LASTING {
            self.until = Some(now + Self::LINGER);
        }
    }

    /// The photo on screen has a date, or it doesn't.
    pub fn note(&mut self, date: bool, now: Instant) {
        self.dated = self.is_up(now) && (self.dated || date);
    }

    pub fn is_up(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Wednesday: 2026-12-23, half past one.
    const NOW: i64 = 1_798_032_600;

    fn when(text: &str) -> When {
        When::parse(text, NOW, None).unwrap_or_else(|| panic!("{text}"))
    }

    fn at(text: &str) -> i64 {
        when(text).span().0
    }

    #[test]
    fn a_stamp_is_the_date_and_time_in_short() {
        for (at, text) in [
            (0, "1970-01-01 00:00"),
            (-1, "1969-12-31 23:59"),
            (951_782_399, "2000-02-28 23:59"),
            (951_782_400, "2000-02-29 00:00"),
            (1_709_251_199, "2024-02-29 23:59"),
            (1_754_554_320, "2025-08-07 08:12"),
            (4_107_542_400, "2100-03-01 00:00"),
            (-2_208_988_800, "1900-01-01 00:00"),
        ] {
            assert_eq!(stamp(at), text);
        }
    }

    #[test]
    fn days_go_there_and_back() {
        for n in (-400_000..400_000).step_by(17) {
            let (y, m, d) = civil(n);
            assert_eq!(days(y, m, d), n);
        }
    }

    #[test]
    fn people_write_dates_in_many_ways() {
        assert_eq!(stamp(NOW), "2026-12-23 13:30");
        for (text, means) in [
            ("2019", "2019"),
            (" '19 ", "2019"),
            ("2019-08", "August 2019"),
            ("2019/8", "August 2019"),
            ("8/2019", "August 2019"),
            ("8/85", "August 1985"),
            ("201908", "August 2019"),
            ("aug 2019", "August 2019"),
            ("2019 AUGUST", "August 2019"),
            ("aug '24", "August 2024"),
            ("Sept 2019", "September 2019"),
            ("May of 2019", "May 2019"),
            ("August", "August 2026"),
            ("last december", "December 2025"),
            ("décembre 2019", "December 2019"),
            ("juin 2019", "June 2019"),
            ("juillet 2019", "July 2019"),
            ("agosto de 2019", "August 2019"),
            ("2019年8月", "August 2019"),
            ("19年8月", "August 2019"),
            ("2019-08-24", "August 24, 2019"),
            ("August 24, 2019", "August 24, 2019"),
            ("Saturday 24 Aug. 2019", "August 24, 2019"),
            ("le mardi 3 mars 2019", "March 3, 2019"),
            ("aug 3rd, 2019", "August 3, 2019"),
            ("the 1st of may 2019", "May 1, 2019"),
            ("24/8/2019", "August 24, 2019"),
            ("8/24/19", "August 24, 2019"),
            ("24/8/05", "August 24, 2005"),
            ("7/8/2019", "July 8, 2019"),
            ("2024-02-29", "February 29, 2024"),
            ("Aug 24", "August 24, 2026"),
            ("dec 31", "December 31, 2025"),
            ("feb 29", "February 29, 2024"),
            ("today", "December 23, 2026"),
            ("yesterday", "December 22, 2026"),
            ("3 days ago", "December 20, 2026"),
            ("a week ago", "December 16, 2026"),
            ("2 years ago", "December 2024"),
            ("two years ago", "December 2024"),
            ("a year ago", "December 2025"),
            ("12 months ago", "December 2025"),
            ("last month", "November 2026"),
            ("last year", "2025"),
            ("summer 2019", "Summer 2019"),
            ("summer of '19", "Summer 2019"),
            ("last summer", "Summer 2026"),
            ("winter", "Winter 2026"),
            ("last winter", "Winter 2025"),
            ("christmas 2019", "December 25, 2019"),
            ("last christmas", "December 25, 2025"),
            ("Christmas", "December 25, 2025"),
            ("new year’s eve 2019", "December 31, 2019"),
            ("halloween", "October 31, 2026"),
            ("Canada Day 2017", "July 1, 2017"),
        ] {
            let when = When::parse(text, NOW, None).map(|w| w.text);
            assert_eq!(when.as_deref(), Some(means), "{text}");
        }
        for text in [
            "",
            "-",
            "19",
            "0019",
            "1234",
            "last",
            "rome",
            "2019-13",
            "2019-00",
            "2019-02-30",
            "2023-02-29",
            "13/13/2019",
            "2019-08-24-01",
            "rome 2019",
            "2019 aug sep",
            "5000 years ago",
            "13:30",
            "aug 2019 3pm",
            "2019-08-24 25:00",
            "2019-08-24 13 pm",
            "2019-08-24 3pm 4pm",
            "٢٠١٩",
            "99999999999999999999",
        ] {
            assert_eq!(When::parse(text, NOW, None), None, "{text}");
        }
    }

    /// The owner's idea: a time as well, without getting in the way of a date.
    #[test]
    fn a_time_goes_with_a_day() {
        // The photo on screen is from the first of May, at ten to nine in the evening.
        let here = Some(at("2019-05-01") + 20 * 3600 + 50 * 60);
        for (text, means, from, minutes) in [
            (
                "2019-08-24 14:05",
                "August 24, 2019 at 2:05 PM",
                "2019-08-24 14:05",
                1,
            ),
            (
                "2019-08-24T14:05:09",
                "August 24, 2019 at 2:05 PM",
                "2019-08-24 14:05",
                1,
            ),
            (
                "aug 24 2019 3pm",
                "August 24, 2019 at 3:00 PM",
                "2019-08-24 15:00",
                1,
            ),
            (
                "3 p.m. on august 24, 2019",
                "August 24, 2019 at 3:00 PM",
                "2019-08-24 15:00",
                1,
            ),
            (
                "8/24/19 2:05p",
                "August 24, 2019 at 2:05 PM",
                "2019-08-24 14:05",
                1,
            ),
            (
                "24 août 2019, 14h05",
                "August 24, 2019 at 2:05 PM",
                "2019-08-24 14:05",
                1,
            ),
            (
                "le 3 août 2019 à 14h",
                "August 3, 2019 at 2:00 PM",
                "2019-08-03 14:00",
                1,
            ),
            (
                "aug 24 2019 12 am",
                "August 24, 2019 at 12:00 AM",
                "2019-08-24 00:00",
                1,
            ),
            (
                "aug 24 2019 noon",
                "August 24, 2019 at 12:00 PM",
                "2019-08-24 12:00",
                1,
            ),
            (
                "2001-04-20 4:00p",
                "April 20, 2001 at 4:00 PM",
                "2001-04-20 16:00",
                1,
            ),
            (
                "yesterday 9:30 pm",
                "December 22, 2026 at 9:30 PM",
                "2026-12-22 21:30",
                1,
            ),
            (
                "christmas morning",
                "December 25, 2025, morning",
                "2025-12-25 05:00",
                420,
            ),
            (
                "the evening of 2019-08-24",
                "August 24, 2019, evening",
                "2019-08-24 17:00",
                240,
            ),
            (
                "last night",
                "December 22, 2026, night",
                "2026-12-22 21:00",
                180,
            ),
            ("3pm", "May 1, 2019 at 3:00 PM", "2019-05-01 15:00", 1),
            ("morning", "May 1, 2019, morning", "2019-05-01 05:00", 420),
        ] {
            let when = When::parse(text, NOW, here).unwrap_or_else(|| panic!("{text}"));
            let (a, b) = when.span();
            assert_eq!((&*when.text, &*stamp(a)), (means, from), "{text}");
            assert_eq!((b - a, when.moment), (60 * minutes, minutes == 1), "{text}");
        }
        assert!(!when("aug 3 2019").moment && !when("3 août 2019").moment);
    }

    /// The owner's own parser, whose rules these are (@jdlien/validator-utils), and its tests. Years
    /// are never in the future here.
    #[test]
    fn days_are_read_as_the_owners_parser_reads_them() {
        for (text, y, m, d) in [
            ("2019-01-01", 2019, 1, 1),
            ("1/2/3", 2003, 1, 2),
            ("2000-2-1", 2000, 2, 1),
            ("Jan 5 2000", 2000, 1, 5),
            ("5 Jan 99", 1999, 1, 5),
            ("3 30 05", 2005, 3, 30),
            ("3 05 30", 1930, 3, 5),
            ("jan/5/30", 1930, 1, 5),
            ("jan/2005/10", 2005, 1, 10),
            ("30 2001 Jan", 2001, 1, 30),
            ("Jan 30, 2001", 2001, 1, 30),
            ("010203", 2001, 2, 3),
            ("20010203", 2001, 2, 3),
            ("1 2 '02", 2002, 1, 2),
            ("'01 2 03", 2001, 2, 3),
            ("Feb 40 5", 1940, 2, 5),
            ("02-03", 2026, 2, 3),
            ("Jan-06", 2026, 1, 6),
            ("12-30", 2025, 12, 30),
            ("Saturday 30 Jan 2001", 2001, 1, 30),
            ("30 Jan 2001 Mon", 2001, 1, 30),
            ("25 12 2022", 2022, 12, 25),
            ("25-12-23", 2023, 12, 25),
            ("85-01-02", 1985, 1, 2),
            ("2024年1月15日", 2024, 1, 15),
            ("24年1月5日", 2024, 1, 5),
            ("2024년 1월 15일", 2024, 1, 15),
            ("2024 年 1 月 15 日", 2024, 1, 15),
            ("2024年1月15", 2024, 1, 15),
        ] {
            assert_eq!(When::parse(text, NOW, None), When::day(y, m, d), "{text}");
        }
    }

    #[test]
    fn nothing_someone_types_can_break_it() {
        let mut seed = 7_u64;
        let mut rnd = |n: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let bits = [
            "2019",
            "19",
            "'",
            "’",
            "-",
            "/",
            " ",
            ".",
            ":",
            "0",
            "8",
            "31",
            "99",
            "99999999",
            "aug",
            "last",
            "ago",
            "years",
            "month",
            "summer",
            "christmas",
            "年",
            "月",
            "日",
            "é",
            "am",
            "p",
            "t",
            "th",
            "🎄",
        ];
        for _ in 0..200_000 {
            let text: String = (0..rnd(8)).map(|_| bits[rnd(bits.len())]).collect();
            if let Some(w) = When::parse(&text, NOW, None) {
                assert!(w.from < w.to && !w.text.is_empty(), "{text}");
                assert!(
                    w.from % DAY == 0
                        || w.text.contains(" at ")
                        || w.text.matches(',').count() == 2,
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn a_span_reaches_to_the_next_one() {
        for (text, last) in [
            ("2019", "2019-12-31 23:59"),
            ("2019-12", "2019-12-31 23:59"),
            ("2024-02", "2024-02-29 23:59"),
            ("2024-02-29", "2024-02-29 23:59"),
        ] {
            assert_eq!(stamp(when(text).span().1 - 1), last);
        }
    }

    #[test]
    fn the_first_one_in_the_list_is_where_it_goes() {
        let span = |text| when(text).span();
        let newest_first = [
            Some(at("2024-05-01")),
            Some(at("2019-08-24")),
            Some(at("2019-08-02")),
            Some(at("2018-01-01")),
            None,
        ];
        let look = |text| find(newest_first.into_iter(), span(text));
        assert_eq!(look("2019"), Some(Found::Here(1)));
        assert_eq!(look("2019-08-02"), Some(Found::Here(2)));
        assert_eq!(look("2019-07"), Some(Found::Nearest(2)));
        assert_eq!(look("2024-06"), Some(Found::Nearest(0)));
        assert_eq!(look("1950"), Some(Found::Nearest(3)));
        let oldest_first = newest_first.into_iter().rev();
        assert_eq!(find(oldest_first, span("2019")), Some(Found::Here(2)));
        assert_eq!(find([None, None].into_iter(), span("2019")), None);
        assert_eq!(find([].into_iter(), span("2019")), None);
    }

    #[test]
    fn the_newest_is_at_one_end_or_the_other() {
        let newest_first = [Some(9), Some(9), Some(4), None];
        assert_eq!(newest(newest_first.into_iter(), true), Some(0));
        let oldest_first = [Some(4), Some(9), Some(9), None, None];
        assert_eq!(newest(oldest_first.into_iter(), false), Some(2));
        assert_eq!(newest([None, None].into_iter(), true), None);
    }

    #[test]
    fn months_go_by_one_at_a_time() {
        // Two in May, none in April, three in March, one without a date, one in January.
        let list = [Some(5), Some(5), Some(3), Some(3), Some(3), None, Some(1)];
        for sorted in [Some(true), None] {
            let step = |at, forward| step_month(list.len(), at, forward, sorted, |i| list[i]);
            let next = [0, 1, 2, 4, 5, 6].map(|i| step(i, true));
            assert_eq!(next, [Some(2), Some(2), Some(6), Some(6), Some(6), None]);
            let before = [0, 1, 2, 4, 6].map(|i| step(i, false));
            assert_eq!(before, [None, None, Some(0), Some(0), Some(2)]);
        }
        // Oldest first. Someone flew from Sydney to Los Angeles on the first of August.
        let list = [7, 7, 8, 7, 7, 8, 8, 9];
        let step = |at, forward| step_month(8, at, forward, Some(false), |i| Some(list[i]));
        assert_eq!(
            [0, 2, 3, 5].map(|i| step(i, true)),
            [Some(2), Some(7), Some(5), Some(7)]
        );
        assert_eq!(
            [7, 6, 2].map(|i| step(i, false)),
            [Some(2), Some(0), Some(0)]
        );
        // An album in its own order: from one stretch to the next.
        let list = [3, 9, 9, 3, 3];
        let step = |at, forward| step_month(5, at, forward, None, |i| Some(list[i]));
        assert_eq!([step(0, true), step(1, true)], [Some(1), Some(3)]);
        assert_eq!([step(4, false), step(2, false)], [Some(1), Some(0)]);
    }

    #[test]
    fn months_have_numbers_and_clocks_have_names() {
        assert_eq!(month_number(at("2025-01")) - month_number(at("2024-12")), 1);
        assert_eq!(
            month_number(at("1969-12")) - month_number(at("1970-01")),
            -1
        );
        let span = when("2024-08").span();
        assert!(near_an_edge(at("2024-08-02"), span) && near_an_edge(at("2024-09-02"), span));
        assert!(!near_an_edge(at("2024-08-15"), span) && !near_an_edge(at("2024-10-01"), span));
        assert_eq!(clock_name("Europe/Rome"), "Rome time");
        assert_eq!(
            clock_name("America/Argentina/Buenos_Aires"),
            "Buenos Aires time"
        );
    }

    #[test]
    fn dates_go_by_only_when_someone_is_really_fast() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // Photos one after another, `gap` ms apart, from `from` on. When the date first came up.
        let run = |p: &mut Passing, from: u64, gap: u64, n: u64| {
            let mut came = None;
            for i in 0..n {
                let t = from + i * gap;
                p.look(Some(t as usize), at(t));
                p.look(Some(t as usize), at(t + 1)); // most ticks bring nothing new
                came = came.or(p.is_up(at(t)).then_some(t));
            }
            came
        };
        // Paging through, tapping quickly, and a key held at 6 or 7 a second: never.
        for gap in [1000, 400, 250, 200, 166, 143] {
            assert_eq!(run(&mut Passing::default(), 0, gap, 60), None, "{gap}");
        }
        // Eight a second, after about a second, and 60 a second, after half of one.
        assert_eq!(run(&mut Passing::default(), 0, 125, 60), Some(1000));
        assert_eq!(run(&mut Passing::default(), 0, 16, 60), Some(464));
        // A quick burst isn't enough.
        assert_eq!(run(&mut Passing::default(), 0, 16, 20), None);

        // At six a second it stays once it's there, and at four it goes, a second later.
        let mut p = Passing::default();
        run(&mut p, 0, 100, 20);
        run(&mut p, 2000, 166, 40);
        assert!(p.is_up(at(8500)));
        run(&mut p, 8640, 250, 4);
        let left = p.until.unwrap();
        assert!(left <= at(8640 + 250 * 3 + 1000));
        run(&mut p, 9640, 250, 8);
        assert!(!p.is_up(at(11_400)));
        // And it takes the full pace again to come back.
        assert_eq!(run(&mut p, 11_640, 166, 30), None);
        // One second after the last photo.
        let mut p = Passing::default();
        run(&mut p, 0, 100, 20);
        assert!(p.is_up(at(1900 + 999)) && !p.is_up(at(1900 + 1000)));
    }
}
