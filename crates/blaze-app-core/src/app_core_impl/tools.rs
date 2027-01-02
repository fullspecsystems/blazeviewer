//! The tools beside the picture, in the core (task #351): the `AppCore` half of [`crate::tools`].
//!
//! Which tools are on screen is the shell's word ([`AppCore::present_tools`]). Until a shell says, it's the
//! Inspector's one tab, exactly as before: every question here has the old answer then, and the comments say
//! which expression that was.

use super::*;
use crate::panels::InspectorSnapshot;
use crate::tools::{About, Shown, Tool};

impl AppCore {
    /// The shell says which tools are on screen, and how each came there: by somebody's command, or with a
    /// layout that the shell put back. Until a shell says, it's the Inspector's one tab.
    ///
    /// It takes effect with the next tick: only then is a tool's content made and its version raised. A shell
    /// that lays out and draws in one turn draws what it had once more, or asks [`AppCore::tool_snapshot`]
    /// itself for a tool that's new on screen.
    pub fn present_tools(&mut self, tools: &[(Tool, Shown)]) {
        self.tools.present(tools);
    }

    /// Back to the Inspector's one tab.
    pub fn present_one_panel(&mut self) {
        self.tools.present_one_panel();
    }

    /// How each tool is on screen right now, if it is. Tab hides them all, whoever put them there.
    fn tools_on_screen(&self) -> [Option<Shown>; 4] {
        let mut on = [None; 4];
        if !self.native_inspector || self.panels.hidden {
            return on;
        }
        if self.tools.presented().is_some() {
            for tool in Tool::ALL {
                on[tool.index()] = self.tools.presented_as(tool);
            }
        } else if self.inspector_panel_visible() {
            // The one tab: the chosen one, or Details for a file that hasn't got it. Somebody chose it.
            let tab = Tool::from(self.inspector_tab());
            on[tab.index()] = Some(Shown::ByCommand);
        }
        on
    }

    /// Whether a tool is on screen. It may have nothing to show about this item, and say so.
    pub fn tool_on_screen(&self, tool: Tool) -> bool {
        self.tools_on_screen()[tool.index()].is_some()
    }

    /// How a tool is on screen, if the item has such a thing to show.
    pub(super) fn tool_shown_how(&self, tool: Tool) -> Option<Shown> {
        let how = self.tools_on_screen()[tool.index()]?;
        // The one tab is always one that the item has: `inspector_tab` saw to that, so it isn't asked again.
        let has = self.tools.presented().is_none() || self.item_has()[tool.index()];
        has.then_some(how)
    }

    /// On screen, and the item has such a thing to show.
    pub(super) fn tool_shows(&self, tool: Tool) -> bool {
        self.tool_shown_how(tool).is_some()
    }

    /// It shows, and somebody asked for it. Only that begins what a layout alone may not: hearing a whole
    /// recording, fetching a file.
    pub(super) fn tool_asked_for(&self, tool: Tool) -> bool {
        self.tool_shown_how(tool) == Some(Shown::ByCommand)
    }

    /// Somebody chose this tool, whether or not the item on screen has it, and it isn't hidden with Tab. With
    /// the one panel that's `!hidden && inspector == Some(tab)`, also under Export.
    pub(super) fn tool_chosen(&self, tool: Tool) -> bool {
        if self.panels.hidden {
            return false;
        }
        match self.tools.presented() {
            Some(_) => self.tools.presented_as(tool) == Some(Shown::ByCommand),
            None => self.panels.inspector == Some(tool.tab()),
        }
    }

    /// The tool is meant to be on screen, whether or not the item has it. With the one panel that's
    /// `inspector == Some(tab) && inspector_panel_visible()`.
    pub(super) fn tool_wanted(&self, tool: Tool) -> bool {
        match self.tools.presented() {
            Some(_) => self.tool_on_screen(tool),
            None => self.panels.inspector == Some(tool.tab()) && self.inspector_panel_visible(),
        }
    }

    /// The tool is still part of what's laid out, shown or not: something that waits for it goes on waiting.
    /// With the one panel that's `inspector == Some(tab)`.
    pub(super) fn tool_kept(&self, tool: Tool) -> bool {
        match self.tools.presented() {
            Some(_) => self.tools.presented_as(tool).is_some(),
            None => self.panels.inspector == Some(tool.tab()),
        }
    }

