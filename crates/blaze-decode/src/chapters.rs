//! Chapters on the playback clock. Readers supply the timestamps, never navigation policy.
use std::time::Duration;

pub const MAX_CHAPTERS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub start: Duration,
    pub title: String,
}

impl Chapter {
    pub fn new(start: Duration, title: &str) -> Self {
        let cleaned: String = title
            .chars()
            .take(160)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        Self {
            start,
            title: cleaned.trim().to_owned(),
        }
    }
}

/// An exact boundary belongs to the new chapter. The lead-in can be unmarked.
pub fn at(marks: &[Chapter], time: Duration) -> Option<usize> {
    marks.partition_point(|m| m.start <= time).checked_sub(1)
}

/// Preserve the first nonempty title at each start, even for unsorted inputs.
pub fn normalize(marks: &mut Vec<Chapter>, duration: Option<Duration>) {
    marks.truncate(MAX_CHAPTERS);
    if let Some(d) = duration {
        marks.retain(|mark| mark.start < d);
    }
    marks.sort_by_key(|mark| (mark.start, mark.title.is_empty()));
    marks.dedup_by_key(|mark| mark.start);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chapter_hover_uses_real_boundaries_even_if_ticks_draw_together() {
        let marks = [1000, 1001, 2000].map(|v| Chapter::new(Duration::from_millis(v), ""));
        for (time, want) in [
            (999, None),
            (1000, Some(0)),
            (1001, Some(1)),
            (2001, Some(2)),
        ] {
            assert_eq!(super::at(&marks, Duration::from_millis(time)), want);
        }
    }

    #[test]
    fn chapter_normalization_respects_duration_and_bounds_untrusted_labels() {
        let mark = |n, title: &str| Chapter::new(Duration::from_secs(n), title);
        let mut v = vec![
            mark(4, ""),
            mark(2, "\nTitle"),
            mark(4, "Final\tcut"),
            mark(8, "end"),
        ];
        normalize(&mut v, Some(Duration::from_secs(8)));
        assert_eq!(v, [mark(2, "Title"), mark(4, "Final cut")]);
        assert_eq!(mark(1, &"é".repeat(300)).title.chars().count(), 160);
    }
}
