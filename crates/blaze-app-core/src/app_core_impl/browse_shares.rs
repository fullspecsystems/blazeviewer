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
    /// The drive's name.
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

/// The network drives that are connected, as the host has last said.
#[derive(Default)]
pub struct Shares {
    here: Option<Vec<PinnedShare>>,
}

impl AppCore {
    /// A host has read the drives. Each network drive with what the system says it's connected to, in whatever form that is: `//robin@attic.local/photos`, for example.
    pub fn browse_shares_are(&mut self, drives: Vec<(PathBuf, String)>) {
        let here = drives.into_iter().filter_map(|(at, from)| {
            let from = network_place::read(&from).ok()?.to_keep();
            Some(PinnedShare { at, from })
        });
        let here = Some(here.collect::<Vec<_>>());
        if self.browse_shares.here == here {
            return;
        }
        let waits = self.browse_view().connect.is_some();
        self.browse_shares.here = here;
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
        let here = self.browse_shares.here.iter().flatten();
        let mut keep: Vec<PinnedShare> = here.filter(|s| pinned(s)).cloned().collect();
        // One that's away is known from before.
        let before = &self.settings.pinned_shares;
        let away = before.iter().filter(|s| pinned(s));
        for share in away {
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
        let here = self.browse_shares.here.as_ref()?;
        if here.iter().any(|s| folder.starts_with(&s.at)) {
            return None;
        }
        let mut known = self.settings.pinned_shares.iter();
        let share = known.find(|s| folder.starts_with(&s.at))?;
        let place = network_place::read(&share.from).ok()?;
        Some(AwayShare {
            name: crate::fs_tree::display_name(&share.at),
            server: place.server,
            address: share.from.clone(),
        })
    }

    /// The address with the folders in the share, so that Browse is in the very folder afterwards.
    pub fn browse_away_address(&self, folder: &Path) -> Option<String> {
        let away = self.browse_away(folder)?;
        let share = (self.settings.pinned_shares.iter()).find(|s| folder.starts_with(&s.at))?;
        let inside = folder.strip_prefix(&share.at).ok()?;
        let mut place = network_place::read(&away.address).ok()?;
        place.go_into(inside.iter().map(|f| f.to_string_lossy().into_owned()));
        Some(place.to_keep())
    }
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
        assert!(view
            .trouble
            .unwrap()
            .starts_with("“photos” isn't connected\n"));
        assert_eq!(
            view.connect.as_deref(),
            Some("smb://attic.local/photos/trip")
        );
        std::fs::create_dir_all(&trip).unwrap();
        std::fs::write(trip.join("a.jpg"), b"x").unwrap();
        core.browse_shares_are(vec![(drive, "//attic.local/photos".into())]);
        settle(&mut core);
        let view = core.browse_view();
        assert_eq!((view.trouble, view.connect, view.rows), (None, None, 1));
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
