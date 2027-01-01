//! The pictures of a Markdown page: only those from the page's own folder, only those near the screen, and never more than so many
//! bytes of them. The same rule as the Mac's (`MarkdownPicture`).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

use blaze_app_core::text_file::markdown;
use blaze_decode::{DecodedImage, FitBox, PixelFormat};

use super::super::Wake;

/// The longest side that's kept of a picture.
const SIDE: u32 = 1600;
/// A larger file isn't opened.
const LARGEST: u64 = 50 << 20;
const MOST: usize = 256 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    New,
    Asked,
    /// With so many bytes.
    Here(usize),
    /// It had so many, and had to make room.
    Gone(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// Its letters, counted from the beginning of the page.
    pub letters: Range<usize>,
    pub state: State,
    /// Once it has been here.
    pub size: Option<(u32, u32)>,
}

impl Picture {
    pub fn new(letters: Range<usize>) -> Self {
        Picture {
            letters,
            state: State::New,
            size: None,
        }
    }

    /// How many letters are between it and the screen.
    fn far(&self, screen: &Range<usize>) -> usize {
        let above = screen.start.saturating_sub(self.letters.end);
        let below = self.letters.start.saturating_sub(screen.end);
        above.max(below)
    }

    fn bytes(&self) -> usize {
        match self.state {
            State::Here(bytes) => bytes,
            _ => 0,
        }
    }
}

/// The one to load now: near the screen, the nearest first. One that had to go comes back only when there's room for it beside the
/// nearer ones.
fn next(all: &[Picture], screen: &Range<usize>, most: usize) -> Option<usize> {
    let near = 3 * screen.len() + 2000;
    let wanted = |p: &Picture| {
        let far = p.far(screen);
        far <= near
            && match p.state {
                State::New => true,
                State::Gone(bytes) => {
                    let nearer = all.iter().filter(|o| o.far(screen) <= far);
                    bytes + nearer.map(Picture::bytes).sum::<usize>() <= most
                }
                State::Asked | State::Here(_) => false,
            }
    };
    let wanted = all.iter().enumerate().filter(|(_, p)| wanted(p));
    wanted.min_by_key(|(_, p)| p.far(screen)).map(|(n, _)| n)
}

/// Those that have to go, from the farthest one on. What's on the screen stays.
fn too_many(all: &[Picture], screen: &Range<usize>, most: usize) -> Vec<usize> {
    let mut sum: usize = all.iter().map(Picture::bytes).sum();
    let mut away: Vec<usize> = (0..all.len())
        .filter(|n| all[*n].bytes() > 0 && all[*n].far(screen) > 0)
        .collect();
    away.sort_by_key(|n| std::cmp::Reverse(all[*n].far(screen)));
    let goes = |n: &usize| {
        let go = sum > most;
        sum -= if go { all[*n].bytes() } else { 0 };
        go
    };
    away.into_iter().take_while(goes).collect()
}

/// A picture as the graphics card takes it: each size is half the one before, so that a small one looks calm.
#[derive(Debug, PartialEq, Eq)]
pub struct Made {
    pub size: (u32, u32),
    /// Red, green, blue and alpha, which the others are multiplied with.
    pub levels: Vec<Vec<u8>>,
}

impl Made {
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }
}

/// All pictures of one page, and the one that's being read.
#[derive(Default)]
pub struct Pictures {
    pub all: Vec<Picture>,
    coming: Option<(usize, Receiver<Option<Made>>)>,
}

impl Pictures {
    pub fn new(all: Vec<Picture>) -> Self {
        Pictures { all, coming: None }
    }

    /// The one that has come now.
    pub fn take(&mut self) -> Option<(usize, Made)> {
        let (n, coming) = self.coming.as_ref()?;
        let made = match coming.try_recv() {
            Err(TryRecvError::Empty) => return None,
            got => got.ok().flatten(),
        };
        let n = *n;
        self.coming = None;
        let made = made?;
        self.all[n].state = State::Here(made.bytes());
        self.all[n].size = Some(made.size);
        Some((n, made))
    }

