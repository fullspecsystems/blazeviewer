//! Precision-touchpad gestures on Windows, through Direct Manipulation (task #158).
//!
//! A precision touchpad's two-finger swipe reaches a plain window as `WM_MOUSEWHEEL`, which
//! winit reports as `LineDelta`, exactly like a notched mouse wheel; a pinch arrives as
//! Ctrl+wheel steps. Nothing in those messages says which device sent them (the per-message
//! source API reports "mouse" for touchpad scrolling), so a 3D model couldn't zoom on the wheel
//! and still turn on a swipe, the way it does on a Mac.
//!
//! Direct Manipulation is how Windows hands an app the touchpad itself: the window registers a
//! viewport, and at the start of each touchpad contact (`DM_POINTERHITTEST`) we give the
//! contact to it (`SetContact`). From then on the swipe and the pinch arrive as a content
//! transform (pan offsets and a scale, with inertia after a flick) instead of wheel messages,
//! while a real mouse wheel keeps arriving as a wheel. Chromium and Firefox drive precision
//! touchpads this way, and so does Blender, whose swipe turns the view and pinch zooms it.
//! The viewport is a stand-in that never draws anything: `MANUALUPDATE` means we step it
//! ourselves, once per frame while a gesture runs, and read the transform back.
//!
//! Each gesture then reaches the core exactly as the Mac's trackpad does: a swipe is a
//! pixel-precise `Scroll` (pans a photo, turns a model) and a pinch is a `Pinch`.
//!
//! A contact that starts over an egui panel isn't taken, so the panel still scrolls on wheel
//! messages. `PB_DIRECT_MANIPULATION=0` turns the whole thing off (the old wheel path), and
//! `PB_TOUCHPAD_DIAG=1` logs each status change and gesture to stderr (no paths, no pixels).
//!
//! [`Tracker`] is the pure half: it turns Direct Manipulation's cumulative transforms and
//! status changes into per-update gestures, and is unit-tested. The whole module is Windows-only
//! (`main.rs` declares it `cfg(windows)`).

/// A content scale this close to 1 is a pan, not a pinch.
const SCALE_EPS: f32 = 1e-4;
/// Translation changes smaller than this (pixels) are noise.
const MOVE_EPS: f32 = 0.01;

/// What one content update means for the viewer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// A two-finger swipe (or its inertia), in physical pixels; positive is right / down, the
    /// way the content follows the fingers.
    Pan { dx: f32, dy: f32 },
    /// A pinch: multiply the zoom by `factor` (> 1 spreads, zooming in).
    Pinch { factor: f32 },
    /// The fingers came down, left, or the movement is over ([`touch_of`]), so the core knows which swipes are one
    /// movement however long the fingers rest (the waveform's slide, task #326).
    Touch(blaze_app_core::contract::Touch),
}

/// What a status change means for the fingers: running is down (also when they come down again during a glide),
/// running into inertia is lifted, and ready, or any other stop, after either is over. `None` for the rest.
pub fn touch_of(current: Status, previous: Status) -> Option<blaze_app_core::contract::Touch> {
    use blaze_app_core::contract::Touch;
    let moving = |s: Status| matches!(s, Status::Running | Status::Inertia);
    match (previous, current) {
        (p, c) if p == c => None,
        (_, Status::Running) => Some(Touch::Down),
        (Status::Running, Status::Inertia) => Some(Touch::Lifted),
        (p, _) if moving(p) => Some(Touch::Over),
        _ => None,
    }
}

/// Direct Manipulation's viewport status, reduced to the states the tracker acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Fingers down and moving.
    Running,
    /// Fingers lifted after a flick; the content still glides.
    Inertia,
    /// The gesture is over.
    Ready,
    /// Building, enabled, disabled, suspended, autocompleting: nothing to act on.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    None,
    Pan,
    Pinch,
    /// The glide after a swipe: still pans.
    Fling,
}

