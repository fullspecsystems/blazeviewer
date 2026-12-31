//! Browse's address bar (task #380, the owner, 2026-12-29): the folders of the path, each of which leads there, and a field in their place for somebody who
//! would rather type or paste. While they type it offers the folders that fit. The app's own thread never asks a disk about any of it, and what was typed is
//! forgotten when the field closes.
//!
//! Offers follow the same rule as the numbers at the folders ([`crate::browse_counts::may_look`]): nobody gets a permission question in the middle of a word.
//! With Return it's another matter, because then somebody wants to go there.

use super::*;
use crate::address::{look, offers, read, split, without_backslashes, Asking, Bar, There};
use crate::browse::Place;
use crate::fs_tree::{crumbs, Crumb, CrumbKind};
use crate::readers::Place as Drive;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::TryRecvError;

const NOTHING_THERE: &str = "There’s nothing at this address";

/// The field, for a host to draw.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct AddressField {
    pub open: bool,
    /// Another number each time it's opened. Then the field gets `text`, all of it selected. After that the text is the host's.
    pub openings: u64,
    pub text: String,
    /// Another number whenever something below is another.
    pub version: u64,
    pub offers: Vec<String>,
    pub chosen: Option<usize>,
    /// Why Return led nowhere, or "".
    pub trouble: &'static str,
    /// Return was pressed a while ago, and the drive hasn't answered yet. A host says so where the trouble would be: [`LOOKING`].
    pub looking: bool,
}

pub const LOOKING: &str = "Looking for this folder…";
/// Most drives answer before that, and then nothing has to flash up.
const A_WHILE: std::time::Duration = std::time::Duration::from_millis(500);

impl AppCore {
    /// The folders of the path that's listed, from the drive on, and the one somebody is in last. Every other one leads there
    /// ([`browse_to_above`](Self::browse_to_above)). Empty for what has no path, like an album or the checked files: then there's only the title.
    pub fn browse_crumbs(&self) -> Vec<Crumb> {
        let packed = self.disk_container();
        let from = match &self.browse.place {
            Place::Folder(folder) => folder,
            Place::Packed(folder) => return self.packed_crumbs(folder),
            Place::Deck if self.browse_viewing().is_none() && !self.source.remote() => {
                match packed.or(self.scan_root.as_deref()) {
                    Some(path) => path,
                    None => return Vec::new(),
                }
            }
            _ => return Vec::new(),
        };
        let mut steps = crumbs(from);
        let Some((last, above)) = steps.split_last_mut() else {
            return steps;
        };
        // Only listing a folder costs little, so a whole drive can be a step here, unlike in the Thumbnails panel, where a click opens it.
        above.iter_mut().for_each(|step| step.opens = true);
        if self.browse.place == Place::Deck {
            if packed.is_some() {
                last.kind = CrumbKind::Archive;
            }
            let title = self.browse_title();
            if title != last.name {
                // A folder in an archive.
                steps.push(Crumb {
                    name: title,
                    path: PathBuf::new(),
                    kind: CrumbKind::Folder,
                    opens: false,
                });
            }
        }
        steps
    }

    /// The way to a folder in the open archive: to the archive as on the disk, and on through its folders.
    fn packed_crumbs(&self, folder: &Path) -> Vec<Crumb> {
        let mut steps = crumbs(folder);
        let archive = self.archive_on_disk();
        for step in &mut steps {
            step.opens = true;
            if archive == Some(&step.path) {
                step.kind = CrumbKind::Archive;
            } else if archive.is_some_and(|a| step.path.starts_with(a)) {
                step.name = crate::packed_folder::shown_name(&step.path);
            }
        }
        if let Some(last) = steps.last_mut() {
            last.opens = false;
        }
        steps
    }