    /// What `slot_content() == Some(..)` asked of the one panel, by tool: whether the tool is up, and how it
    /// came. With the one panel that's the old question, word for word: the chosen tab holds the slot, which
    /// Help and Export take from it and Tab hides. The HUD has one panel for Details and the Transcript, so
    /// either of them answers for both there. Somebody chose that tab.
    pub(super) fn tool_up(&self, tool: Tool) -> Option<Shown> {
        if self.tools.presented().is_some() {
            return self.tools_on_screen()[tool.index()];
        }
        let slot = match tool {
            Tool::Details | Tool::Transcript => SlotContent::Details,
            Tool::Text => SlotContent::Text,
            Tool::Describe => SlotContent::Describe,
        };
        (self.slot_content() == Some(slot)).then_some(Shown::ByCommand)
    }

    /// A number that goes up when a tool on screen shows something else, or is about another item. A shell
    /// that keeps it knows whether to ask for the tool's content again.
    pub fn tool_version(&self, tool: Tool) -> u64 {
        self.tools.version(tool)
    }

    /// Which item a tool on screen is about. A row that somebody clicks belongs to that item, whatever is on
    /// screen by then (`listed_item`, task #341).
    pub fn tool_about(&self, tool: Tool) -> About {
        self.tools.seen(tool).and_then(|seen| seen.about)
    }

    /// What a tool on screen showed at the last tick, as it's kept: nothing is made for this. `None` while the
    /// tool is off screen. With [`AppCore::tool_version`] a shell reads it only when it's another.
    pub fn tool_shown(&self, tool: Tool) -> Option<&InspectorSnapshot> {
        self.tools.seen(tool).map(|seen| &seen.content)
    }

    /// What one tool has to show about the item on screen right now, whichever tab is chosen. It's made anew.
    pub fn tool_snapshot(&self, tool: Tool) -> InspectorSnapshot {
        match tool {
            Tool::Details => InspectorSnapshot::Details(self.details_panel()),
            Tool::Text => InspectorSnapshot::Text(self.text_panel()),
            Tool::Describe => InspectorSnapshot::Describe(self.describe_panel()),
            Tool::Transcript => InspectorSnapshot::Transcript(self.transcript_panel()),
        }
    }

    /// Whether a tool is on screen only because a layout put it there, by the shell's word. Such a tool has
    /// begun nothing, so it may not say that it's at work. Never so in the one tab: that's on screen because
    /// somebody chose it.
    pub(super) fn tool_only_laid_out(&self, tool: Tool) -> bool {
        self.tools.presented_as(tool) == Some(Shown::ByLayout)
    }

    /// What such a tool has instead: a button that begins it, with its key.
    pub(super) fn offers(&self, label: &'static str, action: Action) -> crate::panels::Offer {
        let key = self.shortcut_for(action);
        crate::panels::Offer { label, key, action }
    }

    /// What such a tool says instead: how to begin, with the key that does it ("Press T to read the text in
    /// this image."), or `otherwise` when the command has no key.
    pub(super) fn how_to_begin(&self, action: Action, what: &str, otherwise: &str) -> String {
        let key = self.shortcut_for(action);
        match key.is_empty() {
            true => otherwise.into(),
            false => format!("Press {key} to {what}"),
        }
    }

    /// Whether the Text tool has nothing of this picture, and nothing is reading it: the tool came with a
    /// layout, and no read is going on that something else began (Copy Text).
    pub(super) fn text_waits_to_be_asked(&self, item: usize) -> bool {
        let reading = self.text_scan.as_ref().is_some_and(|s| s.item == item);
        self.tool_only_laid_out(Tool::Text) && !reading
    }

    /// What a tool's content is made from, as one number, where that can be said without making it. Text and
    /// Describe can, for a plain picture: their content is what's in a cache, or that somebody is at work.
    /// Anything else there is to say (a PDF's page, a file that failed, a download, a model on its way) is
    /// made and compared as before, and so are Details, which read some thirty things that move, and the
    /// Transcript's few numbers.
    fn tool_stamp(&self, tool: Tool) -> Option<u64> {
        let item = self.displayed_item?;
        let no_picture = || {
            self.current_nothing_to_show() || self.item_is_text(item) || self.song_card().is_some()
        };
        match tool {
            Tool::Text => {
                // One that waits to be asked says which key reads it, and that's no version of the text.
                let waits = self.tool_only_laid_out(Tool::Text)
                    && !self.recognized_text.contains_key(&item);
                let odd = no_picture()
                    || self.failure_presented()
                    || self.file_not_here(item)
                    || self.pdf_text.key.is_some()
                    || waits;
                // Both only go up, so their sum is another one whenever one of them is.
                (!odd).then(|| self.recognized_text.version() + self.captions.version())
            }
            Tool::Describe => {
                let busy = self.describe_scan.as_ref().is_some_and(|s| s.item == item);
                // Its offer names the key that describes, and that's no version of the descriptions.
                let offers = !busy && !self.descriptions.contains_key(&item);
                let odd = no_picture() || self.waits_for_model(item).is_some() || offers;
                (!odd).then(|| self.descriptions.version() << 1 | u64::from(busy))
            }
            Tool::Details | Tool::Transcript => None,
        }
    }

