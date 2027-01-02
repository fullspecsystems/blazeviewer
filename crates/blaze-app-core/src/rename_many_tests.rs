use super::*;
use proptest::prelude::*;

fn file(name: &str, has: &[(&'static str, &str)]) -> File {
    File {
        folder: "/Music".into(),
        name: name.into(),
        has: has.iter().map(|(k, v)| (*k, v.to_string())).collect(),
        ..File::default()
    }
}

/// The badly named music of the mock-up.
fn music() -> Vec<File> {
    let paper = |name: &str, track: &str, title: &str| {
        let has = [
            ("artist", "The Paper Lanterns"),
            ("album", "Harbour Lights"),
            ("year", "2009"),
            ("track", track),
            ("title", title),
        ];
        file(name, &has)
    };
    let mut files = vec![
        paper("01 track 1 (final).mp3", "1", "Low Tide"),
        paper("paper lanterns harbour 03.mp3", "3", "Night/Day"),
        paper("untitled(1).mp3", "4", ""),
        file(
            "NV_disc1_02.m4a",
            &[
                ("artist", "Nora Vale"),
                ("album", "Two Rooms"),
                ("disc", "1"),
                ("track", "2"),
                ("title", "Kitchen Radio"),
            ],
        ),
        file(
            "download (7).mp3",
            &[("artist", "Kilo Kilo"), ("title", "Postcard")],
        ),
        file(
            "download (8).mp3",
            &[("artist", "Kilo Kilo"), ("title", "Postcard")],
        ),
        file("voice memo.m4a", &[]),
    ];
    files[2].has.remove("title");
    files
}

const PATTERN: &str = "%artist%/[%year% - ][%album%/][%disc%-][$num(%track%,2) ]%title%";

fn nobody() -> Taken {
    Taken::default()
}

/// As the dialog has it: the folders, the name, and the word.
fn show(files: &[File], way: &Way, duplicates: Duplicates) -> Vec<String> {
    let rows = new_names(files, way, duplicates, Rules::MAC, &nobody()).unwrap();
    let line = |row: &Row| {
        let mark = row
            .mark
            .as_ref()
            .map_or(String::new(), |m| format!(" | {}", m.word()));
        format!(
            "{}{mark}",
            [&row.folders[..], std::slice::from_ref(&row.name)]
                .concat()
                .join("/")
        )
    };
    rows.iter().map(line).collect()
}

fn regex(find: &str, with: &str) -> Way {
    Way::Replace {
        find: find.into(),
        with: with.into(),
        regex: true,
        capitals: true,
    }
}

fn text(find: &str, with: &str) -> Way {
    Way::Replace {
        find: find.into(),
        with: with.into(),
        regex: false,
        capitals: false,
    }
}

/// Match case decides for plain text and for expressions. Off at first, as in Find, and an expression can still say it for itself.
#[test]
fn capitals_count_when_somebody_wants_them_to() {
    let files = [file("Live at the LIVE house.mp3", &[])];
    for (find, regex, capitals, name) in [
        ("live", false, false, "x at the x house.mp3"),
        ("LIVE", false, true, "Live at the x house.mp3"),
        ("l(i)ve", true, false, "x at the x house.mp3"),
        ("L(I)VE", true, true, "Live at the x house.mp3"),
        ("(?i)live", true, true, "x at the x house.mp3"),
        ("(?-i)LIVE", true, false, "Live at the x house.mp3"),
    ] {
        let way = Way::Replace {
            find: find.into(),
            with: "x".into(),
            regex,
            capitals,
        };
        let names = show(&files, &way, Duplicates::Number);
        assert_eq!(names, [name], "{find}, {regex}, {capitals}");
    }
}

#[test]
fn music_is_named_by_its_tags() {
    let way = Way::Pattern(PATTERN.into());
    let both = [
        "The Paper Lanterns/2009 - Harbour Lights/01 Low Tide.mp3",
        "The Paper Lanterns/2009 - Harbour Lights/03 Night-Day.mp3",
        "untitled(1).mp3 | No title",
        "Nora Vale/Two Rooms/1-02 Kitchen Radio.m4a",
        "Kilo Kilo/Postcard.mp3",
    ];
    let number = [
        "Kilo Kilo/Postcard 2.mp3 | Numbered",
        "voice memo.m4a | No artist",
    ];
    let skip = ["download (8).mp3 | Skipped", "voice memo.m4a | No artist"];
    assert_eq!(
        show(&music(), &way, Duplicates::Number),
        [&both[..], &number].concat()
    );
    assert_eq!(
        show(&music(), &way, Duplicates::Skip),
        [&both[..], &skip].concat()
    );
    let rows = new_names(&music(), &way, Duplicates::Number, Rules::MAC, &nobody()).unwrap();
    assert_eq!(&rows[5].name[rows[5].number.clone().unwrap()], " 2");
}

/// The owner's idea: a regular expression, with what the file has in it.
#[test]
fn expressions_and_fields_go_together() {
    let files = music();
    let one = |way: Way, n: usize| show(&files, &way, Duplicates::Number)[n].clone();
    let way = regex(r"^.*?(\d+)\D*$", "$num($1,2) %artist% - %title%");
    assert_eq!(one(way.clone(), 0), "01 The Paper Lanterns - Low Tide.mp3");
    assert_eq!(one(way.clone(), 2), "untitled(1).mp3 | No title");
    assert_eq!(one(way.clone(), 3), "02 Nora Vale - Kitchen Radio.m4a");
    assert_eq!(one(way, 6), "voice memo.m4a", "nothing is found in it");
    assert_eq!(one(regex(r"disc(?<nr>\d)", "%nr%-"), 3), "NV_1-_02.m4a");
    assert_eq!(one(regex(".*", "x"), 6), "x 7.m4a | Numbered");
    assert_eq!(one(regex("TRACK", "x"), 0), "01 track 1 (final).mp3");
    assert_eq!(one(regex("(?i)TRACK", "x"), 0), "01 x 1 (final).mp3");
    assert_eq!(one(regex("(a)|(b)", "$2"), 0), "01 trck 1 (finl).mp3");
    // A field in what's looked for is what this file has, whatever signs are in that.
    let live = [
        file("Kilo (Live) - Song.mp3", &[("artist", "Kilo (Live)")]),
        file("Kilo (Live) - b.mp3", &[]),
    ];
    assert_eq!(
        show(&live, &text("%artist% - ", ""), Duplicates::Number),
        ["Song.mp3", "Kilo (Live) - b.mp3"]
    );
    // Plain text is plain, also with an expression's signs, and in small letters or not.
    let plain = [file("a.b (1) A.B 100%.jpg", &[])];
    assert_eq!(
        show(&plain, &text("a.b", "x"), Duplicates::Number),
        ["x (1) x 100%.jpg"]
    );
    assert_eq!(
        show(&plain, &text("(1)", "'['1']'"), Duplicates::Number),
        ["a.b [1] A.B 100%.jpg"]
    );
    assert_eq!(
        show(&plain, &text("100%", "all"), Duplicates::Number),
        ["a.b (1) A.B all.jpg"]
    );
}

/// For whoever doesn't know expressions.
#[test]
fn a_star_is_any_text() {
    let files = ["IMG_4021.HEIC", "Low Tide - Paper.mp3", "a (1) (2).txt"];
    let files = files.map(|n| file(n, &[("artist", "Nora")]));
    let one = |find: &str, with: &str, n: usize| {
        show(&files, &text(find, with), Duplicates::Number)[n].clone()
    };
    assert_eq!(one("IMG_*", "Iceland *", 0), "Iceland 4021.HEIC");
    assert_eq!(one("IMG_*", "Iceland *", 1), "Low Tide - Paper.mp3");
    assert_eq!(one("* - *", "$2 - $1", 1), "Paper - Low Tide.mp3");
    assert_eq!(one("* - *", "%artist% - *", 1), "Nora - Low Tide.mp3");
    assert_eq!(one(" (*)", "", 2), "a.txt", "each as short as it can be");
    assert_eq!(one("*", "x *", 0), "x IMG_4021.HEIC");
    assert_eq!(
        one("IMG", "a*b", 0),
        "a*b_4021.HEIC",
        "a Mac's name can have one"
    );
}

/// Files of two folders that are open in the list don't get in each other's way, and those in one folder do, whoever stays.
#[test]
fn each_folder_is_its_own() {
    let mut files = ["a.jpg", "b.jpg", "a.jpg", "b.jpg"].map(|n| file(n, &[]));
    files[2].folder = "/Music/more".into();
    files[3].folder = "/Music/more".into();
    assert_eq!(
        show(&files, &regex(".*", "x"), Duplicates::Number),
        ["x.jpg", "x 2.jpg | Numbered", "x.jpg", "x 2.jpg | Numbered"]
    );
    // One goes into a folder that others are in already.
    assert_eq!(
        show(&files, &regex("^(a)$", "more/b"), Duplicates::Skip),
        ["a.jpg | Skipped", "b.jpg", "more/b.jpg", "b.jpg"]
    );
    // c stays because b is there, so a can't have c's name.
    let files =
        [("a.jpg", "c"), ("b.jpg", "b"), ("c.jpg", "b")].map(|(n, t)| file(n, &[("title", t)]));
    assert_eq!(
        show(&files, &Way::Pattern("%title%".into()), Duplicates::Skip),
        ["a.jpg | Skipped", "b.jpg", "c.jpg | Skipped"]
    );
}

#[test]
fn ten_thousand_files_that_want_one_name() {
    let files: Vec<File> = (0..10_000)
        .map(|n| file(&format!("{n}.jpg"), &[]))
        .collect();
    let clock = std::time::Instant::now();
    let rows = new_names(
        &files,
        &regex(".*", "x"),
        Duplicates::Number,
        Rules::EVERYWHERE,
        &nobody(),
    )
    .unwrap();
    assert_eq!(rows[9_999].name, "x 10000.jpg");
    assert!(
        clock.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        clock.elapsed()
    );
}

#[test]
fn text_is_added_and_files_are_numbered() {
    let files = [file("a.jpg", &[]), file("b", &[]), file(".hidden", &[])];
    let add = |text: &str, after| Way::Add {
        text: text.into(),
        after,
    };
    assert_eq!(
        show(&files[..2], &add("100% ", false), Duplicates::Number),
        ["100% a.jpg", "100% b"]
    );
    assert_eq!(
        show(&files[..2], &add(" [x]", true), Duplicates::Number),
        ["a [x].jpg", "b [x]"]
    );
    assert_eq!(
        show(&files, &add("", true), Duplicates::Number),
        ["a.jpg", "b", ".hidden"]
    );
    let number = |name: &str, start, digits| Way::Number {
        name: name.into(),
        start,
        digits,
    };
    assert_eq!(
        show(&files[..2], &number("Iceland ", 9, 2), Duplicates::Number),
        ["Iceland 09.jpg", "Iceland 10"]
    );
    // Exactly what was typed: nobody asked for a space (the owner, 2026-12-29).
    assert_eq!(
        show(&files[..2], &number("spice", 1, 4), Duplicates::Number),
        ["spice0001.jpg", "spice0002"]
    );
    assert_eq!(
        show(&files[..2], &number("spice_", 1, 4), Duplicates::Number),
        ["spice_0001.jpg", "spice_0002"]
    );
    assert_eq!(
        show(&files[..2], &number("", 1, 3), Duplicates::Number),
        ["001.jpg", "002"]
    );
}

/// A Live Photo's film and its photo, and RAW with its JPEG, never part.
#[test]
fn what_belongs_together_keeps_one_name() {
    let on = |name: &str| file(name, &[("date", "2026-06-14")]);
    let files = [
        "IMG_1.HEIC",
        "IMG_2.HEIC",
        "IMG_2.MOV",
        "DSC_3.ARW",
        "dsc_3.jpg",
    ]
    .map(on);
    let way = Way::Pattern("%date%".into());
    assert_eq!(
        show(&files, &way, Duplicates::Number),
        [
            "2026-06-14.HEIC",
            "2026-06-14 2.HEIC | Numbered",
            "2026-06-14 2.MOV | Numbered",
            "2026-06-14 3.ARW | Numbered",
            "2026-06-14 3.jpg | Numbered",
        ]
    );
    assert_eq!(
        show(&files, &way, Duplicates::Skip)[1..3],
        ["IMG_2.HEIC | Skipped", "IMG_2.MOV | Skipped"]
    );
}

/// The film doesn't know when the photo was taken, and counts as one with it. A long name is cut for both at the same place.
#[test]
fn a_film_goes_by_its_photo() {
    let files = [
        file("IMG_1.MOV", &[]),
        file("IMG_1.HEIC", &[("date", "2026-06-14")]),
        file("IMG_2.HEIC", &[("date", "2026-06-15")]),
    ];
    let names = |text: &str| show(&files, &Way::Pattern(text.into()), Duplicates::Number);
    assert_eq!(
        names("%date% %counter%"),
        ["2026-06-14 1.MOV", "2026-06-14 1.HEIC", "2026-06-15 2.HEIC"]
    );
    let long = |name: &str| file(name, &[("title", &"x".repeat(400))]);
    for pattern in ["%title%", "%title%%title%"] {
        let files = [long("a.HEIC"), long("a.MOV"), long("b.HEIC"), long("b.MOV")];
        let rows = new_names(
            &files,
            &Way::Pattern(pattern.into()),
            Duplicates::Number,
            Rules::MAC,
            &nobody(),
        )
        .unwrap();
        let stems: Vec<&str> = rows.iter().map(|r| split(&r.name).0).collect();
        assert!(
            stems[0] == stems[1] && stems[2] == stems[3] && stems[0] != stems[2],
            "{stems:?}"
        );
        assert_eq!(rows.iter().map(|r| r.name.len()).max(), Some(255));
    }
}

/// Two files that don't belong together never look as if they did, whoever was there first.
#[test]
fn no_photo_gets_the_film_of_another() {
    let on = |name: &str| file(name, &[("date", "2026-06-14")]);
    let way = Way::Pattern("%date%".into());
    assert_eq!(
        show(
            &["IMG_1.HEIC", "IMG_9.MOV"].map(on),
            &way,
            Duplicates::Number
        ),
        ["2026-06-14.HEIC", "2026-06-14 2.MOV | Numbered"]
    );
    let names = |there: &Taken| {
        let rows = new_names(
            &[on("IMG_1.HEIC")],
            &way,
            Duplicates::Number,
            Rules::MAC,
            there,
        );
        rows.unwrap()[0].name.clone()
    };
    let mut there = Taken::default();
    there.add("/Music", "2026-06-14", true);
    assert_eq!(
        names(&there),
        "2026-06-14.HEIC",
        "a folder may have that name"
    );
    there.add("/Music", "2026-06-14.mov", false);
    assert_eq!(names(&there), "2026-06-14 2.HEIC");
}

/// A folder has no ending, and nothing in common with a photo of its name.
#[test]
fn folders_get_new_names_too() {
    let mut files = ["Trip 1.2", "Trip 1.jpg", "Trip 1"].map(|n| file(n, &[("title", "x")]));
    files[0].is_folder = true;
    files[2].is_folder = true;
    assert_eq!(
        show(&files, &text("Trip", "Way"), Duplicates::Number),
        ["Way 1.2", "Way 1.jpg", "Way 1"]
    );
    assert_eq!(
        show(&files, &regex(".*", "x"), Duplicates::Number),
        ["x", "x.jpg", "x 2 | Numbered"]
    );
}

/// Letters can be written in two ways, and a Mac's older files have them in the way that no keyboard types.
#[test]
fn a_letter_is_the_same_however_it_is_written() {
    let one = |name: &str, way: &Way| {
        show(&[file(&composed(name), &[])], way, Duplicates::Number)[0].clone()
    };
    assert_eq!(one("Cafe\u{301}.jpg", &text("é", "e")), "Cafe.jpg");
    assert_eq!(one("Café.jpg", &text("e\u{301}", "e")), "Cafe.jpg");
    assert_eq!(one("Café.jpg", &regex("e\u{301}$", "e")), "Cafe.jpg");
    let mut there = Taken::default();
    there.add("/Music", "Cafe\u{301}.JPG", false);
    let way = Way::Pattern("Café".into());
    let rows = new_names(
        &[file("a.jpg", &[])],
        &way,
        Duplicates::Number,
        Rules::LINUX,
        &there,
    )
    .unwrap();
    assert_eq!(rows[0].name, "Café 2.jpg");
}

/// Hebrew and Arabic keep the order in which they're read. Which way it's drawn is for the screen.
#[test]
fn right_to_left_text_stays_in_its_order() {
    let song = |artist, title| {
        file(
            "a.mp3",
            &[
                ("artist", artist),
                ("title", title),
                ("track", "3"),
                ("album", "Live"),
            ],
        )
    };
    let name = |f: File| {
        show(
            &[f],
            &Way::Pattern("%artist%/%album%/$num(%track%,2) %title%".into()),
            Duplicates::Number,
        )[0]
        .clone()
    };
    assert_eq!(
        name(song("עידן רייכל", "ממעמקים")),
        "עידן רייכל/Live/03 ממעמקים.mp3"
    );
    assert_eq!(
        name(song("فيروز", "نسّم علينا الهوى")),
        "فيروز/Live/03 نسّم علينا الهوى.mp3"
    );
    let files = [file("שיר ישן 1.mp3", &[])];
    assert_eq!(
        show(&files, &text("ישן *", "חדש *"), Duplicates::Number),
        ["שיר חדש 1.mp3"]
    );
    assert_eq!(
        show(
            &files,
            &regex(r"(\w+) (\w+) (\d)", "$3 $1"),
            Duplicates::Number
        ),
        ["1 שיר.mp3"]
    );
}

/// What's in a tag is text and nothing else, whatever it looks like.
#[test]
fn a_tag_is_never_a_command() {
    let nasty = [
        "%artist%",
        "$upper(x)",
        "$1",
        "${1}",
        "[",
        "]",
        "'",
        "%",
        "\\1",
        "(?i)",
        "*",
        "../../../x",
        "/etc/passwd",
        "..\\..\\x",
        "a/b/c",
        ".",
        "..",
        "~",
        "",
        "\0",
        "\u{202e}gpj.exe",
        "\r\n",
        "CON",
        "<script>alert(1)</script>",
        "'; DROP TABLE x;--",
        "$(rm -rf ~)",
        "`id`",
        "-rf",
    ];
    for tag in nasty {
        let files = [
            file("IMG (1).jpg", &[("title", tag), ("artist", "NEVER")]),
            file("b.jpg", &[("title", "x")]),
        ];
        for way in [
            Way::Pattern("%title%".into()),
            Way::Pattern("Music/%title%/%name%".into()),
            Way::Pattern("[%title%]$if2(%title%,y)$replace(%title%,a,%title%)".into()),
            regex("(IMG)", "%title%$1"),
            regex("%title%", "found"),
            text("IMG*", "%title%*"),
            text("%title%", "found"),
        ] {
            let rows = new_names(
                &files,
                &way,
                Duplicates::Number,
                Rules::EVERYWHERE,
                &nobody(),
            )
            .unwrap();
            for row in &rows {
                let typed = if way == Way::Pattern("Music/%title%/%name%".into()) {
                    2
                } else {
                    0
                };
                assert!(row.folders.len() <= typed, "{tag:?} {way:?} {row:?}");
                for part in row.folders.iter().chain([&row.name]) {
                    let bad = |c: char| c.is_control() || "/\\:*?<>|\"\u{202e}".contains(c);
                    assert!(
                        !part.contains(bad) && !part.starts_with('.') && !part.is_empty(),
                        "{tag:?} {row:?}"
                    );
                    assert!(!part.contains("NEVER"), "{tag:?} was read as a pattern");
                }
                assert!(row.name.ends_with(".jpg"));
            }
        }
    }
}

/// A pattern that somebody pasted, or a title as long as a book, never keeps anybody waiting.
#[test]
fn nothing_takes_forever() {
    let clock = std::time::Instant::now();
    let book = "a".repeat(100_000);
    let files: Vec<File> = (0..200)
        .map(|n| file(&format!("{}{n}.jpg", "a".repeat(200)), &[("title", &book)]))
        .collect();
    for way in [
        regex("(a*)*$", "x$1"),
        regex("(a|aa)+$", "%title%"),
        regex("(.*)(.*)(.*)(.*)(.*)b", "x"),
        Way::Pattern("%title%%title%$upper(%title%)".into()),
        text("*a*a*a*a*a*b", "*"),
    ] {
        assert!(new_names(
            &files,
            &way,
            Duplicates::Number,
            Rules::EVERYWHERE,
            &nobody()
        )
        .is_ok());
    }
    // One that would take gigabytes is refused.
    let says = new_names(
        &files,
        &regex("((a{100}){100}){100}", ""),
        Duplicates::Number,
        Rules::MAC,
        &nobody(),
    );
    assert!(says.is_err());
    assert!(parse(&"[".repeat(100_000)).is_err() && parse(&"$if(".repeat(100_000)).is_err());
    assert!(
        clock.elapsed() < std::time::Duration::from_secs(20),
        "{:?}",
        clock.elapsed()
    );
}

/// Nothing is missing in a file that nobody could look into, and it gets no name from half of what it has.
#[test]
fn a_file_that_nobody_has_read_stays() {
    let mut files = music()[..1].to_vec();
    for (why, word) in [
        (Unread::Reading, "Reading"),
        (Unread::Cloud, "In the cloud"),
        (Unread::Failed, "Can't be read"),
    ] {
        files[0].unread = Some(why);
        let one = |way: Way| show(&files, &way, Duplicates::Number)[0].clone();
        assert_eq!(
            one(Way::Pattern("[%disc%-]x".into())),
            format!("01 track 1 (final).mp3 | {word}")
        );
        assert_eq!(
            one(regex("track", "[%artist%]")),
            format!("01 track 1 (final).mp3 | {word}")
        );
        assert_eq!(
            one(text("%artist%", "x")),
            format!("01 track 1 (final).mp3 | {word}")
        );
        assert_eq!(
            one(Way::Pattern("x %name%".into())),
            "x 01 track 1 (final).mp3",
            "nobody has to look into it"
        );
    }
    let asks = |way: Way| way.fields().join(",");
    assert_eq!(
        asks(Way::Pattern(
            "[%Artist%/]$if(%year%,%title%,%artist%)".into()
        )),
        "artist,year,title"
    );
    assert_eq!(asks(text("100% of %album% ", "%title%")), "title,album");
}

/// Names of files that aren't among these are taken. One of these files' own is free if that file gets another.
#[test]
fn names_that_are_there_already_are_taken() {
    let files = ["a.jpg", "b.jpg", "c.jpg"].map(|n| file(n, &[]));
    let mut there = Taken::default();
    for name in ["x 2.jpg", "X.jpg"] {
        there.add("/Music", name, false);
    }
    let names = |way: &Way| {
        let rows = new_names(&files, way, Duplicates::Number, Rules::MAC, &there).unwrap();
        rows.into_iter().map(|r| r.name).collect::<Vec<_>>()
    };
    assert_eq!(names(&regex("^a$", "X")), ["X 3.jpg", "b.jpg", "c.jpg"]);
    assert_eq!(
        names(&regex("^a$", "b")),
        ["b 2.jpg", "b.jpg", "c.jpg"],
        "b stays, so its name is taken"
    );
    assert_eq!(
        names(&regex("^a$|^b$", "$if2($3,c)")),
        ["c 2.jpg", "c 3.jpg", "c.jpg"].map(String::from)
    );
    // Two change places, and case alone is no clash with oneself.
    let swap = [
        file("a.jpg", &[("title", "b")]),
        file("b.jpg", &[("title", "a")]),
    ];
    let rows = new_names(
        &swap,
        &Way::Pattern("%title%".into()),
        Duplicates::Skip,
        Rules::MAC,
        &there,
    )
    .unwrap();
    assert_eq!(
        rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["b.jpg", "a.jpg"]
    );
    let rows = new_names(
        &files,
        &Way::Pattern("$upper(%name%)".into()),
        Duplicates::Skip,
        Rules::MAC,
        &there,
    )
    .unwrap();
    assert!(rows.iter().all(|r| r.mark.is_none()), "{rows:?}");
}

#[test]
fn what_makes_no_sense_yet_is_said() {
    let says = |way: Way| {
        new_names(&music(), &way, Duplicates::Number, Rules::MAC, &nobody()).unwrap_err()
    };
    assert_eq!(
        says(Way::Pattern("[%title%".into())),
        "There's a [ without its ]."
    );
    assert_eq!(says(regex("(", "")), "There's a ( without its ).");
    assert_eq!(says(regex("a", "$nmu(1)")), "Blaze doesn't know $nmu.");
    let empty = show(
        &music()[..1],
        &Way::Pattern("[%disc%]".into()),
        Duplicates::Number,
    );
    assert_eq!(empty, ["01 track 1 (final).mp3 | Empty"]);
    assert_eq!(
        says(Way::Pattern("%titel%".into())),
        "Blaze doesn't know %titel%."
    );
    assert_eq!(says(regex("track", "%nr%")), "Blaze doesn't know %nr%.");
}

proptest! {
    /// Whatever is typed: every file has a row, no two end up under one name, and nobody gets a name that's there already.
    #[test]
    fn no_two_files_get_one_name(
        names in prop::collection::hash_set("[a-cA-C]{1,2}(\\.jpg|\\.mov)", 1..12),
        titles in prop::collection::vec("[a-c/ .]{0,3}", 12),
        with in "(%title%|%name%|/|a|\\$1| |\\[%title%\\]){0,4}",
        find in prop::sample::select(vec!["(a)", ".*", "^(b)", "(?i)c$", "a|(b)"]),
        pattern in any::<bool>(),
        skip in any::<bool>(),
    ) {
        // As a Mac's disk has them: no two that differ in their letters' case alone.
        let mut seen = HashSet::new();
        let names: Vec<_> = names.into_iter().filter(|n| seen.insert(n.to_lowercase())).collect();
        let files: Vec<File> = names.iter().zip(&titles).map(|(n, t)| match t.is_empty() {
            true => file(n, &[]),
            false => file(n, &[("title", t)]),
        }).collect();
        let others = ["b.jpg", "a 2.jpg", "aa.mov"];
        let mut there = Taken::default();
        others.iter().for_each(|n| there.add("/Music", n, false));
        let way = if pattern { Way::Pattern(with) } else { regex(find, &with) };
        let duplicates = if skip { Duplicates::Skip } else { Duplicates::Number };
        let Ok(rows) = new_names(&files, &way, duplicates, Rules::EVERYWHERE, &there) else { return Ok(()) };
        prop_assert_eq!(rows.len(), files.len());
        let mut all = HashSet::new();
        for (row, file) in rows.iter().zip(&files) {
            let id = [&row.folders[..], std::slice::from_ref(&row.name)].concat().join("/").to_lowercase();
            prop_assert!(all.insert(id.clone()), "{id} twice: {rows:?}");
            prop_assert!(!row.changes(file) || seen.contains(&id) || !others.contains(&id.as_str()), "{id} is there");
            prop_assert_eq!(split(&row.name).1, split(&file.name).1);
        }
    }
}

fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.name.as_str()).collect()
}

