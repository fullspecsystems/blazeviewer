//! Brother P-touch labels (`.lbx`): `lbx-render` lays them out as an SVG, and they're drawn like one.
//!
//! An `.lbx` is a ZIP, so like a 3MF it can only be routed by name.

use std::sync::{Arc, Mutex, PoisonError};

use chrono::{Datelike, Local, NaiveDateTime, Timelike};
use lbx_render::{Approximation, DateTime, Label, Missing, Mode, Source, SystemFonts, Warning};
use resvg::usvg;

use crate::{svg, DecodeError, DecodeRequest, DecodedImage, ModelInfo};

/// The codec name Details shows.
pub(crate) const CODEC: &str = "LBX";

/// Dots per inch when nothing asks for a size: what the finer P-touch printers print at. At the 96 an SVG has, a label
/// on 24 mm tape would be 90 pixels tall.
const NATURAL_DPI: f32 = 360.0;

/// Whether a file or archive entry called `name` is a label.
pub fn is_label(name: &str) -> bool {
    crate::ext_of(name) == "lbx"
}

/// A label's size on tape, and what isn't as P-touch Editor would have it. None of it is the label's own text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LabelInfo {
    pub width_mm: f64,
    pub height_mm: f64,
    /// Left out of the drawing, such as "frame".
    pub not_drawn: Vec<String>,
    /// Drawn, but not quite right, such as "dot pattern".
    pub approximate: Vec<String>,
    /// What the fonts here can't do, such as "Nimbus Sans instead of Helsinki".
    pub fonts: Vec<String>,
    /// It has a date that's set when it's printed, so it shows today's.
    pub shows_today: bool,
}

/// The moment a label shows whose date is set when it's printed. It stays the same all day: a label is drawn again when
/// someone zooms in, and the part drawn sharp has to show the same time as the rest.
fn moment() -> DateTime {
    static KEPT: Mutex<Option<NaiveDateTime>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let at = same_all_day(*kept, Local::now().naive_local());
    *kept = Some(at);
    DateTime {
        year: at.year(),
        month: at.month(),
        day: at.day(),
        hour: at.hour(),
        minute: at.minute(),
        second: at.second(),
    }
}

fn same_all_day(kept: Option<NaiveDateTime>, now: NaiveDateTime) -> NaiveDateTime {
    kept.filter(|k| k.date() == now.date()).unwrap_or(now)
}

impl LabelInfo {
    fn new(width_mm: f64, height_mm: f64, warnings: &[Warning]) -> Self {
        let mut info = LabelInfo {
            width_mm,
            height_mm,
            ..Default::default()
        };
        for w in warnings {
            let (list, text) = match w {
                Warning::NotDrawn(what) => (&mut info.not_drawn, missing(what)),
                Warning::Approximate(what) => (&mut info.approximate, approximation(what)),
                // Nobody chose this one. It's what P-touch Editor sets the digits under a barcode in.
                Warning::FontReplaced { wanted, used } if wanted.starts_with("BR-OCR") => {
                    (&mut info.fonts, format!("{used} for the barcode's digits"))
                }
                Warning::FontReplaced { wanted, used } => {
                    (&mut info.fonts, format!("{used} instead of {wanted}"))
                }
                Warning::FontMissing { wanted } => {
                    (&mut info.fonts, format!("{wanted} isn't installed"))
                }
                Warning::LettersReplaced { font, used } => (
                    &mut info.fonts,
                    format!("{used} for letters missing in {font}"),
                ),
                Warning::LettersMissing { font } => {
                    (&mut info.fonts, format!("letters missing in {font}"))
                }
                Warning::StyleMissing { font, bold, italic } => {
                    let style = match (bold, italic) {
                        (true, true) => "bold italic",
                        (true, false) => "bold",
                        _ => "italic",
                    };
                    (&mut info.fonts, format!("no {style} in {font}"))
                }
                // There are dozens then, and Details cuts the list short anyway.
                Warning::More => continue,
                other => (&mut info.approximate, other.to_string()),
            };
            if !list.contains(&text) {
                list.push(text);
            }
        }
        info
    }
}