    /// The field in place of the names, with the path in it. It opens Browse if that's closed.
    pub fn browse_open_address(&mut self) {
        if !self.browse_on_screen() {
            self.toggle_browse();
        }
        let steps = self.browse_crumbs();
        let path = steps.iter().rev().find(|s| !s.path.as_os_str().is_empty());
        let inside = self.browse.packed().zip(self.open_archive_names());
        let text = match inside.and_then(|(folder, archive)| archive.text_of(folder)) {
            Some(text) => text,
            None => path.map_or(String::new(), |s| s.path.display().to_string()),
        };
        let bar = &mut self.browse.address;
        *bar = Bar {
            open: true,
            openings: bar.openings + 1,
            version: bar.version + 1,
            text,
            own_drives: std::mem::take(&mut bar.own_drives),
            ..Default::default()
        };
        self.emit_panels_changed();
    }

    /// Esc, or a click somewhere else. The names are back.
    pub fn browse_close_address(&mut self) {
        let bar = &mut self.browse.address;
        if !bar.open {
            return;
        }
        *bar = Bar {
            openings: bar.openings,
            version: bar.version + 1,
            own_drives: std::mem::take(&mut bar.own_drives),
            ..Default::default()
        };
        self.emit_panels_changed();
    }

    pub fn browse_address(&self) -> AddressField {
        let bar = &self.browse.address;
        AddressField {
            open: bar.open,
            openings: bar.openings,
            text: bar.text.clone(),
            version: bar.version,
            offers: bar.offers.clone(),
            chosen: bar.chosen,
            trouble: bar.trouble.unwrap_or_default(),
            looking: bar.looking,
        }
    }

    /// Drives in or at this computer, in which folders can be offered before somebody goes there. On the Mac there are none: it asks about those that can be
    /// taken out.
    pub fn browse_may_offer_in(&mut self, drives: Vec<PathBuf>) {
        self.browse.address.own_drives = drives;
    }

    /// The text is another one now.
    pub fn browse_address_typed(&mut self, text: &str) {
        let bar = &mut self.browse.address;
        if !bar.open || bar.text == text {
            return;
        }
        bar.text = text.to_string();
        (bar.going, bar.trouble, bar.looking) = (None, None, false);
        self.find_offers();
        self.emit_panels_changed();
    }

    /// To the next or the last of the offers, around the ends.
    pub fn browse_address_move(&mut self, back: bool) {
        let bar = &mut self.browse.address;
        let Some(last) = bar.offers.len().checked_sub(1) else {
            return;
        };
        bar.chosen = Some(match (bar.chosen, back) {
            (None, false) => 0,
            (None, true) => last,
            (Some(0), true) => last,
            (Some(i), true) => i - 1,
            (Some(i), false) if i == last => 0,
            (Some(i), false) => i + 1,
        });
        bar.moved = true;
        bar.version += 1;
        self.emit_panels_changed();
    }

    /// Tab: the chosen offer goes into the text, and what's in there is offered next. The new text for the field.
    pub fn browse_address_complete(&mut self) -> Option<String> {
        let bar = &self.browse.address;
        let name = bar.offers.get(bar.chosen.unwrap_or(0))?;
        let (folder, _) = split(&bar.text);
        // With the kind of slash that's there already.
        let slash = folder
            .chars()
            .next_back()
            .filter(|c| std::path::is_separator(*c));
        let slash = slash.unwrap_or(std::path::MAIN_SEPARATOR);
        let text = format!("{folder}{name}{slash}");
        self.browse_address_typed(&text);
        Some(text)
    }

    /// An offer was clicked.
    pub fn browse_address_pick(&mut self, offer: usize) {
        let bar = &mut self.browse.address;
        if offer < bar.offers.len() {
            (bar.chosen, bar.moved) = (Some(offer), true);
            self.browse_address_go();
        }
    }

