use super::*;
use proptest::prelude::*;

fn of(sample: &[u8]) -> Option<Encoding> {
    match sniff(sample, true) {
        Sniffed::Text(encoding, _) => Some(encoding),
        _ => None,
    }
}

fn written(encoding: Encoding, text: &str) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        Encoding::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        Encoding::Cp437 => text
            .chars()
            .map(|c| match c.is_ascii() {
                true => c as u8,
                false => 0x80 + DOS.chars().position(|d| d == c).unwrap() as u8,
            })
            .collect(),
        _ => {
            let (bytes, _, lost) = encoding.table().unwrap().encode(text);
            assert!(!lost, "{encoding:?} {text}");
            bytes.into_owned()
        }
    }
}

const SAMPLES: &[(Encoding, &str)] = &[
    (
        Encoding::Utf8,
        "Café, naïve, “quotes”, €5, Ærøskøbing\nשלום, 日本語\n",
    ),
    (
        Encoding::Utf16Le,
        "Café, naïve, “quotes”, €5, Ærøskøbing\nSecond line\n",
    ),
    (
        Encoding::Utf16Be,
        "Café, naïve, “quotes”, €5, Ærøskøbing\nSecond line\n",
    ),
    (
        Encoding::Windows1252,
        "Café, naïve, “quotes”, €5, Ærøskøbing\nSecond line\n",
    ),
    (
        Encoding::Windows1252,
        "Don’t panic. It’s only a test – nothing more.\r\n",
    ),
    (
        Encoding::Windows1252,
        "Grüße aus Köln, schöne Straße, große Äpfel und Öl für Übermut.\r\n",
    ),
    (
        Encoding::Windows1252,
        "Mañana será otro día. ¿Qué tal? ¡Adiós, señor!\r\n",
    ),
    (
        Encoding::MacRoman,
        "Café, naïve, “quotes”, €5, Ærøskøbing\rSecond line\r",
    ),
    (
        Encoding::MacRoman,
        "Don’t panic. It’s only a test – nothing more.\r",
    ),
    (
        Encoding::MacRoman,
        "Grüße aus Köln, schöne Straße, große Äpfel und Öl für Übermut.\r",
    ),
    (
        Encoding::MacRoman,
        "L’été dernier, à la fenêtre, nous avons déjeuné près de la forêt.\r",
    ),
    (
        Encoding::Cp437,
        "╔═══════╗\r\n║ ░▒▓█ ║ Café ½ ñ\r\n╚═══════╝\r\n",
    ),
    (
        Encoding::Cp437,
        "Grüße aus Köln, schöne Straße, große Äpfel und Öl für Übermut.\r\n",
    ),
    (
        Encoding::ShiftJis,
        "日本語テキスト。\r\nこんにちは、世界。\r\n",
    ),
    (
        Encoding::ShiftJis,
        "ｶﾀｶﾅと漢字が混ざった文章です。長い文章を書くのは難しい。\r\n",
    ),
    (
        Encoding::EucJp,
        "日本語のテキストです。こんにちは、世界。今日は良い天気ですね。\n",
    ),
    (
        Encoding::Gb18030,
        "这是一个简体中文的文本文件。你好，世界！今天天气很好，我们去公园吧。\n",
    ),
    (
        Encoding::Big5,
        "這是一個繁體中文的文字檔案。你好，世界！今天天氣很好，我們去公園吧。\n",
    ),
    (
        Encoding::EucKr,
        "이것은 한국어 텍스트 파일입니다. 안녕하세요, 세계! 오늘 날씨가 좋네요.\n",
    ),
    (
        Encoding::Windows1251,
        "Это обычный текстовый файл на русском языке. Привет, мир! Сегодня хорошая погода.\r\n",
    ),
    (
        Encoding::Koi8R,
        "Это обычный текстовый файл на русском языке. Привет, мир! Сегодня хорошая погода.\n",
    ),
    (
        Encoding::Windows1253,
        "Αυτό είναι ένα απλό αρχείο κειμένου στα ελληνικά. Γεια σου, κόσμε!\r\n",
    ),
    (
        Encoding::Windows1250,
        "Příliš žluťoučký kůň úpěl ďábelské ódy. Dobrý den, světe, jak se máte?\r\n",
    ),
    (
        Encoding::Windows1255,
        "זהו קובץ טקסט רגיל בעברית. שלום עולם, מה שלומך היום? מזג האוויר יפה.\r\n",
    ),
];

#[test]
fn each_encoding_is_recognized_and_reads_right() {
    for (encoding, text) in SAMPLES {
        let bytes = written(*encoding, text);
        assert_eq!(of(&bytes), Some(*encoding), "{text}");
        assert_eq!(&encoding.decode(&bytes), text);
    }
}

#[test]
fn a_mark_at_the_beginning_isnt_part_of_the_text() {
    for (mark, encoding) in [
        ("\u{FEFF}".as_bytes().to_vec(), Encoding::Utf8),
        (vec![0xFF, 0xFE], Encoding::Utf16Le),
        (vec![0xFE, 0xFF], Encoding::Utf16Be),
    ] {
        let first = mark.len() as u64;
        let bytes = [mark, written(encoding, "日本語")].concat();
        assert_eq!(sniff(&bytes, true), Sniffed::Text(encoding, first));
    }
}

