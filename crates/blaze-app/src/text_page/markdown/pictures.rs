//! The pictures of a Markdown page: only those from the page's own folder, only those near the screen, and never more than so many
//! bytes of them. A file that's shown many times is read once, and it's kept about as large as it's drawn. The Mac's are in
//! `MarkdownPicture`.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use blaze_app_core::text_file::markdown;
use blaze_decode::{DecodedImage, FitBox, PixelFormat};

use super::super::Wake;
use super::near::is_here;

/// The longest side that's kept of a picture.
const SIDE: u32 = 1600;
/// A larger file isn't opened.
const LARGEST: u64 = 50 << 20;
const MOST: usize = 256 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    New,
    /// It's being read, or there's nothing to show.
    Asked,
    /// It's in the cloud or on a server, and only somebody's click brings it here.
    Waits,
    /// With so many bytes.
    Here(usize),
    /// It had so many, and had to make room.
    Gone(usize),
}

/// A place in the page that has a picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Its letters, counted from the beginning of the page.
    letters: Range<usize>,
    /// Its number in [`Pictures::files`].
    file: usize,
}

impl Place {
    /// How many letters are between it and the screen.
    fn far(&self, screen: &Range<usize>) -> usize {
        let above = screen.start.saturating_sub(self.letters.end);
        let below = self.letters.start.saturating_sub(screen.end);
        above.max(below)
    }
}

/// What's shown there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Where it is, as the page says it.
    pub link: String,
    pub state: State,
    /// How large it is in the page, once it has been here.
    pub size: Option<(u32, u32)>,
    /// What's here is good enough for this width.
    enough: u32,
    /// It's as large as its text says, in points, and has to be drawn again for another screen.
    drawn: bool,
    stale: bool,
    /// Somebody has clicked its name.
    fetch: bool,
}

impl File {
    fn new(link: &str) -> Self {
        File {
            link: link.to_string(),
            state: State::New,
            size: None,
            enough: 0,
            drawn: false,
            stale: false,
            fetch: false,
        }
    }

    fn bytes(&self) -> usize {
        match self.state {
            State::Here(bytes) => bytes,
            _ => 0,
        }
    }
}

/// The places near the screen, the nearest first. `all` is in the order of the page, and no others are looked at.
fn around(all: &[Place], screen: &Range<usize>) -> Vec<usize> {
    let near = 3 * screen.len() + 2000;
    let first = all.partition_point(|p| p.letters.end + near < screen.start);
    let after = all.partition_point(|p| p.letters.start <= screen.end + near);
    let mut around: Vec<usize> = (first..after.max(first)).collect();
    around.sort_by_key(|n| all[*n].far(screen));
    around
}

/// A picture as the graphics card takes it: each size is half the one before, so that a small one looks calm.
#[derive(Debug, PartialEq, Eq)]
pub struct Made {
    /// How large it is in the page.
    pub size: (u32, u32),
    /// Of the first level.
    pub pixels: (u32, u32),
    /// Red, green, blue and alpha, which the others are multiplied with.
    pub levels: Vec<Vec<u8>>,
    /// As in [`File`].
    drawn: bool,
}

impl Made {
    #[cfg(test)]
    pub fn red_pixel() -> Self {
        Made {
            size: (1, 1),
            pixels: (1, 1),
            levels: vec![vec![255, 0, 0, 255]],
            drawn: false,
        }
    }

    fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }

    /// Without the levels that are larger than somebody sees.
    fn fit(&mut self, width: u32) {
        while self.levels.len() > 1 && self.pixels.0 / 2 >= width.max(1) {
            self.levels.remove(0);
            self.pixels = ((self.pixels.0 / 2).max(1), (self.pixels.1 / 2).max(1));
        }
    }
}