/// Turns the cumulative content transform of one gesture into per-update deltas.
///
/// A gesture is a pan until its scale moves, then a pinch for the rest of it. Direct
/// Manipulation can start a slow pinch with a little translation, and once the content scales
/// (about the fingers' centre) its translation is noise, so a pinch never pans.
#[derive(Debug, Clone, Copy)]
pub struct Tracker {
    kind: Kind,
    scale: f32,
    x: f32,
    y: f32,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            kind: Kind::None,
            scale: 1.0,
            x: 0.0,
            y: 0.0,
        }
    }
}

impl Tracker {
    /// A new content transform: the gesture's total scale and translation so far. Returns the
    /// change since the last one, or `None` when there's nothing to act on.
    pub fn content(&mut self, scale: f32, x: f32, y: f32) -> Option<Gesture> {
        if !(scale.is_finite() && scale > 0.0 && x.is_finite() && y.is_finite()) {
            return None; // Windows has been seen to report a zero scale
        }
        let scaled = (scale - 1.0).abs() > SCALE_EPS;
        self.kind = match self.kind {
            Kind::None | Kind::Pan if scaled => Kind::Pinch,
            Kind::None => Kind::Pan,
            k => k,
        };
        let out = match self.kind {
            Kind::Pan | Kind::Fling => {
                let (dx, dy) = (x - self.x, y - self.y);
                (dx.abs() > MOVE_EPS || dy.abs() > MOVE_EPS).then_some(Gesture::Pan { dx, dy })
            }
            Kind::Pinch => {
                let factor = scale / self.scale;
                ((factor - 1.0).abs() > SCALE_EPS).then_some(Gesture::Pinch { factor })
            }
            Kind::None => None,
        };
        self.scale = scale;
        self.x = x;
        self.y = y;
        out
    }

    /// The viewport's status changed. Returns whether its content must be put back at the
    /// identity transform (the gesture ended away from it), so the next gesture starts fresh.
    pub fn status(&mut self, current: Status, previous: Status) -> bool {
        if current == previous {
            return false;
        }
        match current {
            // A glide only follows a swipe. After a pinch the fingers' last drift would pan, so
            // the gesture stays a pinch (and inertia only translates, so nothing more happens).
            Status::Inertia if previous == Status::Running && self.kind == Kind::Pan => {
                self.kind = Kind::Fling;
                false
            }
            // Fingers down again during a glide: a new gesture, measured from where it is.
            Status::Running if previous == Status::Inertia => {
                self.kind = Kind::None;
                false
            }
            Status::Ready => {
                let moved = self.scale != 1.0 || self.x != 0.0 || self.y != 0.0;
                *self = Self::default();
                moved
            }
            _ => false,
        }
    }
}

/// Whether Direct Manipulation should be used: on unless `PB_DIRECT_MANIPULATION=0`.
pub fn enabled() -> bool {
    std::env::var("PB_DIRECT_MANIPULATION").map_or(true, |v| v != "0")
}

fn diag_on() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("PB_TOUCHPAD_DIAG").is_ok_and(|v| v != "0"))
}

fn diag(msg: std::fmt::Arguments) {
    if diag_on() {
        eprintln!("PB touchpad {msg}");
    }
}

pub use win::Touchpad;

mod win {
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use windows::core::{implement, Ref, Result};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::DirectManipulation::{
        DirectManipulationManager, IDirectManipulationContent,
        IDirectManipulationFrameInfoProvider, IDirectManipulationManager,
        IDirectManipulationUpdateManager, IDirectManipulationViewport,
        IDirectManipulationViewportEventHandler, IDirectManipulationViewportEventHandler_Impl,
        DIRECTMANIPULATION_CONFIGURATION_INTERACTION, DIRECTMANIPULATION_CONFIGURATION_SCALING,
        DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA,
        DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X,
        DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y, DIRECTMANIPULATION_INERTIA,
        DIRECTMANIPULATION_READY, DIRECTMANIPULATION_RUNNING, DIRECTMANIPULATION_STATUS,
        DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Input::Pointer::GetPointerType;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        DM_POINTERHITTEST, POINTER_INPUT_TYPE, PT_TOUCHPAD,
    };

