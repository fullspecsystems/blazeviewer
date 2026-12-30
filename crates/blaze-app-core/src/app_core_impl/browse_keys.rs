//! Browse's keys (task #260): the `AppCore` half of [`crate::browse_keys`].

use super::*;
use crate::browse::At;
use crate::browse_keys::{line_from, of_command, of_key, Meaning, Step};

impl AppCore {
    /// The keys are Browse's from now on, or the viewer's again. A host says so when somebody clicks in Browse, and when
    /// they click anywhere else, a button for the photo included.
    pub fn browse_take_keys(&mut self, take: bool) {
        let take = take && self.browse.visible;
        if !take {
            (self.browse.looks_soon, self.browse.opens_soon) = (false, false);
        }
        if std::mem::replace(&mut self.browse.has_keys, take) == take {
            return;
        }
        self.browse_typed_it();
        // A key that's held to go through photos is let go of here, where the viewer won't hear about it.
        self.held.clear();
        self.hold_start = None;
        self.emit_panels_changed();
    }

    /// How many tiles the host draws side by side.
    pub fn browse_set_columns(&mut self, columns: usize) {
        self.browse.columns = columns;
    }

    /// Whether Browse has taken care of this press. If so, it never gets to the viewer.
    pub(super) fn browse_key(
        &mut self,
        key: BlazeKey,
        mods: contract::Modifiers,
        repeat: bool,
    ) -> bool {
        self.browse.took_key = false;
        if !self.browse.has_keys {
            return false;
        }
        let action = self.keymap.action_for(&mods.chord_with(key));
        // Space does what it does in the viewer, not what it does in Finder (the owner, 2026-12-28): it pauses what's
        // playing, and otherwise goes to the next photo, or from photo to photo while it's held. And Backspace goes back: "that's arguably the most important
        // behaviour of Blaze Viewer" (the owner, 2026-12-30).
        let on = matches!(action, Some(Action::Next | Action::SkipNext));
        let back = action == Some(Action::Prev);
        if on && key == BlazeKey::Space || back && key == BlazeKey::Backspace {
            return false;
        }
        let meaning = of_key(
            key,
            mods,
            action,
            self.browse.layout,
            cfg!(target_os = "macos"),
        );
        // Esc closes Blaze at once, unless something would be lost (the owner, 2026-12-29). Here that's only the filter.
        let meaning = match meaning {
            Meaning::Leave if self.browse.filter.is_empty() => Meaning::Viewer,
            other => other,
        };
        // The menu bar has some of these chords, too, for the viewer: Command+Up went up two folders at once.
        self.browse.took_key = !matches!(meaning, Meaning::Viewer | Meaning::Nothing);
        let steps = matches!(
            meaning,
            Meaning::Move(_)
                | Meaning::Line(_)
                | Meaning::Page(_)
                | Meaning::Reach(_)
                | Meaning::Larger
                | Meaning::Smaller
        );
        if repeat && !steps {
            return true; // the viewer does nothing with those, either
        }
        self.browse_does(meaning)
    }

    /// Esc in the filter's own field. What's typed there goes first, and the list has the keys then. With nothing in it, it's the same as
    /// anywhere else.
    pub fn browse_escape(&mut self) {
        self.browse_take_keys(true);
        self.handle(crate::CoreEvent::KeyDown {
            key: BlazeKey::Escape,
            mods: contract::Modifiers::NONE,
            repeat: false,
        });
    }

    /// Whether the last key press meant something in Browse. The host passes on what didn't.
    pub fn browse_took_key(&self) -> bool {
        self.browse.took_key
    }

    /// Somebody has clicked a button for this command beside the photo. When it's about the photo, the photo is what they mean,
    /// and the keys go back to it.
    pub fn browse_gives_way_to(&mut self, action: Action) {
        let about = matches!(
            of_command(action),
            Meaning::AboutThePhoto | Meaning::Nothing
        );
        if self.browse.has_keys && about {
            self.browse_take_keys(false);
        }
    }

    /// For a command about the viewer's selection that has no [`Action`]: nobody at work in Browse means that. Whether it's
    /// been said.
    pub(super) fn browse_keeps_it(&mut self) -> bool {
        let keeps = self.browse.has_keys;
        if keeps {
            self.browse_does(Meaning::AboutThePhoto);
        }
        keeps
    }