    /// Ask for the next one, if none is coming. `path`: where it is, if it's one that may be shown.
    pub fn ask(
        &mut self,
        screen: &Range<usize>,
        folder: Option<&Path>,
        path: impl Fn(usize) -> Option<PathBuf>,
        scale: f32,
        wake: &Wake,
    ) {
        let Some(folder) = folder else { return };
        while self.coming.is_none() {
            let Some(n) = next(&self.all, screen, MOST) else {
                return;
            };
            self.all[n].state = State::Asked;
            let Some(file) = path(n) else { continue };
            let (give, take) = std::sync::mpsc::channel();
            let (folder, wake) = (folder.to_path_buf(), wake.clone());
            let started = std::thread::Builder::new()
                .name("text-picture".into())
                .spawn(move || {
                    let _ = give.send(read(&folder, &file, scale));
                    wake();
                });
            if started.is_ok() {
                self.coming = Some((n, take));
            }
        }
    }

    /// Those that have to go make room. Theirs on the page stays.
    pub fn tidy(&mut self, screen: &Range<usize>) -> Vec<usize> {
        let go = too_many(&self.all, screen, MOST);
        for n in &go {
            self.all[*n].state = State::Gone(self.all[*n].bytes());
        }
        go
    }
}

/// On a thread of its own. Only a file that's really in the folder, and here and not in the cloud.
fn read(folder: &Path, file: &Path, scale: f32) -> Option<Made> {
    if !markdown::is_inside(folder, file) {
        return None;
    }
    let about = std::fs::metadata(file).ok()?;
    if !about.is_file() || about.len() > LARGEST || blaze_app_core::is_only_in_the_cloud(&about) {
        return None;
    }
    let open = |wide: u32, high: u32| {
        let fit = FitBox {
            max_width: wide,
            max_height: high,
        };
        blaze_decode::decode_image_file(file, Some(fit), false).ok()
    };
    // A drawing would fill any room. It's as large as it says, in points.
    let kind = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    if blaze_decode::is_drawn_to_fit(kind) {
        let own = blaze_decode::decode_image_file(file, None, false).ok()?;
        let pixels = |n: u32| ((n as f32 * scale).round() as u32).clamp(1, SIDE);
        return made(open(pixels(own.width), pixels(own.height))?);
    }
    made(open(SIDE, SIDE)?)
}

fn made(image: DecodedImage) -> Option<Made> {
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
        levels,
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

    fn all(states: &[State]) -> Vec<Picture> {
        let one = |(n, state): (usize, &State)| Picture {
            state: *state,
            ..Picture::new(n * 1000..n * 1000 + 10)
        };
        states.iter().enumerate().map(one).collect()
    }

    #[test]
    fn the_nearest_one_comes_first_and_far_ones_not_at_all() {
        let pictures = all(&[State::New; 40]);
        let screen = 10_100..10_900;
        assert_eq!(next(&pictures, &screen, MOST), Some(10));
        let mut some = pictures.clone();
        for p in &mut some[6..16] {
            p.state = State::Asked;
        }
        assert_eq!(next(&some, &screen, MOST), None, "3 screens and 2000 away");
    }

    #[test]
    fn only_so_many_bytes_are_kept() {
        let pictures = all(&[State::Here(100); 6]);
        let screen = 2_000..2_500;
        assert_eq!(
            too_many(&pictures, &screen, 450),
            [5, 0],
            "the farthest first"
        );
        assert!(too_many(&pictures, &screen, 600).is_empty());
        // What's on the screen stays, whatever it takes.
        assert!(!too_many(&pictures, &screen, 0).contains(&2));
    }

    #[test]
    fn one_that_had_to_go_comes_back_when_there_is_room() {
        let mut pictures = all(&[State::Here(100); 4]);
        pictures[3].state = State::Gone(100);
        let screen = 2_000..2_100;
        // The one on the screen is nearer, and the others are farther away: it takes their place.
        assert_eq!(next(&pictures, &screen, 150), None);
        assert_eq!(next(&pictures, &screen, 200), Some(3));
        assert_eq!(next(&pictures, &(3_000..3_100), 100), Some(3));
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
        let drawn = read(&page, &page.join("in.svg"), 2.0);
        let inside = read(&page, &page.join("in.ppm"), 2.0);
        let outside = read(&page, &dir.join("out.ppm"), 2.0);
        let up = read(&page, &page.join("..").join("out.ppm"), 2.0);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(drawn.unwrap().size, (60, 40), "in points");
        assert_eq!(inside.unwrap().levels, [vec![255, 0, 0, 255]]);
        assert_eq!((outside, up), (None, None));
    }
}