#[test]
fn what_isnt_text() {
    let mut noise = vec![0u8; 8192];
    let mut n = 1u32;
    for b in &mut noise {
        n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *b = (n >> 24) as u8;
    }
    assert_eq!(sniff(&noise, true), Sniffed::Binary);
    let without_zeros: Vec<u8> = noise.iter().map(|b| (*b).max(1)).collect();
    assert_eq!(sniff(&without_zeros, true), Sniffed::Binary);
    assert_eq!(
        sniff(&b"text\0with\0nuls\n".repeat(20), true),
        Sniffed::Binary
    );
    assert_eq!(sniff(b"%PDF-1.7\n...", true), Sniffed::Known(Known::Pdf));
}

#[test]
fn what_is_text_all_the_same() {
    assert_eq!(of(b""), Some(Encoding::Utf8));
    assert_eq!(of(&b"\n".repeat(500)), Some(Encoding::Utf8));
    assert_eq!(
        of(b"\x1b[32mINFO\x1b[0m ok\n\x1b[1;31mERROR\x1b[0m not ok\n"),
        Some(Encoding::Utf8)
    );
    // A DOS file ends with 1A.
    assert_eq!(of(b"the end\r\n\x1a"), Some(Encoding::Utf8));
    // Three broken bytes in an English text. In which encoding doesn't matter, as long as it shows.
    assert!(of(b"good line\nbad \xFF\xFE\xC3( bytes\ngood again\n").is_some());
    // Two in a text that's UTF-8 otherwise.
    let mut text = "schöne Grüße für alle Äpfel, größer und größer "
        .as_bytes()
        .to_vec();
    text.extend(b"\xFF\xFE");
    assert_eq!(of(&text), Some(Encoding::Utf8));
}

/// The sample ends in the middle of a sign, which isn't an error. At the end of the whole file it is one.
#[test]
fn a_sample_may_end_inside_a_sign() {
    let text = "日本語".as_bytes();
    assert_eq!(sniff(&text[..8], false), Sniffed::Text(Encoding::Utf8, 0));
}

#[test]
fn a_recording_isnt_typescript() {
    for (size, from) in [(188, 0), (188, 77), (192, 4), (204, 100)] {
        let bytes: Vec<u8> = (0..size * 8)
            .map(|i| {
                if i % size == from {
                    0x47
                } else {
                    (i * 31 % 251) as u8
                }
            })
            .collect();
        assert_eq!(
            sniff(&bytes, false),
            Sniffed::Known(Known::TransportStream),
            "{size} {from}"
        );
    }
    let code = b"const Greeting: string = 'G';\nexport default Greeting;\n".repeat(40);
    assert_eq!(of(&code), Some(Encoding::Utf8));
    assert_eq!(
        of(&b"G".repeat(4000)),
        Some(Encoding::Utf8),
        "a line of nothing but G"
    );
}

/// `PB_TEXT_CORPUS=~/code/blaze-text-corpus cargo test ... the_corpus -- --ignored`
#[test]
#[ignore = "needs the corpus"]
fn the_corpus() {
    let Some(dir) = std::env::var_os("PB_TEXT_CORPUS") else {
        return;
    };
    let dir = std::path::Path::new(&dir).join("text");
    for (file, want) in [
        ("encodings/utf8.txt", Some(Encoding::Utf8)),
        ("encodings/utf8-bom.txt", Some(Encoding::Utf8)),
        ("encodings/utf16le-bom.txt", Some(Encoding::Utf16Le)),
        ("encodings/utf16be-bom.txt", Some(Encoding::Utf16Be)),
        ("encodings/utf16le-nobom.txt", Some(Encoding::Utf16Le)),
        ("encodings/windows-1252.txt", Some(Encoding::Windows1252)),
        ("encodings/mac-roman.txt", Some(Encoding::MacRoman)),
        ("encodings/cp437.txt", Some(Encoding::Cp437)),
        ("encodings/shift-jis.txt", Some(Encoding::ShiftJis)),
        ("encodings/mixed-endings.txt", Some(Encoding::Utf8)),
        ("edge-cases/empty.txt", Some(Encoding::Utf8)),
        ("edge-cases/only-newlines.txt", Some(Encoding::Utf8)),
        ("edge-cases/nul-bytes.txt", None),
        ("edge-cases/binary-pretending.txt", None),
        ("edge-cases/bidi-and-invisible.txt", Some(Encoding::Utf8)),
        ("edge-cases/emoji-and-combining.txt", Some(Encoding::Utf8)),
        ("edge-cases/no-extension", Some(Encoding::Utf8)),
        ("edge-cases/log-with-ansi.log", Some(Encoding::Utf8)),
        ("code/app.ts", Some(Encoding::Utf8)),
    ] {
        assert_eq!(of(&std::fs::read(dir.join(file)).unwrap()), want, "{file}");
    }
    assert!(of(&std::fs::read(dir.join("encodings/invalid-utf8.txt")).unwrap()).is_some());
}

proptest! {
    /// Any bytes in any encoding: each byte belongs to one sign, and they're in order.
    #[test]
    fn every_byte_belongs_to_one_sign(bytes in prop::collection::vec(any::<u8>(), 0..200), which in 0..Encoding::ALL.len()) {
        let encoding = Encoding::ALL[which];
        let mut next = 0;
        let mut text = String::new();
        encoding.each(&bytes, |at, wide, sign| {
            assert_eq!(at, next);
            assert!(wide > 0 && !sign.is_empty());
            next = at + wide;
            text.push_str(sign);
        });
        prop_assert_eq!(next, bytes.len());
        prop_assert_eq!(text, encoding.decode(&bytes));
        let _ = sniff(&bytes, false);
    }

    /// What was written in an encoding reads the same again.
    #[test]
    fn utf8_and_utf16_read_as_written(text in "\\PC{0,60}") {
        for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be] {
            prop_assert_eq!(encoding.decode(&written(encoding, &text)), text.clone());
        }
    }
}
