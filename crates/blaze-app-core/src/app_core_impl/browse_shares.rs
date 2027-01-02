//! Where a pinned folder on another computer comes from (task #432, ADR-027): a drive that was disconnected is a path that leads nowhere, and only its server and share bring
//! it back. So both are kept in the settings for as long as a folder on it is pinned, without the user's name. Of any other network drive, nothing is kept.

use super::*;
use crate::network_place;

/// A network drive with a pinned folder on it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PinnedShare {
    /// The drive, such as `/Volumes/photos`.
    pub at: PathBuf,
    /// `smb://attic.local/photos`, or `\\attic\photos` as Windows has it. Never with a name or a password.
    pub from: String,
}

/// A folder on a network drive that isn't connected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwayShare {
    /// The drive.
    pub at: PathBuf,
    /// Its name.
    pub name: String,
    pub server: String,
    /// To connect it again.
    pub address: String,
}

impl AwayShare {
    pub fn words(&self) -> String {
        let (name, server) = (&self.name, &self.server);
        format!("“{name}” isn't connected\nIt's on {server}, which may be turned off or on another network.")
    }
}

/// The drives, as a host has read them.
#[derive(Default)]
pub struct Drives {
    /// Each network drive with what the system says it's connected to, in whatever form that is: `//robin@attic.local/photos`, for example.
    pub connected: Vec<(PathBuf, String)>,
    /// Windows: the ones that it knows and hasn't connected.
    pub remembered: Vec<(PathBuf, String)>,
    /// Windows: every letter that's in use. A USB stick can have got the one of a network drive.
    pub taken: Vec<PathBuf>,
}

/// The network drives, as the host has last said. None of this is kept but for [`PinnedShare`].
#[derive(Default)]
pub struct Shares {
    known: Option<Known>,
}

#[derive(PartialEq, Eq)]
struct Known {
    here: Vec<PinnedShare>,
    remembered: Vec<PinnedShare>,
    taken: Vec<PathBuf>,
}

impl AppCore {
    /// A host has read the drives, and its system doesn't remember those that aren't connected.
    pub fn browse_shares_are(&mut self, connected: Vec<(PathBuf, String)>) {
        self.browse_drives_are(Drives {
            connected,
            ..Default::default()
        });
    }

    /// A host has read the drives.
    pub fn browse_drives_are(&mut self, drives: Drives) {
        let shares = |drives: Vec<(PathBuf, String)>| {
            let read = drives.into_iter().filter_map(|(at, from)| {
                let from = network_place::read(&from).ok()?.to_keep();
                Some(PinnedShare { at, from })
            });
            read.collect::<Vec<_>>()
        };
        let known = Some(Known {
            here: shares(drives.connected),
            remembered: shares(drives.remembered),
            taken: drives.taken,
        });
        if self.browse_shares.known == known {
            return;
        }
        let waits = self.browse_view().connect.is_some();
        self.browse_shares.known = known;
        self.keep_pinned_shares();
        // The one that somebody is looking at is back.
        if waits && self.browse_view().connect.is_none() {
            self.browse_refresh();
        }
        self.emit_panels_changed();
    }

    /// Those with a pin on them are kept, and the others forgotten.
    pub(super) fn keep_pinned_shares(&mut self) {
        let pins = &self.settings.pinned_folders;
        let pinned = |share: &PinnedShare| pins.iter().any(|pin| pin.starts_with(&share.at));
        let known = self.browse_shares.known.iter();
        let here = known.clone().flat_map(|k| &k.here);
        let mut keep: Vec<PinnedShare> = here.filter(|s| pinned(s)).cloned().collect();
        // One that's away is known to the system, or from before.
        let before = &self.settings.pinned_shares;
        let away = known.flat_map(|k| &k.remembered).chain(before);
        for share in away.filter(|s| pinned(s)) {
            if !keep.iter().any(|k| k.at == share.at) {
                keep.push(share.clone());
            }
        }
        keep.sort_by(|a, b| a.at.cmp(&b.at));
        if keep != self.settings.pinned_shares {
            self.settings.pinned_shares = keep;
            if self.persist_prefs {
                self.settings.save();
            }
        }
    }