fn missing(what: &Missing) -> String {
    match what {
        Missing::Barcode(kind) => format!("{kind} barcode"),
        Missing::Remainder => "the rest (too much to draw)".into(),
        Missing::OversizeQr => "QR code with too much data".into(),
        Missing::Clipart => "clip art".into(),
        Missing::Picture => "picture (missing or damaged)".into(),
        Missing::OversizePicture => "picture that's too large".into(),
        other => other.to_string(),
    }
}

fn approximation(what: &Approximation) -> String {
    match what {
        Approximation::LineStyle => "dashed line".into(),
        Approximation::Arrowheads => "arrowheads".into(),
        Approximation::CurvedText => "curved text".into(),
        Approximation::DotPattern(_) => "dot pattern".into(),
        Approximation::TextEffect(name) => format!("{} effect", name.to_lowercase()),
        other => other.to_string(),
    }
}

/// Reads and lays out a label, ready to draw any part of it at any size.
pub(crate) fn open(bytes: &[u8]) -> Result<(usvg::Tree, LabelInfo), DecodeError> {
    let label = Label::parse(bytes).map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    let drawing = label.to_svg_at(SystemFonts::shared(), Mode::Screen, moment());
    let mut info = LabelInfo::new(drawing.width_mm, drawing.height_mm, &drawing.warnings);
    info.shows_today = drawing.shows_now;
    Ok((svg::parse(drawing.svg.as_bytes())?, info))
}

/// What a label says, in the order somebody would read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabelText {
    /// What's in its QR codes.
    pub qr: Vec<String>,
    /// The words of each text, with its line breaks, dates as they show, and what's in the other barcodes.
    pub lines: Vec<String>,
}

/// The words of a label, from the file and not from a picture of it. So they're exact, also where the font has no such
/// letter, and there at once.
pub fn label_text(bytes: &[u8]) -> Result<LabelText, DecodeError> {
    let label = Label::parse(bytes).map_err(|e| DecodeError::Corrupt(e.to_string()))?;
    let mut text = LabelText::default();
    for words in label.texts(Some(moment())) {
        match &words.source {
            Source::Barcode { protocol } if protocol == "QRCODE" => text.qr.push(words.text),
            _ => text.lines.push(words.text),
        }
    }
    Ok(text)
}

pub(crate) fn decode(req: &DecodeRequest) -> Result<DecodedImage, DecodeError> {
    decode_at_most(req, f64::INFINITY)
}

