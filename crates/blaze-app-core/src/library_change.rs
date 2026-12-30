//! Changes to someone's photo library (task #258): what can be asked of it, what it answers, and what
//! takes a change back. The `AppCore` half is `app_core_impl/library_change.rs`.
//!
//! Each one happens only on an explicit command. The library does a change whole or not at all, and
//! what it says is what counts: a photo leaves the deck when the library no longer has it there, not
//! when we asked.

use crate::batch::count;
use crate::words::number;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub type PhotoId = Arc<str>;

/// The list of albums is up. The photos are the ones it was opened for, whatever comes on screen
/// behind it.
pub struct Choosing {
    pub(crate) photos: Vec<PhotoId>,
    pub(crate) plain: bool,
    /// The number key that has no album yet. It gets the one that's chosen.
    pub(crate) slot: Option<u8>,
}

/// One album in that list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumChoice {
    pub id: Arc<str>,
    pub title: String,
    /// The folders it's in, for telling two albums of one name apart.
    pub inside: String,
    /// The key that adds to it.
    pub key: String,
}

/// What someone chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlbumChosen {
    Album(Arc<str>),
    New(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Into an album someone made. The ones that are already in it stay where they are.
    Add {
        photos: Vec<PhotoId>,
        to: Arc<str>,
    },
    /// Back into an album, each to where it was among the others ([`places_back`]). `order` = the whole
    /// album as it was then.
    PutBack {
        photos: Vec<PhotoId>,
        to: Arc<str>,
        order: Vec<PhotoId>,
    },
    /// Out of an album. They stay in the library.
    TakeOut {
        photos: Vec<PhotoId>,
        from: Arc<str>,
    },
    NewAlbum {
        title: String,
        photos: Vec<PhotoId>,
    },
    /// `was` = its name until now, for Undo. Nothing happens if it has another one by then.
    Rename {
        album: Arc<str>,
        title: String,
        was: String,
    },
    /// Only to take back [`NewAlbum`](Self::NewAlbum): the album goes, its photos stay. Not when it
    /// holds anything but `photos` by now, or has another name, for someone has done that.
    DropAlbum {
        album: Arc<str>,
        title: String,
        photos: Vec<PhotoId>,
    },
    Favorite {
        photos: Vec<PhotoId>,
        on: bool,
    },
    /// Turned clockwise by so many quarters, as an edit that Photos can revert. The photo itself stays
    /// in the library as it was. Undo turns it on to where it was, and nothing is left of the edit.
    Turn {
        photo: PhotoId,
        turns: u8,
        /// Only if it's turned that far now, which Undo asks for. Otherwise someone has reverted it or
        /// turned it again since.
        from: Option<u8>,
    },
    /// To Recently Deleted, on every device. The library itself asks first, and nothing here can take
    /// it back.
    Delete {
        photos: Vec<PhotoId>,
    },
}

/// What the library says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Done(Changed),
    /// The library asked, and someone said no.
    Refused,
    /// The library doesn't let anyone change this album or these photos.
    NotAllowed,
    /// We could, and it would do harm.
    Cant(Cant),
    /// For the console. Not for people.
    Failed(String),
}

/// Why a photo isn't turned. The edit is a picture drawn anew, so whatever that can't hold would be lost
/// to everyone who doesn't know to revert it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cant {
    /// Someone has edited it. Photos couldn't adjust those edits any more.
    Edited,
    Raw,
    Animated,
    Spatial,
    /// It isn't what it was when this was asked for.
    Changed,
}

impl Cant {
    fn text(self) -> &'static str {
        match self {
            Self::Edited => "This photo has edits that only Photos can keep. Rotate it there.",
            Self::Raw => "Can't save rotation for a RAW photo in the library",
            Self::Animated => "Can't save rotation for an animated picture in the library",
            Self::Spatial => "Can't save rotation for a spatial photo",
            Self::Changed => "That photo has changed since, so it was left alone",
        }
    }
}

