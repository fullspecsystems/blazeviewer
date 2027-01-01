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
    ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, NodeId, TreeUpdate,
};
use egui_winit::accesskit_winit::Adapter;
use winit::event::WindowEvent;
use winit::window::Window;

use crate::text_page::access::{Asked, Spoken};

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

impl Inbox {
    /// What a screen reader asked to be done since the last frame: nothing while the window `waits`, and it's gone then.
    fn take(&self, waits: bool) -> Vec<ActionRequest> {
        let Ok(mut actions) = self.actions.lock() else {
            return Vec::new();
        };
        let all: Vec<ActionRequest> = actions.drain(..).collect();
        match waits {
            true => Vec::new(),
            false => all,
        }
    }
}

/// The screen readers' view of one window drawn with egui.
pub struct Access {
    adapter: Adapter,
    inbox: Arc<Inbox>,
    /// egui has been told to build the tree.
    building: bool,
    /// What was in what, in the tree that the system has.
    parents: Parents,
    /// What a screen reader wants of the text on the screen.
    asked: Vec<Asked>,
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
            asked: Vec::new(),
        }
    }

    /// A screen reader wants to know what's there.
    pub fn listens(&self) -> bool {
        self.inbox.wanted.load(Ordering::Acquire)
    }

    /// What was asked of the text since the last time.
    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.asked)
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
    /// `waits`: the window is switched off behind a question ([`crate::waits`]), and what a screen reader asked to be done
    /// in it is let go, as a click would be. It's so for everybody, a screen reader too (Rowan).
    /// `text`: the one on the screen, which egui knows nothing about.
    pub fn before_frame(
        &mut self,
        ctx: &egui::Context,
        raw: &mut egui::RawInput,
        waits: bool,
        text: Option<&Spoken>,
    ) {
        let wanted = self.inbox.wanted.load(Ordering::Acquire);
        if wanted && !self.building {
            ctx.enable_accesskit();
        }
        self.building = wanted;
        for request in self.inbox.take(waits) {
            let asked = text.and_then(|t| t.asked(&request));
            if asked == Some(Asked::Keys) {
                // They may have been a button's until now.
                let had = ctx.memory(|m| m.focused());
                had.inspect(|id| ctx.memory_mut(|m| m.surrender_focus(*id)));
            }
            match asked {
                Some(asked) => self.asked.push(asked),
                None => (raw.events).push(egui::Event::AccessKitActionRequest(request)),
            }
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

    /// After a frame: its tree to the system, if one is connected. `text`: the document that has the keys when nothing of egui's does.
    pub fn after_frame(&mut self, output: &mut egui::PlatformOutput, text: Option<egui::Id>) {
        if let Some(mut update) = output.accesskit_update.take() {
            focus_text(&mut update, text);
            if self.parents.moved(&update) {
                self.adapter.update_if_active(only_the_window);
            }
            self.adapter.update_if_active(|| update);
        }
    }
}

/// Somebody who looks at a text is in it, though egui thinks that they're nowhere.
fn focus_text(update: &mut TreeUpdate, text: Option<egui::Id>) {
    let Some(text) = text.map(|id| NodeId(id.value())) else {
        return;
    };
    let nowhere = (update.tree.as_ref()).is_some_and(|t| t.root == update.focus);
    if nowhere && update.nodes.iter().any(|(id, _)| *id == text) {
        update.focus = text;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::{Action, NodeId};

    /// What a screen reader asked to be done in the main window while a question is open is let go, not kept for later
    /// (Rowan: a viewer that's switched off is so for everybody). Afterwards its requests come as before.
    #[test]
    fn a_screen_readers_press_behind_a_question_goes_nowhere() {
        let inbox = Inbox::default();
        let press = || ActionRequest {
            action: Action::Default,
            target: NodeId(7),
            data: None,
        };
        inbox.actions.lock().unwrap().push(press());
        assert!(inbox.take(true).is_empty(), "nothing behind the question");
        assert!(
            inbox.take(false).is_empty(),
            "and nothing kept for after it"
        );
        inbox.actions.lock().unwrap().push(press());
        assert_eq!(inbox.take(false).len(), 1);
    }
    /// A text has the focus while no button does, and only if it's there.
    #[test]
    fn whoever_looks_at_a_text_is_in_it() {
        use egui::accesskit::Role;
        let text = egui::Id::new("text");
        let frame = |with_text: bool, button: bool| {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut update = None;
            for _ in 0..3 {
                let out = ctx.run(egui::RawInput::default(), |ctx| {
                    if with_text {
                        ctx.accesskit_node_builder(text, |b| b.set_role(Role::Document));
                    }
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let there = ui.button("Press");
                        if button {
                            there.request_focus();
                        }
                    });
                });
                update = out.platform_output.accesskit_update.or(update);
            }
            let mut update = update.unwrap();
            focus_text(&mut update, Some(text));
            update.focus == NodeId(text.value())
        };
        assert!(frame(true, false));
        assert!(!frame(true, true), "a button has the keys");
        assert!(!frame(false, false), "no text");
    }
}
