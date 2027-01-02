//! Blaze's own small sheet for folders on other computers (task #432): a mapped drive that isn't connected, on Windows, and on Linux a field for an address. Who signs
//! in there, and with what, the system asks. This sheet has no field for either.

use crate::network_drive::{server_name, share_name};
use blaze_app_core::network_place::{self, Place, Refused};
use blaze_ui as pbui;
use std::path::PathBuf;

/// What it's about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    /// A mapped drive that's away. `at`: where it is, as Windows remembers it. Without a `root`: a share that has no letter, such as one that was typed.
    #[cfg_attr(not(windows), allow(dead_code))]
    Drive { root: Option<PathBuf>, at: String },
    /// An address that somebody types.
    #[cfg_attr(windows, allow(dead_code))]
    Address,
}

pub struct Sheet {
    pub about: About,
    /// Connect at once: somebody has read already that it isn't connected, and pressed the button beside that.
    pub starts: bool,
    /// The folder that they'd like to see, in the drive.
    pub goes_to: Option<PathBuf>,
    /// The system is at it, which can take most of a minute.
    busy: bool,
    /// Why it didn't work: a short sentence, and what to do about it.
    trouble: Option<(String, String)>,
    input: String,
    take_focus: bool,
}

/// The words of the sheet as it is now.
#[derive(Debug, PartialEq, Eq)]
struct Words {
    title: String,
    text: String,
    button: &'static str,
}

impl Sheet {
    pub fn new(about: About) -> Self {
        Self {
            about,
            starts: false,
            goes_to: None,
            busy: false,
            trouble: None,
            input: String::new(),
            take_focus: true,
        }
    }

    /// For the folder in Browse's list, which has said what's wrong. `address`: what the field has in it, where the sheet has one.
    pub fn for_the_list(about: About, folder: PathBuf, address: String) -> Self {
        Self {
            starts: true,
            goes_to: Some(folder),
            input: address,
            ..Self::new(about)
        }
    }

