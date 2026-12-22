//! Keep the screen on while a video or slideshow plays, by asking the Linux desktop over D-Bus.
//!
//! The answer can take a moment, so a thread of its own does the asking. The desktop drops the
//! request by itself if Blaze closes or crashes.

use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;

use gio::glib::{ToVariant, Variant};

/// A desktop service that can hold the screen on. KDE, GNOME and Xfce answer to the first; the
/// second is GNOME's own, which Cinnamon and MATE have too.
struct Service {
    name: &'static str,
    path: &'static str,
    ask: &'static str,
    drop: &'static str,
    request: fn() -> Variant,
}

const APP: &str = "Blaze Viewer";
const REASON: &str = "Playing a video or slideshow";
const SERVICES: [Service; 2] = [
    Service {
        name: "org.freedesktop.ScreenSaver",
        path: "/org/freedesktop/ScreenSaver",
        ask: "Inhibit",
        drop: "UnInhibit",
        request: || (APP, REASON).to_variant(),
    },
    Service {
        name: "org.gnome.SessionManager",
        path: "/org/gnome/SessionManager",
        ask: "Inhibit",
        drop: "Uninhibit",
        // No window id, and 8: don't call the session idle.
        request: || (APP, 0u32, REASON, 8u32).to_variant(),
    },
];

/// Hold the screen on, or let it sleep again. Returns at once.
pub fn set(on: bool) {
    static WORKER: OnceLock<Option<Sender<bool>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("display-awake".into())
            .spawn(move || {
                let mut held = None;
                while let Ok(mut on) = rx.recv() {
                    // Only the latest wish matters.
                    while let Ok(newer) = rx.try_recv() {
                        on = newer;
                    }
                    match (on, held.take()) {
                        (true, None) => held = hold(),
                        (false, Some(request)) => release(request),
                        (_, same) => held = same,
                    }
                }
            })
            .ok()
            .map(|_| tx)
    });
    if let Some(worker) = worker {
        let _ = worker.send(on);
    }
}

fn hold() -> Option<(&'static Service, u32)> {
    let held = SERVICES.iter().find_map(|service| {
        let answer = call(service, service.ask, (service.request)())?;
        Some((service, answer.child_value(0).get::<u32>()?))
    });
    if held.is_none() {
        eprintln!("video: this desktop has no way to keep the screen on");
    }
    held
}

fn release((service, cookie): (&'static Service, u32)) {
    call(service, service.drop, (cookie,).to_variant());
}

fn call(service: &Service, method: &str, body: Variant) -> Option<Variant> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let answer = bus.call_sync(
        Some(service.name),
        service.path,
        service.name,
        method,
        Some(&body),
        None,
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
    );
    answer.ok()
}