    /// Whether this folder is on a network drive that's known and isn't connected. Nobody is asked for it.
    pub fn browse_away(&self, folder: &Path) -> Option<AwayShare> {
        let known = self.browse_shares.known.as_ref()?;
        let here = known.here.iter().map(|s| &s.at);
        if here.chain(&known.taken).any(|at| folder.starts_with(at)) {
            return None;
        }
        let mut away = known.remembered.iter().chain(&self.settings.pinned_shares);
        let share = away.find(|s| folder.starts_with(&s.at))?;
        let place = network_place::read(&share.from).ok()?;
        // A letter is no name: the drive is called what it leads to, as in the sidebar.
        let name = match share.at.file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => place.last_folder().unwrap_or(place.server_name()).into(),
        };
        Some(AwayShare {
            at: share.at.clone(),
            name,
            server: place.server_name().to_string(),
            address: share.from.clone(),
        })
    }

    /// The address with the folders in the share, so that Browse is in the very folder afterwards.
    pub fn browse_away_address(&self, folder: &Path) -> Option<String> {
        let away = self.browse_away(folder)?;
        let inside = folder.strip_prefix(&away.at).ok()?;
        let mut place = network_place::read(&away.address).ok()?;
        place.go_into(inside.iter().map(|f| f.to_string_lossy().into_owned()));
        Some(place.to_keep())
    }
}