fn with(files: &[File], way: &Way, extras: Extras) -> Result<Vec<Row>, String> {
    new_names(files, way, extras, Rules::WINDOWS, &Taken::default())
}

/// "For instance, to homogenize jpeg -> jpg" (the owner, 2026-12-29). By itself, or with any of the four ways. A name that's nobody's business stays letter
/// for letter, and two files never come out the same.
#[test]
fn endings_get_one_spelling() {
    let same = Way::Add {
        text: String::new(),
        after: true,
    };
    let all = |names: &[&str], endings| {
        let files: Vec<File> = names.iter().map(|n| file(n, &[])).collect();
        let extras = Extras {
            endings,
            ..Default::default()
        };
        with(&files, &same, extras).unwrap()
    };
    let old = [
        " a.JPEG",
        "b.jpeg",
        "c.JPG",
        "d.Tiff",
        "e.jfif",
        "f.PNG",
        "README",
        "g.tar.GZ",
        "h.v2.mpeg",
    ];
    assert_eq!(names(&all(&old, Endings::Keep)), old);
    let small = [
        " a.jpeg",
        "b.jpeg",
        "c.jpg",
        "d.tiff",
        "e.jfif",
        "f.png",
        "README",
        "g.tar.gz",
        "h.v2.mpeg",
    ];
    assert_eq!(names(&all(&old, Endings::Lower)), small);
    let common = [
        " a.jpg", "b.jpg", "c.jpg", "d.tif", "e.jpg", "f.png", "README", "g.tar.gz", "h.v2.mpg",
    ];
    assert_eq!(names(&all(&old, Endings::Common)), common);
    // Two pictures with one name: the one that's right already keeps it.
    for old in [["x.jpeg", "x.jpg"], ["x.jpg", "x.JPEG"]] {
        let rows = all(&old, Endings::Common);
        assert_eq!(names(&rows), old);
        let marks: Vec<_> = rows.iter().filter_map(|r| r.mark.as_ref()).collect();
        assert_eq!(marks.len(), 1);
        assert!(marks[0].word().to_lowercase() == "still .jpeg" && !marks[0].stays());
    }
    let rows = all(&["x.jpe", "x.jpeg"], Endings::Common);
    assert_eq!(names(&rows), ["x.jpg", "x.jpeg"]);
    // A photo's RAW file has the right one already, and isn't in the way.
    let rows = all(&["y.cr2", "y.jpeg", "y.mov"], Endings::Common);
    assert_eq!(names(&rows), ["y.cr2", "y.jpg", "y.mov"]);
    assert!(rows.iter().all(|r| r.mark.is_none()));
    // With another way: both happen.
    let files = [file("IMG_1.JPEG", &[]), file("scan.JPEG", &[])];
    let extras = Extras {
        endings: Endings::Common,
        ..Default::default()
    };
    let rows = with(&files, &text("IMG", "Trip"), extras).unwrap();
    assert_eq!(names(&rows), ["Trip_1.jpg", "scan.jpg"]);
}

