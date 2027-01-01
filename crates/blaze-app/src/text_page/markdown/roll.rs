//! Scrolling through pieces whose heights aren't known until they're placed. The place on the screen is a piece and how far down in it,
//! so nothing there moves when a piece above turns out to be higher than it was thought to be.

/// Gives a piece's height, and places it for that.
pub trait Heights {
    fn height(&mut self, piece: usize) -> f32;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roll {
    /// As far as they're known, and a guess for the others.
    heights: Vec<f32>,
    pub at: usize,
    pub off: f32,
}

impl Roll {
    pub fn new(guesses: Vec<f32>) -> Roll {
        Roll {
            heights: guesses,
            ..Roll::default()
        }
    }

    fn height(&mut self, n: usize, all: &mut dyn Heights) -> f32 {
        let height = all.height(n).max(0.0);
        self.heights[n] = height;
        height
    }

    /// Go to a place that may be anywhere, and then to where there's a page for the window.
    fn go(&mut self, view: f32, all: &mut dyn Heights) {
        let count = self.heights.len();
        if count == 0 {
            (self.at, self.off) = (0, 0.0);
            return;
        }
        self.find(all);
        let mut below = -self.off;
        for n in self.at..count {
            below += self.height(n, all);
            if below >= view {
                return;
            }
        }
        // The end is on the screen, so it goes to the bottom.
        self.off -= view - below;
        self.find(all);
    }

    /// The piece that has the place, which may be above or below the one that it's counted from.
    fn find(&mut self, all: &mut dyn Heights) {
        while self.off < 0.0 {
            if self.at == 0 {
                self.off = 0.0;
                break;
            }
            self.at -= 1;
            self.off += self.height(self.at, all);
        }
        while self.at + 1 < self.heights.len() {
            let height = self.height(self.at, all);
            if self.off < height {
                break;
            }
            self.off -= height;
            self.at += 1;
        }
    }

    pub fn by(&mut self, y: f32, view: f32, all: &mut dyn Heights) {
        if y.abs() > 4.0 * view {
            // Nobody sees what's between, so it isn't placed.
            return self.to(self.above() + f64::from(y), view, all);
        }
        self.off += y;
        self.go(view, all);
    }

    /// To so many pixels from the top of the page, as far as that's known.
    fn to(&mut self, y: f64, view: f32, all: &mut dyn Heights) {
        let mut rest = y.max(0.0);
        self.at = self.heights.len().saturating_sub(1);
        for (n, height) in self.heights.iter().enumerate() {
            if rest < f64::from(*height) {
                self.at = n;
                break;
            }
            rest -= f64::from(*height);
        }
        self.off = rest as f32;
        self.go(view, all);
    }

    /// `off`: what's so far down in the piece is on top.
    pub fn show(&mut self, piece: usize, off: f32, view: f32, all: &mut dyn Heights) {
        self.at = piece.min(self.heights.len().saturating_sub(1));
        self.off = off;
        self.go(view, all);
    }

    pub fn end(&mut self, view: f32, all: &mut dyn Heights) {
        if let Some(last) = self.heights.len().checked_sub(1) {
            let below = self.height(last, all);
            self.show(last, below, view, all);
        }
    }

    fn above(&self) -> f64 {
        let sum: f64 = self.heights[..self.at].iter().map(|h| f64::from(*h)).sum();
        sum + f64::from(self.off)
    }

    pub fn whole(&self) -> f64 {
        self.heights.iter().map(|h| f64::from(*h)).sum()
    }

    /// For the scroll bar: where the window is in the page, and how much of it there is, as parts of the whole.
    pub fn thumb(&self, view: f32) -> (f64, f64) {
        let whole = self.whole();
        if whole <= f64::from(view) || whole <= 0.0 {
            return (0.0, 1.0);
        }
        (self.above() / whole, f64::from(view) / whole)
    }

    pub fn go_to_part(&mut self, part: f64, view: f32, all: &mut dyn Heights) {
        if part >= 1.0 {
            return self.end(view, all);
        }
        self.to(part * self.whole(), view, all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real heights, and which of them somebody has asked for.
    struct Real(Vec<f32>, Vec<usize>);

    impl Heights for Real {
        fn height(&mut self, piece: usize) -> f32 {
            self.1.push(piece);
            self.0[piece]
        }
    }

    fn page(count: usize) -> (Roll, Real) {
        let real = (0..count).map(|n| 20.0 + (n % 7) as f32 * 10.0).collect();
        (Roll::new(vec![35.0; count]), Real(real, Vec::new()))
    }

    #[test]
    fn it_goes_by_what_was_asked_for() {
        let (mut roll, mut real) = page(1000);
        roll.by(45.0, 300.0, &mut real);
        assert_eq!((roll.at, roll.off), (1, 25.0));
        roll.by(-30.0, 300.0, &mut real);
        assert_eq!((roll.at, roll.off), (0, 15.0));
        roll.by(-1000.0, 300.0, &mut real);
        assert_eq!((roll.at, roll.off), (0, 0.0));
        assert!(real.1.iter().all(|n| *n < 20), "only what's near is placed");
    }

    #[test]
    fn the_end_is_at_the_bottom_of_the_window() {
        let (mut roll, mut real) = page(1000);
        roll.end(300.0, &mut real);
        let below = |roll: &Roll, real: &Real| real.0[roll.at..].iter().sum::<f32>() - roll.off;
        assert!((below(&roll, &real) - 300.0).abs() < 0.01);
        let there = roll.clone();
        roll.by(500.0, 300.0, &mut real);
        assert_eq!((roll.at, roll.off), (there.at, there.off));
        assert!(real.1.iter().all(|n| *n > 970));
        let (from, much) = roll.thumb(300.0);
        assert!((from + much - 1.0).abs() < 1e-3, "{from} and {much}");
    }

    #[test]
    fn a_page_that_fits_stays_where_it_is() {
        let (mut roll, mut real) = page(3);
        roll.by(100.0, 300.0, &mut real);
        assert_eq!((roll.at, roll.off), (0, 0.0));
        roll.end(300.0, &mut real);
        assert_eq!((roll.at, roll.off), (0, 0.0));
        assert_eq!(roll.thumb(300.0), (0.0, 1.0));
        let (mut none, mut real) = page(0);
        none.by(10.0, 300.0, &mut real);
        none.end(300.0, &mut real);
        none.go_to_part(0.5, 300.0, &mut real);
        assert_eq!(none.thumb(300.0), (0.0, 1.0));
    }

    #[test]
    fn the_scroll_bar_places_only_what_is_there() {
        let (mut roll, mut real) = page(100_000);
        roll.go_to_part(0.5, 300.0, &mut real);
        assert!((49_000..51_000).contains(&roll.at), "{}", roll.at);
        assert!(real.1.len() < 200);
        roll.go_to_part(1.0, 300.0, &mut real);
        assert!(roll.at > 99_900);
        roll.go_to_part(0.0, 300.0, &mut real);
        assert_eq!((roll.at, roll.off), (0, 0.0));
    }
}
