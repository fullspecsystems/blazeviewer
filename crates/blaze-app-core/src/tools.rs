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
use std::cell::Cell;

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

    fn index(self) -> usize {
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    /// Somebody chose it: a key, a menu, a click on its tab.
    ByCommand,
    /// The shell put it there with the rest of a layout.
    ByLayout,
}

/// The tools of one viewing session.
#[derive(Debug, Default)]
pub struct Tools {
    /// What the shell says is on screen. `None`: it hasn't said, and it's the one tab of the Inspector, as ever.
    presented: Option<Vec<(Tool, Shown)>>,
    /// How often each tool's content was made, for tests and for measuring.
    builds: [Cell<u32>; 4],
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

    /// A tool's content was made.
    pub fn built(&self, tool: Tool) {
        let count = &self.builds[tool.index()];
        count.set(count.get().wrapping_add(1));
    }

    /// How often that happened.
    pub fn builds(&self, tool: Tool) -> u32 {
        self.builds[tool.index()].get()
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