#[test]
fn capitals_are_an_option_of_their_own() {
    let files = [file("don't STOP_the ÉTÉ (straße) 2nd.JPG", &[])];
    let same = Way::Add {
        text: String::new(),
        after: true,
    };
    for (capitals, name) in [
        (Capitals::Keep, "don't STOP_the ÉTÉ (straße) 2nd.JPG"),
        (Capitals::Lower, "don't stop_the été (straße) 2nd.JPG"),
        (Capitals::Upper, "DON'T STOP_THE ÉTÉ (STRASSE) 2ND.JPG"),
        (Capitals::Words, "Don't Stop_The Été (Straße) 2nd.JPG"),
        (Capitals::First, "Don't stop_the été (straße) 2nd.JPG"),
    ] {
        let extras = Extras {
            capitals,
            ..Default::default()
        };
        assert_eq!(names(&with(&files, &same, extras).unwrap()), [name]);
        let rows = with(&files, &text("2nd", "third"), extras).unwrap();
        let ending = rows[0].name.to_lowercase();
        assert!(ending.ends_with("third.jpg"), "{ending}");
    }
}

/// The folders that a pattern makes are written like the names in them (Dom asked, 2026-12-30).
#[test]
fn capitals_count_for_folders_too() {
    let extras = Extras {
        capitals: Capitals::Lower,
        ..Default::default()
    };
    let way = Way::Pattern("%artist%/%title%".into());
    let rows = with(&music()[..1], &way, extras).unwrap();
    assert_eq!(rows[0].folders, ["the paper lanterns"]);
    assert_eq!(rows[0].name, "low tide.mp3");
}

