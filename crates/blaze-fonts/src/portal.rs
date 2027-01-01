//! What a Linux desktop is set to. Its portal is asked over D-Bus if it's running, and Blaze starts no program for it. It's beside the
//! fonts because they were the first to ask. Settings are org.freedesktop.portal.Settings, which GNOME, KDE and others have.

use zbus::blocking::{proxy::Builder, Connection, Proxy};
use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::zvariant::{OwnedValue, Value};

/// What a desktop has for less motion: 1 if somebody wants it. KDE and newer ones have it.
const LESS: (&str, &str) = ("org.freedesktop.appearance", "reduced-motion");
/// GNOME's own, which is older: whether things may move.
const MOVES: (&str, &str) = ("org.gnome.desktop.interface", "enable-animations");

/// `None`: there's no desktop to ask.
pub(crate) fn open() -> Option<Proxy<'static>> {
    settings(&Connection::session().ok()?)
}

fn settings(bus: &Connection) -> Option<Proxy<'static>> {
    Builder::<Proxy>::new(bus)
        .destination("org.freedesktop.portal.Desktop")
        .and_then(|b| b.path("/org/freedesktop/portal/desktop"))
        .and_then(|b| b.interface("org.freedesktop.portal.Settings"))
        .ok()?
        .cache_properties(CacheProperties::No)
        .build()
        .ok()
}

pub(crate) fn read(portal: &Proxy, setting: (&str, &str)) -> Option<OwnedValue> {
    // `Read` is the older one of two and is everywhere. Its answer is wrapped twice.
    let flags = MethodFlags::NoAutoStart.into();
    portal.call_with_flags("Read", flags, &setting).ok()?
}

/// What's in it, however often it's wrapped.
pub(crate) fn inside<'a>(mut value: &'a Value<'a>) -> &'a Value<'a> {
    while let Value::Value(inner) = value {
        value = inner;
    }
    value
}

/// Says whether somebody wants less motion on this desktop, once at the beginning and then whenever it's different. That's on a thread of
/// its own, as some buses take a question and never answer.
pub fn follow_motion(tell: impl Fn(bool) + Send + 'static) {
    let follows = move || open().and_then(|portal| follow(&portal, tell).ok());
    let thread = std::thread::Builder::new().name("desktop-motion".into());
    let _ = thread.spawn(follows);
}

fn follow(portal: &Proxy, tell: impl Fn(bool)) -> zbus::Result<()> {
    // It listens before it asks, so that nothing changes in between.
    let changes = portal.receive_signal("SettingChanged")?;
    let mut motion = Motion::default();
    for setting in [LESS, MOVES] {
        if let Some(value) = read(portal, setting) {
            motion.is(setting, &value);
        }
    }
    let mut told = motion.is_reduced();
    tell(told);
    for change in changes {
        let body = change.body();
        let Ok((space, key, value)) = body.deserialize::<(&str, &str, Value)>() else {
            continue;
        };
        motion.is((space, key), &value);
        if motion.is_reduced() != told {
            told = motion.is_reduced();
            tell(told);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Motion {
    less: bool,
    still: bool,
}

impl Motion {
    fn is(&mut self, setting: (&str, &str), value: &Value) {
        match (setting, inside(value)) {
            (LESS, Value::U32(n)) => self.less = *n == 1,
            (MOVES, Value::Bool(moves)) => self.still = !moves,
            _ => {}
        }
    }

    fn is_reduced(&self) -> bool {
        self.less || self.still
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;
    use zbus::{fdo, AuthMechanism};

    /// The name that a bus has given the portal.
    const PORTAL: &str = ":1.7";

    type Name = (&'static str, &'static str);

    /// A desktop's settings, and as much of a bus as it takes to find them.
    struct Desktop(Vec<(Name, OwnedValue)>);

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Desktop {
        fn read(&self, space: &str, key: &str) -> fdo::Result<Value<'static>> {
            let found = self.0.iter().find(|(name, _)| *name == (space, key));
            let (_, value) = found.ok_or(fdo::Error::Failed("no such setting".into()))?;
            // Wrapped once more than it has to be, as the real one does.
            Ok(Value::new(Value::from(value.try_clone().unwrap())))
        }
    }

    struct Bus;

    #[zbus::interface(name = "org.freedesktop.DBus")]
    impl Bus {
        fn get_name_owner(&self, name: &str) -> fdo::Result<String> {
            assert_eq!(name, "org.freedesktop.portal.Desktop");
            Ok(PORTAL.into())
        }
    }

    /// Runs `follow` against a desktop with these settings. Returns the desktop's end, and what's told.
    fn desktop(has: &[(Name, Value<'static>)]) -> (Connection, Receiver<bool>) {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let ours = TcpStream::connect(door.local_addr().unwrap()).unwrap();
        let theirs = door.accept().unwrap().0;
        let owned = |v: &Value<'static>| OwnedValue::try_from(v.try_clone().unwrap()).unwrap();
        let has = has.iter().map(|(name, v)| (*name, owned(v))).collect();
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            let bus = zbus::blocking::connection::Builder::tcp_stream(ours);
            let bus = bus.auth_mechanism(AuthMechanism::Anonymous);
            let bus = bus.p2p().build().unwrap();
            let tell = move |less| tell.send(less).unwrap_or_default();
            follow(&settings(&bus).unwrap(), tell)
        });
        let desktop = zbus::blocking::connection::Builder::tcp_stream(theirs)
            .server(zbus::Guid::generate())
            .unwrap()
            // Otherwise the two go by a file in the home folder, and sometimes one has read it before the other has written it.
            .auth_mechanism(AuthMechanism::Anonymous)
            .p2p()
            .serve_at("/org/freedesktop/DBus", Bus)
            .unwrap()
            .serve_at("/org/freedesktop/portal/desktop", Desktop(has))
            .unwrap()
            .build()
            .unwrap();
        (desktop, told)
    }

    fn change(desktop: &Connection, (space, key): (&str, &str), value: Value) {
        let (path, name) = (
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
        );
        let signal = zbus::Message::signal(path, name, "SettingChanged").unwrap();
        let signal = signal.sender(PORTAL).unwrap();
        desktop
            .send(&signal.build(&(space, key, value)).unwrap())
            .unwrap();
    }

    fn next(told: &Receiver<bool>) -> Option<bool> {
        told.recv_timeout(Duration::from_secs(10)).ok()
    }

    #[test]
    fn a_desktop_says_when_somebody_wants_less_motion() {
        // KDE: nothing of GNOME's.
        let (kde, told) = desktop(&[(LESS, Value::U32(1))]);
        assert_eq!(next(&told), Some(true), "at the start");
        change(&kde, LESS, Value::U32(0));
        assert_eq!(next(&told), Some(false));
        // Something else, and the same again: nobody hears of it. The next one that counts does come.
        change(
            &kde,
            ("org.freedesktop.appearance", "color-scheme"),
            Value::U32(1),
        );
        change(&kde, LESS, Value::U32(0));
        change(&kde, LESS, Value::U32(1));
        assert_eq!(next(&told), Some(true));
        change(&kde, LESS, Value::U32(7));
        assert_eq!(next(&told), Some(false), "a value that nobody knows");
        // An older GNOME.
        let (gnome, told) = desktop(&[(MOVES, Value::Bool(true))]);
        assert_eq!(next(&told), Some(false));
        change(&gnome, MOVES, Value::Bool(false));
        assert_eq!(next(&told), Some(true));
        // A desktop without either, and one that has gone.
        let (other, told) = desktop(&[]);
        assert_eq!(next(&told), Some(false));
        drop(other);
        assert_eq!(next(&told), None);
    }
}
