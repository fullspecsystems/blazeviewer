//! Whether the desktop asks for less motion: GNOME's Settings > Accessibility > Seeing > Reduce Animation, or KDE's animation speed at
//! its fastest. Blinking text in old pictures then stands still. Windows' is `motion.rs`.

use std::sync::{Arc, Mutex};
use winit::window::Window;

/// What the desktop has said since the app's loop looked last.
static TOLD: Mutex<Option<bool>> = Mutex::new(None);

/// Whether less motion is asked for, once the desktop has answered and then whenever it's different.
pub fn news() -> Option<bool> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner()).take()
}

/// Hear of it, and wake the app's loop then.
pub fn watch(window: Arc<Window>) {
    blaze_fonts::portal::follow_motion(move |less| {
        *TOLD.lock().unwrap_or_else(|e| e.into_inner()) = Some(less);
        window.request_redraw();
    });
}