/// What the owner tried: they see now what each part finds, and where it goes.
#[test]
fn whats_found_is_known_in_both_names() {
    let files = [
        file("holiday photos 12.jpg", &[]),
        file("no number.jpg", &[]),
        file(" été 7.jpg", &[]),
    ];
    let shown = |spots: &[Spot], name: &str| -> Vec<(usize, String)> {
        spots
            .iter()
            .map(|s| (s.group, name[s.at.clone()].to_string()))
            .collect()
    };
    let rows = with(
        &files,
        &regex(r"(\w+).* (\d+)", "trip-$1 $upper($2)"),
        Extras::default(),
    );
    let rows = rows.unwrap();
    assert_eq!(
        names(&rows),
        ["trip-holiday 12.jpg", "no number.jpg", "trip-été 7.jpg"]
    );
    let is = |parts: [(usize, &str); 3]| parts.map(|(n, t)| (n, t.to_string())).to_vec();
    assert_eq!(
        shown(&rows[0].found, &files[0].name),
        is([(0, "holiday photos 12"), (1, "holiday"), (2, "12")])
    );
    assert_eq!(
        shown(&rows[0].placed, &rows[0].name),
        is([(0, "trip-holiday 12"), (1, "holiday"), (2, "12")])
    );
    assert!(rows[1].found.is_empty() && rows[1].placed.is_empty());
    assert_eq!(
        shown(&rows[2].placed, &rows[2].name),
        is([(0, "trip-été 7"), (1, "été"), (2, "7")])
    );
    // Several in one name, and plain text with a star.
    let rows = with(&files[..1], &text("h*o", "[*]"), Extras::default());
    assert!(rows.is_err() || !rows.unwrap()[0].found.is_empty());
    let rows = with(&files[..1], &regex("o", "0"), Extras::default()).unwrap();
    assert_eq!(shown(&rows[0].found, &files[0].name).len(), 3);
    assert_eq!(rows[0].placed.len(), 3);
}

