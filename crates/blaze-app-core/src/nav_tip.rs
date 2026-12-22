//! When to say which keys change photos (task #242): after two presses in a row that did
//! nothing. Kept in memory only. [`AppCore`](crate::AppCore) decides which presses those are.

/// What holding a navigation key or button does, where someone looks for it: the toolbar's
/// tooltips and the shortcuts list. Never a message, and not in the blank window, which should
/// stay nearly blank. It says "files" because Blaze
/// opens videos, PDFs and models too.
pub const HOLD_HINT: &str = "hold to blaze through files";

/// The run of key presses that did nothing.
#[derive(Debug, Default)]
pub struct NavTip {
    streak: u8,
    /// Between a key going down and its handling ending. A menu command isn't a key press.
    pressing: bool,
    /// The press being handled did nothing.
    dead: bool,
    /// The message on screen is the tip.
    pub showing: bool,
    /// Stands in for the picture on the GPU, which tests don't have.
    #[cfg(test)]
    pub image: Option<(u32, u32)>,
}

impl NavTip {
    pub fn begin_press(&mut self) {
        self.pressing = true;
        self.dead = false;
    }

    /// This press did nothing. True from the second one in a row.
    pub fn dead_press(&mut self) -> bool {
        if !self.pressing {
            return false;
        }
        self.dead = true;
        self.streak = self.streak.saturating_add(1);
        self.streak >= 2
    }

    /// The press has been handled. True when the tip should go: this one did something.
    pub fn end_press(&mut self) -> bool {
        self.pressing = false;
        if self.dead {
            return false;
        }
        self.streak = 0;
        std::mem::take(&mut self.showing)
    }
}