    /// Return: go to what the text says, or to the offer that somebody has gone to. When the text leads nowhere it's the first folder that begins like that,
    /// whether it has been offered yet or not, so a quick Return does the same as a slow one.
    pub fn browse_address_go(&mut self) {
        if !self.browse.address.open || self.go_in_the_archive() {
            return;
        }
        let bar = &self.browse.address;
        let home = home();
        let here = self.folder_here();
        let mean = |text: &str| read(text, here.as_deref(), home.as_deref());
        let Some(path) = mean(&bar.text) else {
            return self.browse_close_address();
        };
        let (folder, begins) = split(&bar.text);
        let above = match folder.is_empty() {
            true => here.clone(),
            false => mean(folder),
        };
        let chosen = bar
            .chosen
            .filter(|_| bar.moved)
            .and_then(|i| bar.offers.get(i));
        let paths = match (chosen, &above) {
            (Some(name), Some(above)) => vec![above.join(name)],
            _ => {
                let other = without_backslashes(&bar.text).and_then(|t| mean(&t));
                std::iter::once(path).chain(other).collect()
            }
        };
        let begins = begins.trim_end().to_string();
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        let asked = self.now;
        let going = Asking {
            off: off.clone(),
            answer,
            asked,
        };
        let bar = &mut self.browse.address;
        (bar.going, bar.trouble, bar.looking) = (Some(going), None, false);
        let drive = Drive::to_list(&paths[0]);
        self.tree_readers.run(drive, off.clone(), move || {
            let mut there = look(&paths);
            if there == There::Nothing && !begins.is_empty() {
                let first = above.and_then(|above| {
                    let names = folders_in(&above, &off);
                    Some(above.join(offers(&names, &begins).first()?))
                });
                there = first.map_or(There::Nothing, There::Folder);
            }
            let _ = tell.send(there);
        });
    }

    /// Return on a text that means something in the archive that's open. That's known without asking a drive, **and never looked for on one**. `false`: it's about something else.
    fn go_in_the_archive(&mut self) -> bool {
        let bar = &self.browse.address;
        let Some(archive) = self.open_archive_names() else {
            return false;
        };
        let (above, begins) = split(&bar.text);
        let above = archive.typed(above);
        let offer = bar.chosen.filter(|_| bar.moved);
        let offer = offer.and_then(|i| bar.offers.get(i));
        let to = match offer {
            Some(name) => above.as_ref().map(|above| archive.child(above, name)),
            None => archive.typed(&bar.text),
        };
        let Some(to) = to else {
            return false;
        };
        let there = |folder: &PathBuf| archive.list(folder, true).is_some();
        // As on a disk: a text that leads nowhere is the first folder that begins like it.
        let first = || {
            let above = above.as_ref().filter(|_| !begins.trim().is_empty())?;
            let names = archive.folders_in(above);
            Some(archive.child(above, offers(&names, begins.trim_end()).first()?))
        };
        let to = Some(to).filter(there).or_else(first);
        match to {
            Some(to) => {
                self.browse_close_address();
                self.browse_to(to);
                self.browse_take_keys(true);
            }
            None => {
                let bar = &mut self.browse.address;
                (bar.trouble, bar.version) = (Some(NOTHING_THERE), bar.version + 1);
                self.emit_panels_changed();
            }
        }
        true
    }

    /// The folder that a path without a beginning starts in.
    fn folder_here(&self) -> Option<PathBuf> {
        match &self.browse.place {
            Place::Folder(folder) => Some(folder.clone()),
            // What somebody types there is looked for on a disk, so it begins at the folder that the archive is in.
            Place::Packed(_) => self.archive_on_disk()?.parent().map(Path::to_path_buf),
            _ => self.above_browse().map(|(folder, _)| folder),
        }
    }

    /// Offer what fits the text, or ask for the folders that it could be.
    fn find_offers(&mut self) {
        let (home, here) = (home(), self.folder_here());
        let archive = self.open_archive_names();
        let bar = &mut self.browse.address;
        bar.version += 1;
        (bar.chosen, bar.moved) = (None, false);
        bar.offers.clear();
        let (folder, begins) = split(&bar.text);
        let inside = archive.and_then(|a| Some(a.folders_in(&a.typed(folder)?)));
        if let Some(names) = inside {
            let fits = offers(&names, begins.trim_end());
            bar.offers = fits.into_iter().map(str::to_string).collect();
            bar.chosen = (!begins.trim().is_empty() && !bar.offers.is_empty()).then_some(0);
            bar.asking = None;
            return;
        }
        let above = match folder.is_empty() {
            true => here.clone(),
            false => read(folder, here.as_deref(), home.as_deref()),
        };
        let Some(above) = above.filter(|_| !bar.text.trim().is_empty()) else {
            bar.asking = None;
            return;
        };
        if let Some((_, names)) = bar.listed.as_ref().filter(|(listed, _)| *listed == above) {
            let begins = begins.trim_end();
            bar.offers = offers(names, begins)
                .into_iter()
                .map(str::to_string)
                .collect();
            // Only with something typed is the first one what somebody means. After a slash, Return goes to the folder before it.
            bar.chosen = (!begins.is_empty() && !bar.offers.is_empty()).then_some(0);
            bar.asking = None;
            return;
        }
        let starts = here.iter().chain(&home).chain(&bar.own_drives);
        let guards = home.as_deref().filter(|_| cfg!(target_os = "macos"));
        let mut may = starts.map(|from| crate::browse_counts::may_look(guards, from, &above));
        if !may.any(|may| may) {
            bar.asking = None;
            return;
        }
        let (tell, answer) = std::sync::mpsc::channel();
        let off = Arc::<AtomicBool>::default();
        bar.asking = Some(Asking {
            off: off.clone(),
            answer,
            asked: self.now,
        });
        let drive = Drive::to_list(&above);
        self.tree_readers.run(drive, off.clone(), move || {
            let names = folders_in(&above, &off);
            let _ = tell.send((above, names));
        });
    }

