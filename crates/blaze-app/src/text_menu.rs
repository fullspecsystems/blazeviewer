//! What the menus have for a text file (task #173): View > Text, and the same in the menu of a right-click. Which commands there are and
//! what they say is here. `menu.rs` makes Windows' menus and ours of it. The Mac's is `TextMenu.swift`.

use blaze_app_core::text_file::encoding::Encoding;
use blaze_app_core::{Action, AppCore};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Find,
    FindNext,
    FindPrevious,
    Wrap,
    Numbers,
    Source,
    Browser,
    /// By its number in [`Encoding::ALL`], from 1 on. 0 is Automatic.
    Encoding(u8),
}

const SIMPLE: [(Command, &str); 7] = [
    (Command::Find, "text_find"),
    (Command::FindNext, "text_find_next"),
    (Command::FindPrevious, "text_find_previous"),
    (Command::Wrap, "text_wrap"),
    (Command::Numbers, "text_numbers"),
    (Command::Source, "text_source"),
    (Command::Browser, "text_browser"),
];
const ENCODING: &str = "text_encoding:";

impl Command {
    /// For a menu item, and back.
    pub fn id(self) -> String {
        match self {
            Command::Encoding(n) => format!("{ENCODING}{n}"),
            _ => {
                let found = SIMPLE.iter().find(|(c, _)| *c == self);
                found.map_or(String::new(), |(_, id)| id.to_string())
            }
        }
    }

    pub fn from_id(id: &str) -> Option<Command> {
        if let Some(n) = id.strip_prefix(ENCODING) {
            let n: u8 = n.parse().ok()?;
            return (usize::from(n) <= Encoding::ALL.len()).then_some(Command::Encoding(n));
        }
        SIMPLE.iter().find(|(_, i)| *i == id).map(|(c, _)| *c)
    }

    /// What it means for the core. `None`: Automatic.
    pub fn encoding(self) -> Option<Encoding> {
        match self {
            Command::Encoding(n) => Encoding::ALL.get(usize::from(n).checked_sub(1)?).copied(),
            _ => None,
        }
    }
}

/// What the text on the screen is like, as far as its menu says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    /// The picture that a text with colour codes opens as, such as a group's `.nfo`. All there is to say is that it has a text.
    pub picture: bool,
    /// Find has something to go to.
    pub finds: bool,
    /// A page of blocks, which has no lines.
    pub page: bool,
    /// It's a chapter of a book.
    pub book: bool,
    pub wraps: bool,
    pub numbers: bool,
    /// The one that's used, and whether somebody has chosen it.
    pub encoding: Option<(Encoding, bool)>,
    /// `None`: there's only the source.
    pub source: Option<bool>,
    pub browser: bool,
    /// Describe is about its words ([`AppCore::sums_up_a_text`]).
    pub sums_up: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub command: Command,
    /// After a tab, its keys.
    pub label: String,
    /// It has a check mark, or could have one.
    pub on: Option<bool>,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Item(Item),
    Line,
    /// Text Encoding: a flyout. Automatic comes first, and a line after it.
    Encodings(Vec<Item>),
}

/// Whether what's on the screen is a photo, or something like one. That's what can be rotated.
pub fn is_photo(text: Option<&State>) -> bool {
    text.is_none_or(|t| t.picture)
}

impl State {
    /// Some plain text, for tests.
    #[cfg(test)]
    pub const SAMPLE: State = State {
        picture: false,
        finds: false,
        page: false,
        book: false,
        wraps: true,
        numbers: false,
        encoding: Some((Encoding::Utf8, false)),
        source: None,
        browser: false,
        sums_up: true,
    };

    /// `None`: no text is on the screen, and no picture of one.
    pub fn of(core: &AppCore, finds: bool) -> Option<State> {
        let text = core.text_presented();
        let picture = !text && core.text_shows_source() == Some(false);
        (text || picture).then(|| State {
            picture,
            finds,
            page: core.text_page().is_some(),
            book: core.text_is_book(),
            wraps: core.text_wraps(),
            numbers: core.text_has_numbers(),
            encoding: core.text_encoding(),
            source: core.text_shows_source(),
            browser: core.text_for_a_browser().is_some(),
            sums_up: core.sums_up_a_text(),
        })
    }

