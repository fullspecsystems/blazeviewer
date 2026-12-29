//! The tools beside the picture, for the Mac (task #351): what each of them shows, as rows that Swift can read.
//!
//! The Inspector's one tab has one buffer of rows, one table of row actions and one list of chapters, and a
//! refresh replaces all three. With two tools on screen each needs its own, or refreshing the transcript would
//! take away the chapters that somebody is about to click. What the tools are and when they change is the
//! core's (`blaze_app_core::tools`). This is only how their content is laid out in rows.
//!
//! See `.taskmaster/docs/panel-architecture-plan.md`.

#[cfg(test)]
mod tests {
    use crate::tests::test_handle;
    use crate::AppCoreHandle;
    use blaze_app_core::contract::CoreEffect;
    use blaze_app_core::overlay::InspectorTab;
    use std::sync::Arc;
    use std::time::Duration;

    /// What Details know of a recording with three chapters. The middle one begins a second later in each item.
    fn chaptered(item: usize) -> blaze_app_core::app_core::ItemDetails {
        use blaze_decode::chapters::Chapter;
        let secs = Duration::from_secs;
        let facts = blaze_decode::AudioFacts {
            duration: Some(secs(4000)),
            chapters: vec![
                Chapter::new(secs(0), "Intro"),
                Chapter::new(secs(30 + item as u64), "Middle"),
                Chapter::new(secs(3661), "Mail"),
            ],
            ..Default::default()
        };
        let known = Some(facts.clone());
        let track = blaze_app_core::track_details::Track::new(
            &Default::default(),
            &facts,
            known,
            Vec::new,
            7,
        );
        let mut details = blaze_app_core::app_core::ItemDetails::ready(0, Vec::new());
        details.track = Some(track);
        details
    }

    /// These files in a folder of their own, the first on screen. Recordings have chapters.
    fn showing(names: &[&str]) -> (tempfile::TempDir, AppCoreHandle) {
        let dir = tempfile::tempdir().unwrap();
        let paths = names.iter().map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"fLaC").unwrap();
            path
        });
        let mut h = test_handle(1000, 800, 2.0);
        h.core.source = Arc::new(blaze_source::FsSource::new(paths.collect()));
        h.core.displayed_item = Some(0);
        h.core.target_item = Some(0);
        for (item, name) in names.iter().enumerate() {
            if name.ends_with(".flac") {
                h.core.exif_cache.insert(item, chaptered(item));
            }
        }
        (dir, h)
    }

    /// The Inspector's rows, as Swift reads them.
    fn rows(h: &AppCoreHandle) -> Vec<(u8, String, String)> {
        let row = |i| {
            (
                h.inspector_row_kind(i),
                h.inspector_row_a(i),
                h.inspector_row_b(i),
            )
        };
        (0..h.inspector_row_count()).map(row).collect()
    }

    /// The chapters among them: which row, its time and its title.
    fn chapters(rows: &[(u8, String, String)]) -> Vec<(usize, &str, &str)> {
        let mut found = Vec::new();
        for (i, (kind, time, title)) in rows.iter().enumerate() {
            if *kind == 7 {
                found.push((i, &time[..], &title[..]));
            }
        }
        found
    }

    /// Where playing was asked to begin or to go, in seconds.
    fn went_to(h: &mut AppCoreHandle) -> Vec<u64> {
        let effects = std::mem::take(&mut h.core.effects);
        let to = |e: &CoreEffect| match e {
            CoreEffect::StartAudio { start, .. } => Some(start.as_secs()),
            CoreEffect::SeekVideoAudio { position } => Some(position.as_secs()),
            _ => None,
        };
        effects.iter().filter_map(to).collect()
    }

    // MARK: - The one tab, as it is

    #[test]
    fn the_one_tab_lists_a_recordings_chapters_and_a_click_goes_there() {
        let (_dir, mut h) = showing(&["talk.flac"]);
        h.core.panels.open_inspector(InspectorTab::Details);
        h.inspector_refresh();
        let all = rows(&h);
        let listed = chapters(&all);
        let times: Vec<_> = listed
            .iter()
            .map(|&(_, time, title)| (time, title))
            .collect();
        assert_eq!(
            times,
            [("0:00", "Intro"), ("0:30", "Middle"), ("1:01:01", "Mail")]
        );
        h.inspector_go(listed[1].0);
        assert_eq!(went_to(&mut h), [30]);
        // A row that's no chapter does nothing.
        h.inspector_go(0);
        assert_eq!(went_to(&mut h), [] as [u64; 0]);
    }

    #[test]
    fn the_one_tab_shows_text_and_a_description_as_rows() {
        let (_dir, mut h) = showing(&["photo.jpg"]);
        h.core.panels.open_inspector(InspectorTab::Text);
        h.inspector_refresh();
        assert_eq!(rows(&h), [(3, "Reading text…".into(), String::new())]);
        let read = blaze_app_core::image_text::ImageText {
            qr: vec!["https://example.org".into()],
            lines: vec!["Pier 4".into(), "Closes at nine".into()],
            ocr_error: None,
            frame: Default::default(),
        };
        h.core.recognized_text.insert(0, read);
        h.inspector_refresh();
        let text = |kind: u8, text: &str| (kind, text.to_string(), String::new());
        assert_eq!(
            rows(&h),
            [
                text(2, "QR code → https://example.org"),
                text(2, "Pier 4"),
                text(2, "Closes at nine")
            ]
        );
        h.core.panels.open_inspector(InspectorTab::Describe);
        h.inspector_refresh();
        assert_eq!(
            rows(&h),
            [
                text(0, "Description"),
                text(3, "Press D to describe this image.")
            ]
        );
        h.core.descriptions.insert(0, Ok("A pier at dusk.".into()));
        h.inspector_refresh();
        assert_eq!(
            rows(&h),
            [text(0, "Description"), text(2, "A pier at dusk.")]
        );
        // The Transcript has a view of its own, and no rows.
        h.core.panels.open_inspector(InspectorTab::Transcript);
        h.inspector_refresh();
        assert!(h.core.inspector_tab() != InspectorTab::Transcript || rows(&h).is_empty());
    }
}
