use super::*;

/// A made-up disc, and what's written wrongly in it on purpose.
#[derive(Default)]
struct Made {
    /// `folder/name.ending` and what's in it. The short names are made from these.
    files: Vec<(&'static str, Vec<u8>)>,
    joliet: bool,
    rock_ridge: bool,
}

/// Every file is listed twice, as on a real disc: once with a short name and once more by Joliet.
impl Made {
    fn new(files: &[(&'static str, &[u8])]) -> Self {
        let files = files.iter().map(|(n, b)| (*n, b.to_vec())).collect();
        Made {
            files,
            ..Default::default()
        }
    }

    fn folders(&self) -> Vec<&'static str> {
        let mut all = vec![""];
        for (name, _) in &self.files {
            for (i, _) in name.match_indices('/') {
                if !all.contains(&&name[..i]) {
                    all.push(&name[..i]);
                }
            }
        }
        all
    }

    /// The disc: descriptors at 16, a sector for each folder of each listing, then the files.
    fn build(&self) -> Vec<u8> {
        let folders = self.folders();
        let listings = 1 + usize::from(self.joliet);
        let first_folder = 16 + 3;
        let first_file = first_folder + listings * folders.len();
        let mut places = Vec::new();
        let mut next = first_file;
        for (_, bytes) in &self.files {
            places.push(next);
            next += bytes.len().div_ceil(2048).max(1);
        }
        let mut disc = vec![0; next * 2048];
        for listing in 0..listings {
            let joliet = listing == 1;
            let sector_of = |f: &str| {
                let at = folders.iter().position(|x| *x == f).unwrap();
                first_folder + listing * folders.len() + at
            };
            for folder in &folders {
                let mut records = Vec::new();
                let own: &[u8] = match self.rock_ridge && !joliet && folder.is_empty() {
                    true => &[b'S', b'P', 7, 1, 0xBE, 0xEF, 0],
                    false => &[],
                };
                records.extend(record(&[0], sector_of(folder), 2048, 2, own));
                records.extend(record(&[1], sector_of(folder), 2048, 2, &[]));
                let inside = |path: &str| {
                    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                    (dir == *folder && !path.is_empty()).then(|| name.to_string())
                };
                for f in &folders {
                    if let Some(name) = inside(f) {
                        let (raw, long) = self.names(&name, joliet, true);
                        records.extend(record(&raw, sector_of(f), 2048, 2, &long));
                    }
                }
                for ((path, bytes), place) in self.files.iter().zip(&places) {
                    if let Some(name) = inside(path) {
                        let (raw, long) = self.names(&name, joliet, false);
                        records.extend(record(&raw, *place, bytes.len(), 0, &long));
                    }
                }
                let at = sector_of(folder) * 2048;
                assert!(records.len() <= 2048, "one sector is enough here");
                disc[at..at + records.len()].copy_from_slice(&records);
            }
            let about = &mut disc[(16 + listing) * 2048..][..2048];
            about[0] = 1 + listing as u8;
            about[1..7].copy_from_slice(b"CD001\x01");
            if joliet {
                about[88..91].copy_from_slice(b"%/E");
            }
            about[80..84].copy_from_slice(&(next as u32).to_le_bytes());
            about[128..130].copy_from_slice(&2048u16.to_le_bytes());
            let root = record(&[0], sector_of(""), 2048, 2, &[]);
            about[156..156 + root.len()].copy_from_slice(&root);
        }
        let end = &mut disc[(16 + listings) * 2048..][..2048];
        end[..7].copy_from_slice(b"\xFFCD001\x01");
        for ((_, bytes), place) in self.files.iter().zip(&places) {
            disc[place * 2048..][..bytes.len()].copy_from_slice(bytes);
        }
        disc
    }

    /// The name in the record, and what Rock Ridge adds.
    fn names(&self, name: &str, joliet: bool, folder: bool) -> (Vec<u8>, Vec<u8>) {
        if joliet {
            let version = if folder { "" } else { ";1" };
            let units = name.encode_utf16().chain(version.encode_utf16());
            return (units.flat_map(u16::to_be_bytes).collect(), Vec::new());
        }
        let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
        let short = |s: &str, n| -> String {
            let plain = s.chars().filter(char::is_ascii_alphanumeric);
            plain.take(n).collect::<String>().to_uppercase()
        };
        let raw = match folder {
            true => short(name, 8),
            false => format!("{}.{};1", short(stem, 8), short(ending, 3)),
        };
        let long = match self.rock_ridge {
            true => [&[b'N', b'M', 5 + name.len() as u8, 1, 0], name.as_bytes()].concat(),
            false => Vec::new(),
        };
        (raw.into_bytes(), long)
    }
}

fn record(name: &[u8], sector: usize, len: usize, flags: u8, more: &[u8]) -> Vec<u8> {
    let mut r = vec![0; 33];
    r[2..6].copy_from_slice(&(sector as u32).to_le_bytes());
    r[10..14].copy_from_slice(&(len as u32).to_le_bytes());
    r[25] = flags;
    r[32] = name.len() as u8;
    r.extend(name);
    if r.len() % 2 == 1 {
        r.push(0);
    }
    r.extend(more);
    if r.len() % 2 == 1 {
        r.push(0);
    }
    r[0] = r.len() as u8;
    r
}

/// The same disc as a drive reads it, sector by sector.
fn raw(disc: &[u8], mode: u8, size: usize) -> Vec<u8> {
    let sectors = disc.chunks(2048).enumerate().map(|(i, data)| {
        let mut s = vec![0; size];
        s[..12].copy_from_slice(&SYNC);
        (s[14], s[15]) = (i as u8, mode);
        let at = if mode == 1 { 16 } else { 24 };
        s[at..at + data.len()].copy_from_slice(data);
        s
    });
    sectors.collect::<Vec<_>>().concat()
}

fn names(disc: &[u8]) -> Vec<String> {
    let files = list(io::Cursor::new(disc), None).unwrap().files;
    files.into_iter().map(|f| f.name).collect()
}

fn holiday() -> Made {
    let long = "Ein langer Name äöü.jpg";
    let big: Vec<u8> = (0..300_000u32).map(|i| (i / 7) as u8).collect();
    let mut made = Made::new(&[
        ("readme.txt", b"hello"),
        (long, b"photo"),
        ("Trip 2003/Rome/IMG_0001.jpg", b"rome"),
        ("Trip 2003/IMG_0002.jpg", b""),
    ]);
    made.files.push(("Trip 2003/film.avi", big));
    made
}

fn open(bytes: &[u8]) -> (tempfile::TempDir, Result<DiscImage, OpenError>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("disc.iso");
    std::fs::write(&path, bytes).unwrap();
    let image = DiscImage::open(&path, |e| ["jpg", "avi"].contains(&e), None);
    (dir, image)
}

/// The best names a disc has: Joliet's, else Rock Ridge's, else the short ones without the number of a version.
#[test]
fn names_are_the_longest_there_are() {
    let mut disc = holiday();
    assert_eq!(
        names(&disc.build()),
        [
            "EINLANGE.JPG",
            "README.TXT",
            "TRIP2003/FILM.AVI",
            "TRIP2003/IMG0002.JPG",
            "TRIP2003/ROME/IMG0001.JPG",
        ]
    );
    let long = [
        "Ein langer Name äöü.jpg",
        "readme.txt",
        "Trip 2003/film.avi",
        "Trip 2003/IMG_0002.jpg",
        "Trip 2003/Rome/IMG_0001.jpg",
    ];
    disc.rock_ridge = true;
    assert_eq!(names(&disc.build()), long);
    (disc.rock_ridge, disc.joliet) = (false, true);
    assert_eq!(names(&disc.build()), long);
}

/// Only what can be viewed is an item, and the others are beside it. The bytes are the same ones, however the sectors are kept.
#[test]
fn files_are_read_in_place() {
    let mut disc = holiday();
    disc.joliet = true;
    let plain = disc.build();
    let film = &disc.files.last().unwrap().1;
    let kept = [
        plain.clone(),
        raw(&plain, 1, 2352),
        raw(&plain, 2, 2352),
        raw(&plain, 1, 2448),
    ];
    for (n, bytes) in kept.iter().enumerate() {
        let (dir, image) = open(bytes);
        let image = image.unwrap();
        assert_eq!(is_raw_disc(&dir.path().join("disc.iso")), n > 0);
        let named = |i| image.name(i).to_string();
        let all: Vec<String> = (0..image.len()).map(named).collect();
        let of = |name: &str| all.iter().position(|n| n == name).unwrap();
        assert_eq!(all.len(), 4, "{all:?}");
        assert_eq!(
            image.bytes(of("Trip 2003/Rome/IMG_0001.jpg")).unwrap(),
            b"rome"
        );
        assert_eq!(image.bytes(of("Trip 2003/IMG_0002.jpg")).unwrap(), b"");
        let i = of("Trip 2003/film.avi");
        assert!(image.bytes(i).unwrap() == *film, "{n}");
        assert!(image.bytes_prefix(i, 5000).unwrap() == film[..5000]);
        assert_eq!(image.size_hint(i), Some(300_000));
        assert_eq!(
            image.sibling_names(i),
            ["Trip 2003/film.avi", "Trip 2003/IMG_0002.jpg"]
        );
        let photo = of("Ein langer Name äöü.jpg");
        assert_eq!(
            image.sibling_bytes(photo, "readme.txt", 99).unwrap(),
            b"hello"
        );
        assert_eq!(
            image.sibling_start(photo, "readme.txt", 2, 99).unwrap(),
            b"he"
        );
        assert!(image.sibling_bytes(photo, "readme.txt", 4).is_err());
        assert!(image
            .sibling_bytes(photo, "Trip 2003/film.avi", 1 << 30)
            .is_err());
        assert_eq!(image.path(i), None);
    }
}

/// A disc that isn't true: a folder in itself, a file beyond the end, one that says it's 4 GB, and only half of the disc.
#[test]
fn a_disc_that_lies_does_no_harm() {
    let disc = Made::new(&[("A/x.jpg", b"x"), ("y.jpg", b"y")]);
    let good = disc.build();
    let find = |name: &[u8]| good.windows(name.len()).position(|w| w == name).unwrap() - 33;
    // The folder A is the disc's own root.
    let mut own = good.clone();
    // With the length of its name, that's the only one.
    let (root, a) = (19u32, find(b"\x01A") + 1);
    own[a + 2..a + 6].copy_from_slice(&root.to_le_bytes());
    assert_eq!(names(&own), ["Y.JPG"]);
    let y = find(b"Y.JPG;1");
    for (at, len) in [(1 << 30, 1u32), (21, u32::MAX), (u32::MAX, u32::MAX)] {
        let mut bad = good.clone();
        bad[y + 2..y + 6].copy_from_slice(&at.to_le_bytes());
        bad[y + 10..y + 14].copy_from_slice(&len.to_le_bytes());
        assert_eq!(names(&bad), ["A/X.JPG"], "{at} {len}");
    }
    for len in (0..good.len()).step_by(700) {
        let _ = list(io::Cursor::new(&good[..len]), None);
    }
    // Every byte of the listings once with something else in it.
    for at in 16 * 2048..21 * 2048 {
        let mut bad = good.clone();
        bad[at] ^= 0xFF;
        let _ = list(io::Cursor::new(&bad), None);
    }
}

/// A copy that was broken off has the names and not the files. It said "no viewable files", as if there had never been any (Armin, 2026-12-31).
#[test]
fn half_a_disc_is_damaged_and_not_empty() {
    let photo = vec![7; 3 * 2048];
    let disc = Made::new(&[("Read me.txt", b"x"), ("a.jpg", &photo), ("z.jpg", &photo)]);
    let good = disc.build();
    assert_eq!(open(&good).1.unwrap().len(), 2);
    // The last photo is missing. The other one is shown, and it says so itself.
    let (_dir, one) = open(&good[..good.len() - 2 * 2048]);
    let one = one.unwrap();
    assert_eq!((one.len(), one.name(1)), (2, "Z.JPG"));
    assert_eq!(one.bytes(0).unwrap(), photo);
    for lost in [one.bytes(1), one.bytes_prefix(1, 100)] {
        let why = lost.unwrap_err();
        assert_eq!(why.kind(), io::ErrorKind::UnexpectedEof);
        assert!(why.to_string().contains("cut off"), "{why}");
    }
    // An image that's as long as it says has a file in its list that never was in there. Nobody misses that.
    let mut odd = good.clone();
    let z = odd.windows(7).position(|w| w == b"Z.JPG;1").unwrap() - 33;
    odd[z + 2..z + 6].copy_from_slice(&(1u32 << 20).to_le_bytes());
    assert_eq!(open(&odd).1.unwrap().len(), 1);
    // Both are.
    let none = open(&good[..good.len() - 5 * 2048]).1;
    assert!(
        matches!(none, Err(OpenError::Corrupt(_))),
        "{:?}",
        none.err()
    );
    // One that never had any is still that.
    let text = Made::new(&[("Read me.txt", b"x")]).build();
    assert_eq!(open(&text).1.unwrap().len(), 0);
}

/// Discs with a few bytes changed anywhere, and always the same ones. None of them may do more than fail.
#[test]
fn damaged_discs_only_fail() {
    let mut made = Made::new(&[
        ("A/B/x.jpg", b"x"),
        ("A/long name.jpg", b"y"),
        ("z.jpg", b"z"),
    ]);
    let mut n = 0x2545_F491_4F6C_DD1Du64;
    let mut random = |below: usize| {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        (n % below as u64) as usize
    };
    for (joliet, rock_ridge) in [(false, false), (true, false), (false, true)] {
        (made.joliet, made.rock_ridge) = (joliet, rock_ridge);
        let good = made.build();
        for turn in 0..3000 {
            let mut bad = good.clone();
            for _ in 0..1 + turn % 5 {
                // Where the listings are, and mostly in the records at the beginning of a sector.
                let sector = 16 + random(good.len() / 2048 - 16);
                let within = if turn % 3 == 0 { 2048 } else { 300 };
                bad[sector * 2048 + random(within)] = random(256) as u8;
            }
            if let Ok(Found { files, .. }) = list(io::Cursor::new(&bad), None) {
                let inside = |p: &Part| p.at + p.len <= bad.len() as u64;
                assert!(files.iter().all(|f| f.cut || f.parts.iter().all(inside)));
            }
        }
    }
}

/// What can't be opened yet is called by its name, and nobody sees an empty folder.
#[test]
fn other_formats_are_named() {
    let says = |bytes: &[u8]| match open(bytes).1 {
        Err(e) => format!("{e:?}"),
        Ok(image) => format!("{} files", image.len()),
    };
    let mut udf = vec![0; 40 * 2048];
    for (i, id) in [b"BEA01", b"NSR02", b"TEA01"].iter().enumerate() {
        udf[(16 + i) * 2048 + 1..][..5].copy_from_slice(*id);
    }
    assert!(says(&udf).contains("UDF"));
    // Both, with only a note in the one that can be read.
    let mut both = Made::new(&[("readme.txt", b"another system")]).build();
    both.splice(18 * 2048..18 * 2048, udf[17 * 2048..18 * 2048].to_vec());
    let end = 18 * 2048;
    assert_eq!(&both[end + 1..end + 6], b"NSR02");
    let mut mac = vec![0; 40 * 2048];
    mac[1024..1026].copy_from_slice(b"H+");
    assert!(says(&mac).contains("HFS"));
    assert!(says(&vec![7; 40 * 2048]).contains("Corrupt"));
    assert!(says(b"short").contains("Corrupt"));
    // Music and Video CDs have sectors without files.
    assert!(!is_raw_disc(Path::new("/nowhere/at/all.bin")));
    assert!(says(&raw(&vec![0; 40 * 2048], 0, 2352)).contains("Corrupt"));
}

/// Images that other programs have made, against the folders they were made from: `BLAZE_DISCS` has pairs of an image and a folder, one path in each line.
#[test]
#[ignore = "needs images made by other programs"]
fn images_of_other_programs() {
    let pairs = std::fs::read_to_string(std::env::var("BLAZE_DISCS").unwrap()).unwrap();
    let pairs: Vec<&str> = pairs.lines().collect();
    for pair in pairs.chunks(2) {
        let image = match DiscImage::open(pair[0], |_| true, None) {
            Ok(image) => image,
            Err(e) => {
                println!("{}: {e:?}", pair[0]);
                continue;
            }
        };
        let (mut same, mut others) = (0, Vec::new());
        for i in 0..image.len() {
            let file = Path::new(pair[1]).join(image.name(i));
            match std::fs::read(&file).is_ok_and(|b| b == image.bytes(i).unwrap()) {
                true => same += 1,
                false => others.push(image.name(i)),
            }
        }
        println!("{}: {same} the same, others {others:?}", pair[0]);
    }
}
