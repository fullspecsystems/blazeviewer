//! Any bytes at all: nothing panics, nothing grows past the limits, and whatever opens can be
//! drawn. The fuzz targets in `fuzz/` look for the same with coverage to guide them.

use blaze_ansi::{open, sauce, xbin_header, Format, Limits, Look, Playback};
use proptest::prelude::*;

const FORMATS: [Format; 6] = [
    Format::Ansi,
    Format::Ice,
    Format::Text,
    Format::Diz,
    Format::Bin,
    Format::Xbin,
];

/// Small limits, so that the ways out at a limit are taken often.
const SMALL: Limits = Limits {
    max_cells: 6_000,
    max_columns: 300,
};

/// What a scene file is made of, in pieces that reach further than plain noise does.
fn piece() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..40),
        // A code with numbers, of the kinds the player knows and some it doesn't.
        (
            proptest::collection::vec(0u16..400, 0..6),
            prop::sample::select(b"ABCDHfJKmsuthlnpqr@~".to_vec()),
            any::<bool>(),
        )
            .prop_map(|(numbers, command, private)| {
                let numbers: Vec<String> = numbers.iter().map(u16::to_string).collect();
                let mark = if private { "?" } else { "" };
                let mut code = format!("\x1b[{mark}{}", numbers.join(";")).into_bytes();
                code.push(command);
                code
            }),
        Just(b"\r\n".to_vec()),
        Just(b"\n".to_vec()),
        Just(b"\t\x08\x07\x1a".to_vec()),
        Just("┌─é".as_bytes().to_vec()),
        // The start of an XBIN, with any size, font height and flags.
        (any::<u16>(), any::<u16>(), any::<u8>(), any::<u8>())
            .prop_map(|(w, h, font, flags)| xbin_header(w % 400, h % 400, font, flags)),
        // A record, with any kind, numbers and flags, and sometimes a comment block before it.
        (
            any::<u8>(),
            any::<u8>(),
            any::<[u16; 2]>(),
            any::<u8>(),
            0u8..4
        )
            .prop_map(|(data_type, file_type, tinfo, flags, lines)| {
                let mut record = sauce::record(data_type % 8, file_type, tinfo, flags, "IBM VGA50");
                record[104] = lines;
                let mut tail = b"\x1aCOMNT".to_vec();
                tail.extend(vec![b'c'; 64 * (lines as usize % 3)]);
                tail.extend(record);
                tail
            }),
    ]
}

fn file() -> impl Strategy<Value = Vec<u8>> {
    proptest::collection::vec(piece(), 0..12).prop_map(|pieces| pieces.concat())
}

fn check(bytes: &[u8], limits: &Limits) {
    for format in FORMATS {
        let Ok(art) = open(format, bytes, limits) else {
            continue;
        };
        let grid = &art.grid;
        assert!(grid.width() >= 1 && grid.height() >= 1);
        assert!(grid.width() <= limits.max_columns);
        assert!(grid.width() as usize * grid.height() as usize <= limits.max_cells);
        assert!((1..=32).contains(&art.font.height()));
        let _ = grid.text();
        for look in [
            art.look(),
            Look {
                nine: true,
                dos_aspect: true,
                ice: true,
                blink_off: true,
            },
        ] {
            let (width, height) = art.size(look);
            assert!(width >= 8 && height >= 1);
            // The whole, small, and a corner at the font's own size.
            let size = art.size_within(look, (64, 64));
            let small = art.draw(look, [0.0, 0.0, 1.0, 1.0], size).unwrap();
            assert_eq!(small.len(), (size.0 * size.1 * 4) as usize);
            let (w, h) = art.native_size(look);
            let corner = [
                0.0,
                0.0,
                16f64.min(w as f64) / w as f64,
                8f64.min(h as f64) / h as f64,
            ];
            let tile = art.draw(look, corner, (16.min(w), 8.min(h))).unwrap();
            assert_eq!(tile.len(), (16.min(w) * 8.min(h) * 4) as usize);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]

    #[test]
    fn any_bytes_open_within_the_limits_or_not_at_all(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
        check(&bytes, &SMALL);
    }

    #[test]
    fn files_made_of_real_pieces_stay_within_the_limits(bytes in file()) {
        check(&bytes, &SMALL);
        check(&bytes, &Limits::default());
    }

    /// Whatever the file and however many bytes at a time, playing ends in the picture that
    /// playing at once gives.
    #[test]
    fn playing_in_pieces_ends_in_the_whole(bytes in file(), step in 1usize..40, format in 0usize..4) {
        let format = FORMATS[format];
        let whole = open(format, &bytes, &SMALL);
        let playback = Playback::new(format, &bytes, &SMALL);
        let played = whole.as_ref().is_ok_and(|art| art.kind == blaze_ansi::Kind::Ansi);
        prop_assert_eq!(playback.is_some(), played);
        if let (Some(mut playback), Ok(whole)) = (playback, whole) {
            let mut rounds = 0;
            while playback.advance(step) {
                rounds += 1;
                prop_assert!(rounds <= bytes.len() + 1);
                prop_assert!(playback.so_far().grid.height() >= 1);
            }
            prop_assert_eq!(&playback.so_far().grid, &whole.grid);
            prop_assert_eq!(playback.so_far().ice, whole.ice);
            prop_assert_eq!(playback.so_far().cut_short, whole.cut_short);
        }
    }

    /// The record is found or it isn't, and either way the artwork ends inside the file.
    #[test]
    fn the_artwork_ends_inside_the_file(bytes in file()) {
        let (record, end) = sauce::find(&bytes);
        prop_assert!(end <= bytes.len());
        if let Some(record) = record {
            prop_assert!(end + 128 <= bytes.len());
            prop_assert!(record.comments.len() <= 255);
            prop_assert!(record.title.chars().count() <= 35);
        }
    }
}