/// What really changed. Asking for what's already so changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changed {
    /// The photos it changed something for.
    pub photos: Vec<PhotoId>,
    /// For [`Change::TakeOut`]: the whole album before.
    pub order: Vec<PhotoId>,
    /// The album that was made.
    pub album: Option<Arc<str>>,
    /// How many of them the library doesn't have any more.
    pub missing: u32,
    /// For [`Change::Delete`]: what went along, because one of them stood for a whole burst.
    pub with_it: Vec<PhotoId>,
    /// For [`Change::Delete`]: what the library kept, whatever it said.
    pub stayed: Vec<PhotoId>,
    /// For [`Change::Turn`]: how far the photo is turned now.
    pub turned: Option<u8>,
}

/// Where photos go back into an album: each behind the nearest one before it in `order` that's there.
/// Numbers wouldn't do, for others may have left or come since. In the order to insert them, each with
/// its place in the finished album. One that's in the album already is left out.
pub fn places_back(
    album: &[PhotoId],
    order: &[PhotoId],
    photos: &[PhotoId],
) -> Vec<(usize, PhotoId)> {
    let there: HashSet<&PhotoId> = album.iter().collect();
    let missing: HashSet<&PhotoId> = photos.iter().filter(|id| !there.contains(id)).collect();
    // The ones that come right behind each photo of the album. `None` = at the start.
    let mut behind: HashMap<Option<&PhotoId>, Vec<&PhotoId>> = HashMap::new();
    let known: HashSet<&PhotoId> = order.iter().collect();
    let strangers = photos.iter().filter(|id| !known.contains(id));
    let mut last = None;
    for id in strangers.chain(order) {
        if there.contains(id) {
            last = Some(id);
        } else if missing.contains(id) {
            behind.entry(last).or_default().push(id);
        }
    }
    let mut places = Vec::new();
    let mut at = 0;
    for id in std::iter::once(None).chain(album.iter().map(Some)) {
        at += usize::from(id.is_some());
        for back in behind.remove(&id).into_iter().flatten() {
            places.push((at, back.clone()));
            at += 1;
        }
    }
    places
}

/// Called once, on any thread.
pub type Reply = Box<dyn FnOnce(Answer) + Send>;

impl Change {
    pub fn photos(&self) -> Vec<PhotoId> {
        match self {
            Self::Add { photos, .. }
            | Self::PutBack { photos, .. }
            | Self::TakeOut { photos, .. }
            | Self::NewAlbum { photos, .. }
            | Self::DropAlbum { photos, .. }
            | Self::Favorite { photos, .. }
            | Self::Delete { photos } => photos.clone(),
            Self::Turn { photo, .. } => vec![photo.clone()],
            Self::Rename { .. } => Vec::new(),
        }
    }

    /// What it's about, when others about the same mustn't run beside it: an album, or the favorites
    /// (an empty name). Each reads what's there before it changes it.
    pub fn touches(&self) -> Option<&str> {
        match self {
            Self::Add { to: album, .. }
            | Self::PutBack { to: album, .. }
            | Self::TakeOut { from: album, .. }
            | Self::Rename { album, .. }
            | Self::DropAlbum { album, .. } => Some(album),
            Self::Favorite { .. } => Some(""),
            Self::Turn { photo, .. } => Some(photo),
            Self::NewAlbum { .. } | Self::Delete { .. } => None,
        }
    }

    /// The change that takes this one back, now that it's known what it did. Only what it did: a
    /// photo that was in the album before stays in it.
    pub fn undone_by(&self, did: &Changed) -> Option<Self> {
        let ids = || did.photos.clone();
        if did.photos.is_empty() && did.album.is_none() {
            return None;
        }
        match self {
            Self::Add { to, .. } | Self::PutBack { to, .. } => Some(Self::TakeOut {
                photos: ids(),
                from: to.clone(),
            }),
            Self::TakeOut { from, .. } => Some(Self::PutBack {
                photos: ids(),
                to: from.clone(),
                order: did.order.clone(),
            }),
            Self::NewAlbum { title, .. } => Some(Self::DropAlbum {
                album: did.album.clone()?,
                title: title.clone(),
                photos: ids(),
            }),
            Self::Rename { album, title, was } => Some(Self::Rename {
                album: album.clone(),
                title: was.clone(),
                was: title.clone(),
            }),
            Self::Favorite { on, .. } => Some(Self::Favorite {
                photos: ids(),
                on: !on,
            }),
            Self::Turn { photo, turns, .. } => Some(Self::Turn {
                photo: photo.clone(),
                turns: (4 - turns % 4) % 4,
                from: did.turned,
            }),
            Self::DropAlbum { .. } | Self::Delete { .. } => None,
        }
    }