    /// Once a tick, for a shell that draws the tools itself: begin what the tools on screen may begin, and tell
    /// the shell when one of them has something new.
    pub(super) fn tick_tools(&mut self, blazing: bool) {
        if !self.native_inspector {
            return;
        }
        let on = self.tools_on_screen();
        let any = on.iter().any(Option::is_some);
        if on[Tool::Text.index()].is_none() {
            self.captions.leave();
        }
        // Kick each tool's scan (no-op when cached / already running): the tools track the displayed photo.
        //
        // NOT while blazing: OCR and describe are expensive (a per-photo OCR thread, or a describe network
        // round-trip), and at blaze speed they'd fire on every photo you pass, starving decode and stuttering
        // the flight. Only kick when settled: the current photo gets scanned the moment you stop.
        //
        // Also hard-cap concurrency: only auto-kick when no scan is already in flight. Each scan
        // `std::thread::spawn`s an uncancellable job that full-res-decodes + OCRs/describes (holding a whole
        // image), so without this a fast walk, or a slow network volume where each job lives for seconds,
        // piles up resident full-res decodes until OOM. Deferring (vs. superseding) keeps at most one auto job
        // alive; the explicit Copy Text / D commands still supersede for responsiveness. With Text and Describe
        // both on screen, the description waits for the text.
        //
        // Reading text and describing are analysis, and a layout alone can't ask for that: only a tool that
        // somebody chose begins them. What a file says about itself is no analysis, so Details read it
        // however they came on screen.
        if any && self.current.is_some() && !blazing {
            let has = self.item_has();
            let shows = |tool: Tool| on[tool.index()].is_some() && has[tool.index()];
            let asked =
                |tool: Tool| on[tool.index()] == Some(Shown::ByCommand) && has[tool.index()];
            // Warm the Details for the *displayed* photo. A photo's facts come with its pixels, so there's
            // nothing to do for most of them. What's missing is read on a worker (task 98.6, #312).
            if shows(Tool::Details) {
                if let Some(item) = self.displayed_item {
                    self.ensure_exif_cached(item);
                }
            }
            if shows(Tool::Text) {
                self.ensure_caption(); // what a file says is no analysis either
            } else {
                self.captions.leave();
            }
            if asked(Tool::Text) && self.text_scan.is_none() {
                self.ensure_text_scan();
            }
            // Never auto-describe a playing video/animation frame by frame (#81).
            let reading = asked(Tool::Text) && self.text_scan.is_some();
            if !asked(Tool::Describe) {
                self.frame_capture.describe_soon = None;
            } else if let Some(question) = self.frame_capture.describe_soon.take() {
                self.ensure_describe_scan(question);
            }
            if asked(Tool::Describe)
                && !reading
                && self.describes_by_itself()
                && self.describe_scan.is_none()
                && !self.displayed_item.is_some_and(|i| self.frame_is_moving(i))
            {
                self.ensure_describe_scan(None);
            }
        }
        // Tell the shell on any change of what's on screen or what it shows. Async OCR and describe results
        // have landed in the caches by now (the polls ran above). A tool that can say it hasn't changed isn't
        // made to find out.
        let about = self.listed_item();
        let mut news = false;
        for tool in Tool::ALL {
            if on[tool.index()].is_none() {
                news |= self.tools.hide(tool);
                continue;
            }
            let stamp = self.tool_stamp(tool);
            if self.tools.is_as_seen(tool, about, stamp) {
                #[cfg(test)]
                self.check_as_seen(tool);
                continue;
            }
            let content = self.tool_snapshot(tool);
            news |= self.tools.show(tool, about, stamp, content);
        }
        if news {
            self.emit_panels_changed();
        }
    }

    /// In this crate's tests, a tool that says it hasn't changed is made anyway and compared. So something its
    /// stamp leaves out fails a test, and never shows somebody an old panel.
    #[cfg(test)]
    fn check_as_seen(&self, tool: Tool) {
        let fresh = self.tools.checking(|| self.tool_snapshot(tool));
        let seen = self.tools.seen(tool).map(|seen| &seen.content);
        assert!(
            seen == Some(&fresh),
            "{tool:?} shows something else and its stamp didn't say so: {fresh:?}, was {seen:?}"
        );
    }
}
