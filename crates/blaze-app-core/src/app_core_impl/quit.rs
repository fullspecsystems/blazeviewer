//! Esc in full screen: quit, ask first, or only leave full screen.
//!
//! Blaze keeps no history, so quitting by mistake loses your place in the folder, and in full
//! screen Esc usually means "let me out". In a window, Esc always quits.

use super::*;
use crate::app_core::QuitWait;
use crate::settings::EscFullscreen;
use crate::words::number;

/// From this many selected photos on, quitting asks first. The owner's number (task #275): one or two
/// are selected again before the question is read.
const ASK_FROM: usize = 5;

impl AppCore {
    /// Quitting would lose a selection that took some work, so ask, unless that's been answered. The
    /// host calls this while there's still a window to ask in, before [`may_quit`](Self::may_quit).
    /// `true`: don't quit. If the answer is to quit, the core does so itself.
    pub fn asks_about_selection(&mut self) -> bool {
        let (here, elsewhere) = self.selection.at_stake();
        let answered = self.selection.may_go == Some(self.selection.changes());
        if here + elsewhere < ASK_FROM || answered || self.quit_waits == QuitWait::Yes {
            return false;
        }
        let what = if elsewhere == 0 && here == self.selection.len() {
            self.selection_words()
        } else {
            format!("{} items", number(here + elsewhere))
        };
        let where_to = match elsewhere {
            0 => String::new(),
            n if here == 0 && n == 1 => ", in another folder or library".into(),
            _ if here == 0 => ", in other folders or libraries".into(),
            n => format!(", {} of them in other folders or libraries", number(n)),
        };
        let message = format!("{what} are checked{where_to}. If you quit, the checks are lost.");
        self.effects
            .push(contract::CoreEffect::ShowLoseSelection { message });
        true
    }

    /// The answer to [`ShowLoseSelection`](contract::CoreEffect::ShowLoseSelection).
    pub(super) fn answer_lose_selection(&mut self, quit: bool) {
        self.effects.push(contract::CoreEffect::CloseDialog);
        if quit {
            self.selection.may_go = Some(self.selection.changes());
            self.dispatch_action(Action::Quit);
        }
    }

    /// Esc was pressed and nothing closer, such as a list or a dialog, wanted it.
    pub fn escape_pressed(&mut self) {
        // Already quitting, and finishing files. Asking again means stop waiting.
        if self.quit_waits == QuitWait::Yes || (self.windowed && self.native_fullscreen.is_none()) {
            return self.dispatch_action(Action::Quit);
        }
        match self.settings.esc_fullscreen {
            EscFullscreen::Quit => self.dispatch_action(Action::Quit),
            EscFullscreen::Leave => self.leave_fullscreen(),
            EscFullscreen::Ask => {
                let native = self.native_fullscreen.clone();
                let key = native.unwrap_or_else(|| self.keymap_shortcut(Action::Fullscreen));
                let message = if key.is_empty() {
                    "You can also leave full screen and keep browsing.".to_string()
                } else {
                    format!("To leave full screen instead, press {key}.")
                };
                self.effects
                    .push(contract::CoreEffect::ShowQuitPrompt { message });
            }
        }
    }

    /// Whether the app may close now. While files are still being sorted or exported it may not:
    /// this says so on screen, and [`poll_quit`](Self::poll_quit) asks the host to quit once they
    /// are done. Asking again gives up on what's still waiting. Sorted files stay where they are.
    pub fn may_quit(&mut self) -> bool {
        if self.quit_waits == QuitWait::No {
            self.quit_failures.clear();
        }
        // What the library has answered by now isn't waited for, nor said to be unsaved.
        self.poll_library_answers();
        if self.files_left() == 0
            || std::mem::replace(&mut self.quit_waits, QuitWait::Yes) == QuitWait::Yes
        {
            return true;
        }
        self.quitting_answers_renaming();
        // A photo library gets a few seconds from here (`library_changes_unsaved` says what came of it).
        self.library_quit_asked();
        self.show_files_left();
        false
    }

    /// Someone opened something while the last files were being finished, or one of them failed:
    /// finish the rest, and stay.
    pub fn stay_open(&mut self) {
        if self.quit_waits == QuitWait::Yes {
            self.quit_waits = QuitWait::CalledOff;
        }
    }

    /// A file couldn't be saved or sorted. Say so, and stay open so it can be read.
    pub(super) fn file_failed(&mut self, message: &str) {
        if self.quitting() {
            self.quit_failures.push(message.to_string());
        }
        self.stay_open();
        self.show_toast(message);
    }

