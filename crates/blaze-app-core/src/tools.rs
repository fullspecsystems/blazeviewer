//! The tools somebody can have on screen beside the picture (task #351): Details, Text, Describe and
//! Transcript, the Inspector's tabs so far.
//!
//! Until now one of them is on screen at a time, and that one choice says what there is to show, what work
//! begins and where a command goes ([`Panels::inspector`](crate::overlay::Panels)). People want two at once:
//! a transcript to read beside the chapters. So each tool answers for itself: whether it's on screen, how it
//! came there, which item it's about and whether it has changed.
//!
//! This is the state and the rules. What the core does with them is in `app_core_impl/tools.rs`. Where a tool
//! is drawn is the shell's business: nothing here knows about windows.
//!
//! See `.taskmaster/docs/panel-architecture-plan.md`.

use crate::overlay::InspectorTab;
use crate::panels::InspectorSnapshot;
use std::cell::Cell;
use std::ops::{Deref, DerefMut};

/// One of the tools.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Tool {
    Details,
    Text,
    Describe,
    Transcript,
}

impl Tool {
    pub const ALL: [Tool; 4] = [Tool::Details, Tool::Text, Tool::Describe, Tool::Transcript];

    pub fn index(self) -> usize {
        match self {
            Tool::Details => 0,
            Tool::Text => 1,
            Tool::Describe => 2,
            Tool::Transcript => 3,
        }
    }

    /// The Inspector's tab that shows it.
    pub fn tab(self) -> InspectorTab {
        match self {
            Tool::Details => InspectorTab::Details,
            Tool::Text => InspectorTab::Text,
            Tool::Describe => InspectorTab::Describe,
            Tool::Transcript => InspectorTab::Transcript,
        }
    }
}

impl From<InspectorTab> for Tool {
    fn from(tab: InspectorTab) -> Tool {
        match tab {
            InspectorTab::Details => Tool::Details,
            InspectorTab::Text => Tool::Text,
            InspectorTab::Describe => Tool::Describe,
            InspectorTab::Transcript => Tool::Transcript,
        }
    }
}

/// How a tool came to be on screen. Somebody who asks for the transcript wants the whole recording heard.
/// A window that puts its panels back where they were has asked for nothing.
///
/// It's about the tool, not about the last thing that happened to it: a tool that somebody chose stays
/// `ByCommand` when it's moved, joined to another or put in a window of its own, so nothing that was asked for
/// stops. One that a layout brought stays `ByLayout` until somebody asks it for something.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    /// Somebody chose it: a key, a menu, a click on its tab. It may begin what the tool is for: reading text,
    /// describing, hearing a recording, fetching a file.
    ByCommand,
    /// The shell put it there with the rest of a layout. It shows what's there already and what the file says
    /// about itself. It begins no analysis and no download, also where a setting would have it done by itself.
    ByLayout,
}

/// Which item a tool's content is about: the deck's generation and the item's place in it
/// ([`AppCore::listed_item`](crate::AppCore::listed_item)). A row that somebody clicks is about that item,
/// whatever is on screen by then. `None`: nothing is on screen.
pub type About = Option<(u64, usize)>;

/// What a tool showed when the shell was last told.
#[derive(Debug)]
pub struct Seen {
    pub about: About,
    /// What its content was made from, for a tool that can tell cheaply ([`Tools::is_as_seen`]).
    pub stamp: Option<u64>,
    pub content: InspectorSnapshot,
}

/// The tools of one viewing session.
#[derive(Debug, Default)]
pub struct Tools {
    /// What the shell says is on screen. `None`: it hasn't said, and it's the one tab of the Inspector, as ever.
    presented: Option<Vec<(Tool, Shown)>>,
    /// How often each tool's content was made, for tests and for measuring.
    builds: [Cell<u32>; 4],
    /// While something is only made to be checked against what's kept, which is no build.
    checking: Cell<bool>,
    /// What each tool on screen last showed. A tool that isn't on screen keeps nothing.
    seen: [Option<Seen>; 4],
    /// Goes up when a tool shows something else, or the same about another item.
    versions: [u64; 4],
}

