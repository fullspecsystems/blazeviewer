//! A press that the panels haven't drawn a frame with yet, and the key that comes after it.
//!
//! Everything that waits in the window's queue arrives before Blaze's next turn, and only in that turn do the panels hear of a click: that
//! a field has the keys now, or has lost them. A key in the same queue was still told by what had been before the click. Shift+1 went to
//! Quick Sort, which can move the photo, and Esc closed Blaze instead of the field (Codex, 2027-01-01). So before such a key
//! counts, the panels are drawn once ([`App::panels_catch_up`](crate::App)). Without a press nothing is drawn for a key.

use winit::event::{ElementState, KeyEvent, TouchPhase, WindowEvent};

/// Whether a button or a finger went down or up over the panels since they were last drawn.
#[derive(Default)]
pub struct Unseen(bool);

impl Unseen {
    /// An event that was handed to the panels.
    pub fn hears(&mut self, event: &WindowEvent) {
        self.0 |= match event {
            WindowEvent::MouseInput { .. } => true,
            WindowEvent::Touch(t) => t.phase != TouchPhase::Moved,
            _ => false,
        };
    }

    /// Something else the next frame does that says who has the keys.
    pub fn expects(&mut self) {
        self.0 = true;
    }

    /// The panels were drawn.
    pub fn drawn(&mut self) {
        self.0 = false;
    }

    /// Whether there's such a press.
    pub fn waits(&self) -> bool {
        self.0
    }

    /// Whether the panels have to be drawn before this event: a key going down, or a word from an input method.
    pub fn before(&self, event: &WindowEvent) -> bool {
        self.waits()
            && matches!(
                event,
                WindowEvent::KeyboardInput {
                    event: KeyEvent {
                        state: ElementState::Pressed,
                        ..
                    },
                    ..
                } | WindowEvent::Ime(_)
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::{DeviceId, Ime, MouseButton};

    fn button(state: ElementState) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button: MouseButton::Left,
        }
    }

    /// What's typed right after a click waits for the panels, and only then. (A key event can't be made outside winit, so an input
    /// method's word stands for it. The real window's test sends real keys.)
    #[test]
    fn what_is_typed_after_a_press_waits_for_the_panels() {
        let word = WindowEvent::Ime(Ime::Commit("de".into()));
        for state in [ElementState::Pressed, ElementState::Released] {
            let mut unseen = Unseen::default();
            assert!(!unseen.before(&word), "nothing was pressed");
            unseen.hears(&WindowEvent::Focused(true));
            assert!(!unseen.before(&word));
            unseen.hears(&button(state));
            assert!(unseen.before(&word));
            assert!(!unseen.before(&button(ElementState::Released)));
            unseen.drawn();
            assert!(!unseen.before(&word), "the panels know of it");
        }
        let mut unseen = Unseen::default();
        unseen.expects();
        assert!(unseen.before(&word));
    }
}