    /// For a host that is closing by itself, after [`may_quit`](Self::may_quit) told it to wait:
    /// apply what has finished, and say where that leaves it. `No` means quit now.
    pub fn poll_exit(&mut self) -> QuitWait {
        self.poll_quick_sort();
        self.poll_renaming();
        self.poll_export();
        // Changes to a photo library count as files left, so what the library has answered is read
        // here as well. The window may be gone and the tick with it: without this, a change that
        // waited for another was never given to the library, and the host waited for good.
        self.poll_library_answers();
        match self.quit_waits {
            QuitWait::CalledOff => {
                self.quit_waits = QuitWait::No;
                QuitWait::CalledOff
            }
            _ if self.files_left() > 0 => QuitWait::Yes,
            _ => QuitWait::No,
        }
    }

    /// Quit, if that was only waiting for files that are now done.
    pub(super) fn poll_quit(&mut self) {
        if self.quit_waits != QuitWait::Yes {
            return;
        }
        if self.files_left() == 0 {
            self.quit_waits = QuitWait::No;
            self.effects
                .push(contract::CoreEffect::ShellFlowAction(Action::Quit));
        } else if self.toast.is_none() && self.toast_native.is_none() {
            self.show_files_left();
        }
    }

    /// Files still being sorted, exports still being written, and changes to a photo library.
    fn files_left(&self) -> usize {
        let sorts = self.quick_sort_queue.as_ref().map_or(0, |q| q.pending());
        sorts + self.export.in_flight.len() + self.library_changes_waiting() + self.renaming_left()
    }

    pub(super) fn quitting(&self) -> bool {
        self.quit_waits != QuitWait::No
    }

    fn show_files_left(&mut self) {
        let words = finishing(self.files_left(), self.library_changes_waiting());
        self.show_toast(&words);
    }

    /// The answer to [`ShowQuitPrompt`](contract::CoreEffect::ShowQuitPrompt). `remember` makes
    /// the button that was pressed the setting.
    pub(super) fn answer_quit_prompt(&mut self, quit: bool, remember: bool) {
        self.effects.push(contract::CoreEffect::CloseDialog);
        if remember {
            self.settings.esc_fullscreen = if quit {
                EscFullscreen::Quit
            } else {
                EscFullscreen::Leave
            };
            if self.persist_prefs {
                self.settings.save();
            }
        }
        if quit {
            return self.dispatch_action(Action::Quit);
        }
        self.leave_fullscreen();
        if remember {
            self.show_toast("Change this in Settings → General");
        }
    }

    fn leave_fullscreen(&mut self) {
        if self.native_fullscreen.is_some() {
            self.effects
                .push(contract::CoreEffect::LeaveNativeFullscreen);
        } else if !self.windowed {
            self.dispatch_action(Action::Fullscreen);
        }
    }
}

/// What's said while Blaze finishes what it has begun, before it quits. `left`: how many files or changes that is, and
/// `changes`: how many of them are changes to the library.
fn finishing(left: usize, changes: usize) -> String {
    let what = match left {
        n if n == changes => match n {
            1 => "a change to your library".into(),
            n => format!("{} changes to your library", number(n)),
        },
        1 => "1 file".into(),
        n => format!("{} files", number(n)),
    };
    format!("Finishing {what}, then quitting. Quit again to stop.")
}

#[cfg(test)]
mod tests {
    use super::super::test_support::test_core;
    use super::*;
    use contract::{CoreEffect as E, CoreEvent, DialogKind, DialogResult, Modifiers};

    fn core(setting: EscFullscreen, windowed: bool, native: bool) -> AppCore {
        let mut core = test_core();
        core.settings.esc_fullscreen = setting;
        core.windowed = windowed;
        core.native_fullscreen = native.then(|| "🌐F".to_string());
        core.effects.clear();
        core
    }

    fn press_esc(core: &mut AppCore) {
        let (key, mods) = (crate::BlazeKey::Escape, Modifiers::NONE);
        let repeat = false;
        core.handle(CoreEvent::KeyDown { key, mods, repeat });
        core.handle(CoreEvent::KeyUp { key });
    }

    fn quits(core: &AppCore) -> bool {
        let quit = |e: &E| matches!(e, E::ShellFlowAction(Action::Quit));
        core.effects.iter().any(quit)
    }

    fn prompt(core: &AppCore) -> Option<&str> {
        core.effects.iter().find_map(|e| match e {
            E::ShowQuitPrompt { message } => Some(message.as_str()),
            _ => None,
        })
    }

