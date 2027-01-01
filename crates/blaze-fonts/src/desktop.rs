//! Which font a Linux desktop has for texts. Blaze starts no program to find out, as it only looks at a file: the desktop's portal is
//! asked over D-Bus if it's running, and fontconfig's files are read.

use fontconfig_parser::FontConfig;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, OnceLock};
use std::time::Duration;

/// A portal that's there answers in a few milliseconds. Somebody waits for the text.
const PATIENCE: Duration = Duration::from_millis(400);

/// What the desktop is set to, then what fontconfig puts first for "monospace", as the two can differ.
pub fn monospace_names() -> Vec<String> {
    static FONT: Asked = Asked(OnceLock::new());
    let chosen = FONT.or_ask(PATIENCE, || setting("monospace-font-name"));
    let chosen = chosen.as_deref().and_then(family_from);
    let mut names: Vec<String> = chosen.into_iter().collect();
    for name in preferred(&configs()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// A question that's asked once, with its answer, or that there was none. A bus that takes the connection and never answers keeps the thread
/// that asks, and with a question for each text there would be more and more of them.
struct Asked(OnceLock<Option<String>>);

impl Asked {
    fn or_ask(
        &self,
        wait: Duration,
        ask: impl FnOnce() -> Option<String> + Send + 'static,
    ) -> Option<String> {
        self.0.get_or_init(|| soon(wait, ask)).clone()
    }
}

/// The answer, if it comes in time. Nobody can break off a question over D-Bus, so it's asked on a thread of its own.
fn soon<T: Send + 'static>(
    wait: Duration,
    ask: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let (tell, told) = mpsc::channel();
    let asks = move || {
        let _ = tell.send(ask());
    };
    std::thread::Builder::new()
        .name("desktop-font".into())
        .spawn(asks)
        .ok()?;
    told.recv_timeout(wait).ok()?
}

/// One of GNOME's settings, which KDE's portal and others answer for as well.
fn setting(key: &str) -> Option<String> {
    use zbus::proxy::{CacheProperties, MethodFlags};
    use zbus::zvariant::{OwnedValue, Value};
    let bus = zbus::blocking::Connection::session().ok()?;
    let portal = zbus::blocking::proxy::Builder::<zbus::blocking::Proxy>::new(&bus)
        .destination("org.freedesktop.portal.Desktop")
        .and_then(|b| b.path("/org/freedesktop/portal/desktop"))
        .and_then(|b| b.interface("org.freedesktop.portal.Settings"))
        .ok()?
        .cache_properties(CacheProperties::No)
        .build()
        .ok()?;
    // `Read` is the older one of two and is everywhere. Its answer is wrapped twice.
    let wanted = ("org.gnome.desktop.interface", key);
    let flags = MethodFlags::NoAutoStart.into();
    let answer: OwnedValue = portal.call_with_flags("Read", flags, &wanted).ok()??;
    let mut answer: &Value = &answer;
    while let Value::Value(inner) = answer {
        answer = inner;
    }
    match answer {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

/// The family in the desktop's setting, which is a name with a size: `Source Code Pro 10`.
fn family_from(setting: &str) -> Option<String> {
    let name = setting.trim().trim_matches('\'');
    let (family, size) = name.rsplit_once(' ').unwrap_or((name, ""));
    let family = if size.parse::<f32>().is_ok() {
        family
    } else {
        name
    };
    (!family.is_empty()).then(|| family.to_string())
}

/// Where fontconfig's settings begin: the person's own, then the system's, which include others.
fn configs() -> Vec<PathBuf> {
    if let Some(file) = std::env::var_os("FONTCONFIG_FILE") {
        return vec![file.into()];
    }
    let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".config"));
    let own = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let own = own.or(home).map(|dir| dir.join("fontconfig/fonts.conf"));
    own.into_iter()
        .chain(["/etc/fonts/fonts.conf".into()])
        .collect()
}

/// The families that fontconfig tries for "monospace", the first one first. Most of them aren't on this PC. Rules that are written out
/// (`<match>`) don't count here, only the usual short form.
fn preferred(configs: &[PathBuf]) -> Vec<String> {
    let mut all = FontConfig::default();
    for config in configs {
        let _ = all.merge_config(config);
    }
    let fixed = |name: &str| name.eq_ignore_ascii_case("monospace");
    let aliases = all.aliases.into_iter().filter(|a| fixed(&a.alias));
    aliases
        .flat_map(|a| a.prefer)
        .filter(|name| !fixed(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_a_family_and_a_size() {
        for (setting, family) in [
            ("Source Code Pro 10", Some("Source Code Pro")),
            ("'Monospace 11'\n", Some("Monospace")),
            ("Cascadia Code PL 10.5", Some("Cascadia Code PL")),
            ("Iosevka Term", Some("Iosevka Term")),
            ("", None),
        ] {
            assert_eq!(family_from(setting).as_deref(), family, "{setting}");
        }
    }

    /// fontconfig puts the families of each file in front of "monospace", so those of the first file stay in front.
    #[test]
    fn fontconfigs_files_are_read_in_order() {
        let dir = std::env::temp_dir().join(format!("blaze_fontconfig_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("conf.d")).unwrap();
        let file = |name: &str, inner: &str| {
            let text = format!("<?xml version=\"1.0\"?><fontconfig>{inner}</fontconfig>");
            std::fs::write(dir.join(name), text).unwrap();
            dir.join(name)
        };
        let alias = |family: &str, names: &[&str]| {
            let names: String = names
                .iter()
                .map(|n| format!("<family>{n}</family>"))
                .collect();
            format!("<alias><family>{family}</family><prefer>{names}</prefer></alias>")
        };
        let own = file("own.conf", &alias("monospace", &["Mine"]));
        file("conf.d/60-b.conf", &alias("monospace", &["B", "C"]));
        let a = alias("monospace", &["A"]) + &alias("serif", &["Not This"]);
        file("conf.d/50-a.conf", &a);
        let include = format!("<include>{}</include>", dir.join("conf.d").display());
        let system = file("fonts.conf", &include);
        assert_eq!(
            preferred(&[own, dir.join("missing"), system]),
            ["Mine", "A", "B", "C"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A desktop that doesn't answer keeps nobody from their text.
    #[test]
    fn an_answer_that_takes_too_long_is_no_answer() {
        let begun = std::time::Instant::now();
        let slow = || {
            std::thread::sleep(Duration::from_secs(20));
            Some(1)
        };
        assert_eq!(soon(Duration::from_millis(20), slow), None);
        assert!(begun.elapsed() < Duration::from_secs(10));
        assert_eq!(soon(Duration::from_secs(10), || Some(2)), Some(2));
    }

    #[test]
    fn a_desktop_that_never_answers_is_asked_once() {
        let asked = Asked(OnceLock::new());
        let never = || {
            std::thread::sleep(Duration::from_secs(20));
            None
        };
        assert_eq!(asked.or_ask(Duration::from_millis(20), never), None);
        let again = || panic!("one thread is enough");
        assert_eq!(asked.or_ask(Duration::from_secs(10), again), None);
    }

    /// Here it only has to come back: a build machine has no desktop.
    #[test]
    fn asking_this_pc_comes_to_an_end() {
        eprintln!("fonts for texts: {:?}", monospace_names());
    }
}