impl Tools {
    /// The shell says which tools are on screen, and how each came there. A tool is there once.
    pub fn present(&mut self, tools: &[(Tool, Shown)]) {
        let mut once: Vec<(Tool, Shown)> = Vec::with_capacity(tools.len());
        for &(tool, shown) in tools {
            if !once.iter().any(|(t, _)| *t == tool) {
                once.push((tool, shown));
            }
        }
        self.presented = Some(once);
    }

    /// Back to the one tab of the Inspector.
    pub fn present_one_panel(&mut self) {
        self.presented = None;
    }

    /// What the shell said is on screen, if it said.
    pub fn presented(&self) -> Option<&[(Tool, Shown)]> {
        self.presented.as_deref()
    }

    /// How a tool is on screen by the shell's word, if it is.
    pub fn presented_as(&self, tool: Tool) -> Option<Shown> {
        let said = self.presented.as_deref()?;
        said.iter()
            .find(|(t, _)| *t == tool)
            .map(|&(_, shown)| shown)
    }

    /// A tool's content was made.
    pub fn built(&self, tool: Tool) {
        if self.checking.get() {
            return;
        }
        let count = &self.builds[tool.index()];
        count.set(count.get().wrapping_add(1));
    }

    /// How often that happened.
    pub fn builds(&self, tool: Tool) -> u32 {
        self.builds[tool.index()].get()
    }

    /// Make something only to check it against what's kept. That doesn't count as a build.
    pub fn checking<R>(&self, make: impl FnOnce() -> R) -> R {
        let before = self.checking.replace(true);
        let made = make();
        self.checking.set(before);
        made
    }

    /// What a tool last showed, while it's on screen.
    pub fn seen(&self, tool: Tool) -> Option<&Seen> {
        self.seen[tool.index()].as_ref()
    }

    /// A number that goes up when a tool shows something else, or the same about another item. A shell that
    /// keeps it knows whether to ask for the content again.
    pub fn version(&self, tool: Tool) -> u64 {
        self.versions[tool.index()]
    }

    /// Whether a tool still shows what it showed: it's about the same item, and it was made from the same.
    /// Only a tool that has a stamp can say so without being made again.
    pub fn is_as_seen(&self, tool: Tool, about: About, stamp: Option<u64>) -> bool {
        let seen = self.seen(tool);
        stamp.is_some() && seen.is_some_and(|s| s.about == about && s.stamp == stamp)
    }

    /// A tool on screen shows `content` about `about`. `true` if the shell has something to draw anew: the tool
    /// came on screen, or its content is another. The same content about another item is no news for the eye,
    /// but its rows are that item's now, so the version goes up all the same.
    pub fn show(
        &mut self,
        tool: Tool,
        about: About,
        stamp: Option<u64>,
        content: InspectorSnapshot,
    ) -> bool {
        let at = tool.index();
        let (news, other) = match &self.seen[at] {
            Some(was) => (was.content != content, was.about != about),
            None => (true, true),
        };
        if news || other {
            self.versions[at] = self.versions[at].wrapping_add(1);
        }
        self.seen[at] = Some(Seen {
            about,
            stamp,
            content,
        });
        news
    }

    /// A tool went off screen. `true` if it was on. What it showed is let go of.
    pub fn hide(&mut self, tool: Tool) -> bool {
        let at = tool.index();
        let was = self.seen[at].take().is_some();
        if was {
            self.versions[at] = self.versions[at].wrapping_add(1);
        }
        was
    }
}

/// Something that counts how often it may have been changed: each time somebody reaches for it to change it.
/// What's made from it can then tell whether it's still good without looking through it.
#[derive(Clone, Debug, Default)]
pub struct Versioned<T> {
    value: T,
    version: u64,
}

impl<T> Versioned<T> {
    /// Goes up with every reach to change the value. It may go up without a change, never the other way.
    pub fn version(&self) -> u64 {
        self.version
    }
}