/// Where a picture of the page comes from.
pub enum Source {
    /// A file in the page's folder.
    File(PathBuf),
    /// It was in a book, and it's in memory. With its name there.
    Bytes(String, Arc<Vec<u8>>),
    /// It's on its way out of the book, and the page is looked at again once it's here.
    Soon,
    Nowhere,
}

/// Why there's no picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Not {
    /// Reading it would be a download.
    Here,
    /// It isn't in the page's folder, or it's no picture that Blaze can show.
    Shown,
}

/// The one that's being read: its number, and for which scale of the window.
struct Coming {
    file: usize,
    scale: f32,
    made: Receiver<Result<Made, Not>>,
}

#[cfg(test)]
impl Pictures {
    /// As if it was being read, and has come.
    pub fn comes(&mut self, file: usize, made: Result<Made, Not>, scale: f32) {
        let (give, receive) = std::sync::mpsc::channel();
        give.send(made).unwrap();
        self.coming = Some(Coming {
            file,
            scale,
            made: receive,
        });
    }
}

/// All pictures of one page.
#[derive(Default)]
pub struct Pictures {
    pub places: Vec<Place>,
    pub files: Vec<File>,
    scale: f32,
    coming: Option<Coming>,
}

impl Pictures {
    /// Each place with what it shows, in the order of the page.
    pub fn new<'a>(all: impl Iterator<Item = (Range<usize>, &'a str)>) -> Self {
        let mut pictures = Pictures::default();
        let mut numbers: HashMap<&str, usize> = HashMap::new();
        for (letters, link) in all {
            let files = &mut pictures.files;
            let file = *numbers.entry(link).or_insert_with(|| {
                files.push(File::new(link));
                files.len() - 1
            });
            pictures.places.push(Place { letters, file });
        }
        pictures
    }

    /// The file that this place shows.
    pub fn file_of(&self, place: usize) -> Option<usize> {
        self.places.get(place).map(|p| p.file)
    }

    /// How large the picture at this place is in the page. `None`: it hasn't been here.
    pub fn size_of(&self, place: usize) -> Option<(u32, u32)> {
        self.files.get(self.file_of(place)?)?.size
    }

    /// The window is on a screen of this scale now.
    pub fn at_scale(&mut self, scale: f32) {
        if self.scale != scale {
            self.scale = scale;
            let drawn = self.files.iter_mut().filter(|f| f.drawn);
            drawn.for_each(|f| f.stale = true);
        }
    }

    /// The file of this place, if it waits for a click.
    pub fn waiting(&self, place: usize) -> Option<usize> {
        let waits = |n: &usize| self.files[*n].state == State::Waits;
        self.file_of(place).filter(waits)
    }

    /// Somebody wants this file to be read, wherever it is.
    pub fn fetch(&mut self, file: usize) {
        let file = &mut self.files[file];
        if file.state == State::Waits {
            (file.state, file.fetch) = (State::New, true);
        }
    }

    /// The one that has come now, and whether it has another size than it had. `Not::Here`: one waits for a click now.
    pub fn take(&mut self) -> Option<Result<(usize, Made, bool), Not>> {
        let coming = self.coming.as_ref()?;
        let made = match coming.made.try_recv() {
            Err(TryRecvError::Empty) => return None,
            got => got.unwrap_or(Err(Not::Shown)),
        };
        let (n, scale) = (coming.file, coming.scale);
        self.coming = None;
        let file = &mut self.files[n];
        let made = match made {
            Ok(made) => made,
            Err(Not::Here) if file.size.is_none() => {
                file.state = State::Waits;
                return Some(Err(Not::Here));
            }
            Err(_) => {
                // What was there before can't be made any better.
                file.enough = u32::MAX;
                return None;
            }
        };
        // The window went to another screen while it was being read. What was drawn for the last one has the wrong size, so it's read again
        // rather than shown for a moment.
        if made.drawn && scale != self.scale {
            (file.drawn, file.stale) = (true, true);
            if !matches!(file.state, State::Here(_)) {
                file.state = State::New;
            }
            return None;
        }
        let other = file.size != Some(made.size);
        (file.size, file.drawn, file.enough) = (Some(made.size), made.drawn, 0);
        file.stale = false;
        Some(Ok((n, made, other)))
    }

    /// The widest that each file near the screen is drawn there, as `wide` says it for a place.
    pub fn widths(
        &self,
        screen: &Range<usize>,
        mut wide: impl FnMut(usize) -> f32,
    ) -> Vec<(usize, u32)> {
        let mut widths: Vec<(usize, u32)> = Vec::new();
        let mut at: HashMap<usize, usize> = HashMap::new();
        for place in around(&self.places, screen) {
            let n = self.places[place].file;
            let file = &self.files[n];
            // Nothing that's larger could come.
            if file.size.is_none() || file.enough == u32::MAX {
                continue;
            }
            let width = wide(place).ceil() as u32;
            let first = *at.entry(n).or_insert(widths.len());
            match widths.get_mut(first) {
                Some((_, most)) => *most = width.max(*most),
                None => widths.push((n, width)),
            }
        }
        widths
    }

    /// Keep what has come, as large as it's needed.
    pub fn keep(&mut self, n: usize, mut made: Made, widths: &[(usize, u32)]) -> Made {
        let width = widths.iter().find(|(file, _)| *file == n);
        made.fit(width.map_or(0, |w| w.1));
        let whole = made.pixels == made.size;
        let file = &mut self.files[n];
        file.enough = if whole { u32::MAX } else { made.pixels.0 };
        file.state = State::Here(made.bytes());
        made
    }

    /// Those that are drawn larger now than they're here are read again.
    pub fn compare(&mut self, widths: &[(usize, u32)]) {
        for (n, width) in widths {
            let file = &mut self.files[*n];
            file.stale |= *width > file.enough;
        }
    }

    /// The files to load, in this order. One that had to go comes back only when there's room for it beside the nearer ones.
    fn wanted(&self, screen: &Range<usize>, most: usize) -> Vec<usize> {
        let (mut sum, mut seen) = (0, HashSet::new());
        let mut wants = |n: &usize| {
            let file = &self.files[*n];
            if !seen.insert(*n) {
                return false;
            }
            match file.state {
                State::New => sum < most,
                State::Gone(bytes) => sum + bytes <= most,
                State::Asked | State::Waits => false,
                State::Here(bytes) => {
                    sum += bytes;
                    file.stale
                }
            }
        };
        let around = around(&self.places, screen).into_iter();
        let files = around.map(|n| self.places[n].file);
        files.filter(|n| wants(n)).collect()
    }

    /// Those that have to go, from the farthest one on. There's never more than so much, also when all of it is on the screen.
    fn too_many(&self, screen: &Range<usize>, most: usize) -> Vec<usize> {
        let mut sum: usize = self.files.iter().map(File::bytes).sum();
        if sum <= most {
            return Vec::new();
        }
        let mut far = vec![(usize::MAX, usize::MAX); self.files.len()];
        for (n, place) in self.places.iter().enumerate() {
            let to = &mut far[place.file];
            *to = (*to).min((place.far(screen), n));
        }
        let here = |n: &usize| self.files[*n].bytes() > 0;
        let mut away: Vec<usize> = (0..self.files.len()).filter(here).collect();
        away.sort_by_key(|n| std::cmp::Reverse(far[*n]));
        let goes = |n: &usize| {
            let go = sum > most;
            sum -= if go { self.files[*n].bytes() } else { 0 };
            go
        };
        away.into_iter().take_while(goes).collect()
    }

    /// Ask for the next one, if none is coming. `find`: where it is, if it's one that may be shown.
    pub fn ask(
        &mut self,
        screen: &Range<usize>,
        folder: Option<&Path>,
        mut find: impl FnMut(&str) -> Source,
        wake: &Wake,
    ) {
        if self.coming.is_some() {
            return;
        }
        for n in self.wanted(screen, MOST) {
            let source = find(&self.files[n].link);
            if matches!(source, Source::Soon) {
                return;
            }
            let file = &mut self.files[n];
            file.stale = false;
            if !matches!(file.state, State::Here(_)) {
                file.state = State::Asked;
            }
            let (fetch, scale) = (file.fetch, self.scale);
            let read: Box<dyn FnOnce() -> Result<Made, Not> + Send> = match (source, folder) {
                (Source::File(file), Some(folder)) => {
                    let folder = folder.to_path_buf();
                    Box::new(move || read(&folder, &file, scale, fetch))
                }
                (Source::Bytes(name, bytes), _) => {
                    Box::new(move || decode(&Input::Bytes(&name, &bytes), scale).ok_or(Not::Shown))
                }
                _ => continue,
            };
            let (give, made) = std::sync::mpsc::channel();
            let wake = wake.clone();
            let started = std::thread::Builder::new()
                .name("text-picture".into())
                .spawn(move || {
                    let _ = give.send(read());
                    wake();
                });
            if started.is_ok() {
                self.coming = Some(Coming {
                    file: n,
                    scale,
                    made,
                });
                return;
            }
        }
    }

    /// Those that have to go make room. Theirs on the page stays.
    pub fn tidy(&mut self, screen: &Range<usize>) -> Vec<usize> {
        let go = self.too_many(screen, MOST);
        for n in &go {
            let file = &mut self.files[*n];
            file.state = State::Gone(file.bytes());
        }
        go
    }
}

