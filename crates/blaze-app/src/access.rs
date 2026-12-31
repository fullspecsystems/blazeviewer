//! What Blaze draws with egui, for screen readers (task #416): Narrator and NVDA on Windows, Orca on Linux.
//!
//! egui describes each frame's widgets in an AccessKit tree when it's asked to, and AccessKit hands that to the system. This
//! module holds the adapter for one window. Nothing is built while no screen reader is connected: egui starts making the
//! tree only when the system first asks for it ([`Access::before_frame`] switches it on), so it costs nothing otherwise.
//!
//! The adapter is made with direct handlers rather than egui-winit's own setup, which wants the app's event loop to carry
//! AccessKit's events: the loop here carries `()`. When the system asks for the tree, or a screen reader asks for an action
//! (pressing a button, moving the focus), the window is asked to draw again, and that frame hands it over.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use blaze_ui::access::{only_the_window, Parents};
use egui::accesskit::{
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate,
};
use egui_winit::accesskit_winit::Adapter;
use winit::event::WindowEvent;
use winit::window::Window;

/// What the system asked for since the last frame.
#[derive(Default)]
struct Inbox {
    /// A screen reader is connected and wants the tree.
    wanted: AtomicBool,
    actions: Mutex<Vec<ActionRequest>>,
    /// A screen reader asked or acted since the last frame, which has to be drawn even if nothing else changed: the main
    /// window's panels draw only when something did, and a panel wasn't there for Narrator until the mouse moved (Armin).
    owed: AtomicBool,
}

/// The screen readers' view of one window drawn with egui.
pub struct Access {
    adapter: Adapter,
    inbox: Arc<Inbox>,
    /// egui has been told to build the tree.
    building: bool,
    /// What was in what, in the tree that the system has.
    parents: Parents,
}

/// Asks the window to draw again; the system's handlers may be called on another thread.
struct Wake(Arc<Window>);

impl Wake {
    fn now(&self) {
        self.0.request_redraw();
    }
}

struct Activation(Arc<Inbox>, Wake);
struct Actions(Arc<Inbox>, Wake);
struct Deactivation(Arc<Inbox>);

impl ActivationHandler for Activation {
    /// The tree comes with the next frame, which this asks for.
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.wanted.store(true, Ordering::Release);
        self.0.owed.store(true, Ordering::Release);
        self.1.now();
        None
    }
}

impl ActionHandler for Actions {
    fn do_action(&mut self, request: ActionRequest) {
        if let Ok(mut actions) = self.0.actions.lock() {
            actions.push(request);
        }
        self.0.owed.store(true, Ordering::Release);
        self.1.now();
    }
}

impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {
        self.0.wanted.store(false, Ordering::Release);
    }
}

impl Access {
    /// For `window`, which must not have been shown yet: AccessKit's adapter has to be there before the system first looks.
    pub fn new(window: &Arc<Window>) -> Self {
        let inbox = Arc::new(Inbox::default());
        let adapter = Adapter::with_direct_handlers(
            window,
            Activation(inbox.clone(), Wake(window.clone())),
            Actions(inbox.clone(), Wake(window.clone())),
            Deactivation(inbox.clone()),
        );
        Self {
            adapter,
            inbox,
            building: false,
            parents: Parents::default(),
        }
    }

    /// A screen reader asked for the tree or for something to be done since the last time: a frame is owed, whatever else
    /// says nothing changed. Taken once.
    pub fn owes_frame(&self) -> bool {
        self.inbox.owed.swap(false, Ordering::AcqRel)
    }

    /// Each of the window's events, as egui-winit's adapter would have it: focus and size matter to the system.
    pub fn on_event(&mut self, window: &Window, event: &WindowEvent) {
        self.adapter.process_event(window, event);
    }

    /// Before a frame: egui builds the tree from now on if a screen reader has asked for it, and what it asked to be done
    /// goes in with the frame's input.
    pub fn before_frame(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let wanted = self.inbox.wanted.load(Ordering::Acquire);
        if wanted && !self.building {
            ctx.enable_accesskit();
        }
        self.building = wanted;
        if let Ok(mut actions) = self.inbox.actions.lock() {
            raw.events
                .extend(actions.drain(..).map(egui::Event::AccessKitActionRequest));
        }
    }

    /// Nothing of egui's is shown any more, and no frame will say so: the system is given a tree with only the window, so
    /// that a screen reader doesn't go on finding panels that were hidden (Armin: their lines stayed, and did nothing).
    pub fn nothing_shown(&mut self) {
        if !self.building {
            return;
        }
        self.parents.forget();
        self.adapter.update_if_active(only_the_window);
    }

    /// After a frame: its tree to the system, if one is connected.
    pub fn after_frame(&mut self, output: &mut egui::PlatformOutput) {
        if let Some(update) = output.accesskit_update.take() {
            if self.parents.moved(&update) {
                self.adapter.update_if_active(only_the_window);
            }
            self.adapter.update_if_active(|| update);
        }
    }
}
