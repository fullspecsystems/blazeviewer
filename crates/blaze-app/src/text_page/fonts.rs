//! The fonts that the page is drawn in: the one that somebody has chosen, the one of a DOS screen for texts from then, and those of a
//! Markdown page, which has the interface's letters and the chosen ones for code.

use super::Wake;
use blaze_hud::text_lines::TextFont;
use std::sync::mpsc::{Receiver, TryRecvError};

/// A font with a number that no other one has had. What the font itself says of a letter is the same for the first letter of each font.
pub struct Opened {
    pub font: TextFont,
    pub number: u32,
}

/// Looked for on a thread of its own, as that reads files.
#[derive(Default)]
struct One {
    now: Option<Opened>,
    /// The name that somebody chose, once it has been looked for.
    of: Option<String>,
    coming: Option<(String, Receiver<Option<TextFont>>)>,
}

#[derive(Default)]
pub struct Fonts {
    chosen: One,
    dos: One,
    pages: One,
    is_dos: bool,
    /// How many there have been.
    times: u32,
}

impl Fonts {
    /// The page needs the font called `name`, or the one of a DOS screen. Until it's there, the one before stays.
    pub fn follow(&mut self, name: &str, dos: bool, wake: &Wake) {
        self.is_dos = dos;
        match dos {
            true => self.dos.follow("", from_dos, &mut self.times, wake),
            false => (self.chosen).follow(name, TextFont::open, &mut self.times, wake),
        }
    }

    /// The same for a Markdown page, whose code is in the font called `name`.
    pub fn follow_pages(&mut self, name: &str, wake: &Wake) {
        (self.pages).follow(name, TextFont::open_for_pages, &mut self.times, wake);
    }

    pub fn pages(&mut self) -> Option<&mut Opened> {
        self.pages.now.as_mut()
    }

    /// Its number, and whether this PC has none.
    pub fn of_pages(&self) -> (u32, bool) {
        let (now, of) = (self.pages.now.as_ref(), &self.pages.of);
        (now.map_or(0, |o| o.number), of.is_some() && now.is_none())
    }

    fn one(&self) -> &One {
        match self.is_dos {
            true => &self.dos,
            false => &self.chosen,
        }
    }

    pub fn now(&mut self) -> Option<&mut Opened> {
        match self.is_dos {
            true => self.dos.now.as_mut(),
            false => self.chosen.now.as_mut(),
        }
    }

    /// 0 while there's none.
    pub fn number(&self) -> u32 {
        self.one().now.as_ref().map_or(0, |o| o.number)
    }

    /// It was looked for, and this PC has none.
    pub fn is_missing(&self) -> bool {
        let one = self.one();
        one.of.is_some() && one.now.is_none()
    }

    #[cfg(test)]
    pub fn put(&mut self, font: TextFont) {
        self.times += 1;
        self.chosen.now = Some(Opened {
            font,
            number: self.times,
        });
    }

    #[cfg(test)]
    pub fn put_for_pages(&mut self, name: &str, font: TextFont) {
        self.times += 1;
        self.pages.of = Some(name.into());
        self.pages.now = Some(Opened {
            font,
            number: self.times,
        });
    }
}

fn from_dos(_: &str) -> Option<TextFont> {
    TextFont::from_bytes(blaze_app_core::text_file::dos_font())
}

impl One {
    fn follow(
        &mut self,
        name: &str,
        open: fn(&str) -> Option<TextFont>,
        times: &mut u32,
        wake: &Wake,
    ) {
        if let Some((of, coming)) = &self.coming {
            match coming.try_recv() {
                Err(TryRecvError::Empty) => {}
                got => {
                    *times += 1;
                    let number = *times;
                    self.now = got.ok().flatten().map(|font| Opened { font, number });
                    self.of = Some(of.clone());
                    self.coming = None;
                }
            }
        }
        if self.of.as_deref() == Some(name) || self.coming.is_some() {
            return;
        }
        let (give, take) = std::sync::mpsc::channel();
        let (family, wake) = (name.to_string(), wake.clone());
        let started = std::thread::Builder::new()
            .name("text-font".into())
            .spawn(move || {
                let _ = give.send(open(&family));
                wake();
            });
        if started.is_ok() {
            self.coming = Some((name.to_string(), take));
        }
    }
}
