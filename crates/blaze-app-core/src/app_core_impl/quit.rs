//! Esc in full screen: quit, ask first, or only leave full screen.
//!
//! Blaze keeps no history, so quitting by mistake loses your place in the folder, and in full
//! screen Esc usually means "let me out". In a window, Esc always quits.

use super::*;
use crate::app_core::QuitWait;
use crate::settings::EscFullscreen;

impl AppCore {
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
        if self.files_left() == 0
            || std::mem::replace(&mut self.quit_waits, QuitWait::Yes) == QuitWait::Yes
        {
            return true;
        }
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
        self.poll_export();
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

    /// Files still being sorted, and exports still being written.
    fn files_left(&self) -> usize {
        let sorts = self.quick_sort_queue.as_ref().map_or(0, |q| q.pending());
        sorts + self.export.in_flight.len()
    }

    pub(super) fn quitting(&self) -> bool {
        self.quit_waits != QuitWait::No
    }

    fn show_files_left(&mut self) {
        let left = self.files_left();
        let files = if left == 1 { "file" } else { "files" };
        self.show_toast(&format!(
            "Finishing {left} {files}, then quitting. Quit again to stop."
        ));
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