/// On a thread of its own. Only a file that's really in the folder, and here, unless somebody has asked for it.
fn read(folder: &Path, file: &Path, scale: f32, fetch: bool) -> Result<Made, Not> {
    if !markdown::is_inside(folder, file) {
        return Err(Not::Shown);
    }
    let about = std::fs::metadata(file).map_err(|_| Not::Shown)?;
    if !about.is_file() || about.len() > LARGEST {
        return Err(Not::Shown);
    }
    if !fetch && !is_here(file, &about) {
        return Err(Not::Here);
    }
    decode(&Input::File(file), scale).ok_or(Not::Shown)
}

enum Input<'a> {
    File(&'a Path),
    Bytes(&'a str, &'a [u8]),
}

impl Input<'_> {
    fn decode(&self, fit: Option<FitBox>) -> Option<DecodedImage> {
        match self {
            Input::File(file) => blaze_decode::decode_image_file(file, fit, false),
            // A book's own name for it can be a path, and isn't for a decoder.
            Input::Bytes(name, bytes) => {
                let name = blaze_app_core::book::decode_name(name);
                blaze_decode::decode_named_bytes(&name, bytes, fit, false)
            }
        }
        .ok()
    }

    fn ending(&self) -> &str {
        let name = match self {
            Input::File(file) => file,
            Input::Bytes(name, _) => Path::new(name),
        };
        name.extension().and_then(|e| e.to_str()).unwrap_or("")
    }
}