    /// "Finishing 8917 files, then quitting." was what Esc said in the middle of renaming 10,000 (the test Mac, 2026-12-29).
    #[test]
    fn what_is_left_is_said_with_commas() {
        let quit = "then quitting. Quit again to stop.";
        assert_eq!(finishing(1, 0), format!("Finishing 1 file, {quit}"));
        assert_eq!(finishing(10, 0), format!("Finishing 10 files, {quit}"));
        assert_eq!(
            finishing(8_917, 0),
            format!("Finishing 8,917 files, {quit}")
        );
        assert_eq!(
            finishing(1, 1),
            format!("Finishing a change to your library, {quit}")
        );
        assert_eq!(
            finishing(1_200, 1_200),
            format!("Finishing 1,200 changes to your library, {quit}")
        );
        assert_eq!(
            finishing(1_201, 1_200),
            format!("Finishing 1,201 files, {quit}")
        );
    }

    #[test]
    fn esc_in_a_window_always_quits() {
        for setting in [
            EscFullscreen::Quit,
            EscFullscreen::Ask,
            EscFullscreen::Leave,
        ] {
            let mut core = core(setting, true, false);
            press_esc(&mut core);
            assert!(quits(&core) && prompt(&core).is_none(), "{setting:?}");
        }
    }

    #[test]
    fn esc_in_full_screen_follows_the_setting() {
        assert_eq!(
            crate::settings::Settings::default().esc_fullscreen,
            EscFullscreen::Ask
        );
        for native in [false, true] {
            let mut c = core(EscFullscreen::Quit, native, native);
            press_esc(&mut c);
            assert!(quits(&c));

            let mut c = core(EscFullscreen::Leave, native, native);
            press_esc(&mut c);
            assert!(!quits(&c) && prompt(&c).is_none() && c.windowed);
            let asked = |e: &E| matches!(e, E::LeaveNativeFullscreen);
            assert_eq!(c.effects.iter().any(asked), native);

            let mut c = core(EscFullscreen::Ask, native, native);
            press_esc(&mut c);
            assert!(!quits(&c));
            // The host names its own shortcut, which depends on the keyboard.
            let key = if native { "🌐F" } else { "F" };
            assert_eq!(
                prompt(&c),
                Some(format!("To leave full screen instead, press {key}.").as_str())
            );
        }
    }

    /// F in the Mac's own full screen switched to Blaze's as well, and the window that came back had no title (#340).
    #[test]
    fn f_leaves_the_macs_full_screen_and_stays_out_of_blazes() {
        for key in [true, false] {
            let press = |core: &mut AppCore| match key {
                true => {
                    let (key, mods) = (crate::BlazeKey::KeyF, Modifiers::NONE);
                    let repeat = false;
                    core.handle(CoreEvent::KeyDown { key, mods, repeat });
                    core.handle(CoreEvent::KeyUp { key });
                }
                false => core.handle(CoreEvent::MenuAction(Action::Fullscreen)),
            };
            let leaves = |e: &E| matches!(e, E::LeaveNativeFullscreen);
            let switches = |e: &E| matches!(e, E::SetWindowMode(_));
            let mut c = core(EscFullscreen::Ask, true, true);
            press(&mut c);
            assert!(c.effects.iter().any(leaves) && !c.effects.iter().any(switches));
            assert!(c.windowed && !c.settings.fullscreen, "nothing to remember");
            // Out of it, F is Blaze's own again.
            let mut c = core(EscFullscreen::Ask, true, false);
            press(&mut c);
            assert!(c.effects.iter().any(switches) && !c.windowed);
        }
    }

    /// ⌘Q, the menu and the close button mean it.
    #[test]
    fn other_ways_to_quit_never_ask() {
        let mut core = core(EscFullscreen::Ask, false, false);
        core.handle(CoreEvent::MenuAction(Action::Quit));
        assert!(quits(&core) && prompt(&core).is_none());
    }

    #[test]
    fn the_answer_acts_and_is_remembered_only_when_asked() {
        for (quit, remember, setting) in [
            (true, false, EscFullscreen::Ask),
            (false, false, EscFullscreen::Ask),
            (true, true, EscFullscreen::Quit),
            (false, true, EscFullscreen::Leave),
        ] {
            let mut core = core(EscFullscreen::Ask, false, false);
            press_esc(&mut core);
            core.effects.clear();
            core.handle(CoreEvent::DialogResolved(DialogResult::QuitAnswered {
                quit,
                remember,
            }));
            assert!(matches!(core.effects[0], E::CloseDialog));
            assert_eq!((quits(&core), core.windowed), (quit, !quit));
            assert_eq!(core.settings.esc_fullscreen, setting);
        }
    }

