//! How large the pictures in Browse are (task #260). The list and the grid each have a size of their own, and both are
//! kept in the settings.

use super::*;
use crate::browse::Layout;

/// After the last step of a slider or a wheel. The file isn't written for each of them.
const SETTLED: Duration = Duration::from_millis(500);

impl AppCore {
    /// In points: the height of a picture in the list, and its longer side in the grid.
    pub fn browse_size(&self, layout: Layout) -> f32 {
        let chosen = match layout {
            Layout::List => self.settings.browse_list_size,
            Layout::Grid => self.settings.browse_grid_size,
        };
        chosen.unwrap_or_else(|| layout.usual_size())
    }

    /// Draw them this large from now on, or as near to it as there is. It's in whole points, so a step of less than half
    /// of one does nothing.
    pub fn browse_set_size(&mut self, layout: Layout, size: f32) {
        let Some(size) = layout.nearest_size(size) else {
            return;
        };
        if size == self.browse_size(layout) {
            return;
        }
        match layout {
            Layout::List => self.settings.browse_list_size = Some(size),
            Layout::Grid => self.settings.browse_grid_size = Some(size),
        }
        self.save_settings_soon();
        self.emit_panels_changed();
    }

    /// Write the settings once somebody has stopped changing them, together with where the window is.
    pub(super) fn save_settings_soon(&mut self) {
        self.geometry_save_at = Some(self.now + SETTLED);
    }