fn decode(file: &Input, scale: f32) -> Option<Made> {
    let open = |wide: u32, high: u32| {
        let fit = FitBox {
            max_width: wide,
            max_height: high,
        };
        file.decode(Some(fit))
    };
    // A drawing would fill any room. It's as large as it says, in points.
    if blaze_decode::is_drawn_to_fit(file.ending()) {
        let own = file.decode(None)?;
        let pixels = |n: u32| ((n as f32 * scale).round() as u32).clamp(1, SIDE);
        return made(open(pixels(own.width), pixels(own.height))?, true);
    }
    made(open(SIDE, SIDE)?, false)
}

fn made(image: DecodedImage, drawn: bool) -> Option<Made> {
    let (width, height) = (image.width, image.height);
    if width == 0 || height == 0 {
        return None;
    }
    let image = blaze_decode::derive_thumbnail(image, SIDE)?;
    let (width, height) = (image.width, image.height);
    if image.format != PixelFormat::Rgba8 {
        return None;
    }
    let mut first = image.pixels;
    for p in first.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    let (mut levels, mut size) = (vec![first], (width, height));
    while size.0 > 1 || size.1 > 1 {
        let (next, half) = halved(levels.last()?, size);
        levels.push(next);
        size = half;
    }
    Some(Made {
        size: (width, height),
        pixels: (width, height),
        levels,
        drawn,
    })
}