    /// Take in what the disks have said. Whether there's something new to show.
    pub(super) fn poll_address(&mut self) -> bool {
        let bar = &mut self.browse.address;
        let mut new = false;
        if let Some(asking) = &bar.asking {
            match asking.answer.try_recv() {
                Ok(listed) => {
                    bar.listed = Some(listed);
                    bar.asking = None;
                    self.find_offers();
                    new = true;
                }
                Err(TryRecvError::Disconnected) => bar.asking = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        let bar = &mut self.browse.address;
        let Some(going) = &bar.going else {
            return new;
        };
        let there = match going.answer.try_recv() {
            Ok(there) => there,
            Err(TryRecvError::Empty) => {
                let long = self.now.saturating_duration_since(going.asked) >= A_WHILE;
                let other = std::mem::replace(&mut bar.looking, long) != long;
                bar.version += u64::from(other);
                return other || new;
            }
            Err(TryRecvError::Disconnected) => There::Nothing,
        };
        (bar.going, bar.looking) = (None, false);
        match there {
            There::Nothing => bar.trouble = Some(NOTHING_THERE),
            There::Folder(folder) if blaze_source::is_photo_library(&folder) => {
                bar.trouble = Some("Blaze can’t list what’s in a photo library")
            }
            There::Folder(folder) => {
                self.browse_close_address();
                self.browse_take_keys(true);
                self.browse_to(folder);
            }
            There::File(file) => {
                self.browse_close_address();
                self.browse_take_keys(true);
                self.browse_to_file(file);
            }
        }
        self.browse.address.version += 1;
        true
    }

    /// Browse is in the file's folder, at its row, and the file is on screen, as after a click on it.
    fn browse_to_file(&mut self, file: PathBuf) {
        let Some(folder) = file.parent().map(Path::to_path_buf) else {
            return;
        };
        let shows = crate::scan::admits_library_file(&file, crate::scan::Shown::ALL);
        self.browse.leave_a_trail();
        self.step_in_browse(crate::browse::Stop {
            place: Place::Folder(folder),
            focus: shows.then(|| crate::browse::Spot {
                entry: 0,
                id: super::compare::path_id(&file),
            }),
            ..Default::default()
        });
        match shows {
            true => self.open_to_look(vec![file]),
            false => {
                let name = crate::fs_tree::display_name(&file);
                self.show_toast(&format!(
                    "Blaze can’t show “{}”",
                    crate::browse_picks::short(&name)
                ));
            }
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| h.is_absolute())
}

/// The folders in this one, by name, without those that belong to a program. On a worker.
fn folders_in(folder: &Path, off: &AtomicBool) -> Vec<String> {
    let listed = crate::folder_list::list(folder, off).unwrap_or_default();
    let folders = listed
        .into_iter()
        .map(|(entry, _)| entry)
        .filter(|e| e.is_folder());
    let folders = folders.filter(|e| !blaze_source::is_photo_library(e.path()));
    folders
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

#[cfg(test)]
#[path = "browse_address_tests.rs"]
mod tests;
