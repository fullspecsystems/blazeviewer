//! The dates going by while someone moves fast (task #274): the system's own way of writing a
//! date, and what the shell keeps of the one on screen. The core says which date
//! ([`AppCore::date_passing`](blaze_app_core::AppCore::date_passing)), the rules of writing it are
//! in [`blaze_app_core::passing_date`] and the pill is drawn in `panels_ui/date_pill.rs`.

use crate::panels_ui::DatePill;
use blaze_app_core::passing_date::PassingFormat;
use blaze_app_core::settings::{InfoLineAlign, PassingDate};

/// How dates are written in `style`, as the system is set right now.
pub fn format(style: PassingDate) -> PassingFormat {
    let (date, time) = system_patterns();
    PassingFormat::new(style, &date, &time)
}

/// The user's short date and time patterns in Windows' settings, such as "M/d/yyyy" and
/// "h:mm tt", including ones they made up.
#[cfg(windows)]
fn system_patterns() -> (String, String) {
    use windows::core::PCWSTR;
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SSHORTDATE, LOCALE_SSHORTTIME};
    let read = |what: u32| {
        let mut buf = [0u16; 128];
        // SAFETY: a null name is the user's locale; the buffer's length goes with it.
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut buf)) };
        let n = usize::try_from(n).unwrap_or(0).saturating_sub(1); // without the NUL
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    };
    (read(LOCALE_SSHORTDATE), read(LOCALE_SSHORTTIME))
}

/// Linux has no one place for this that every desktop honours, so it's 2019-08-24 and 24 hours.
#[cfg(not(windows))]
fn system_patterns() -> (String, String) {
    (String::new(), String::new())
}

/// The pill for `stamp`, as the core gives it: empty for a photo without a date.
pub fn pill(format: &PassingFormat, stamp: &str, align: InfoLineAlign) -> DatePill {
    let example = format.write("2019-08-24 14:05").unwrap_or_default();
    let written = format.write(stamp);
    DatePill {
        known: written.is_some(),
        written: written.unwrap_or_else(|| example.clone()),
        example,
        align,
        fade: 1.0,
    }
}

/// The date on screen, written once per photo rather than once per frame.
#[derive(Default)]
pub struct Passing {
    /// Read from the system when the dates come up, as the Mac does.
    format: Option<PassingFormat>,
    stamp: String,
    pill: Option<DatePill>,
}

impl Passing {
    /// Follow the core's date; `true` when what's drawn changed.
    pub fn update(&mut self, date: Option<&str>, style: PassingDate, align: InfoLineAlign) -> bool {
        let Some(stamp) = date else {
            self.format = None;
            return self.pill.take().is_some();
        };
        let format = self.format.get_or_insert_with(|| format(style));
        if self.pill.as_ref().is_some_and(|p| p.align == align) && self.stamp == stamp {
            return false;
        }
        self.stamp = stamp.to_owned();
        self.pill = Some(pill(format, stamp, align));
        true
    }

    pub fn up(&self) -> bool {
        self.pill.is_some()
    }

    pub fn pill(&self) -> Option<DatePill> {
        self.pill.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_written_once_and_the_place_kept_without_one() {
        let mut p = Passing::default();
        let (style, align) = (PassingDate::Iso, InfoLineAlign::Right);
        assert!(!p.update(None, style, align), "nothing to take down");
        assert!(p.update(Some("2019-08-24 14:05"), style, align));
        assert!(
            !p.update(Some("2019-08-24 14:05"), style, align),
            "the same photo"
        );
        assert_eq!(p.pill().unwrap().written.text(), "2019-08-24");
        assert!(p.update(Some(""), style, align));
        let empty = p.pill().unwrap();
        assert!(!empty.known);
        assert_eq!(empty.written, empty.example, "the place keeps its size");
        assert!(p.update(None, style, align));
        assert!(!p.up());
    }

    /// The format is read when the dates come up, so a change in Settings counts the next time.
    #[test]
    fn the_style_is_taken_when_the_dates_come_up() {
        let mut p = Passing::default();
        let align = InfoLineAlign::Left;
        p.update(Some("2019-08-24 14:05"), PassingDate::Iso, align);
        p.update(Some("2019-08-25 14:05"), PassingDate::DayFirst, align);
        assert_eq!(p.pill().unwrap().written.text(), "2019-08-25");
        p.update(None, PassingDate::DayFirst, align);
        p.update(Some("2019-08-25 14:05"), PassingDate::DayFirst, align);
        assert_eq!(p.pill().unwrap().written.text(), "25 Aug 2019");
    }

    #[test]
    #[cfg(windows)]
    fn windows_gives_its_patterns() {
        let (date, time) = system_patterns();
        assert!(
            date.contains('d') && date.contains('M') && date.contains('y'),
            "{date}"
        );
        assert!(time.contains('m'), "{time}");
    }
}
