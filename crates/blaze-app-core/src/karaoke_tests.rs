use super::*;
use blaze_cdg::{parity, Packet, PACKET_LEN};
use blaze_source::FsSource;

/// One instruction, with the parity a disc has.
fn packet(instruction: u8, data: &[u8]) -> Packet {
    let mut p = [0; PACKET_LEN];
    (p[0], p[1]) = (9, instruction);
    p[4..4 + data.len()].copy_from_slice(data);
    parity::encode(&mut p);
    p
}

/// A made-up song of so many seconds. It's black at first. At 2 s a title of `title` tiles comes, at 20 s the screen is cleared, and from then on there's one tile more with every
/// second.
pub(crate) fn made_up(seconds: usize, title: usize) -> Vec<u8> {
    let mut all = vec![[0; PACKET_LEN]; seconds * PACKETS_PER_SECOND];
    let white = [0, 0, 0x3F, 0x3F];
    all[0] = packet(30, &white);
    all[1] = packet(1, &[0, 0]);
    let tile = |row: usize, column: usize| {
        let mut data = [0; 16];
        data[..4].copy_from_slice(&[0, 1, row as u8, column as u8]);
        data[4..].fill(0b101010);
        packet(6, &data)
    };
    for i in 0..title {
        all[2 * PACKETS_PER_SECOND + i] = tile(5 + i / 40, 5 + i % 40);
    }
    if seconds > 20 {
        all[20 * PACKETS_PER_SECOND] = packet(1, &[0, 0]);
    }
    for s in 21..seconds {
        all[s * PACKETS_PER_SECOND] = tile(8, 2 + s % 40);
    }
    all.concat()
}

#[test]
fn a_songs_graphics_have_its_name() {
    let beside = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let all = beside(&[
        "b.cdg",
        "A.CDG",
        "a.mp3",
        "a.cdg.txt",
        "ab.cdg",
        "a.cdg",
        "c.MCG",
    ]);
    assert_eq!(graphics_of("a.mp3", &all), Some("a.cdg"));
    assert_eq!(
        graphics_of("A.mp3", &all),
        Some("A.CDG"),
        "exactly the same first"
    );
    assert_eq!(graphics_of("c.flac", &all), Some("c.MCG"));
    assert_eq!(graphics_of("B.ogg", &all), Some("b.cdg"));
    for none in ["d.mp3", "a.b.mp3", "a"] {
        assert_eq!(graphics_of(none, &all), None, "{none}");
    }
    let inside = beside(&["Disc 1/song.CDG", "Disc 1/song.mp3"]);
    assert_eq!(
        graphics_of("Disc 1/song.mp3", &inside),
        Some("Disc 1/song.CDG")
    );
}

/// In a folder and in a ZIP, with other capitals, and only what's really karaoke. Something huge isn't read at all.
#[test]
fn its_read_from_a_folder_and_from_an_archive() {
    let dir = tempfile::tempdir().unwrap();
    let at = |n: &str| dir.path().join(n);
    for (song, graphics, bytes) in [
        ("one.mp3", Some("one.cdg"), made_up(30, 40)),
        ("two.flac", Some("two.CDG"), made_up(30, 40)),
        ("three.mp3", None, vec![]),
        (
            "four.mp3",
            Some("four.cdg"),
            b"not karaoke at all ".repeat(5000),
        ),
        ("five.mp3", Some("five.cdg"), vec![]),
    ] {
        std::fs::write(at(song), b"sound").unwrap();
        if let Some(name) = graphics {
            std::fs::write(at(name), bytes).unwrap();
        }
    }
    std::fs::write(at("six.mp3"), b"sound").unwrap();
    let huge = std::fs::File::create(at("six.cdg")).unwrap();
    huge.set_len(LARGEST + 1).unwrap();
    let names = [
        "one.mp3",
        "two.flac",
        "three.mp3",
        "four.mp3",
        "five.mp3",
        "six.mp3",
    ];
    let source = FsSource::new(names.iter().map(|n| at(n)).collect());
    let there: Vec<bool> = (0..names.len())
        .map(|i| read(SongFile::new(&source, i), None).is_some())
        .collect();
    assert_eq!(there, [true, true, false, false, false, false]);
}

/// The first picture is the title, not the empty screen at the beginning nor a line of the words.
#[test]
fn the_first_picture_is_the_title() {
    let song = song(&made_up(60, 120)).unwrap();
    let at = song.title_seconds();
    assert!((2.0..=20.0).contains(&at), "{at}");
    let mut player = Player::new(song);
    player.seek_seconds(at);
    assert!(how_full(&draw(&player)) > 0.05);
    player.seek_seconds(0.5);
    assert_eq!(
        how_full(&draw(&player)),
        0.0,
        "at the beginning there's nothing"
    );
}