    /// For "Undo …" in the Edit menu. `album` = what people call it. `None`: there's no undoing it.
    pub fn undo_title(&self, album: &str, did: &Changed, photos: bool) -> Option<String> {
        let what = match did.photos.len() {
            1 => String::new(),
            n => format!(" {}", count(n, photos)),
        };
        Some(match self {
            Self::Add { .. } => format!("Add{what} to {album}"),
            Self::TakeOut { .. } => format!("Remove{what} from {album}"),
            Self::NewAlbum { .. } => format!("New Album {album}"),
            Self::Favorite { on: true, .. } => format!("Add{what} to Favorites"),
            Self::Favorite { on: false, .. } => format!("Remove{what} from Favorites"),
            Self::Turn { .. } => "Rotate Photo".into(),
            Self::Rename { was, .. } => format!("Rename {was}"),
            Self::PutBack { .. } | Self::DropAlbum { .. } | Self::Delete { .. } => return None,
        })
    }

    /// The message when it's done. `photos`: they all are, so they can be called that.
    pub fn said(&self, album: &str, did: &Changed, photos: bool) -> String {
        let (asked, n) = (self.photos().len(), did.photos.len());
        let many = |verb: &str, rest: String| match n {
            1 => format!("{verb} {rest}"),
            n => format!("{verb} {} {rest}", count(n, photos)),
        };
        let is = |n: usize| if n == 1 { "is" } else { "are" };
        match self {
            Self::Rename { title, .. } => format!("Renamed to {title}"),
            Self::Add { .. } if did.missing > 0 => {
                let gone = did.missing as usize;
                let there = asked.saturating_sub(n + gone);
                let left = "no longer in your library";
                if asked == 1 {
                    return format!("That photo is {left}");
                }
                let first = match n {
                    0 => "Nothing was added".into(),
                    _ => many("Added", format!("to {album}")),
                };
                match there {
                    0 => format!("{first}. {} {} {left}.", number(gone), is(gone)),
                    _ => format!(
                        "{first}. {} {} in {album} already, and {} {} {left}.",
                        number(there),
                        is(there),
                        number(gone),
                        is(gone)
                    ),
                }
            }
            Self::Add { .. } if n == 0 && asked == 1 => format!("Already in {album}"),
            Self::Add { .. } if n == 0 => format!("They're all in {album} already"),
            _ if n == 0 && !matches!(self, Self::NewAlbum { .. } | Self::DropAlbum { .. }) => {
                "Nothing was changed".into()
            }
            Self::Add { .. } if n < asked => {
                let rest = asked - n;
                let were = if rest == 1 { "was" } else { "were" };
                format!(
                    "{}. {} {were} in it already.",
                    many("Added", format!("to {album}")),
                    number(rest)
                )
            }
            Self::Add { .. } => many("Added", format!("to {album}")),
            Self::PutBack { .. } if n == 1 => format!("Back in {album}"),
            Self::PutBack { .. } => format!("{} are back in {album}", count(n, photos)),
            // The owner's wish: nobody may think it's been deleted.
            Self::TakeOut { .. } => {
                let still = if n == 1 { "It's" } else { "They're" };
                let removed = many("Removed", format!("from {album}"));
                format!("{removed}. {still} still in your library.")
            }
            Self::NewAlbum { .. } if n == 0 => format!("New album: {album}"),
            Self::NewAlbum { .. } => many("Added", format!("to the new album {album}")),
            Self::DropAlbum { .. } => format!("The new album {album} is gone again"),
            Self::Turn { .. } => "Saved rotation".into(),
            Self::Favorite { on: true, .. } => many("Added", "to Favorites".into()),
            Self::Favorite { on: false, .. } => many("Removed", "from Favorites".into()),
            Self::Delete { .. } if n == 1 => "Deleted. It's in Recently Deleted in Photos.".into(),
            Self::Delete { .. } => format!(
                "Deleted {}. They're in Recently Deleted in Photos.",
                count(n, photos)
            ),
        }
    }