impl<T> Deref for Versioned<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Versioned<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.version = self.version.wrapping_add(1);
        &mut self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_is_on_screen_once_and_the_first_word_counts() {
        let mut tools = Tools::default();
        assert_eq!(tools.presented(), None, "nobody has said: the one tab");
        tools.present(&[
            (Tool::Details, Shown::ByCommand),
            (Tool::Transcript, Shown::ByLayout),
            (Tool::Details, Shown::ByLayout),
        ]);
        let both = [
            (Tool::Details, Shown::ByCommand),
            (Tool::Transcript, Shown::ByLayout),
        ];
        assert_eq!(tools.presented(), Some(&both[..]));
        tools.present(&[]);
        assert_eq!(tools.presented(), Some(&[][..]), "nothing is on screen");
        tools.present_one_panel();
        assert_eq!(tools.presented(), None);
    }

    fn text(body: &str) -> InspectorSnapshot {
        use crate::panels::{DescribeBody, DescribePanel};
        InspectorSnapshot::Describe(DescribePanel {
            title: DescribePanel::TITLE,
            asks: true,
            body: DescribeBody::Ready(body.into()),
        })
    }

    /// The version says whether to ask again, and the answer to `show` whether there's something to draw.
    #[test]
    fn a_tools_version_goes_up_when_it_shows_something_else_or_is_about_another_item() {
        let mut tools = Tools::default();
        let (photo, next) = (Some((7, 0)), Some((7, 1)));
        assert!(
            tools.show(Tool::Describe, photo, Some(1), text("A ferry")),
            "it came on screen"
        );
        let v = tools.version(Tool::Describe);
        assert!(tools.is_as_seen(Tool::Describe, photo, Some(1)));
        assert!(
            !tools.is_as_seen(Tool::Describe, photo, Some(2)),
            "made from something else"
        );
        assert!(
            !tools.is_as_seen(Tool::Describe, next, Some(1)),
            "about another item"
        );
        assert!(
            !tools.is_as_seen(Tool::Describe, photo, None),
            "a tool without a stamp can't tell"
        );
        assert!(
            !tools.is_as_seen(Tool::Text, photo, Some(1)),
            "another tool"
        );
        // The same again: nothing to draw, and nobody asks again.
        assert!(!tools.show(Tool::Describe, photo, Some(2), text("A ferry")));
        assert_eq!(tools.version(Tool::Describe), v);
        // Something else.
        assert!(tools.show(Tool::Describe, photo, Some(3), text("A pier")));
        assert_eq!(tools.version(Tool::Describe), v + 1);
        // The same words about the next photo: nothing to draw, but its rows are that photo's.
        assert!(!tools.show(Tool::Describe, next, Some(3), text("A pier")));
        assert_eq!(tools.version(Tool::Describe), v + 2);
        assert_eq!(tools.seen(Tool::Describe).map(|s| s.about), Some(next));
        // Off screen, it keeps nothing.
        assert!(tools.hide(Tool::Describe));
        assert!(!tools.hide(Tool::Describe));
        assert!(tools.seen(Tool::Describe).is_none());
        assert_eq!(tools.version(Tool::Describe), v + 3);
        assert_eq!(tools.version(Tool::Details), 0, "the others are their own");
    }

    #[test]
    fn checking_is_no_build() {
        let tools = Tools::default();
        tools.checking(|| tools.built(Tool::Text));
        assert_eq!(tools.builds(Tool::Text), 0);
        tools.built(Tool::Text);
        assert_eq!(tools.builds(Tool::Text), 1);
    }

    #[test]
    fn a_versioned_value_counts_every_reach_to_change_it() {
        let mut texts: Versioned<Vec<&str>> = Versioned::default();
        let v = texts.version();
        assert!(texts.is_empty() && texts.iter().next().is_none());
        assert_eq!(texts.version(), v, "reading changes nothing");
        texts.push("ferry");
        assert_eq!(texts.version(), v + 1);
        texts.clear();
        assert_eq!(texts.version(), v + 2);
    }

    #[test]
    fn every_tool_is_a_tab_and_counts_its_own_builds() {
        let tools = Tools::default();
        for tool in Tool::ALL {
            assert_eq!(Tool::from(tool.tab()), tool);
            assert_eq!(tools.builds(tool), 0);
        }
        tools.built(Tool::Text);
        tools.built(Tool::Text);
        tools.built(Tool::Transcript);
        let counts = Tool::ALL.map(|t| tools.builds(t));
        assert_eq!(counts, [0, 2, 0, 1]);
    }
}