    /// `for_bar`: with the commands that somebody at a right-click doesn't look for. `source_keys`: what Show Source's key is.
    pub fn rows(&self, for_bar: bool, source_keys: &str) -> Vec<Row> {
        let item = |command, label: &str, on, enabled| {
            Row::Item(Item {
                command,
                label: label.into(),
                on,
                enabled,
            })
        };
        let source = |on| {
            let keys = match source_keys {
                "" => String::new(),
                keys => format!("\t{keys}"),
            };
            let words = format!("Show Source{keys}");
            item(Command::Source, &words, Some(on), true)
        };
        if self.picture {
            return vec![source(false)];
        }
        let mut rows = Vec::new();
        if for_bar {
            rows.extend([
                item(Command::Find, "Find\u{2026}\tCtrl+F", None, true),
                item(Command::FindNext, "Find Next\tF3", None, self.finds),
                item(
                    Command::FindPrevious,
                    "Find Previous\tShift+F3",
                    None,
                    self.finds,
                ),
                Row::Line,
            ]);
        }
        // Where commands have their place they're dimmed for a page, and a right-click leaves them out.
        if for_bar || !self.page {
            let (wraps, numbers) = (self.wraps && !self.page, self.numbers && !self.page);
            rows.extend([
                item(Command::Wrap, "Wrap Lines", Some(wraps), !self.page),
                item(Command::Numbers, "Line Numbers", Some(numbers), !self.page),
            ]);
        }
        if for_bar || !self.book {
            rows.push(Row::Encodings(self.encodings()));
        }
        if let Some(on) = self.source {
            rows.extend([Row::Line, source(on)]);
        }
        if self.browser {
            let words = "Open in Web Browser";
            rows.extend([Row::Line, item(Command::Browser, words, None, true)]);
        }
        rows
    }

    pub fn encodings(&self) -> Vec<Item> {
        let chosen = self.encoding.filter(|e| e.1).map(|e| e.0);
        let automatic = match self.encoding {
            Some((used, false)) => format!("Automatic ({})", used.name()),
            _ => "Automatic".into(),
        };
        let each = Encoding::ALL
            .into_iter()
            .map(|e| (e.name().to_string(), chosen == Some(e)));
        std::iter::once((automatic, chosen.is_none()))
            .chain(each)
            .enumerate()
            .map(|(n, (label, on))| Item {
                command: Command::Encoding(n as u8),
                label,
                on: Some(on),
                // A book says for itself what its parts are in.
                enabled: !self.book,
            })
            .collect()
    }
}

/// What a command does, apart from those that need the window.
pub fn run(core: &mut AppCore, command: Command) {
    match command {
        Command::Find | Command::FindNext | Command::FindPrevious => {}
        Command::Wrap => core.toggle_text_wrap(),
        Command::Numbers => core.toggle_text_numbers(),
        Command::Source => core.dispatch_action(Action::ShowSource),
        Command::Encoding(_) => core.choose_text_encoding(command.encoding()),
        // The program for web pages, not the one that edits them. It's the person's own click, and nothing else leads here.
        Command::Browser => {
            let url = core.text_for_a_browser().and_then(|p| file_url(&p));
            if url.is_some_and(|url| webbrowser::open(&url).is_err()) {
                core.show_toast("Couldn\u{2019}t open the browser");
            }
        }
    }
}