    /// Nothing is selected in the list, and the photo on screen is in it.
    pub fn only_the_eye_is_meant(&self) -> bool {
        let view = self.browse_view();
        view.selected == 0 && !view.viewer_is_elsewhere && self.displayed_item.is_some()
    }

    /// The same for a command from the menu bar.
    pub(super) fn browse_command(&mut self, action: Action) -> bool {
        self.browse.has_keys && self.browse_does(of_command(action))
    }

    fn browse_does(&mut self, meaning: Meaning) -> bool {
        self.browse_typed_it();
        let view = self.browse_view();
        let (version, focus) = (view.version, view.focus);
        let page = self.browse.tiles.in_view;
        let page = page.map_or(1, |v| (v.last - v.first).max(1)) as isize;
        let to = |row: usize| At { version, row };
        let went = self.browse.focus.clone();
        match meaning {
            Meaning::Viewer => return false,
            Meaning::Move(by) => self.browse_move_focus(by),
            Meaning::Page(by) => self.browse_move_focus(by * page),
            Meaning::Line(by) => {
                let row = focus.map(|row| line_from(row, by, self.browse.columns, view.rows));
                self.browse_focus(to(row.unwrap_or(0)));
            }
            Meaning::Unfold(open) => self.browse_unfold(open),
            Meaning::First => _ = self.browse_focus(to(0)),
            Meaning::Last => _ = self.browse_focus(to(view.rows.saturating_sub(1))),
            Meaning::Open => {
                let folder = focus.and_then(|row| self.browse_row(row));
                let folder = folder.is_none_or(|row| row.is_folder);
                // What was opened gets the keys, so that its shortcuts work: in the list, letters lead to names (the owner, 2026-12-30).
                if self.browse_open_focus() && !folder {
                    self.browse_take_keys(false);
                }
            }
            Meaning::Up => _ = self.browse_up(),
            Meaning::Back => _ = self.browse_back(),
            Meaning::Forward => _ = self.browse_forward(),
            Meaning::Reach(step) => {
                let last = view.rows.saturating_sub(1);
                let row = focus.unwrap_or(0);
                let on = |by: isize| row.saturating_add_signed(by).min(last);
                self.browse_reach(match step {
                    Step::Rows(by) => on(by),
                    Step::Lines(by) => line_from(row, by, self.browse.columns, view.rows),
                    Step::Pages(by) => on(by * page),
                    Step::First => 0,
                    Step::Last => last,
                });
            }
            Meaning::Check => self.browse_check_picked(),
            Meaning::PickAll => _ = self.browse_pick_all(),
            Meaning::PickNone => self.browse_pick_none(),
            Meaning::View => _ = self.browse_view_picked(),
            Meaning::Trash => self.browse_trash_picked(),
            // With no blue row it's the photo that has the eye in this list (Fabio, 2026-12-29), and never one from somewhere else.
            Meaning::Rename if self.only_the_eye_is_meant() => self.rename_shown(),
            Meaning::AdvancedRename if self.only_the_eye_is_meant() => self.advanced_rename_shown(),
            Meaning::Rename => self.browse_name_picked(),
            Meaning::AdvancedRename => self.browse_rename_picked(),
            Meaning::Copy => self.browse_copy_picked(false),
            Meaning::Cut => self.browse_copy_picked(true),
            Meaning::Paste { moving } => self.browse_wants_paste(moving),
            Meaning::NewFolder => {
                if let Err(why) = self.browse_new_folder() {
                    self.show_toast(&why);
                }
            }
            Meaning::Refresh => self.browse_refresh(),
            Meaning::Larger | Meaning::Smaller => {
                let (layout, now) = (view.layout, self.browse_size(view.layout));
                self.browse_set_size(layout, layout.next_size(now, meaning == Meaning::Larger));
            }
            Meaning::Leave => self.browse_set_filter(""),
            Meaning::AboutThePhoto => {
                self.show_toast(
                    "The keys are in the file list. Click the photo to use this on it.",
                );
            }
            Meaning::Nothing => {}
        }
        let steps = matches!(
            meaning,
            Meaning::Move(_) | Meaning::Line(_) | Meaning::Page(_) | Meaning::First | Meaning::Last
        );
        if steps && self.browse.focus != went {
            // Right after a letter was typed, the next row may be one that nobody has asked for.
            match self.browse.rows_match() {
                true => self.browse_look(),
                false => self.browse.looks_soon = true,
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "browse_keys_tests.rs"]
pub(super) mod tests;