    use super::{diag, touch_of, Gesture, Status, Tracker};

    /// The stand-in viewport's size. It never draws; its content's translation is unbounded and
    /// is put back at the origin after every gesture.
    const VIEW: i32 = 1000;
    /// This window subclass's id (any constant unique to this module).
    const SUBCLASS_ID: usize = 0x5042_544f; // "PBTO"
    /// How long a taken contact may sit without the viewport starting to run before we stop
    /// stepping it (a resting finger, a tap): so the loop never stays awake for nothing.
    const ARM_TIMEOUT: Duration = Duration::from_millis(500);

    /// State the event handler and the window subclass share with the shell (all on the UI
    /// thread; the mutex is never held across a Direct Manipulation call, which can call back).
    #[derive(Default)]
    struct Shared {
        tracker: Tracker,
        out: Vec<Gesture>,
        running: bool,
        armed: Option<Instant>,
        /// Whether a new contact may be taken (the pointer is over the photo, not a panel).
        accepting: bool,
    }

    fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
        s.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn status_of(s: DIRECTMANIPULATION_STATUS) -> Status {
        match s {
            DIRECTMANIPULATION_RUNNING => Status::Running,
            DIRECTMANIPULATION_INERTIA => Status::Inertia,
            DIRECTMANIPULATION_READY => Status::Ready,
            _ => Status::Other,
        }
    }

    #[implement(IDirectManipulationViewportEventHandler)]
    struct Handler {
        shared: Arc<Mutex<Shared>>,
    }

    impl IDirectManipulationViewportEventHandler_Impl for Handler_Impl {
        fn OnViewportStatusChanged(
            &self,
            viewport: Ref<IDirectManipulationViewport>,
            current: DIRECTMANIPULATION_STATUS,
            previous: DIRECTMANIPULATION_STATUS,
        ) -> Result<()> {
            let (cur, prev) = (status_of(current), status_of(previous));
            let reset = {
                let mut s = lock(&self.shared);
                s.running = matches!(cur, Status::Running | Status::Inertia);
                if s.running {
                    s.armed = None;
                }
                // Into the same queue as the swipes, so Down comes before the first of them.
                if let Some(touch) = touch_of(cur, prev) {
                    s.out.push(Gesture::Touch(touch));
                }
                s.tracker.status(cur, prev)
            };
            diag(format_args!(
                "status {:?} -> {:?} (dm {} -> {})",
                prev, cur, previous.0, current.0
            ));
            if reset {
                if let Some(vp) = viewport.as_ref() {
                    // SAFETY: a live viewport handed to us by Direct Manipulation; the lock is
                    // released, so the content update this triggers can take it.
                    unsafe { vp.ZoomToRect(0.0, 0.0, VIEW as f32, VIEW as f32, false)? };
                }
            }
            Ok(())
        }

        fn OnViewportUpdated(&self, _viewport: Ref<IDirectManipulationViewport>) -> Result<()> {
            Ok(())
        }

        fn OnContentUpdated(
            &self,
            _viewport: Ref<IDirectManipulationViewport>,
            content: Ref<IDirectManipulationContent>,
        ) -> Result<()> {
            let Some(content) = content.as_ref() else {
                return Ok(());
            };
            // [scale x, skew, skew, scale y, translate x, translate y]
            let mut m = [0f32; 6];
            // SAFETY: a live content object handed to us by Direct Manipulation.
            unsafe { content.GetContentTransform(&mut m)? };
            let mut s = lock(&self.shared);
            if let Some(g) = s.tracker.content(m[0], m[4], m[5]) {
                s.out.push(g);
            }
            Ok(())
        }
    }

    /// What the window subclass needs at a touchpad's first contact.
    struct HitTarget {
        viewport: IDirectManipulationViewport,
        shared: Arc<Mutex<Shared>>,
    }