    /// The system has begun to connect.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn connects(&mut self) {
        (self.busy, self.trouble) = (true, None);
    }

    /// Somebody has closed the system's question: the sheet is as before, for another try.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn waits_again(&mut self) {
        (self.busy, self.trouble, self.take_focus) = (false, None, true);
    }

    pub fn failed(&mut self, why: Refused) {
        self.trouble = match &self.about {
            // Windows answers the same for a server that's off and for a folder that's no longer shared.
            About::Drive { at, .. } if why == Refused::NoShare => Some((
                format!("Can't find \u{201c}{}\u{201d}", share_name(at)),
                "Check that its server is turned on, and that it still shares this folder.".into(),
            )),
            _ => self.place().ok().map(|place| why.says(&place)),
        };
        (self.busy, self.take_focus) = (false, true);
    }

    /// Where it leads to. With an address that can't be read, the sheet says so.
    pub fn place(&mut self) -> Result<Place, ()> {
        let text = match &self.about {
            About::Drive { at, .. } => format!(r"\\{}\{}", server_name(at), share_name(at)),
            About::Address => self.input.clone(),
        };
        network_place::read(&text).map_err(|wrong| {
            self.trouble = Some((wrong.text().to_string(), String::new()));
            self.take_focus = true;
        })
    }

    fn words(&self) -> Words {
        let (title, text) = match (&self.about, &self.trouble) {
            (About::Drive { .. }, Some((title, text))) => (title.clone(), text.clone()),
            (About::Drive { at, .. }, None) => {
                let name = share_name(at);
                let title = match self.busy {
                    true => format!("Connecting to \u{201c}{name}\u{201d}\u{2026}"),
                    false => format!("\u{201c}{name}\u{201d} isn't connected"),
                };
                (title, at.clone())
            }
            (About::Address, Some((title, text))) => (title.clone(), text.clone()),
            (About::Address, None) => (String::new(), String::new()),
        };
        let button = match &self.about {
            About::Drive { .. } if self.trouble.is_some() => "Try Again",
            About::Drive { .. } => "Connect",
            // The file manager connects, and asks for the password. Most call it Files.
            About::Address => "Connect with Files",
        };
        Words {
            title,
            text,
            button,
        }
    }

    /// The click of this frame, if there was one: `true` to connect, `false` for Cancel.
    pub fn ui(&mut self, ctx: &egui::Context) -> Option<bool> {
        let mut result = None;
        let p = pbui::Palette::new(ctx.style().visuals.dark_mode);
        let words = self.words();
        let address = self.about == About::Address;
        let can = !self.busy && !(address && self.input.trim().is_empty());
        let mut focus = std::mem::take(&mut self.take_focus);
        crate::dialog::button_bar(ctx, "network_bar", |ui| {
            if pbui::secondary_button(ui, "Cancel").clicked() {
                result = Some(false);
            }
            let connect = ui.add_enabled_ui(can, |ui| pbui::primary_button(ui, &p, words.button));
            if connect.inner.clicked() {
                result = Some(true);
            }
            if !address && std::mem::take(&mut focus) {
                connect.inner.request_focus();
            }
            if self.busy {
                ui.add_space(8.0);
                ui.spinner();
            }
        });
        egui::CentralPanel::default()
            .frame(crate::dialog::dialog_frame(ctx))
            .show(ctx, |ui| {
                if address {
                    if self.field(ui, &words, std::mem::take(&mut focus), can) {
                        result = Some(true);
                    }
                    return;
                }
                let (icon, tone) = match self.trouble {
                    Some(_) => (pbui::icon::Icon::Warning, pbui::icon::Tone::Warning),
                    None => (pbui::icon::Icon::Network, pbui::icon::Tone::Accent),
                };
                pbui::icon::lead_row(ui, &p, icon, tone, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&words.title).size(16.0)).wrap());
                    ui.add_space(6.0);
                    let text = egui::RichText::new(&words.text).color(p.text_secondary);
                    ui.add(egui::Label::new(text).wrap());
                });
            });
        result
    }

    /// The field for an address, and what's wrong with it. Whether Return was pressed in it.
    fn field(&mut self, ui: &mut egui::Ui, words: &Words, focus: bool, can: bool) -> bool {
        ui.label(egui::RichText::new("Address").size(crate::dialog::MSG_SIZE));
        ui.add_space(8.0);
        let before = self.input.clone();
        let field = pbui::text_field(ui, &mut self.input, "smb://server/share");
        let resp = ui.add(field.desired_width(f32::INFINITY));
        if focus {
            resp.request_focus();
        }
        if self.input != before {
            self.trouble = None;
        }
        ui.add_space(8.0);
        // Always laid out, so that nothing moves when there's something to say.
        let red = egui::Color32::from_rgb(220, 90, 90);
        ui.colored_label(
            red,
            if words.title.is_empty() {
                " "
            } else {
                &words.title
            },
        );
        let p = pbui::Palette::new(ui.visuals().dark_mode);
        let text = egui::RichText::new(&words.text).color(p.text_secondary);
        ui.add(egui::Label::new(text).wrap());
        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && can
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn away() -> Sheet {
        Sheet::new(About::Drive {
            root: Some(PathBuf::from("P:\\")),
            at: r"\\attic\photos".into(),
        })
    }

    #[test]
    fn a_drive_thats_away_says_what_it_is_and_where() {
        let mut sheet = away();
        let words = sheet.words();
        assert_eq!(words.title, "\u{201c}photos\u{201d} isn't connected");
        assert_eq!(words.text, r"\\attic\photos");
        assert_eq!(words.button, "Connect");
        sheet.connects();
        let words = sheet.words();
        assert_eq!(words.title, "Connecting to \u{201c}photos\u{201d}\u{2026}");
        // Why it didn't work, and then nothing of it while it's tried again.
        sheet.failed(Refused::Unreachable);
        let words = sheet.words();
        assert!(words.title.contains("\u{201c}attic\u{201d}"), "{words:?}");
        assert!(words.text.contains("turned on") && words.button == "Try Again");
        sheet.connects();
        assert!(sheet.busy && sheet.words().title.starts_with("Connecting"));
        // The system's question was closed.
        sheet.waits_again();
        assert!(!sheet.busy && sheet.words() == away().words());
    }

    /// A WebDAV server has its port in its name. Windows says \"no such share\" when it's off.
    #[test]
    fn a_drive_that_cant_be_found_is_called_by_its_own_name() {
        let mut sheet = Sheet::new(About::Drive {
            root: Some(PathBuf::from("P:\\")),
            at: r"\\attic@8123\DavWWWRoot\photos".into(),
        });
        sheet.failed(Refused::NoShare);
        let words = sheet.words();
        assert_eq!(words.title, "Can't find \u{201c}photos\u{201d}");
        assert!(words.text.contains("still shares"), "{words:?}");
        sheet.failed(Refused::NotLetIn);
        let title = sheet.words().title;
        assert!(title.starts_with("\u{201c}attic\u{201d}"), "{title}");
    }

    #[test]
    fn an_address_that_isnt_one_is_said_and_the_next_letter_clears_it() {
        let mut sheet = Sheet::new(About::Address);
        assert_eq!(sheet.words().button, "Connect with Files");
        sheet.input = "https://example.com/x".into();
        assert!(sheet.place().is_err());
        assert!(sheet.words().title.contains("this kind of address"));
        sheet.input = "smb://robin:secret@attic/photos".into();
        let place = sheet.place().unwrap();
        assert_eq!(place.address(), "smb://robin@attic/photos", "no password");
        sheet.failed(Refused::NoProgram);
        assert_eq!(sheet.words().title, "No app here opens this address");
    }

    /// Each frame is drawn and says its words, for whoever can't see them, too.
    #[test]
    fn the_sheet_is_drawn_in_every_state() {
        let texts = |sheet: &mut Sheet| {
            let ctx = egui::Context::default();
            let mut all = String::new();
            for _ in 0..2 {
                let out = ctx.run(egui::RawInput::default(), |ctx| {
                    assert_eq!(sheet.ui(ctx), None);
                });
                all.clear();
                for shape in &out.shapes {
                    if let egui::Shape::Text(t) = &shape.shape {
                        all.push_str(t.galley.text());
                        all.push('\n');
                    }
                }
            }
            all
        };
        let mut sheet = away();
        let all = texts(&mut sheet);
        assert!(all.contains("connected") && all.contains("Cancel"), "{all}");
        sheet.connects();
        assert!(texts(&mut sheet).contains("Connecting"));
        sheet.failed(Refused::NotLetIn);
        assert!(texts(&mut sheet).contains("Try Again"));
        let mut sheet = Sheet::new(About::Address);
        let all = texts(&mut sheet);
        assert!(all.contains("Address") && all.contains("Connect with Files"));
    }
}