/// `\1` is `$1` when Find has a ( ) for it. Everywhere else a backslash makes a folder, as on Windows.
#[test]
fn a_backslash_with_a_number() {
    let files = [file("a-2026.jpg", &[("artist", "ABBA")])];
    let one = |way: Way| {
        let rows = with(&files, &way, Extras::default())?;
        let row = &rows[0];
        Ok::<_, String>([row.folders.join("/"), row.name.clone()].join("|"))
    };
    let find = r"(\w)-(\d+)";
    assert_eq!(one(regex(find, r"\2 \1")).unwrap(), "|2026 a.jpg");
    assert_eq!(one(regex(find, r"\2\$1")).unwrap(), "2026|a.jpg");
    assert_eq!(
        one(regex(find, r"x'\'1")).unwrap(),
        "|x-1.jpg",
        "a quoted one"
    );
    let why = one(regex(r"(\d+)", r"%artist%\2026")).unwrap_err();
    assert_eq!(
        why,
        r"Find has only one ( ), so there's no \2. For a folder, write a / before the 2."
    );
    assert!(one(regex("a", r"\1"))
        .unwrap_err()
        .starts_with("Find has no ( )"));
    // Found by Fabio: it said that Find has no ( ), and it had one without its other half.
    let why = one(regex(r"(IMG_(\d+)", r"$2-\1")).unwrap_err();
    assert_eq!(why, "There's a ( without its ).");
    assert_eq!(
        one(regex(r"-(\d+)", "/2026/$1")).unwrap(),
        "a/2026|2026.jpg"
    );
    assert_eq!(
        one(Way::Pattern(r"%artist%\2026 x".into())).unwrap(),
        "ABBA|2026 x.jpg"
    );
}