/// The same, with no more than `per_point` pixels for each point (1/72 inch) of its size on tape, whatever would fit.
pub(crate) fn decode_at_most(
    req: &DecodeRequest,
    per_point: f64,
) -> Result<DecodedImage, DecodeError> {
    let (tree, info) = open(req.bytes)?;
    let side = |mm: f64, fit: u32| {
        let most = (mm / 25.4 * 72.0 * per_point).round().max(1.0);
        fit.min(most as u32) // what's too large for it is the largest there is
    };
    let fit = req.fit.map(|f| crate::FitBox {
        max_width: side(info.width_mm, f.max_width),
        max_height: side(info.height_mm, f.max_height),
    });
    let mut img = svg::draw_whole(&tree, fit, NATURAL_DPI / 96.0, CODEC)?;
    img.model = Some(Arc::new(ModelInfo {
        source_bytes: req.bytes.len() as u64,
        geometry: None,
        metadata: Vec::new(),
        label: Some(info),
        scene: None,
        pict: None,
    }));
    Ok(img)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        decode_named_bytes, is_supported_extension, is_vector_extension, FitBox, VectorPicture,
    };
    use std::io::{Cursor, Write};

    /// A label 100 by 50 points: a black square in the left half, and whatever `more` adds.
    pub(crate) fn label(more: &str) -> Vec<u8> {
        label_on(r#"width="50pt" height="100pt""#, more)
    }

    /// The same on paper that's described by `paper`.
    fn label_on(paper: &str, more: &str) -> Vec<u8> {
        let xml = format!(
            r##"<pt:document xmlns:pt="p" xmlns:style="s" xmlns:text="t" xmlns:draw="d" xmlns:barcode="b"><pt:body><style:sheet><style:paper {paper} orientation="landscape" paperColor="#FFFFFF"/><pt:objects>
<draw:rect><pt:objectStyle x="10pt" y="10pt" width="30pt" height="30pt"><pt:pen style="NULL"/><pt:brush style="PATTERN" id="1" color="#000000"/></pt:objectStyle><draw:rectStyle shape="RECTANGLE"/></draw:rect>{more}</pt:objects></style:sheet></pt:body></pt:document>"##
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("label.xml", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    const UNKNOWN_PARTS: &str = r##"<draw:frame><pt:objectStyle x="0pt" y="0pt" width="9pt" height="9pt"/></draw:frame><draw:frame><pt:objectStyle x="0pt" y="0pt" width="9pt" height="9pt"/></draw:frame><barcode:barcode><pt:objectStyle x="0pt" y="0pt" width="9pt" height="9pt"/><barcode:barcodeStyle protocol="NOSUCHCODE"/><pt:data>secret</pt:data></barcode:barcode>"##;

    fn info(img: &DecodedImage) -> LabelInfo {
        img.model.as_ref().unwrap().label.clone().unwrap()
    }

    #[test]
    fn a_label_is_drawn_within_the_fit() {
        assert!(is_supported_extension("LBX"));
        assert!(is_vector_extension("lbx"));
        let fit = FitBox {
            max_width: 400,
            max_height: 400,
        };
        let img = decode_named_bytes("tape.LBX", &label(""), Some(fit), false).unwrap();
        assert_eq!((img.width, img.height, img.codec), (400, 200, "LBX"));
        let at = |x: usize, y: usize| img.pixels[(y * 400 + x) * 4];
        assert_eq!((at(100, 100), at(300, 100), at(20, 100)), (0, 255, 255));
    }

    /// The owner's first label from Finder, 2026-12-27: a thin line across the screen. With an automatic length the file only
    /// says how long it may get, which is a metre, and that's most of their labels.
    #[test]
    fn an_automatic_length_ends_with_the_content() {
        let bytes = label_on(
            r##"width="50pt" height="2834.4pt" marginLeft="2.8pt" marginTop="5.6pt" marginRight="2.8pt" marginBottom="5.6pt" autoLength="true""##,
            r##"<draw:rect><pt:objectStyle x="50pt" y="10pt" width="25pt" height="30pt"><pt:pen style="NULL"/><pt:brush style="PATTERN" id="1" color="#000000"/></pt:objectStyle><draw:rectStyle shape="RECTANGLE"/></draw:rect>"##,
        );
        let img = decode_named_bytes("a.lbx", &bytes, None, false).unwrap();
        // The last one ends at 75 points, and a margin follows. The first one leaves a gap of 4.4 after the margin, and
        // P-touch Editor leaves the same at the end.
        let long = 75.0 + 5.6 + 4.4;
        let info = info(&img);
        assert!((info.width_mm - long / 72.0 * 25.4).abs() < 0.2, "{info:?}");
        assert!((info.height_mm - 17.64).abs() < 0.01, "{info:?}");
        let shape = f64::from(img.width) / f64::from(img.height);
        assert!((shape - long / 50.0).abs() < 0.02, "{shape}");
    }

    #[test]
    fn the_words_come_from_the_file() {
        let words = |x: u32, y: u32, text: &str| {
            format!(
                r##"<text:text><pt:objectStyle x="{x}pt" y="{y}pt" width="30pt" height="9pt"/><text:ptFontInfo><text:logFont name="Helsinki" italic="false" weight="400"/><text:fontExt effect="NOEFFECT" size="9pt" textColor="#000000"/></text:ptFontInfo><pt:data>{text}</pt:data></text:text>"##
            )
        };
        let code = |x: u32, kind: &str, data: &str| {
            format!(
                r##"<barcode:barcode><pt:objectStyle x="{x}pt" y="30pt" width="15pt" height="15pt"/><barcode:barcodeStyle protocol="{kind}"/><pt:data>{data}</pt:data></barcode:barcode>"##
            )
        };
        let bytes = label(
            &[
                code(60, "QRCODE", "https://example.com/?a=1&amp;b=2"),
                code(10, "CODE128", "4711"),
                words(50, 2, "抵抗\nשלום 123"),
                words(5, 2, "R1 = 47 kΩ"),
                date(false),
            ]
            .concat(),
        );
        let text = label_text(&bytes).unwrap();
        assert_eq!(text.qr, ["https://example.com/?a=1&b=2"]);
        let lines: Vec<&str> = text.lines.iter().map(String::as_str).collect();
        assert_eq!(lines[..2], ["R1 = 47 kΩ", "抵抗\nשלום 123"]);
        assert_eq!(lines.len(), 4, "a date and a code as well: {lines:?}");
        assert!(lines.contains(&"4711"), "{lines:?}");
        assert_eq!(label_text(&label("")).unwrap(), LabelText::default());
        assert!(label_text(b"PK").is_err());
    }

    #[test]
    fn a_label_knows_its_size_on_tape() {
        let img = decode_named_bytes("a.lbx", &label(""), None, false).unwrap();
        let info = info(&img);
        assert!((info.width_mm - 35.28).abs() < 0.01, "{info:?}");
        assert!((info.height_mm - 17.64).abs() < 0.01, "{info:?}");
        // 100 by 50 points, at 360 dots an inch.
        assert_eq!((img.width, img.height), (500, 250));
        assert!(info.not_drawn.is_empty() && info.approximate.is_empty() && info.fonts.is_empty());
    }

    #[test]
    fn what_is_left_out_is_named_once_and_never_quotes_the_label() {
        let img = decode_named_bytes("a.lbx", &label(UNKNOWN_PARTS), None, false).unwrap();
        let info = info(&img);
        assert_eq!(info.not_drawn, ["NOSUCHCODE barcode", "frame"]);
        assert!(!format!("{info:?}").contains("secret"));
    }

    #[test]
    fn warnings_read_well_in_details() {
        let name = |s: &str| s.to_string();
        let info = LabelInfo::new(
            1.0,
            1.0,
            &[
                Warning::NotDrawn(Missing::Remainder),
                Warning::NotDrawn(Missing::Clipart),
                Warning::NotDrawn(Missing::InvalidBarcode(name("EAN13"))),
                Warning::Approximate(Approximation::LineStyle),
                Warning::Approximate(Approximation::DotPattern(7)),
                Warning::Approximate(Approximation::DotPattern(8)),
                Warning::Approximate(Approximation::TextEffect(name("SHADOW"))),
                Warning::LettersMissing {
                    font: name("Arial"),
                },
                Warning::LettersReplaced {
                    font: name("Helsinki"),
                    used: name("Helvetica"),
                },
                Warning::FontReplaced {
                    wanted: name("Helsinki"),
                    used: name("Arial"),
                },
                Warning::FontReplaced {
                    wanted: name("BR-OCRB"),
                    used: name("Arial"),
                },
                Warning::StyleMissing {
                    font: name("Zapfino"),
                    bold: true,
                    italic: false,
                },
                Warning::More,
            ],
        );
        assert_eq!(
            info.not_drawn,
            [
                "the rest (too much to draw)",
                "clip art",
                "invalid EAN13 barcode"
            ]
        );
        assert_eq!(
            info.approximate,
            ["dashed line", "dot pattern", "shadow effect"]
        );
        assert_eq!(
            info.fonts,
            [
                "letters missing in Arial",
                "Helvetica for letters missing in Helsinki",
                "Arial instead of Helsinki",
                "Arial for the barcode's digits",
                "no bold in Zapfino"
            ]
        );
    }

    /// The font labels are made in belongs to P-touch Editor. Where that isn't installed, one that comes with Blaze stands
    /// in, and never whatever the system would pick.
    #[test]
    fn helsinki_has_a_stand_in_everywhere() {
        let bytes = label(&date(false).replace("Arial", "Helsinki"));
        let img = decode_named_bytes("a.lbx", &bytes, None, false).unwrap();
        let fonts = &img.model.as_ref().unwrap().label.as_ref().unwrap().fonts;
        let known = fonts.is_empty() || *fonts == ["Nimbus Sans instead of Helsinki"];
        assert!(known, "{fonts:?}");
    }

    fn date(at_print: bool) -> String {
        format!(
            r##"<text:datetime><pt:objectStyle x="50pt" y="10pt" width="45pt" height="20pt"/><text:ptFontInfo><text:logFont name="Arial" italic="false" weight="400"/><text:fontExt effect="NOEFFECT" size="9pt" textColor="#000000"/></text:ptFontInfo><text:dateTimeStyle fixedFrame="false" mode="DATE" format="15" atPrint="{at_print}"/><text:dateAndTime date="2024-02-03" hour="1" minute="2"/></text:datetime>"##
        )
    }

    #[test]
    fn only_a_date_set_at_printing_shows_today() {
        for at_print in [true, false] {
            let bytes = label(&date(at_print));
            let img = decode_named_bytes("a.lbx", &bytes, None, false).unwrap();
            assert_eq!(info(&img).shows_today, at_print);
            assert!(info(&img).not_drawn.is_empty());
            // Zoomed in, it's the same date.
            let base = (img.width, img.height);
            let picture = VectorPicture::open("a.lbx", &bytes).unwrap();
            let whole = picture.render_region(base, [0.0, 0.0, 1.0, 1.0], base);
            assert_eq!(whole.unwrap().pixels, img.pixels);
        }
    }

    #[test]
    fn the_moment_changes_with_the_day_only() {
        let at = |day, hour| {
            chrono::NaiveDate::from_ymd_opt(2026, 12, day)
                .unwrap()
                .and_hms_opt(hour, 0, 0)
                .unwrap()
        };
        assert_eq!(same_all_day(None, at(27, 9)), at(27, 9));
        assert_eq!(same_all_day(Some(at(27, 9)), at(27, 23)), at(27, 9));
        assert_eq!(same_all_day(Some(at(27, 9)), at(28, 0)), at(28, 0));
        // Someone set the clock back.
        assert_eq!(same_all_day(Some(at(27, 9)), at(26, 9)), at(26, 9));
    }

    #[test]
    fn a_zoomed_part_lines_up_with_the_label() {
        let fit = FitBox {
            max_width: 401,
            max_height: 401,
        };
        let bytes = label("");
        let img = decode_named_bytes("a.lbx", &bytes, Some(fit), false).unwrap();
        let base = (img.width, img.height);
        let picture = VectorPicture::open("a.lbx", &bytes).unwrap();
        let whole = picture
            .render_region(base, [0.0, 0.0, 1.0, 1.0], base)
            .unwrap();
        assert_eq!(whole.pixels, img.pixels);
        assert_eq!(whole.codec, "LBX");
    }

    #[test]
    fn a_label_exports_at_the_size_it_shows() {
        let size = Some((640, 320));
        let source = crate::export::decode_named_bytes_for_export_at("a.lbx", &label(""), size);
        let source = source.unwrap();
        assert_eq!((source.width, source.height), (640, 320));
    }

    #[test]
    fn a_file_that_is_no_label_is_an_error() {
        for bytes in [&b""[..], b"PK\x03\x04", b"hello"] {
            assert!(decode_named_bytes("a.lbx", bytes, None, false).is_err());
            assert!(VectorPicture::open("a.lbx", bytes).is_err());
        }
    }
}
