//! What the card of an archive says about its contents (task #419): the names at the top of it, how many files there are in each folder, and what they are.

use blaze_source::Listed;

use crate::media::Media;
use crate::words::number;

/// The most lines there are for names, the one that counts the others included.
pub const LINES: usize = 9;

/// One name at the top of an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    /// "62 items" for a folder, and the size of a file. Empty for what Blaze can't show.
    pub detail: String,
    pub sign: Sign,
}

/// The icon before a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Folder,
    Photo,
    Video,
    Audio,
    /// A document, a drawing or a model.
    Document,
    /// A folder without anything that Blaze can show, drawn in grey.
    OtherFolder,
    /// A file that it can't show, in grey as well.
    Other,
}

impl Sign {
    /// Whether opening the archive shows it.
    pub fn is_shown(self) -> bool {
        !matches!(self, Sign::OtherFolder | Sign::Other)
    }
}

/// All that the card says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inside {
    /// "214 photos, 6 videos".
    pub what: String,
    /// The first ones, [`LINES`] at most.
    pub rows: Vec<Row>,
    /// How many there are.
    pub count: usize,
    /// There's something to open it for.
    pub opens: bool,
    /// Something in it is encrypted, so opening it may ask for the password. Only a ZIP says so without being read: for the others it's `false` (task #440).
    pub locked: bool,
    /// A ZIP's `FILE_ID.DIZ`, which says in a few lines what it is (task #173). Not from the list of files: whoever has looked into the ZIP adds it.
    pub diz: Option<crate::scene_art::Diz>,
}

/// What a file is, by its name, if Blaze can show it.
fn media(name: &str) -> Option<Media> {
    let path = std::path::Path::new(name);
    let kind = crate::video::classify_library_file(path)?;
    // An archive in an archive can't be opened.
    Some(Media::of_name(name, kind)).filter(|m| *m != Media::Archive)
}

fn some(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", number(n), if n == 1 { one } else { many })
}

/// "214 photos, 6 videos and 2 songs", the most first, and three kinds at most.
fn what(counts: &[(Media, usize)]) -> String {
    let mut counts: Vec<_> = counts.iter().filter(|c| c.1 > 0).copied().collect();
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    let words = counts.iter().take(3).map(|&(m, n)| match m {
        Media::Photo => some(n, "photo", "photos"),
        Media::Video => some(n, "video", "videos"),
        Media::Audio => some(n, "song", "songs"),
        Media::Document => some(n, "document", "documents"),
        Media::Code => some(n, "code file", "code files"),
        Media::Drawing => some(n, "drawing", "drawings"),
        Media::Model => some(n, "3D model", "3D models"),
        Media::Archive | Media::Other => some(n, "file", "files"),
    });
    words.collect::<Vec<_>>().join(", ")
}