proptest! {
    /// Whatever is typed, chosen and there already: the coloured parts are whole letters inside their names, and no two files come out the same.
    #[test]
    fn colours_are_never_outside_a_name(
        names in prop::collection::hash_set("[aéß .(]{1,6}[.](jpg|JPG|jpeg|JPEG|tiff)", 1..8),
        find in "(\\(a\\)|\\(.\\)|[aé.]|.*|\\(ß\\)\\?){1,3}",
        put in prop::collection::vec(prop::sample::select(vec!["$1", r"\1", r"$upper($1)", "x", "/", "[$2]", r"\"]), 0..5),
        capitals in 0usize..5,
        endings in 0usize..3,
    ) {
        let names: HashSet<String> = names.into_iter().map(|n| composed(&n)).collect();
        // A disk that doesn't tell capitals apart can't have both.
        let mut seen = HashSet::new();
        let files: Vec<File> = names.iter().filter(|n| seen.insert(n.to_lowercase())).map(|n| file(n, &[])).collect();
        let extras = Extras {
            capitals: Capitals::ALL[capitals],
            endings: Endings::ALL[endings],
            ..Default::default()
        };
        if let Ok(rows) = with(&files, &regex(&find, &put.concat()), extras) {
            let mut after = HashSet::new();
            for (row, file) in rows.iter().zip(&files) {
                for s in &row.found {
                    prop_assert!(file.name.get(s.at.clone()).is_some(), "{:?}", row);
                }
                for s in &row.placed {
                    prop_assert!(row.name.get(s.at.clone()).is_some(), "{:?}", row);
                }
                let whole = [row.folders.join("/"), row.name.clone()].join("/").to_lowercase();
                prop_assert!(after.insert(whole), "twice: {:?}", row);
            }
        }
    }
}
