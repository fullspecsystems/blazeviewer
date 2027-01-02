//! Renaming many files for the Mac (task #369): the calls of `blaze_app_core`'s `rename_many`, one by one. Lists come as text with a line for each entry.

use std::time::Instant;

use blaze_app_core::app_core_impl::rename_many::{AfterCrash, SortRows};
use blaze_app_core::rename_batch::Answer;
use blaze_app_core::rename_many::{Capitals, Duplicates, Endings, Extras, Spot, Way};
use blaze_app_core::rename_signs::{self, Sign};
use blaze_pattern::{join, pieces, Missing, Piece};

use crate::{ffi, AppCoreHandle};

/// The choices below the list, as one number: 1 to skip duplicates, and then the numbers of the capitals (2, 4, ...) and of the endings (16, 32).
fn extras(all: usize) -> Extras {
    Extras {
        duplicates: match all & 1 {
            0 => Duplicates::Number,
            _ => Duplicates::Skip,
        },
        capitals: Capitals::ALL.get(all >> 1 & 7).copied().unwrap_or_default(),
        endings: Endings::ALL.get(all >> 4 & 3).copied().unwrap_or_default(),
    }
}

/// Places in a text as Swift counts them: where, how long, and a number for each.
fn places(text: &str, all: impl Iterator<Item = (std::ops::Range<usize>, usize)>) -> Vec<usize> {
    let units = |part: &str| part.encode_utf16().count();
    let mut out = Vec::new();
    for (at, number) in all {
        if let (Some(before), Some(it)) = (text.get(..at.start), text.get(at)) {
            out.extend([units(before), units(it), number]);
        }
    }
    out
}

pub(crate) fn rename_capitals(n: usize) -> String {
    Capitals::ALL
        .get(n)
        .map_or(String::new(), |c| c.label().into())
}

pub(crate) fn rename_endings(n: usize) -> String {
    Endings::ALL
        .get(n)
        .map_or(String::new(), |e| e.label().into())
}

/// The signs in Find (kind 0 for plain text, 1 for an expression) or in Replace with (2, with what `find` has), each with a number for its colour.
pub(crate) fn rename_signs(text: &str, kind: u8, find: &str, regex: bool) -> Vec<usize> {
    let signs = match kind {
        0 => rename_signs::find(text, false),
        1 => rename_signs::find(text, true),
        _ => {
            let groups = regex.then(|| rename_signs::groups(find));
            let stars = if regex { 0 } else { find.matches('*').count() };
            rename_signs::with(text, groups, stars)
        }
    };
    let number = |sign| match sign {
        Sign::Field => 1,
        Sign::Folder => 2,
        Sign::Escape => 3,
        Sign::OneOf => 4,
        Sign::Often => 5,
        Sign::Place => 6,
        Sign::Function => 7,
        Sign::Wrong => 8,
        Sign::Group(n) => 20 + n,
    };
    places(text, signs.into_iter().map(|(at, sign)| (at, number(sign))))
}

/// Lines of a sign and what it means, with a tab between.
pub(crate) fn rename_common_signs() -> String {
    let lines = rename_signs::COMMON.map(|(sign, meaning)| format!("{sign}\t{meaning}"));
    lines.join("\n")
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
            settled: v.settled,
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

    /// What was found in the old name (`new` false), or where it is in the new one.
    pub(crate) fn rename_spots(&self, n: usize, new: bool) -> Vec<usize> {
        let Some(row) = self.core.rename_row(n, false) else {
            return Vec::new();
        };
        let all = |spots: &[Spot]| {
            spots
                .iter()
                .map(|s| (s.at.clone(), s.group))
                .collect::<Vec<_>>()
                .into_iter()
        };
        match new {
            true => places(&(row.head + &row.number + &row.tail), all(&row.placed)),
            false => places(&row.old, all(&row.found)),
        }
    }

    pub(crate) fn rename_replace(
        &mut self,
        find: &str,
        with: &str,
        regex: bool,
        capitals: bool,
        choices: usize,
    ) {
        let way = Way::Replace {
            find: find.into(),
            with: with.into(),
            regex,
            capitals,
        };
        self.core.rename_ask(way, extras(choices));
    }

    pub(crate) fn rename_add(&mut self, text: &str, after: bool, choices: usize) {
        let text = text.into();
        self.core
            .rename_ask(Way::Add { text, after }, extras(choices));
    }

    pub(crate) fn rename_number(&mut self, name: &str, start: u64, digits: usize, choices: usize) {
        let name = name.into();
        let way = Way::Number {
            name,
            start,
            digits,
        };
        self.core.rename_ask(way, extras(choices));
    }

    pub(crate) fn rename_pattern(&mut self, text: &str, choices: usize) {
        self.core
            .rename_ask(Way::Pattern(text.into()), extras(choices));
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

    /// A line for each: its id, its title, and "1" when it can be used. The title is empty when it isn't there.
    pub(crate) fn file_commands(&self) -> String {
        let all = self.core.file_commands();
        let lines = [
            ("rename", &all.rename),
            ("advanced_rename", &all.advanced_rename),
            ("rename_checked", &all.rename_checked),
            ("delete", &all.trash),
            ("delete_permanent", &all.delete),
            ("delete_selected", &all.trash_checked),
            ("deselect_all", &all.none),
            ("toggle_selected", &all.check),
        ];
        let line = |(id, c): &(&str, &blaze_app_core::command_target::FileCommand)| {
            format!("{id}\t{}\t{}", flat(&c.title), u8::from(c.enabled))
        };
        lines.iter().map(line).collect::<Vec<_>>().join("\n")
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