/// What the list says of a server that has refused. Its button is Connect.
pub(super) fn not_let_in(place: &network_place::Place) -> String {
    let (title, _) = network_place::Refused::NotLetIn.says(place);
    format!("{title}\nYou may need to sign in.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_core_impl::test_support::test_core;

    fn at(path: &str) -> PathBuf {
        // A made-up drive, in a form that's a whole path on this system.
        PathBuf::from(if cfg!(windows) {
            format!("Z:{path}")
        } else {
            path.to_string()
        })
    }

    fn connected() -> Vec<(PathBuf, String)> {
        vec![
            (
                at("/Volumes/photos"),
                "//robin:secret@attic.local/photos".into(),
            ),
            (at("/Volumes/scans"), "//cellar.local/scans".into()),
        ]
    }

    /// Only a drive with a pin on it is kept, and never who somebody is there.
    #[test]
    fn a_pinned_share_keeps_its_server_and_nothing_else_is_kept() {
        let mut core = test_core();
        core.browse_shares_are(connected());
        assert!(core.settings.pinned_shares.is_empty(), "nothing is pinned");
        let trip = at("/Volumes/photos/2024/Spring Trip");
        assert!(core.browse_pin(&trip, None));
        let kept = [PinnedShare {
            at: at("/Volumes/photos"),
            from: "smb://attic.local/photos".into(),
        }];
        assert_eq!(core.settings.pinned_shares, kept);
        let text = toml::to_string_pretty(&core.settings).unwrap();
        assert!(!text.contains("robin") && !text.contains("secret") && !text.contains("cellar"));
        let back: crate::settings::Settings = toml::from_str(&text).unwrap();
        assert_eq!(back.pinned_shares, kept);
        core.browse_unpin(&trip);
        assert!(
            core.settings.pinned_shares.is_empty(),
            "and it goes with the pin"
        );
    }

    /// Somebody clicks the pin of a drive that's away: the list says so, and has a button. When the drive is back, its files are there without another click.
    #[test]
    fn browse_says_it_and_goes_on_when_the_drive_is_back() {
        use crate::app_core_impl::browse::tests::settle;
        let dir = tempfile::tempdir().unwrap();
        let drive = dir.path().join("photos");
        let trip = drive.join("trip");
        let mut core = test_core();
        core.show_browse(true);
        core.browse_shares_are(vec![(drive.clone(), "//attic.local/photos".into())]);
        core.browse_pin(&trip, None);
        core.browse_shares_are(Vec::new());
        core.browse_to(trip.clone());
        settle(&mut core);
        let view = core.browse_view();
        let words = view.trouble.clone();
        assert!(view
            .trouble
            .unwrap()
            .starts_with("“photos” isn't connected\n"));
        assert_eq!(
            view.connect.as_deref(),
            Some("smb://attic.local/photos/trip")
        );
        // A press on the button gives the window the focus back, and the folder is read again at that moment. The words and the button stay (Armin, 2027-01-02:
        // Connect did nothing).
        core.browse_refresh();
        assert!(core.browse.reading.is_some());
        let again = core.browse_view();
        assert_eq!((again.trouble, again.connect), (words, view.connect));
        settle(&mut core);
        assert!(core.browse_view().connect.is_some());
        // Another folder doesn't say what was wrong with the last one.
        core.browse_to(dir.path().to_path_buf());
        assert!(core.browse.reading.is_some());
        let other = core.browse_view();
        assert_eq!((other.trouble, other.connect), (None, None));
        core.browse_to(trip.clone());
        settle(&mut core);
        std::fs::create_dir_all(&trip).unwrap();
        std::fs::write(trip.join("a.jpg"), b"x").unwrap();
        core.browse_shares_are(vec![(drive, "//attic.local/photos".into())]);
        settle(&mut core);
        let view = core.browse_view();
        assert_eq!((view.trouble, view.connect, view.rows), (None, None, 1));
    }

    /// A drive of Windows has a letter and no name, and Windows itself remembers where it leads.
    #[cfg(windows)]
    #[test]
    fn a_letter_that_windows_remembers() {
        let (root, trip) = (PathBuf::from("P:\\"), PathBuf::from(r"P:\2024\May"));
        let at = (root.clone(), r"\\attic@8123\DavWWWRoot\photos".to_string());
        let drives = |connected: bool, remembered: bool, taken: bool| Drives {
            connected: connected.then(|| at.clone()).into_iter().collect(),
            remembered: remembered.then(|| at.clone()).into_iter().collect(),
            taken: taken.then(|| root.clone()).into_iter().collect(),
        };
        let mut core = test_core();
        core.browse_drives_are(drives(false, true, false));
        let away = core.browse_away(&trip).unwrap();
        assert_eq!((&*away.name, &*away.server), ("photos", "attic"));
        assert_eq!(away.at, root);
        let address = core.browse_away_address(&trip).unwrap();
        let place = network_place::read(&address).unwrap();
        assert_eq!(
            place.for_windows(),
            r"\\attic@8123\DavWWWRoot\photos\2024\May"
        );
        assert!(core.settings.pinned_shares.is_empty(), "nothing is pinned");
        // With a pin it's known for good, also when Windows forgets it.
        core.browse_pin(&trip, None);
        assert_eq!(core.settings.pinned_shares.len(), 1);
        core.browse_drives_are(drives(false, false, false));
        assert_eq!(core.browse_away(&trip), Some(away));
        // A stick has got the letter, and its folders are nobody else's.
        core.browse_drives_are(drives(false, true, true));
        assert_eq!(core.browse_away(&trip), None);
        assert_eq!(core.settings.pinned_shares.len(), 1);
        core.browse_drives_are(drives(true, true, true));
        assert_eq!(core.browse_away(&trip), None);
        core.browse_unpin(&trip);
        assert!(core.settings.pinned_shares.is_empty());
    }

    /// The server doesn't know who somebody is: the list says so, and its button has the address, in which nobody is named.
    #[test]
    fn a_server_that_has_refused_has_the_button() {
        use crate::browse_folder::Trouble;
        let mut core = test_core();
        core.show_browse(true);
        let on = |path: &str, trouble: Trouble, core: &mut AppCore| {
            core.browse.place = crate::browse::Place::Folder(PathBuf::from(path));
            (core.browse.reading, core.browse.trouble) = (None, Some(trouble));
            let view = core.browse_view();
            (view.trouble.unwrap(), view.connect, view.not_allowed)
        };
        let share = r"\\attic@8123\photos\May 2024";
        let (words, connect, not_allowed) = on(share, Trouble::NotLetIn, &mut core);
        assert!(words.starts_with("“attic” didn't let you in\n"), "{words}");
        assert_eq!(
            connect.as_deref(),
            Some("smb://attic%408123/photos/May%202024")
        );
        assert!(!not_allowed);
        // A folder that isn't for everybody, on a server that has let somebody in.
        let (words, connect, _) = on(share, Trouble::NotAllowed, &mut core);
        assert!(words.contains("allowed") && connect.is_none(), "{words}");
    }

    #[test]
    fn a_share_thats_away_says_where_it_is() {
        let mut core = test_core();
        let trip = at("/Volumes/photos/2024/Spring Trip");
        core.browse_shares_are(connected());
        core.browse_pin(&trip, None);
        assert_eq!(core.browse_away(&trip), None, "it's here");
        core.browse_shares_are(connected().split_off(1));
        let away = core.browse_away(&trip).unwrap();
        assert_eq!((&*away.name, &*away.server), ("photos", "attic.local"));
        assert_eq!(
            core.browse_away_address(&trip).unwrap(),
            "smb://attic.local/photos/2024/Spring%20Trip"
        );
        assert_eq!(
            core.browse_away(&at("/Volumes/other/x")),
            None,
            "nobody knows that one"
        );
        assert_eq!(core.settings.pinned_shares.len(), 1, "it stays pinned");
        // The next time Blaze starts, until the host has read the drives nobody says that it's away.
        let mut next = test_core();
        next.settings = core.settings.clone();
        assert_eq!(next.browse_away(&trip), None);
        next.browse_shares_are(Vec::new());
        assert!(next.browse_away(&trip).is_some());
        next.browse_shares_are(connected());
        assert_eq!(next.browse_away(&trip), None);
    }
}