impl Inside {
    /// From an archive's table of contents.
    pub fn of(files: &[Listed]) -> Inside {
        let mut names: Vec<(String, u64, Option<Media>)> = files
            .iter()
            .map(|f| (f.name.replace('\\', "/"), f.size, media(&f.name)))
            .collect();
        // A song and its karaoke graphics are one song, as everywhere else (Fabio, 2026-12-31).
        let stem = |name: &str| name.rsplit_once('.').map(|(stem, _)| stem.to_lowercase());
        let songs = names.iter().filter(|n| crate::karaoke::is_song(&n.0));
        let songs: std::collections::HashSet<_> = songs.filter_map(|n| stem(&n.0)).collect();
        let theirs = |name: &str| {
            crate::karaoke::is_graphics(name) && stem(name).is_some_and(|s| songs.contains(&s))
        };
        let graphics: Vec<usize> = (0..names.len()).filter(|&i| theirs(&names[i].0)).collect();
        graphics.into_iter().for_each(|i| names[i].2 = None);
        // Most are packed as one folder, which says nothing that the archive's own name doesn't. So it begins with what's in there.
        while let Some(only) = only_folder(&names) {
            names.iter_mut().for_each(|n| _ = n.0.drain(..only));
        }
        let mut counts: Vec<(Media, usize)> = Media::ALL.map(|m| (m, 0)).into();
        for kind in names.iter().filter_map(|n| n.2) {
            counts
                .iter_mut()
                .filter(|c| c.0 == kind)
                .for_each(|c| c.1 += 1);
        }
        // Each folder with how many files it has that can be shown.
        let mut folders: Vec<(&str, usize)> = Vec::new();
        let mut at = std::collections::HashMap::new();
        let mut rows = Vec::new();
        for (name, size, kind) in &names {
            if let Some((folder, _)) = name.split_once('/') {
                let i = *at.entry(folder).or_insert_with(|| {
                    folders.push((folder, 0));
                    folders.len() - 1
                });
                folders[i].1 += usize::from(kind.is_some());
                continue;
            }
            rows.push(Row {
                name: name.clone(),
                detail: kind.map_or(String::new(), |_| crate::words::size(*size)),
                sign: match kind {
                    Some(Media::Photo) => Sign::Photo,
                    Some(Media::Video) => Sign::Video,
                    Some(Media::Audio) => Sign::Audio,
                    Some(_) => Sign::Document,
                    None => Sign::Other,
                },
            });
        }
        rows.extend(folders.into_iter().map(|(name, n)| Row {
            name: name.into(),
            detail: match n {
                0 => String::new(),
                n => some(n, "item", "items"),
            },
            sign: if n > 0 {
                Sign::Folder
            } else {
                Sign::OtherFolder
            },
        }));
        // Folders first, as in the list. What can't be shown is at the end.
        let place = |r: &Row| match r.sign {
            Sign::Folder => 0,
            s if s.is_shown() => 1,
            Sign::OtherFolder => 2,
            _ => 3,
        };
        rows.sort_by(|a, b| {
            let names = || blaze_source::order::name_cmp(&a.name, &b.name);
            place(a).cmp(&place(b)).then_with(names)
        });
        let count = rows.len();
        rows.truncate(LINES);
        let opens = counts.iter().any(|c| c.1 > 0);
        let what = match what(&counts) {
            none if none.is_empty() => "Nothing Blaze can show".into(),
            some => some,
        };
        Inside {
            what,
            rows,
            count,
            opens,
            locked: files.iter().any(|f| f.encrypted),
            diz: None,
        }
    }

    /// What there's room for in so many lines: the names, and "and 23 more" if that isn't all. A line that said "and 1 more" could just as well say what it is.
    pub fn fit(&self, lines: usize) -> (&[Row], String) {
        if self.count <= lines.min(LINES) {
            return (&self.rows, String::new());
        }
        let shown = lines.clamp(1, LINES) - 1;
        let more = format!("and {} more", number(self.count - shown));
        let more = if shown == 0 {
            some(self.count, "item", "items")
        } else {
            more
        };
        (&self.rows[..shown], more)
    }
}

