//! **Opening a file from Browse in its usual program** (task #411): the `AppCore` half of [`crate::elsewhere`], which has the words and what's never started.
//!
//! The host answers [`CoreEffect::AskOpenElsewhere`](contract::CoreEffect::AskOpenElsewhere): it asks its system for the program, by the name's ending and without
//! touching the file, gets the words from [`elsewhere_question`](AppCore::elsewhere_question), and hands the answer to
//! [`elsewhere_answer`](AppCore::elsewhere_answer).

use super::*;
use crate::elsewhere::{question, Answer, Question, Usual};

impl AppCore {
    /// Somebody has opened a file in Browse that Blaze can't show.
    pub(super) fn open_elsewhere(&mut self, path: PathBuf) {
        if self.dialog_open || self.quitting() {
            return;
        }
        self.dialog_open = true;
        self.elsewhere = Some(path.clone());
        self.effects
            .push(contract::CoreEffect::AskOpenElsewhere(path));
    }

    /// What to ask. `None`: nothing's being asked any more.
    pub fn elsewhere_question(&self, usual: Usual) -> Option<Question> {
        self.elsewhere.as_deref().map(|path| question(path, usual))
    }

    /// `starts`: what the host's system had said, in [`Usual::starts`]. A file that could start something isn't opened, whatever the answer is.
    pub fn elsewhere_answer(&mut self, answer: Answer, starts: bool) {
        let Some(path) = self.elsewhere.take() else {
            return;
        };
        self.dialog_open = false;
        let name = crate::engine::file_name_of(&path.to_string_lossy());
        match answer {
            Answer::Open if !starts && !crate::elsewhere::starts_something(&name) => {
                self.effects.push(contract::CoreEffect::OpenElsewhere(path));
            }
            Answer::Show => self.effects.push(contract::CoreEffect::RevealPath(path)),
            Answer::Open | Answer::Cancel => {}
        }
    }
}