    /// Blaze is about to quit, so what waits to be written is written now.
    pub(super) fn save_waiting_settings(&mut self) {
        if self.geometry_save_at.take().is_some() && self.persist_prefs {
            self.settings.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;
    use crate::settings::Settings;

    fn sizes(core: &AppCore) -> (f32, f32) {
        let view = core.browse_view();
        (view.list_size, view.grid_size)
    }

    /// Each layout has its own, and the host hears of a change.
    #[test]
    fn the_list_and_the_grid_have_sizes_of_their_own() {
        let mut core = test_core();
        let usual = (Layout::List.usual_size(), Layout::Grid.usual_size());
        assert_eq!(sizes(&core), usual);
        core.effects.clear();
        core.browse_set_size(Layout::Grid, 180.4);
        assert_eq!(sizes(&core), (usual.0, 180.0));
        let news = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
        assert!(core.effects.iter().any(news));
        core.browse_set_size(Layout::List, 48.0);
        assert_eq!(sizes(&core), (48.0, 180.0));
    }

    #[test]
    fn a_size_stays_in_its_range() {
        let mut core = test_core();
        for layout in [Layout::List, Layout::Grid] {
            assert!(layout.sizes().contains(&layout.usual_size()));
            for (asked, got) in [
                (0.0, *layout.sizes().start()),
                (f32::NEG_INFINITY, *layout.sizes().start()),
                (1e9, *layout.sizes().end()),
                (f32::NAN, *layout.sizes().end()), // stays as it was
            ] {
                core.browse_set_size(layout, asked);
                assert_eq!(core.browse_size(layout), got, "{layout:?} {asked}");
            }
        }
        // As large as the largest tile on a screen with two pixels to a point, so nothing is ever drawn blurred there.
        let most = crate::browse_tiles::EDGES.into_iter().max().unwrap();
        assert_eq!(*Layout::Grid.sizes().end() * 2.0, most as f32);
    }

    /// A slider that's dragged writes the file once, half a second after it has stopped. Quitting doesn't wait for that.
    #[test]
    fn the_file_is_written_once_somebody_has_stopped() {
        let mut core = test_core();
        assert!(!core.persist_prefs);
        let start = core.now;
        for step in 0..100 {
            core.now = start + Duration::from_millis(16) * step;
            core.browse_set_size(Layout::Grid, 60.0 + step as f32);
            assert_eq!(core.geometry_save_at, Some(core.now + SETTLED));
        }
        let due = core.geometry_save_at;
        core.now += Duration::from_millis(100);
        core.browse_set_size(Layout::Grid, 159.0); // nothing new
        assert_eq!(core.geometry_save_at, due);
        core.now = due.unwrap();
        core.tick();
        assert_eq!(core.geometry_save_at, None);
        core.browse_set_size(Layout::Grid, 100.0);
        core.finish_file_work_for_exit(Duration::ZERO);
        assert_eq!(core.geometry_save_at, None);
    }

    /// A list or tiles, and the order of the rows, are how somebody likes Browse: they're kept and come back with the next
    /// start. Where Browse was and what was filtered there are not.
    #[test]
    fn the_layout_and_the_order_are_kept() {
        use crate::browse::{Browse, Sort, SortBy};
        let mut core = test_core();
        let by_size = Sort {
            by: SortBy::Size,
            reversed: true,
        };
        core.browse_set_layout(Layout::Grid);
        assert!(core.settings.browse_grid);
        assert!(
            core.geometry_save_at.take().is_some(),
            "written once somebody has stopped"
        );
        core.browse_set_layout(Layout::Grid); // nothing new
        assert_eq!(core.geometry_save_at, None);
        core.browse_set_sort(by_size);
        assert_eq!(core.settings.browse_sort, "size");
        assert!(core.settings.browse_sort_reversed);
        assert!(core.geometry_save_at.take().is_some());
        core.browse_set_sort(by_size);
        assert_eq!(core.geometry_save_at, None);

        // A folder and a filter leave nothing in the file.
        core.show_browse(true);
        core.browse_to(std::env::temp_dir().join("blaze-nobody-keeps-this"));
        core.browse_set_filter("zebra");
        let text = toml::to_string(&core.settings).unwrap();
        assert!(
            !text.contains("zebra") && !text.contains("nobody-keeps-this"),
            "{text}"
        );

        // Through the file and back.
        let read: Settings = toml::from_str(&text).unwrap();
        let again = Browse::kept(&read);
        assert_eq!((again.layout, again.sort), (Layout::Grid, by_size));
        assert!(again.filter.is_empty() && !again.visible);
        // The usual order has no line. A name nobody knows is the usual order, and the rest of the file still counts.
        let usual = toml::to_string(&Settings::default()).unwrap();
        assert!(!usual.contains("browse_sort ="), "{usual}");
        assert_eq!(Browse::kept(&Settings::default()).layout, Layout::List);
        let odd: Settings = toml::from_str("browse_sort = \"colour\"\nbrowse_grid = true").unwrap();
        assert_eq!(Browse::kept(&odd).sort, Sort::default());
        assert_eq!(Browse::kept(&odd).layout, Layout::Grid);
        // Back to the usual order: its line goes.
        core.browse_set_sort(Sort::default());
        assert!(!toml::to_string(&core.settings)
            .unwrap()
            .contains("browse_sort ="));
    }

    /// Left open, it comes back with the first folder, and not for a photo somebody double-clicked.
    #[test]
    fn it_comes_back_with_a_folder() {
        use crate::browse::Browse;
        use blaze_core::open::{Cursor, OpenPlan, Source};
        let start = |settings: &Settings| {
            let mut core = test_core();
            core.settings = toml::from_str(&toml::to_string(settings).unwrap()).unwrap();
            core.browse = Browse::kept(&core.settings);
            core
        };
        let open = |core: &mut AppCore, photo: Option<&str>| {
            let source = Source::Scan {
                roots: vec!["/photos".into()],
                recursive: false,
            };
            let cursor = photo.map_or(Cursor::First, |p| Cursor::At(p.into()));
            core.open_asked_for(OpenPlan { source, cursor }, true);
            core.browse_visible()
        };
        let mut core = start(&Settings::default());
        assert!(!open(&mut core, None), "it was never open");
        core.toggle_browse();
        assert!(core.settings.browse_open && core.geometry_save_at.is_some());

        let mut core = start(&core.settings);
        assert!(!core.browse_visible(), "nothing is open yet");
        assert!(!open(&mut core, Some("/photos/a.jpg")));
        assert!(core.settings.browse_open, "nobody has closed it");
        assert!(open(&mut core, None));
        assert!(!core.browse.has_keys, "the arrows are the viewer's");
        assert_eq!(core.geometry_save_at, None, "nothing new to write");
        // Closed is closed, also for the next folder and after the next start.
        core.toggle_browse();
        assert!(!open(&mut core, None));
        assert!(!open(&mut start(&core.settings), None));
        // Somebody was quicker than the folder.
        core.toggle_browse();
        let mut core = start(&core.settings);
        core.toggle_browse();
        core.toggle_browse();
        assert!(!open(&mut core, None));
    }

    /// Whatever somebody opens by hand counts, and going on to another folder with a key doesn't: whoever has double-clicked a photo gets no
    /// file browser with Page Down.
    #[test]
    fn only_a_folder_that_somebody_opens_brings_it() {
        use crate::browse::Browse;
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.jpg");
        std::fs::write(&photo, "").unwrap();
        let start = || {
            let mut core = test_core();
            core.settings.browse_open = true;
            core.browse = Browse::kept(&core.settings);
            core
        };
        let folder = dir.path().to_path_buf();
        let mut core = start();
        core.open_paths(vec![photo.clone()], None);
        assert!(!core.browse_visible(), "a photo");
        core.open_dir(folder.clone());
        assert!(!core.browse_visible(), "the next folder");
        core.open_paths(vec![folder.clone()], None);
        assert!(core.browse_visible(), "a folder");
        let mut core = start();
        core.open_paths(vec![photo.clone(), dir.path().join("b.jpg")], None);
        assert!(!core.browse_visible(), "several photos");
    }

    /// Started with nothing, it's the place to begin, with the keys, and always in the same folder. Nothing is written for that.
    #[test]
    fn it_opens_when_blaze_starts_with_nothing() {
        use crate::browse::Browse;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.jpg"), "").unwrap();
        let start = |open: bool| {
            let mut core = test_core();
            core.settings.browse_open = open;
            core.settings.picker_dir = Some(dir.path().to_path_buf());
            core.settings.last_folder = Some("/somewhere/else".into());
            core.browse = Browse::kept(&core.settings);
            core
        };
        let mut core = start(true);
        core.started_with_nothing();
        crate::app_core_impl::browse::tests::settle(&mut core);
        assert!(core.browse_visible() && core.browse.has_keys);
        assert_eq!(core.browse_view().folder.as_deref(), Some(dir.path()));
        assert_eq!(crate::app_core_impl::browse::tests::rows(&core), ["a.jpg"]);
        assert!(core.source.is_empty(), "nothing is shown by itself");
        assert_eq!(core.geometry_save_at, None, "nothing to write");
        // Closed is closed, and a file that's on its way comes first.
        let mut core = start(false);
        core.started_with_nothing();
        assert!(!core.browse_visible());
        let mut core = start(true);
        core.open_paths(vec![dir.path().join("a.jpg")], None);
        core.started_with_nothing();
        assert!(!core.browse_visible());
        let mut core = start(true);
        core.launching = true;
        core.started_with_nothing();
        assert!(!core.browse_visible());
    }

    #[test]
    fn sizes_are_kept_and_a_broken_one_isnt() {
        let read = |text: &str| {
            let mut settings: Settings = toml::from_str(text).unwrap();
            settings.clamp();
            (settings.browse_list_size, settings.browse_grid_size)
        };
        let kept = Settings {
            browse_grid_size: Some(200.0),
            ..Settings::default()
        };
        let text = toml::to_string(&kept).unwrap();
        assert!(!text.contains("browse_list_size"), "nobody has chosen it");
        assert_eq!(read(&text), (None, Some(200.0)));
        let broken = "browse_list_size = nan\nbrowse_grid_size = 1e30";
        assert_eq!(read(broken), (None, Some(*Layout::Grid.sizes().end())));
        assert_eq!(read(""), (None, None));
    }

    /// Command-1 and Command-2 in Finder. They open it as well, and never close it.
    #[test]
    fn a_key_for_the_grid_and_one_for_the_list() {
        let mut core = test_core();
        core.persist_prefs = false;
        core.show_browse(false);
        for (action, layout) in [
            (Action::BrowseGrid, Layout::Grid),
            (Action::BrowseGrid, Layout::Grid),
            (Action::BrowseList, Layout::List),
        ] {
            core.dispatch_action(action);
            let now = (core.browse.visible, core.browse_view().layout);
            assert_eq!(now, (true, layout), "{action:?}");
        }
        // Also from the list, where the keys are Browse's.
        core.browse_take_keys(true);
        assert!(!core.browse_command(Action::BrowseGrid));
    }
}