/// How many bytes the only folder takes that everything is in, with its slash.
fn only_folder(names: &[(String, u64, Option<Media>)]) -> Option<usize> {
    let (folder, _) = names.first()?.0.split_once('/')?;
    let len = folder.len() + 1;
    let within = |n: &str| n.len() > len && n.starts_with(folder) && n.as_bytes()[len - 1] == b'/';
    names.iter().all(|n| within(&n.0)).then_some(len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(files: &[(&str, u64)]) -> Inside {
        let files = files.iter().map(|(name, size)| Listed {
            name: name.to_string(),
            size: *size,
            encrypted: false,
        });
        Inside::of(&files.collect::<Vec<_>>())
    }

    fn lines(i: &Inside) -> Vec<String> {
        let line = |r: &Row| {
            format!("{:?} {} {}", r.sign, r.name, r.detail)
                .trim_end()
                .to_string()
        };
        i.rows.iter().map(line).collect()
    }

    /// One file is enough: opening it asks all the same.
    #[test]
    fn it_is_locked_when_something_in_it_is() {
        let file = |name: &str, encrypted| Listed {
            name: name.into(),
            size: 1,
            encrypted,
        };
        assert!(!Inside::of(&[file("a.jpg", false), file("b.jpg", false)]).locked);
        assert!(Inside::of(&[file("a.jpg", false), file("b.jpg", true)]).locked);
        assert!(!Inside::of(&[]).locked);
    }

    #[test]
    fn the_top_of_it_with_folders_first() {
        let _on = crate::audio::force(true);
        let i = inside(&[
            ("read me.docx", 9),
            ("Cover.jpg", 4_100_000),
            ("Day 2/b.jpg", 1),
            ("Day 10/c.jpg", 1),
            ("Day 2/deeper/c.mp4", 1),
            ("Fonts/x.ttf", 1),
            ("Glacier.mp4", 310_000_000),
            ("Song.flac", 1),
        ]);
        assert_eq!(i.what, "3 photos, 2 videos, 1 song");
        let (small, large) = (
            crate::words::size(4_100_000),
            crate::words::size(310_000_000),
        );
        let bytes = crate::words::size(1);
        assert_eq!(
            lines(&i),
            [
                "Folder Day 2 2 items".to_string(),
                "Folder Day 10 1 item".into(),
                format!("Photo Cover.jpg {small}"),
                format!("Video Glacier.mp4 {large}"),
                format!("Audio Song.flac {bytes}"),
                "OtherFolder Fonts".into(),
                "Other read me.docx".into(),
            ]
        );
        assert_eq!(i.fit(LINES).1, "");
    }

    /// Two karaoke songs said "4 songs". Graphics without a song play by themselves, so those count.
    #[test]
    fn a_song_and_its_graphics_are_one() {
        let _on = crate::audio::force(true);
        let i = inside(&[
            ("One.mp3", 1),
            ("One.cdg", 1),
            ("in/Two.flac", 1),
            ("in/TWO.CDG", 1),
        ]);
        assert_eq!(i.what, "2 songs");
        assert!(
            lines(&i).contains(&"Folder in 1 item".to_string()),
            "{:?}",
            lines(&i)
        );
        let some = [("One.mp3", 1), ("Two.mp3", 1), ("Alone.cdg", 1)];
        assert_eq!(inside(&some).what, "3 songs");
    }

    /// Most archives are one folder, and its name says nothing new.
    #[test]
    fn the_only_folder_is_left_out() {
        let i = inside(&[("Trip/2024/a.jpg", 1), ("Trip/2024/Rome/b.jpg", 1)]);
        assert_eq!(lines(&i)[0], "Folder Rome 1 item");
        assert!(lines(&i)[1].starts_with("Photo a.jpg"));
        let i = inside(&[("Trip/a.jpg", 1), ("Trips/b.jpg", 1)]);
        assert_eq!(lines(&i), ["Folder Trip 1 item", "Folder Trips 1 item"]);
        assert_eq!(inside(&[("a/", 0)]).rows.len(), 1, "and it ends");
    }

    #[test]
    fn many_names_are_counted() {
        let names: Vec<String> = (0..1300).map(|n| format!("{n:04}.jpg")).collect();
        let of = |n: usize| {
            let files: Vec<_> = names[..n].iter().map(|n| (n.as_str(), 1)).collect();
            inside(&files)
        };
        let fit = |n: usize, lines: usize| {
            let i = of(n);
            let (rows, more) = i.fit(lines);
            (rows.len(), more)
        };
        assert_eq!(of(1300).what, "1,300 photos");
        assert_eq!(fit(1300, LINES), (8, "and 1,292 more".to_string()));
        assert_eq!(fit(9, LINES), (9, String::new()));
        assert_eq!(fit(10, LINES), (8, "and 2 more".into()));
        // In a small window.
        assert_eq!(fit(9, 4), (3, "and 6 more".into()));
        assert_eq!(fit(4, 4), (4, String::new()));
        assert_eq!(fit(9, 1), (0, "9 items".into()));
        assert_eq!(fit(1300, 99), (8, "and 1,292 more".into()));
        assert_eq!(inside(&[]).what, "Nothing Blaze can show");
        assert_eq!(inside(&[("a.docx", 1)]).what, "Nothing Blaze can show");
    }
}