    /// The message when the library didn't do it.
    pub fn not_done(&self, album: &str, answer: &Answer) -> String {
        match (answer, self) {
            (Answer::Refused, Self::Delete { .. }) => "Nothing was deleted".into(),
            (Answer::Refused, _) => "Nothing was changed".into(),
            // It has had more than one name by now.
            (Answer::Cant(Cant::Changed), Self::Rename { .. }) => {
                "That album has changed since, so it was left alone".into()
            }
            (Answer::Cant(why), _) => why.text().into(),
            (Answer::NotAllowed, Self::Favorite { .. } | Self::Turn { .. }) => {
                "Photos can't change that one".into()
            }
            (Answer::Failed(_), Self::Turn { .. }) => "Couldn't save the rotation".into(),
            (Answer::NotAllowed, Self::Delete { .. }) => "Photos can't delete that".into(),
            (Answer::NotAllowed, Self::DropAlbum { .. }) => {
                format!("{album} has changed since, so it was left alone")
            }
            (Answer::NotAllowed, Self::Rename { .. }) => format!("{album} can't be renamed"),
            (Answer::NotAllowed, _) => format!("{album} can't be changed"),
            _ => "Photos couldn't do that".into(),
        }
    }
}

/// A change that got no answer before the app quit, for [`unsaved`]: whether it's a rotation, and the photo's
/// file name when there's one to say.
pub struct Unanswered<'a> {
    pub rotation: bool,
    pub name: Option<&'a str>,
}

