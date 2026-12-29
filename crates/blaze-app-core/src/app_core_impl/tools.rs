//! The tools beside the picture, in the core (task #351): the `AppCore` half of [`crate::tools`].

use super::*;
use crate::panels::InspectorSnapshot;
use crate::tools::{Shown, Tool};

impl AppCore {
    /// The shell says which tools are on screen, and how each came there: by somebody's command, or with a
    /// layout that the shell put back. Until a shell says, it's the Inspector's one tab.
    pub fn present_tools(&mut self, tools: &[(Tool, Shown)]) {
        self.tools.present(tools);
    }

    /// Back to the Inspector's one tab.
    pub fn present_one_panel(&mut self) {
        self.tools.present_one_panel();
    }

    /// Whether a tool is on screen. Until the tools are told apart, that's the Inspector's one tab.
    pub fn tool_on_screen(&self, tool: Tool) -> bool {
        self.inspector_panel_visible() && Tool::from(self.inspector_tab()) == tool
    }

    /// What one tool has to show about the item on screen, whichever tab is chosen.
    pub fn tool_snapshot(&self, tool: Tool) -> InspectorSnapshot {
        match tool {
            Tool::Details => InspectorSnapshot::Details(self.details_panel()),
            Tool::Text => InspectorSnapshot::Text(self.text_panel()),
            Tool::Describe => InspectorSnapshot::Describe(self.describe_panel()),
            Tool::Transcript => InspectorSnapshot::Transcript(self.transcript_panel()),
        }
    }
}