    /// Watches the winit window's messages for `DM_POINTERHITTEST`, the first message of each
    /// touchpad contact, and gives touchpad contacts over the photo to the viewport. Everything
    /// is passed on unchanged.
    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        refdata: usize,
    ) -> LRESULT {
        if msg == DM_POINTERHITTEST && refdata != 0 {
            // SAFETY: `refdata` is the `HitTarget` the `Touchpad` boxed for this subclass; it
            // frees it only after removing the subclass.
            let target = unsafe { &*(refdata as *const HitTarget) };
            let id = (wparam.0 & 0xFFFF) as u32; // GET_POINTERID_WPARAM
            let mut kind = POINTER_INPUT_TYPE::default();
            // SAFETY: a plain query on the pointer this message is about.
            let touchpad = unsafe { GetPointerType(id, &mut kind) }.is_ok() && kind == PT_TOUCHPAD;
            let take = touchpad && {
                let mut s = lock(&target.shared);
                if s.accepting {
                    s.armed = Some(Instant::now());
                }
                s.accepting
            };
            if take {
                // SAFETY: the viewport lives as long as the subclass; no lock is held.
                let ok = unsafe { target.viewport.SetContact(id) }.is_ok();
                diag(format_args!("contact {id} taken (ok {ok})"));
            } else if touchpad {
                diag(format_args!(
                    "contact {id} left to the wheel (over a panel)"
                ));
            }
        }
        // SAFETY: the documented way to pass a message on from a subclass procedure.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    /// The main window's Direct Manipulation viewport. Dropping it tears everything down.
    pub struct Touchpad {
        hwnd: HWND,
        manager: IDirectManipulationManager,
        updates: IDirectManipulationUpdateManager,
        viewport: IDirectManipulationViewport,
        cookie: Option<u32>,
        shared: Arc<Mutex<Shared>>,
        hit: *mut HitTarget,
        /// Reused each frame, so delivering gestures never allocates.
        batch: Vec<Gesture>,
    }

    impl Touchpad {
        /// Register the window (`hwnd` from winit) for touchpad gestures. Must run on the
        /// window's thread. On failure the window keeps getting wheel messages, as before.
        pub fn new(hwnd: isize) -> Result<Touchpad> {
            let hwnd = HWND(hwnd as *mut core::ffi::c_void);
            let shared = Arc::new(Mutex::new(Shared {
                accepting: true,
                ..Shared::default()
            }));
            // SAFETY: standard COM setup on the UI thread. COM is already initialized there
            // (winit's OLE init), so this is a balanced no-op that only guards a missing init.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let manager: IDirectManipulationManager =
                    CoCreateInstance(&DirectManipulationManager, None, CLSCTX_INPROC_SERVER)?;
                let updates: IDirectManipulationUpdateManager = manager.GetUpdateManager()?;
                let viewport: IDirectManipulationViewport =
                    manager.CreateViewport(None::<&IDirectManipulationFrameInfoProvider>, hwnd)?;
                let mut pad = Touchpad {
                    hwnd,
                    manager,
                    updates,
                    viewport,
                    cookie: None,
                    shared,
                    hit: std::ptr::null_mut(),
                    batch: Vec::with_capacity(8),
                };
                // From here on, `pad`'s Drop undoes whatever was set up if a step fails.
                pad.viewport.ActivateConfiguration(
                    DIRECTMANIPULATION_CONFIGURATION_INTERACTION
                        | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X
                        | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y
                        | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA
                        | DIRECTMANIPULATION_CONFIGURATION_SCALING,
                )?;
                pad.viewport
                    .SetViewportOptions(DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE)?;
                let handler: IDirectManipulationViewportEventHandler = Handler {
                    shared: Arc::clone(&pad.shared),
                }
                .into();
                pad.cookie = Some(pad.viewport.AddEventHandler(Some(hwnd), &handler)?);
                pad.viewport.SetViewportRect(&RECT {
                    left: 0,
                    top: 0,
                    right: VIEW,
                    bottom: VIEW,
                })?;
                pad.manager.Activate(hwnd)?;
                pad.viewport.Enable()?;
                let hit = Box::into_raw(Box::new(HitTarget {
                    viewport: pad.viewport.clone(),
                    shared: Arc::clone(&pad.shared),
                }));
                if SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, hit as usize).as_bool()
                {
                    pad.hit = hit;
                } else {
                    drop(Box::from_raw(hit));
                    return Err(windows::core::Error::from_thread());
                }
                diag(format_args!("ready"));
                Ok(pad)
            }
        }

        /// Whether a contact starting now may be taken: false while the pointer is over an egui
        /// panel, so the panel keeps scrolling on wheel messages.
        pub fn set_accepting(&self, on: bool) {
            lock(&self.shared).accepting = on;
        }

        /// Step the viewport one frame if a gesture is running, and hand each resulting gesture
        /// to `deliver`. Call once per loop turn; a no-op when idle.
        pub fn pump(&mut self, now: Instant, mut deliver: impl FnMut(Gesture)) {
            let step = {
                let mut s = lock(&self.shared);
                if s.armed
                    .is_some_and(|t| now.saturating_duration_since(t) > ARM_TIMEOUT)
                {
                    s.armed = None;
                }
                s.running || s.armed.is_some()
            };
            if step {
                // SAFETY: our own update manager, on the UI thread, with no lock held (the
                // content callback this triggers takes it).
                let _ = unsafe {
                    self.updates
                        .Update(None::<&IDirectManipulationFrameInfoProvider>)
                };
            }
            std::mem::swap(&mut self.batch, &mut lock(&self.shared).out);
            for g in self.batch.drain(..) {
                diag(format_args!("{g:?}"));
                deliver(g);
            }
        }

        /// When the loop must wake next: one frame from now while a gesture runs, else never.
        pub fn wake(&self, now: Instant, frame: Duration) -> Option<Instant> {
            let s = lock(&self.shared);
            (s.running || s.armed.is_some()).then(|| now + frame)
        }
    }

    impl Drop for Touchpad {
        fn drop(&mut self) {
            // SAFETY: undoing `new` in reverse on the UI thread. The subclass goes first, so
            // its `HitTarget` is never read after it's freed; on a window already destroyed the
            // removal fails harmlessly (the subclass went with the window).
            unsafe {
                if !self.hit.is_null() {
                    let _ = RemoveWindowSubclass(self.hwnd, Some(subclass_proc), SUBCLASS_ID);
                    drop(Box::from_raw(self.hit));
                    self.hit = std::ptr::null_mut();
                }
                let _ = self.viewport.Stop();
                if let Some(cookie) = self.cookie.take() {
                    let _ = self.viewport.RemoveEventHandler(cookie);
                }
                let _ = self.viewport.Abandon();
                let _ = self.manager.Deactivate(self.hwnd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swipe_reports_the_movement_since_the_last_update() {
        let mut t = Tracker::default();
        assert_eq!(
            t.content(1.0, 3.0, -4.0),
            Some(Gesture::Pan { dx: 3.0, dy: -4.0 })
        );
        assert_eq!(
            t.content(1.0, 5.0, -4.0),
            Some(Gesture::Pan { dx: 2.0, dy: 0.0 })
        );
        assert_eq!(
            t.content(1.0, 5.0, -4.0),
            None,
            "no movement, nothing to do"
        );
    }

    #[test]
    fn a_pinch_reports_the_zoom_step_and_never_pans() {
        let mut t = Tracker::default();
        let Some(Gesture::Pinch { factor }) = t.content(1.1, 8.0, 8.0) else {
            panic!("a scale change is a pinch");
        };
        assert!((factor - 1.1).abs() < 1e-6);
        let Some(Gesture::Pinch { factor }) = t.content(1.21, 30.0, 2.0) else {
            panic!("still a pinch");
        };
        assert!(
            (factor - 1.1).abs() < 1e-5,
            "each step is relative to the last"
        );
        assert_eq!(
            t.content(1.21, 50.0, 50.0),
            None,
            "the drift of a pinch never pans"
        );
    }

    #[test]
    fn a_slow_pinch_that_starts_as_a_swipe_becomes_a_pinch() {
        let mut t = Tracker::default();
        assert!(matches!(
            t.content(1.0, 1.0, 0.0),
            Some(Gesture::Pan { .. })
        ));
        assert!(matches!(
            t.content(0.95, 1.5, 0.5),
            Some(Gesture::Pinch { .. })
        ));
        assert_eq!(t.content(0.95, 9.0, 9.0), None);
    }

    #[test]
    fn a_flick_keeps_panning_through_its_glide() {
        let mut t = Tracker::default();
        t.content(1.0, 10.0, 0.0);
        assert!(!t.status(Status::Inertia, Status::Running));
        assert_eq!(
            t.content(1.0, 14.0, 0.0),
            Some(Gesture::Pan { dx: 4.0, dy: 0.0 })
        );
    }

    #[test]
    fn the_glide_after_a_pinch_does_not_pan() {
        let mut t = Tracker::default();
        t.content(1.2, 0.0, 0.0);
        t.status(Status::Inertia, Status::Running);
        assert_eq!(t.content(1.2, 20.0, 0.0), None);
    }

    #[test]
    fn fingers_down_during_a_glide_start_a_new_gesture_from_where_it_is() {
        let mut t = Tracker::default();
        t.content(1.0, 10.0, 0.0);
        t.status(Status::Inertia, Status::Running);
        t.content(1.0, 14.0, 0.0);
        t.status(Status::Running, Status::Inertia);
        // The new gesture is measured from the glide's last position, not from zero...
        assert_eq!(
            t.content(1.0, 15.0, 0.0),
            Some(Gesture::Pan { dx: 1.0, dy: 0.0 })
        );
        // ...and may be a pinch this time.
        assert!(matches!(
            t.content(1.3, 15.0, 0.0),
            Some(Gesture::Pinch { .. })
        ));
    }

    #[test]
    fn the_end_of_a_gesture_resets_only_a_moved_viewport() {
        let mut t = Tracker::default();
        assert!(!t.status(Status::Ready, Status::Running), "nothing moved");
        t.content(1.0, 6.0, 0.0);
        assert!(
            t.status(Status::Ready, Status::Running),
            "put the content back"
        );
        // After the reset the content is at the origin again: the reset's own update is no move.
        assert_eq!(t.content(1.0, 0.0, 0.0), None);
        assert!(
            !t.status(Status::Ready, Status::Ready),
            "a repeated status is ignored"
        );
    }

    #[test]
    fn nonsense_transforms_are_ignored() {
        let mut t = Tracker::default();
        assert_eq!(t.content(0.0, 5.0, 5.0), None, "a zero scale");
        assert_eq!(t.content(f32::NAN, 5.0, 5.0), None);
        assert_eq!(t.content(1.0, f32::INFINITY, 0.0), None);
        assert_eq!(
            t.content(1.0, 2.0, 0.0),
            Some(Gesture::Pan { dx: 2.0, dy: 0.0 })
        );
    }

    /// The fingers as the core hears them (task #326): down when it runs, lifted into a glide, over when it's done.
    #[test]
    fn status_changes_tell_when_the_fingers_come_down_and_the_movement_ends() {
        use blaze_app_core::contract::Touch;
        use Status::*;
        let walk = |steps: &[Status]| -> Vec<Touch> {
            steps
                .windows(2)
                .filter_map(|w| touch_of(w[1], w[0]))
                .collect()
        };
        assert_eq!(
            walk(&[Ready, Running, Inertia, Ready]),
            [Touch::Down, Touch::Lifted, Touch::Over],
            "a flick"
        );
        assert_eq!(
            walk(&[Ready, Running, Ready]),
            [Touch::Down, Touch::Over],
            "lifted without a glide"
        );
        assert_eq!(
            walk(&[Ready, Running, Inertia, Running, Ready]),
            [Touch::Down, Touch::Lifted, Touch::Down, Touch::Over],
            "down again during the glide"
        );
        assert_eq!(
            walk(&[Ready, Running, Other, Ready]),
            [Touch::Down, Touch::Over],
            "stopped another way, and over only once"
        );
        assert_eq!(walk(&[Other, Ready, Ready]), [], "nothing moved");
    }
}
