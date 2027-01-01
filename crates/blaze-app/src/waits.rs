//! While Blaze asks something, the viewer behind the question waits.
//!
//! Its keys did so already. But a click on the toolbar's Trash button moved the photo in sight to the Recycle Bin, while the question asked about the one before (Armin,
//! 2026-12-31). Windows has a way for this that its own questions use: their owner is switched off, with its menus and all controls in it. Elsewhere the viewer passes over
//! clicks by itself ([`waits_for`]).

use std::sync::atomic::{AtomicUsize, Ordering};
use winit::event::{ElementState, WindowEvent};
use winit::window::Window;

/// How many questions are open. One can take another's place, and the new one is there before the old one goes.
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Whether a question is open, and the viewer waits.
pub fn any_open() -> bool {
    OPEN.load(Ordering::Acquire) > 0
}

/// The viewer waits as long as this is there. **It has to go before the question's window does:** when the owner of a closing window is switched off, Windows brings another
/// program to the front.
pub struct Waits {
    #[cfg(windows)]
    viewer: Option<isize>,
}

impl Waits {
    pub fn new(viewer: &Window) -> Self {
        #[cfg(windows)]
        return Self::of(crate::hwnd_of(viewer).unwrap_or_default());
        #[cfg(not(windows))]
        {
            OPEN.fetch_add(1, Ordering::AcqRel);
            let _ = viewer;
            Self {}
        }
    }

    /// The same for the window with this handle.
    #[cfg(windows)]
    pub fn of(viewer: isize) -> Self {
        OPEN.fetch_add(1, Ordering::AcqRel);
        let viewer = (viewer != 0).then_some(viewer);
        switch(viewer, false);
        Self { viewer }
    }
}

impl Drop for Waits {
    fn drop(&mut self) {
        let last = OPEN.fetch_sub(1, Ordering::AcqRel) == 1;
        #[cfg(windows)]
        if last {
            switch(self.viewer, true);
        }
        #[cfg(not(windows))]
        let _ = last;
    }
}

#[cfg(windows)]
fn switch(viewer: Option<isize>, on: bool) {
    use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::EnableWindow};
    if let Some(viewer) = viewer {
        // SAFETY: a window's handle. If that's gone, Windows says so and does nothing.
        let _ = unsafe { EnableWindow(HWND(viewer as *mut core::ffi::c_void), on) };
    }
}

/// What to do with an event of the viewer while a question is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// It isn't for the photos: a new size, a button that's let go, a key, which has rules of its own.
    AsEver,
    Nothing,
    /// A click brings the question forward.
    ShowQuestion,
}

pub fn waits_for(event: &WindowEvent) -> Then {
    match event {
        WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        } => Then::ShowQuestion,
        WindowEvent::MouseWheel { .. } | WindowEvent::DroppedFile(_) => Then::Nothing,
        _ => Then::AsEver,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::{DeviceId, MouseButton, MouseScrollDelta, TouchPhase};

    #[test]
    fn a_click_behind_a_question_shows_the_question() {
        let device_id = DeviceId::dummy();
        let click = |state| WindowEvent::MouseInput {
            device_id,
            state,
            button: MouseButton::Left,
        };
        assert_eq!(waits_for(&click(ElementState::Pressed)), Then::ShowQuestion);
        // The button that was held when the question came is let go: Next doesn't go on for ever.
        assert_eq!(waits_for(&click(ElementState::Released)), Then::AsEver);
        let wheel = WindowEvent::MouseWheel {
            device_id,
            delta: MouseScrollDelta::LineDelta(0.0, 1.0),
            phase: TouchPhase::Moved,
        };
        assert_eq!(waits_for(&wheel), Then::Nothing);
        assert_eq!(waits_for(&WindowEvent::RedrawRequested), Then::AsEver);
    }
}