/// What to tell the person when the app quits with changes the library hasn't answered (task #355). `unsent`
/// were never given to the library, because another change came first: those aren't saved. `sent` are with the
/// library, which may still make them after the app is gone, so that line only says to look.
pub fn unsaved(unsent: &[Unanswered], sent: &[Unanswered]) -> Vec<String> {
    // What they are, and whether that's more than one.
    let words = |changes: &[Unanswered]| -> Option<(String, bool)> {
        let rotations = changes.iter().all(|c| c.rotation);
        Some(match (changes, rotations) {
            ([], _) => return None,
            ([one], true) => match one.name.filter(|n| !n.is_empty()) {
                Some(name) => (format!("the rotation of {name}"), false),
                None => ("a rotation".into(), false),
            },
            (many, true) => (format!("{} rotations", number(many.len())), true),
            ([_], false) => ("a change to your library".into(), false),
            (many, false) => (
                format!("{} changes to your library", number(many.len())),
                true,
            ),
        })
    };
    let mut lines = Vec::new();
    if let Some((what, many)) = words(unsent) {
        let mut what = what.chars();
        let first = what.next().map(|c| c.to_ascii_uppercase());
        let what: String = first.into_iter().chain(what).collect();
        let were = if many { "weren't" } else { "wasn't" };
        lines.push(format!("{what} {were} saved"));
    }
    if let Some((what, many)) = words(sent) {
        let them = if many { "them" } else { "it" };
        lines.push(format!(
            "Photos hasn't confirmed {what} yet, so check {them} in Photos"
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that was never given to the library isn't saved. One that the library has may still be made after the
    /// app is gone, so nobody is told it's lost.
    #[test]
    fn what_the_library_didnt_answer_is_told_by_what_became_of_it() {
        let turn = |name| Unanswered {
            rotation: true,
            name,
        };
        let other = || Unanswered {
            rotation: false,
            name: None,
        };
        assert!(unsaved(&[], &[]).is_empty());
        assert_eq!(
            unsaved(
                &[turn(Some("IMG_0001.HEIC"))],
                &[turn(Some("IMG_0001.HEIC"))]
            ),
            [
                "The rotation of IMG_0001.HEIC wasn't saved",
                "Photos hasn't confirmed the rotation of IMG_0001.HEIC yet, so check it in Photos",
            ]
        );
        assert_eq!(unsaved(&[turn(None)], &[]), ["A rotation wasn't saved"]);
        assert_eq!(unsaved(&[turn(Some(""))], &[]), ["A rotation wasn't saved"]);
        assert_eq!(
            unsaved(&[], &[turn(None), turn(Some("a.jpg"))]),
            ["Photos hasn't confirmed 2 rotations yet, so check them in Photos"]
        );
        assert_eq!(
            unsaved(&[other(), turn(None), other()], &[other()]),
            [
                "3 changes to your library weren't saved",
                "Photos hasn't confirmed a change to your library yet, so check it in Photos",
            ]
        );
        assert_eq!(
            unsaved(&[other()], &[]),
            ["A change to your library wasn't saved"]
        );
    }

    /// One photo, the plain way to say it.
    fn place_back(album: &[PhotoId], order: &[PhotoId], photo: &PhotoId) -> usize {
        let was = order.iter().position(|id| id == photo).unwrap_or(0);
        let before = order[..was].iter().rev();
        let place = |id: &PhotoId| album.iter().position(|there| there == id);
        before.filter_map(place).next().map_or(0, |at| at + 1)
    }

    fn put_back(album: &[PhotoId], order: &[PhotoId], photos: &[PhotoId]) -> Vec<PhotoId> {
        let mut album = album.to_vec();
        for (at, id) in places_back(&album.clone(), order, photos) {
            album.insert(at, id);
        }
        album
    }

    #[test]
    fn many_go_back_as_they_would_one_by_one() {
        let mut dice = 7u64;
        let mut roll = |n: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % n as u64) as usize
        };
        for _ in 0..3000 {
            // Some were taken out, and then others left, came and moved.
            let mut order: Vec<char> = ('a'..='l').collect();
            for i in (1..order.len()).rev() {
                order.swap(i, roll(i + 1));
            }
            let order = ids(&order.iter().collect::<String>());
            let (mut album, mut photos) = (Vec::new(), Vec::new());
            for id in &order {
                match roll(5) {
                    0 | 1 => photos.insert(roll(photos.len() + 1), id.clone()),
                    2 => {}
                    _ => album.push(id.clone()),
                }
            }
            for new in ids("xyz") {
                album.insert(roll(album.len() + 1), new);
            }
            if album.len() > 1 {
                let (a, b) = (roll(album.len()), roll(album.len()));
                album.swap(a, b);
            }
            let mut one_by_one = album.clone();
            for id in &photos {
                one_by_one.insert(place_back(&one_by_one, &order, id), id.clone());
            }
            assert_eq!(put_back(&album, &order, &photos), one_by_one);
        }
        // One that nobody knows the place of goes to the start, and one that's there stays.
        assert_eq!(put_back(&ids("ab"), &ids("ab"), &ids("qa")), ids("qab"));
    }

    /// It was a search for each photo before: two seconds for 2,000, and eight times that for twice
    /// as many.
    #[test]
    fn a_whole_album_goes_back_at_once() {
        let name = |i| format!("{i:036}/L0/001").into();
        let order: Vec<PhotoId> = (0..20_000).map(name).collect();
        let photos: Vec<_> = order.iter().rev().cloned().collect();
        let t = std::time::Instant::now();
        let places = places_back(&[], &order, &photos);
        assert!(t.elapsed().as_secs() < 2, "{:?}", t.elapsed());
        assert!(places
            .iter()
            .enumerate()
            .all(|(i, (at, id))| i == *at && *id == order[i]));
    }

    fn ids(names: &str) -> Vec<PhotoId> {
        names.chars().map(|c| c.to_string().into()).collect()
    }

    fn did(photos: &str) -> Changed {
        Changed {
            photos: ids(photos),
            ..Changed::default()
        }
    }

    #[test]
    fn a_change_is_taken_back_only_as_far_as_it_went() {
        let add = Change::Add {
            photos: ids("abc"),
            to: "p".into(),
        };
        let back = Change::TakeOut {
            photos: ids("b"),
            from: "p".into(),
        };
        assert_eq!(
            add.undone_by(&did("b")),
            Some(back.clone()),
            "a and c were in it"
        );
        assert_eq!(add.undone_by(&did("")), None, "they all were");
        let was = Changed {
            order: ids("abc"),
            ..did("b")
        };
        let put = Change::PutBack {
            photos: ids("b"),
            to: "p".into(),
            order: ids("abc"),
        };
        assert_eq!(back.undone_by(&was), Some(put));
        let delete = Change::Delete { photos: ids("a") };
        assert_eq!(delete.undone_by(&did("a")), None);
    }

    /// What it was asked for doesn't count: a photo that had gone may be in the album since, when
    /// someone else has put it there.
    #[test]
    fn a_new_album_is_taken_back_with_what_it_got() {
        let new = Change::NewAlbum {
            title: "Trip".into(),
            photos: ids("ab"),
        };
        let was = Changed {
            album: Some("t".into()),
            ..did("a")
        };
        let gone = Change::DropAlbum {
            album: "t".into(),
            title: "Trip".into(),
            photos: ids("a"),
        };
        assert_eq!(new.undone_by(&was), Some(gone));
    }

    #[test]
    fn a_photo_goes_back_behind_its_neighbour() {
        let place = |album: &str, order: &str| place_back(&ids(album), &ids(order), &"d".into());
        assert_eq!(place("abc", "abcde"), 3);
        assert_eq!(place("abce", "abcde"), 3);
        assert_eq!(
            place("aexy", "abcde"),
            1,
            "b and c have left, x and y are new"
        );
        assert_eq!(place("exy", "abcde"), 0);
        assert_eq!(place("", "d"), 0);
    }

    #[test]
    fn what_was_done_is_said_plainly() {
        let add = |n: &str| Change::Add {
            photos: ids(n),
            to: "p".into(),
        };
        let say = |c: &Change, d: &str| c.said("Puffins", &did(d), true);
        assert_eq!(say(&add("a"), "a"), "Added to Puffins");
        assert_eq!(say(&add("a"), ""), "Already in Puffins");
        assert_eq!(say(&add("abc"), "abc"), "Added 3 photos to Puffins");
        assert_eq!(
            say(&add("abc"), "ab"),
            "Added 2 photos to Puffins. 1 was in it already."
        );
        assert_eq!(say(&add("abc"), ""), "They're all in Puffins already");
        let delete = Change::Delete { photos: ids("ab") };
        assert_eq!(
            say(&delete, "ab"),
            "Deleted 2 photos. They're in Recently Deleted in Photos."
        );
        assert_eq!(delete.not_done("", &Answer::Refused), "Nothing was deleted");
        assert_eq!(delete.undo_title("", &did("ab"), true), None);
        let title = add("abc").undo_title("Puffins", &did("ab"), true);
        assert_eq!(title.as_deref(), Some("Add 2 photos to Puffins"));
        // Large ones have commas.
        let many = |n: usize| -> Vec<PhotoId> { (0..n).map(|i| i.to_string().into()).collect() };
        let add = Change::Add {
            photos: many(5_000),
            to: "p".into(),
        };
        let went = |n: usize, missing: u32| Changed {
            photos: many(n),
            missing,
            ..Changed::default()
        };
        assert_eq!(
            add.said("Puffins", &went(3_000, 0), true),
            "Added 3,000 photos to Puffins. 2,000 were in it already."
        );
        assert_eq!(
            add.said("Puffins", &went(1_500, 1_200), true),
            "Added 1,500 photos to Puffins. 2,300 are in Puffins already, and 1,200 are no longer in your library."
        );
        assert_eq!(
            add.said("Puffins", &went(3_800, 1_200), true),
            "Added 3,800 photos to Puffins. 1,200 are no longer in your library."
        );
        let title = add.undo_title("Puffins", &went(3_000, 0), true);
        assert_eq!(title.as_deref(), Some("Add 3,000 photos to Puffins"));
    }
}