/// Half as wide and high: each pixel is the middle of four.
fn halved(pixels: &[u8], (width, height): (u32, u32)) -> (Vec<u8>, (u32, u32)) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let mut half = Vec::with_capacity((w * h * 4) as usize);
    let at = |x: u32, y: u32, c: u32| {
        let (x, y) = (x.min(width - 1), y.min(height - 1));
        u32::from(pixels[((y * width + x) * 4 + c) as usize])
    };
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let (a, b) = (2 * x, 2 * y);
                let sum = at(a, b, c) + at(a + 1, b, c) + at(a, b + 1, c) + at(a + 1, b + 1, c);
                half.push(((sum + 2) / 4) as u8);
            }
        }
    }
    (half, (w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture every 1,000 letters, each another file.
    fn all(states: &[State]) -> Pictures {
        let links: Vec<String> = (0..states.len()).map(|n| format!("{n}.png")).collect();
        let places = links.iter().enumerate();
        let places = places.map(|(n, link)| (n * 1000..n * 1000 + 10, link.as_str()));
        let mut pictures = Pictures::new(places);
        for (file, state) in pictures.files.iter_mut().zip(states) {
            file.state = *state;
        }
        pictures
    }

    /// One of this size, with all of its levels.
    fn red(width: u32, height: u32) -> Made {
        let (mut levels, mut size) = (Vec::new(), (width, height));
        loop {
            levels.push(vec![255; (size.0 * size.1 * 4) as usize]);
            if size == (1, 1) {
                break;
            }
            size = ((size.0 / 2).max(1), (size.1 / 2).max(1));
        }
        Made {
            size: (width, height),
            pixels: (width, height),
            levels,
            drawn: false,
        }
    }

    #[test]
    fn the_nearest_one_comes_first_and_far_ones_not_at_all() {
        let mut pictures = all(&[State::New; 40]);
        let screen = 10_100..10_900;
        assert_eq!(pictures.wanted(&screen, MOST).first(), Some(&10));
        for file in &mut pictures.files[6..16] {
            file.state = State::Asked;
        }
        let wanted = pictures.wanted(&screen, MOST);
        assert!(wanted.is_empty(), "3 screens and 2000 away");
    }

    /// A book's picture comes out of the book first. Then it's read like any other, and no folder is needed for it.
    #[test]
    fn a_books_picture_waits_for_its_bytes() {
        let mut pictures = Pictures::new([(0..10, "book:a.svg")].into_iter());
        pictures.at_scale(1.0);
        let wake: Wake = Arc::new(|| ());
        pictures.ask(&(0..100), None, |_| Source::Soon, &wake);
        assert!(pictures.coming.is_none());
        assert_eq!(pictures.files[0].state, State::New, "it's asked for again");
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#;
        let bytes = Arc::new(svg.to_vec());
        let here = |_: &str| Source::Bytes("a.svg".into(), Arc::clone(&bytes));
        pictures.ask(&(0..100), None, here, &wake);
        let begun = std::time::Instant::now();
        let got = loop {
            if let Some(got) = pictures.take() {
                break got;
            }
            assert!(begun.elapsed().as_secs() < 20, "it never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        assert_eq!(got.unwrap().1.size, (20, 10));
    }

    /// Each address is looked at once, and only near the screen: a list of badges can have thousands that nothing may be fetched for.
    #[test]
    fn thousands_from_servers_take_no_time() {
        let links: Vec<String> = (0..200_000).map(|n| format!("https://x/{n}.svg")).collect();
        let places = links.iter().enumerate();
        let places = places.map(|(n, link)| (n * 40..n * 40 + 10, link.as_str()));
        let mut pictures = Pictures::new(places);
        let asked = std::cell::RefCell::new(HashSet::new());
        let path = |link: &str| {
            assert!(asked.borrow_mut().insert(link.to_string()), "{link}: twice");
            Source::Nowhere
        };
        let wake: Wake = std::sync::Arc::new(|| ());
        let started = std::time::Instant::now();
        for n in 0..10 {
            let screen = n * 800_000..n * 800_000 + 2_000;
            for _ in 0..2 {
                pictures.ask(&screen, Some(Path::new("/page")), path, &wake);
                assert!(pictures.tidy(&screen).is_empty());
            }
        }
        // 2,000 letters on the screen, and 8,000 on either side.
        assert!((3_000..5_000).contains(&asked.borrow().len()));
        let took = started.elapsed();
        assert!(took.as_millis() < 500, "{took:?}");
    }

    /// Also when all of them are on the screen: a page can show a thousand photos in a row.
    #[test]
    fn there_are_never_more_than_so_many_bytes() {
        let pictures = all(&[State::Here(100); 6]);
        let screen = 2_000..2_500;
        let far = pictures.too_many(&screen, 450);
        assert_eq!(far, [5, 0], "the farthest first");
        assert!(pictures.too_many(&screen, 600).is_empty());
        for most in [0, 99, 100, 250] {
            let screen = 0..6_000;
            let kept = 6 - pictures.too_many(&screen, most).len();
            assert_eq!(kept * 100, most / 100 * 100, "all on the screen, {most}");
        }
        assert_eq!(pictures.too_many(&(0..6_000), 500), [5], "the last one");
    }

    #[test]
    fn one_that_had_to_go_comes_back_when_there_is_room() {
        let mut pictures = all(&[State::Here(100); 4]);
        pictures.files[3].state = State::Gone(100);
        let screen = 2_000..2_100;
        // The one on the screen is nearer, and the others are farther away: it takes their place.
        assert!(pictures.wanted(&screen, 150).is_empty());
        assert_eq!(pictures.wanted(&screen, 200).first(), Some(&3));
        let wanted = pictures.wanted(&(3_000..3_100), 100);
        assert_eq!(wanted.first(), Some(&3));
    }

    /// What goes isn't asked for again at once, or the same photos would be read for as long as somebody looks at the page.
    #[test]
    fn a_screen_with_too_many_comes_to_rest() {
        let mut pictures = all(&[State::New; 12]);
        let (screen, most, mut read) = (0..12_000, 450, 0);
        while let Some(n) = pictures.wanted(&screen, most).first().copied() {
            pictures.files[n].state = State::Here(100);
            read += 1;
            for n in pictures.too_many(&screen, most) {
                pictures.files[n].state = State::Gone(100);
            }
            let here: usize = pictures.files.iter().map(File::bytes).sum();
            assert!(here <= most && read < 30, "{here} bytes, {read} files");
        }
        let here = |f: &File| matches!(f.state, State::Here(_));
        let here: Vec<bool> = pictures.files.iter().map(here).collect();
        assert_eq!(here[..5], [true, true, true, true, false]);
    }

    #[test]
    fn a_file_that_shows_many_times_is_read_once() {
        let places = (0..300).map(|n| (n * 20..n * 20 + 10, ["a.png", "b.png"][n % 2]));
        let mut pictures = Pictures::new(places);
        assert_eq!((pictures.places.len(), pictures.files.len()), (300, 2));
        assert_eq!(pictures.wanted(&(0..2_000), MOST), [0, 1]);
        pictures.comes(1, Ok(red(40, 20)), 0.0);
        let (n, made, other) = pictures.take().unwrap().unwrap();
        pictures.keep(n, made, &[]);
        assert!(other && n == 1);
        assert_eq!(pictures.size_of(7), Some((40, 20)));
        assert_eq!((pictures.size_of(6), pictures.size_of(300)), (None, None));
    }

    /// A photo is often far smaller in the page than in its file. It comes again once it's needed larger, and until then the old one shows.
    #[test]
    fn a_picture_is_kept_as_large_as_it_is_drawn() {
        let places = [
            (0..10, "a.png"),
            (20..30, "a.png"),
            (90_000..90_010, "a.png"),
        ];
        let mut pictures = Pictures::new(places.into_iter());
        let screen = 0..1000;
        let widths = |pictures: &Pictures, wide: [f32; 3]| {
            let mut asked = Vec::new();
            let all = pictures.widths(&screen, |n| {
                asked.push(n);
                wide[n]
            });
            (all, asked)
        };
        pictures.comes(0, Ok(red(1600, 400)), 0.0);
        let (n, made, _) = pictures.take().unwrap().unwrap();
        let (now, asked) = widths(&pictures, [100.0, 300.5, 900.0]);
        assert_eq!((now.as_slice(), asked), (&[(0, 301)][..], vec![0, 1]));
        let made = pictures.keep(n, made, &now);
        assert_eq!((made.size, made.pixels), ((1600, 400), (400, 100)));
        assert_eq!(made.levels[0].len(), 400 * 100 * 4);
        let here = State::Here(made.bytes());
        assert_eq!(pictures.files[0].state, here);
        pictures.compare(&[(0, 400)]);
        assert!(pictures.wanted(&screen, MOST).is_empty());
        pictures.compare(&[(0, 401)]);
        assert_eq!(pictures.wanted(&screen, MOST), [0]);
        assert_eq!(pictures.files[0].state, here, "it stays until then");
        // All of it has come, and it can't get any better.
        pictures.comes(0, Ok(red(1600, 400)), 0.0);
        let (n, made, other) = pictures.take().unwrap().unwrap();
        assert!(!other);
        pictures.files[0].stale = false;
        assert_eq!(pictures.keep(n, made, &[(0, 900)]).pixels, (1600, 400));
        assert!(widths(&pictures, [1600.0; 3]).0.is_empty());
        // Or the file is gone by now.
        pictures.comes(0, Err(Not::Shown), 0.0);
        assert!(pictures.take().is_none());
        assert!(matches!(pictures.files[0].state, State::Here(_)));
    }

    /// A drawing is as large as it says, in points. Each other screen has its own pixels for that.
    #[test]
    fn a_drawing_comes_again_for_another_scale() {
        let mut pictures = Pictures::new([(0..10, "a.svg"), (20..30, "b.png")].into_iter());
        let drawing = |n| Made {
            drawn: true,
            ..red(n, n)
        };
        pictures.at_scale(1.0);
        for (n, made) in [(0, drawing(30)), (1, red(30, 30))] {
            pictures.comes(n, Ok(made), 1.0);
            let (n, made, _) = pictures.take().unwrap().unwrap();
            pictures.keep(n, made, &[(n, 30)]);
        }
        pictures.at_scale(1.0);
        assert!(pictures.wanted(&(0..100), MOST).is_empty());
        pictures.at_scale(2.0);
        assert_eq!(pictures.wanted(&(0..100), MOST), [0]);
        pictures.files[0].stale = false;
        // The window was moved on while it was being read. Nobody sees the one for the screen before, also when it's the first.
        for state in [State::Here(90 * 90 * 4), State::Asked] {
            (pictures.files[0].state, pictures.files[0].stale) = (state, false);
            let size = pictures.files[0].size;
            pictures.at_scale(1.5);
            pictures.comes(0, Ok(drawing(60)), 2.0);
            assert_eq!(pictures.take(), None);
            assert_eq!(pictures.files[0].size, size);
            assert_eq!(pictures.wanted(&(0..100), MOST), [0]);
            pictures.comes(0, Ok(drawing(45)), 1.5);
            assert!(pictures.take().unwrap().unwrap().2);
            pictures.files[0].size = size;
        }
    }

    #[test]
    fn each_size_is_half_the_one_before() {
        let (half, size) = halved(&[10, 20, 30, 255, 30, 40, 50, 255], (2, 1));
        assert_eq!((half.as_slice(), size), (&[20, 30, 40, 255][..], (1, 1)));
        let white = vec![255; 5 * 3 * 4];
        let (half, size) = halved(&white, (5, 3));
        assert_eq!((half.len(), size), (2 * 4, (2, 1)));
        assert!(half.iter().all(|b| *b == 255));
    }

    #[test]
    fn one_that_waits_is_read_when_somebody_asks() {
        let mut pictures = all(&[State::Asked; 2]);
        pictures.comes(0, Err(Not::Here), 1.0);
        assert_eq!(pictures.take(), Some(Err(Not::Here)));
        assert_eq!((pictures.waiting(0), pictures.waiting(1)), (Some(0), None));
        assert!(pictures.wanted(&(0..1000), MOST).is_empty());
        pictures.fetch(1);
        pictures.fetch(0);
        assert_eq!(pictures.wanted(&(0..1000), MOST), [0]);
        assert!(pictures.files[0].fetch && !pictures.files[1].fetch);
    }

    /// As OneDrive marks a file that's only in the cloud. This one is here, but its mark says that reading it would be a download.
    #[cfg(windows)]
    #[test]
    fn a_file_in_the_cloud_waits() {
        use std::os::windows::fs::OpenOptionsExt;
        const OFFLINE: u32 = 0x1000;
        let page = std::env::temp_dir().join(format!("blaze-md-cloud-{}", std::process::id()));
        std::fs::create_dir_all(&page).unwrap();
        let file = page.join("far.ppm");
        let mut new = std::fs::OpenOptions::new();
        let made = new.write(true).create_new(true).attributes(OFFLINE);
        std::io::Write::write_all(&mut made.open(&file).unwrap(), b"P6 1 1 255\n\xFF\x00\x00")
            .unwrap();
        let (looked, asked) = (
            read(&page, &file, 2.0, false),
            read(&page, &file, 2.0, true),
        );
        std::fs::remove_dir_all(&page).unwrap();
        assert_eq!(looked, Err(Not::Here));
        assert_eq!(asked.unwrap().size, (1, 1));
    }

    #[test]
    fn a_picture_from_elsewhere_isnt_read() {
        let dir = std::env::temp_dir().join(format!("blaze-md-pictures-{}", std::process::id()));
        let page = dir.join("page");
        std::fs::create_dir_all(&page).unwrap();
        // The smallest picture there is: one red pixel, as a PNM.
        let red = b"P6 1 1 255\n\xFF\x00\x00";
        std::fs::write(page.join("in.ppm"), red).unwrap();
        std::fs::write(dir.join("out.ppm"), red).unwrap();
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='30' height='20'><rect width='30' height='20'/></svg>";
        std::fs::write(page.join("in.svg"), svg).unwrap();
        let drawn = read(&page, &page.join("in.svg"), 2.0, false);
        let inside = read(&page, &page.join("in.ppm"), 2.0, false);
        let outside = read(&page, &dir.join("out.ppm"), 2.0, false);
        let up = read(&page, &page.join("..").join("out.ppm"), 2.0, false);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(drawn.unwrap().size, (60, 40), "in points");
        assert_eq!(inside.unwrap().levels, [vec![255, 0, 0, 255]]);
        assert_eq!((outside, up), (Err(Not::Shown), Err(Not::Shown)));
    }
}