/// The song plays at once as it is, and the better one takes its place. Nobody waits for that, and whoever has gone on doesn't get it.
#[test]
fn a_damaged_song_plays_at_once_and_gets_better() {
    let mut bytes = made_up(60, 120);
    // One tile of the title has five wrong symbols, which is more than the parity can put right.
    let at = (2 * PACKETS_PER_SECOND + 60) * PACKET_LEN;
    (8..13).for_each(|i| bytes[at + i] ^= 0x15);
    let damaged = song(&bytes).unwrap();
    assert_eq!(damaged.report().lost, 1);
    let better = damaged.restored(|| false).is_some();
    let mut karaoke = Karaoke::open(move || Some(damaged));
    let end = std::time::Instant::now() + Duration::from_secs(20);
    let mut pictures = Vec::new();
    while karaoke.may_get_better() {
        assert!(std::time::Instant::now() < end, "it never ends");
        pictures.extend(karaoke.follow(Duration::from_secs(5), false));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(pictures.len(), 1 + usize::from(better));
    let left = karaoke.left.clone();
    drop(karaoke);
    assert!(left.load(Ordering::Relaxed));
}

/// Real files, from a list of paths to songs in `BLAZE_KARAOKE_LIST`. It says how many have graphics and how long that takes, never a name. With `BLAZE_KARAOKE_SHEET` it
/// also writes the first pictures there, for a look.
#[test]
#[ignore = "needs a list of real songs"]
fn real_songs() {
    let list = std::fs::read_to_string(std::env::var("BLAZE_KARAOKE_LIST").unwrap()).unwrap();
    let songs: Vec<std::path::PathBuf> = list.lines().map(Into::into).collect();
    let _on = crate::audio::force(true);
    for song in &songs {
        let t = std::time::Instant::now();
        look_into_bin(song);
        if let Some(bin) = blaze_source::RawBin::known(song) {
            let what = matches!(bin, blaze_source::RawBin::Song(_));
            println!("a raw song: {what}, after {:.1?}", t.elapsed());
        }
    }
    let source = FsSource::new(songs.clone());
    let (mut found, mut empty, mut damaged, mut lost) = (0, 0, 0, 0);
    let (mut reading, mut ready, mut first) = (vec![], vec![], vec![]);
    let mut sheet = Vec::new();
    for i in 0..songs.len() {
        let t = std::time::Instant::now();
        let Some(song) = read(SongFile::new(&source, i), None) else {
            continue;
        };
        reading.push(t.elapsed().as_secs_f64() * 1000.0);
        found += 1;
        damaged += usize::from(song.report().repaired > 0);
        lost += usize::from(song.report().lost > 0);
        let t = std::time::Instant::now();
        let mut player = Player::new(song);
        ready.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = std::time::Instant::now();
        let title = player.song().title_seconds();
        player.seek_seconds(title);
        first.push(t.elapsed().as_secs_f64() * 1000.0);
        let picture = draw(&player);
        empty += usize::from(how_full(&picture) == 0.0);
        sheet.extend(picture);
    }
    let middle = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    println!("{} songs, {found} with graphics, {empty} with an empty first picture, {damaged} repaired, {lost} with something lost", songs.len());
    println!(
        "ms, median and most: read {:.1?}, player {:.1?}, first picture {:.1?}",
        middle(&mut reading),
        middle(&mut ready),
        middle(&mut first)
    );
    if let Ok(to) = std::env::var("BLAZE_KARAOKE_SHEET") {
        std::fs::write(to, sheet).unwrap();
    }
}

/// What's a karaoke song in a ZIP of its own, and what's a collection that somebody goes into.
#[test]
fn a_zip_with_one_pair_is_a_song() {
    let _on = crate::audio::force(true);
    let song = |names: &[&str]| {
        let files = names.iter().map(|n| Listed {
            name: n.to_string(),
            size: 1,
            encrypted: n.contains("secret"),
        });
        let files: Vec<Listed> = files.collect();
        packed(&files).map(|i| names[i].to_string())
    };
    let is = |s: &str| Some(s.to_string());
    assert_eq!(song(&["A.cdg", "A.MP3"]), is("A.MP3"));
    assert_eq!(
        song(&["x/A.cdg", "x/A.flac", "read me.txt"]),
        is("x/A.flac")
    );
    // There's nothing else that it could belong to.
    assert_eq!(
        song(&["Track 1.cdg", "Song.mp3", "cover.jpg"]),
        is("Song.mp3")
    );
    // The version with a guide voice has another name.
    assert_eq!(song(&["A.cdg", "A.mp3", "A (vocal).mp3"]), is("A.mp3"));
    for collection in [
        &["A.cdg", "A.mp3", "B.cdg", "B.mp3"][..],
        &["A.mp3"],
        &["A.cdg"],
        &["A.cdg", "one.mp3", "two.mp3"],
        &["x/A.cdg", "y/A.mp3"],
        &["secret.cdg", "secret.mp3"],
        &[],
    ] {
        assert_eq!(song(collection), None, "{collection:?}");
    }
}