/// `file:///C:/a%20b.html`. `None` for what isn't a whole path.
fn file_url(path: &std::path::Path) -> Option<String> {
    let text = path.to_str()?;
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    if !path.is_absolute() {
        return None;
    }
    let mut url = String::from("file://");
    let text = match cfg!(windows) {
        true => text.replace('\\', "/"),
        false => text.to_string(),
    };
    // A computer's name comes right after `file:`, and a drive after a third slash.
    let text = match text.strip_prefix("//") {
        Some(share) => share,
        None => {
            if !text.starts_with('/') {
                url.push('/');
            }
            &text
        }
    };
    for byte in text.bytes() {
        let plain = byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte);
        match plain {
            true => url.push(byte as char),
            false => url.push_str(&format!("%{byte:02X}")),
        }
    }
    Some(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: State = State::SAMPLE;

    fn labels(rows: &[Row]) -> Vec<String> {
        let label = |r: &Row| match r {
            Row::Item(i) => i.label.clone(),
            Row::Line => "-".into(),
            Row::Encodings(all) => format!("> {}", all[0].label),
        };
        rows.iter().map(label).collect()
    }

    #[test]
    fn a_right_click_has_what_belongs_to_the_text() {
        let encodings = format!("> Automatic ({})", Encoding::Utf8.name());
        let want = ["Wrap Lines", "Line Numbers", encodings.as_str()];
        assert_eq!(labels(&PLAIN.rows(false, "")), want);
        let json = State {
            source: Some(false),
            ..PLAIN
        };
        let all = labels(&json.rows(true, "Ctrl+U"));
        assert_eq!(all[0], "Find\u{2026}\tCtrl+F");
        assert_eq!(all.last().unwrap(), "Show Source\tCtrl+U");
    }

    #[test]
    fn the_picture_of_a_text_leads_to_its_text() {
        let picture = State {
            picture: true,
            source: Some(false),
            ..PLAIN
        };
        assert_eq!(
            labels(&picture.rows(true, "Ctrl+U")),
            ["Show Source\tCtrl+U"]
        );
        assert_eq!(labels(&picture.rows(false, "")), ["Show Source"]);
    }

    /// A right-click in a book has nothing of its own, and in the menu bar the encodings are dimmed.
    #[test]
    fn a_book_has_no_encodings() {
        let book = State {
            page: true,
            book: true,
            encoding: None,
            ..PLAIN
        };
        assert!(book.rows(false, "").is_empty());
        assert!(book.encodings().iter().all(|e| !e.enabled));
        assert!(PLAIN.encodings().iter().all(|e| e.enabled));
    }

    #[test]
    fn a_page_has_no_lines() {
        let page = State {
            page: true,
            source: Some(false),
            ..PLAIN
        };
        let encodings = format!("> Automatic ({})", Encoding::Utf8.name());
        let want = [encodings.as_str(), "-", "Show Source"];
        assert_eq!(labels(&page.rows(false, "")), want);
        let wrap = page.rows(true, "").into_iter().find_map(|r| match r {
            Row::Item(i) if i.command == Command::Wrap => Some((i.on, i.enabled)),
            _ => None,
        });
        assert_eq!(wrap, Some((Some(false), false)));
    }

    #[test]
    fn one_encoding_is_checked() {
        let on = |state: State| {
            let all = state.encodings();
            let on: Vec<_> = all.iter().filter(|i| i.on == Some(true)).cloned().collect();
            assert_eq!(on.len(), 1);
            (on[0].command, on[0].command.encoding())
        };
        assert_eq!(on(PLAIN), (Command::Encoding(0), None));
        let chosen = State {
            encoding: Some((Encoding::Koi8R, true)),
            ..PLAIN
        };
        assert_eq!(on(chosen).1, Some(Encoding::Koi8R));
        assert_eq!(chosen.encodings()[0].label, "Automatic");
    }

    #[test]
    fn every_command_comes_back_from_its_id() {
        for (command, id) in SIMPLE {
            assert_eq!(Command::from_id(id), Some(command));
            assert_eq!(command.id(), id);
        }
        let last = Command::Encoding(Encoding::ALL.len() as u8);
        assert_eq!(Command::from_id(&last.id()), Some(last));
        assert_eq!(Command::from_id("text_encoding:200"), None);
        assert_eq!(Command::from_id("text"), None);
    }

    #[test]
    fn a_files_address_for_the_browser() {
        #[cfg(windows)]
        let (path, url) = (r"C:\a b\100%.html", "file:///C:/a%20b/100%25.html");
        #[cfg(not(windows))]
        let (path, url) = ("/a b/100%.html", "file:///a%20b/100%25.html");
        assert_eq!(file_url(path.as_ref()).as_deref(), Some(url));
        #[cfg(windows)]
        assert_eq!(
            file_url(r"\\server\share\x.html".as_ref()).as_deref(),
            Some("file://server/share/x.html")
        );
        assert_eq!(file_url("x.html".as_ref()), None);
    }
}
