//! Renaming many files for the Mac (task #369): the calls of `blaze_app_core`'s `rename_many`, one by one. Lists come as text with a line for each entry.

use std::time::Instant;

use blaze_app_core::app_core_impl::rename_many::{AfterCrash, SortRows};
use blaze_app_core::rename_batch::Answer;
use blaze_app_core::rename_many::{Duplicates, Way};
use blaze_pattern::{join, pieces, Missing, Piece};

use crate::{ffi, AppCoreHandle};

fn duplicates(skip: bool) -> Duplicates {
    match skip {
        true => Duplicates::Skip,
        false => Duplicates::Number,
    }
}

/// Nothing in it may look like the end of an entry.
fn flat(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

/// One piece in a line, and back. A text can't have a line break in it: the editor has a single line.
fn line(piece: &Piece) -> String {
    match piece {
        Piece::Text(text) => format!("t\t{text}"),
        Piece::Raw(text) => format!("r\t{text}"),
        Piece::Field {
            id,
            digits,
            missing,
        } => {
            let missing = match missing {
                Missing::WithText => 0,
                Missing::Stay => 1,
                Missing::Name => 2,
                Missing::LeaveOut => 3,
            };
            format!("f\t{digits}\t{missing}\t{id}")
        }
    }
}

fn piece(line: &str) -> Option<Piece> {
    let (kind, rest) = line.split_once('\t')?;
    Some(match kind {
        "t" => Piece::Text(rest.into()),
        "r" => Piece::Raw(rest.into()),
        _ => {
            let mut parts = rest.splitn(3, '\t');
            Piece::Field {
                digits: parts.next()?.parse().ok()?,
                missing: match parts.next()? {
                    "0" => Missing::WithText,
                    "2" => Missing::Name,
                    "3" => Missing::LeaveOut,
                    _ => Missing::Stay,
                },
                id: parts.next()?.into(),
            }
        }
    })
}

impl AppCoreHandle {
    pub(crate) fn browse_rename_picked(&mut self) {
        self.core.now = Instant::now();
        self.core.browse_rename_picked();
    }

    pub(crate) fn rename_view(&self) -> ffi::RenameViewFfi {
        let view = self.core.rename_view();
        let shown = view.is_some();
        let v = view.unwrap_or_default();
        ffi::RenameViewFfi {
            shown,
            version: v.version,
            title: v.title,
            place: v.place,
            rows: v.rows,
            marked: v.marked,
            only_marked: v.only_marked,
            trouble: v.trouble,
            status: v.status,
            button: v.button,
            can_go: v.can_go,
        }
    }

    pub(crate) fn rename_row(&self, n: usize, marked: bool) -> ffi::RenameRowFfi {
        let r = self.core.rename_row(n, marked).unwrap_or_default();
        ffi::RenameRowFfi {
            old: r.old,
            folders: r.folders.iter().map(|f| format!("{f}/")).collect(),
            head: r.head,
            number: r.number,
            tail: r.tail,
            word: r.word,
            sentence: r.sentence,
            stays: r.stays,
            changes: r.changes,
        }
    }

    pub(crate) fn rename_replace(&mut self, find: &str, with: &str, regex: bool, skip: bool) {
        let way = Way::Replace {
            find: find.into(),
            with: with.into(),
            regex,
        };
        self.core.rename_ask(way, duplicates(skip));
    }

    pub(crate) fn rename_add(&mut self, text: &str, after: bool, skip: bool) {
        let text = text.into();
        self.core
            .rename_ask(Way::Add { text, after }, duplicates(skip));
    }

    pub(crate) fn rename_number(&mut self, name: &str, start: u64, digits: usize, skip: bool) {
        let name = name.into();
        let way = Way::Number {
            name,
            start,
            digits,
        };
        self.core.rename_ask(way, duplicates(skip));
    }

    pub(crate) fn rename_pattern(&mut self, text: &str, skip: bool) {
        self.core
            .rename_ask(Way::Pattern(text.into()), duplicates(skip));
    }

    pub(crate) fn rename_fields(&self, text: &str) -> String {
        let fields = self.core.rename_fields(text);
        let lines = fields
            .iter()
            .map(|(f, example)| format!("{}\t{}\t{}\t{}", f.group, f.id, f.label, flat(example)));
        lines.collect::<Vec<_>>().join("\n")
    }

    pub(crate) fn rename_presets(&self) -> String {
        let presets = self.core.rename_presets();
        let lines = presets.iter().map(|(name, text)| format!("{name}\t{text}"));
        lines.collect::<Vec<_>>().join("\n")
    }

    pub(crate) fn rename_pieces(&self, text: &str) -> String {
        let lines = pieces(&flat(text)).iter().map(line).collect::<Vec<_>>();
        lines.join("\n")
    }

    pub(crate) fn rename_join(&self, text: &str) -> String {
        join(&text.split('\n').filter_map(piece).collect::<Vec<_>>())
    }

    pub(crate) fn rename_order(&self, marked: bool, by: u8, down: bool) -> Vec<usize> {
        let by = match by {
            0 => SortRows::AsListed,
            1 => SortRows::Current,
            2 => SortRows::New,
            _ => SortRows::Mark,
        };
        self.core.rename_order(marked, by, down)
    }

    pub(crate) fn rename_copy(&self, rows: Vec<usize>, only_new: bool) -> String {
        self.core.rename_copy(&rows, only_new)
    }

    pub(crate) fn rename_show(&mut self, n: usize) {
        self.core.now = Instant::now();
        self.core.rename_show(n, false);
    }

    pub(crate) fn checked_to_rename(&self) -> usize {
        self.core.checked_to_rename()
    }

    pub(crate) fn only_the_eye_is_meant(&self) -> bool {
        self.core.only_the_eye_is_meant()
    }

    pub(crate) fn file_to_name(&self) -> String {
        self.core.file_to_name().unwrap_or_default()
    }

    /// Why it can't be that name, or empty.
    pub(crate) fn name_file(&mut self, name: &str) -> String {
        self.core.now = Instant::now();
        self.core.name_file(name).err().unwrap_or_default()
    }

    pub(crate) fn rename_go(&mut self) {
        self.core.now = Instant::now();
        self.core.rename_go();
    }

    pub(crate) fn rename_cancel(&mut self) {
        self.core.now = Instant::now();
        self.core.rename_cancel();
    }

    pub(crate) fn rename_answer(&mut self, answer: u8) {
        self.core.now = Instant::now();
        self.core.rename_answer(match answer {
            0 => Answer::Skip,
            1 => Answer::SkipAlike,
            2 => Answer::Again,
            _ => Answer::Stop,
        });
    }

    pub(crate) fn rename_after_crash(&mut self, choice: u8) {
        self.core.now = Instant::now();
        self.core.rename_after_crash(match choice {
            0 => AfterCrash::PutBack,
            1 => AfterCrash::Finish,
            _ => AfterCrash::Leave,
        });
    }
}