    /// A core with `n` photos in a folder, all selected.
    fn with_selected(n: usize) -> AppCore {
        let mut core = core(EscFullscreen::Ask, true, false);
        folder(&mut core, "/trip", n);
        (0..n).for_each(|i| core.click_selected(i, false));
        core.effects.clear();
        core
    }

    fn folder(core: &mut AppCore, name: &str, n: usize) {
        let root = std::path::PathBuf::from(name);
        let paths = (0..n).map(|i| root.join(format!("{i:03}.jpg"))).collect();
        core.source = std::sync::Arc::new(blaze_source::FsSource::new(paths));
        core.root = root;
        core.selection_arrives();
    }

    fn asked(core: &mut AppCore) -> Option<String> {
        let effects = std::mem::take(&mut core.effects);
        effects.into_iter().find_map(|e| match e {
            E::ShowLoseSelection { message } => Some(message),
            _ => None,
        })
    }

    fn answer(core: &mut AppCore, quit: bool) {
        let answer = DialogResult::LoseSelectionAnswered(quit);
        core.handle(CoreEvent::DialogResolved(answer));
    }

    /// Nobody loses an hour of selecting by bumping Esc.
    #[test]
    fn five_selected_photos_arent_lost_without_a_question() {
        let mut core = with_selected(4);
        press_esc(&mut core);
        assert!(quits(&core), "four are selected again in no time");

        let mut core = with_selected(5);
        press_esc(&mut core);
        assert!(!quits(&core));
        let said = "5 photos are checked. If you quit, the checks are lost.";
        assert_eq!(asked(&mut core).as_deref(), Some(said));
        // Esc on the question closes it.
        let kind = Some(DialogKind::LoseSelection);
        core.handle(CoreEvent::DialogResolved(DialogResult::Dismissed(kind)));
        assert!(!quits(&core) && core.selection.len() == 5);
        // Cmd+Q asks as well, and Keep Browsing keeps everything.
        core.handle(CoreEvent::MenuAction(Action::Quit));
        assert!(asked(&mut core).is_some());
        answer(&mut core, false);
        assert!(!quits(&core) && core.selection.len() == 5);
        // Quit means it, and the host may ask again on its way out.
        assert!(core.asks_about_selection());
        answer(&mut core, true);
        assert!(quits(&core));
        assert!(!core.asks_about_selection() && core.may_quit());
        // Another photo is another selection.
        core.click_selected(0, false);
        core.click_selected(0, false);
        assert!(core.asks_about_selection());
    }

    #[test]
    fn what_was_selected_in_other_folders_counts() {
        let mut core = with_selected(3);
        folder(&mut core, "/other", 9);
        assert!(!core.asks_about_selection());
        core.click_selected(4, false);
        core.click_selected(5, false);
        assert!(core.asks_about_selection());
        let said =
            "5 items are checked, 3 of them in other folders or libraries. If you quit, the \
                    checks are lost.";
        assert_eq!(asked(&mut core).as_deref(), Some(said));
        core.deselect_all();
        assert!(!core.asks_about_selection());
    }

    /// Nothing can be done with photos selected in an archive yet, so nothing is lost.
    #[test]
    fn a_selection_in_an_archive_isnt_worth_a_question() {
        struct Entries;
        impl blaze_source::ItemSource for Entries {
            fn len(&self) -> usize {
                20
            }
            fn name(&self, _: usize) -> &str {
                "a.jpg"
            }
            fn bytes(&self, _: usize) -> std::io::Result<Vec<u8>> {
                Ok(Vec::new())
            }
        }
        let mut core = core(EscFullscreen::Ask, true, false);
        core.source = std::sync::Arc::new(Entries);
        core.root = "/a.zip".into();
        core.selection_arrives();
        let ids = (0..20).map(|i| (i, i.to_string()));
        core.selection.set(ids, true);
        assert_eq!(core.selection.len(), 20);
        assert!(!core.asks_about_selection());
        // Nor after going on to a folder.
        folder(&mut core, "/other", 9);
        assert!(!core.asks_about_selection());
    }

    /// Esc on the question means no to both, so Esc twice never quits.
    #[test]
    fn esc_twice_stays_in_full_screen() {
        let mut core = core(EscFullscreen::Ask, false, false);
        press_esc(&mut core);
        core.handle(CoreEvent::DialogResolved(DialogResult::Dismissed(Some(
            DialogKind::QuitPrompt,
        ))));
        assert!(!quits(&core) && !core.windowed);
        assert_eq!(core.settings.esc_fullscreen, EscFullscreen::Ask);
    }
}
