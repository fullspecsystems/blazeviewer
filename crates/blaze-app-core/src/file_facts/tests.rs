//! What [`read`] finds in made-up files of each kind, and that it keeps to its rules. Every sample is built here.

use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::*;

/// A PNG and a JPEG, as far as anybody here looks: how they begin.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe rest of a picture";
const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0the rest of a picture";

/// A ZIP of these parts.
pub(super) fn zip_of(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in parts {
        let how = zip::write::SimpleFileOptions::default();
        zip.start_file(*name, how).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub(super) fn facts_of(name: &str, file: &[u8]) -> FileFacts {
    let stop = AtomicBool::new(false);
    read(
        name,
        file.len() as u64,
        &mut Cursor::new(file),
        &Limits::default(),
        &stop,
    )
}

fn value<'a>(facts: &'a FileFacts, label: &str) -> Option<&'a str> {
    let row = facts.rows.iter().find(|row| row.label == label);
    row.map(|row| row.value.as_str())
}

fn labels(facts: &FileFacts) -> Vec<&'static str> {
    facts.rows.iter().map(|row| row.label).collect()
}

#[test]
fn a_name_says_what_kind_of_file_it_is() {
    for (name, kind) in [
        ("Budget.numbers", Some("Numbers Spreadsheet")),
        ("BUDGET.XLS", Some("Excel Spreadsheet")),
        ("letter.to.ann.doc", Some("Word Document")),
        ("song.mid", Some("MIDI Song")),
        ("song.midi", Some("MIDI Song")),
        ("intro.swf", Some("Flash Movie")),
        ("what.isthis", None),
        ("no ending", None),
        // Nothing before the dot: a hidden file's name, and not an ending.
        (".numbers", None),
        ("ends with a dot.", None),
    ] {
        assert_eq!(kind_by_name(name), kind, "{name}");
    }
}

#[test]
fn no_ending_is_in_the_list_twice() {
    let mut seen = std::collections::HashSet::new();
    for (endings, kind) in kinds::KINDS {
        assert!(!kind.is_empty() && !kind.contains('—'), "{kind}");
        for ending in endings.split(' ') {
            let plain = !ending.is_empty()
                && ending
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
            assert!(plain, "{ending:?}");
            assert!(seen.insert(ending), "{ending} is there twice");
        }
    }
}

#[test]
fn the_first_bytes_correct_a_misleading_ending() {
    let keynote = zip_of(&[("preview.jpg", JPEG)]);
    assert_eq!(
        facts_of("talk.key", &keynote).kind,
        Some("Keynote Presentation")
    );
    assert_eq!(
        facts_of("server.key", b"-----BEGIN PRIVATE KEY-----").kind,
        Some("KEY File")
    );
    assert_eq!(
        facts_of("doom.wad", b"IWAD\x01\0\0\0").kind,
        Some("Doom Levels")
    );
    assert_eq!(
        facts_of("game.wad", b"\0\0\0\x20Is\0\0").kind,
        Some("WAD File")
    );
    assert_eq!(
        facts_of("letter.doc", b"{\\rtf1\\ansi Dear Ann").kind,
        Some("Rich Text Document")
    );
    assert_eq!(
        facts_of("letter.doc", b"\xFFWPC\0\0").kind,
        Some("WordPerfect Document")
    );
    assert_eq!(
        facts_of("letter.doc", b"\xD0\xCF\x11\xE0").kind,
        Some("Word Document")
    );
    // An empty file, and one that nobody knows: no facts, and nothing goes wrong.
    assert_eq!(
        facts_of("empty.key", b""),
        FileFacts {
            kind: Some("KEY File"),
            ..FileFacts::default()
        }
    );
    assert_eq!(facts_of("what.isthis", b"whatever"), FileFacts::default());
}

const CORE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties"
  xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/">
  <dc:title>Ann &amp; Ben's   plan</dc:title>
  <dc:creator>Ann Example</dc:creator>
  <cp:lastModifiedBy>Ben Example</cp:lastModifiedBy>
  <dcterms:created xsi:type="dcterms:W3CDTF">2004-03-14T09:12:00Z</dcterms:created>
  <dcterms:modified xsi:type="dcterms:W3CDTF">2009-11-02T17:40:00Z</dcterms:modified>
</cp:coreProperties>"#;

#[test]
fn a_word_document_says_who_wrote_it_and_how_long_it_is() {
    let app = r#"<Properties><Application>Microsoft Office Word</Application><Pages>12</Pages>
        <Words>3456</Words><Characters>19000</Characters><TitlesOfParts><vt:vector><vt:lpstr>Pages</vt:lpstr>
        </vt:vector></TitlesOfParts></Properties>"#;
    let file = zip_of(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("docProps/core.xml", CORE.as_bytes()),
        ("docProps/app.xml", app.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
        ("docProps/thumbnail.jpeg", JPEG),
    ]);
    let facts = facts_of("plan.docx", &file);
    assert_eq!(facts.kind, Some("Word Document"));
    assert_eq!(
        labels(&facts),
        [
            "Title",
            "Author",
            "Pages",
            "Words",
            "Created",
            "Application"
        ]
    );
    // Seven things are known, and the card has room for six: when it was last changed goes, as the file's own date
    // says that.
    assert_eq!(facts.rows.len(), MOST_ROWS);
    assert_eq!(value(&facts, "Title"), Some("Ann & Ben's plan"));
    assert_eq!(value(&facts, "Author"), Some("Ann Example"));
    assert_eq!(value(&facts, "Pages"), Some("12"));
    assert_eq!(value(&facts, "Words"), Some("3,456"));
    assert_eq!(value(&facts, "Created"), Some("March 14, 2004"));
    assert_eq!(value(&facts, "Last Changed"), None);
    // With room for it, it's there.
    let short = zip_of(&[("docProps/core.xml", CORE.as_bytes())]);
    let short = facts_of("plan.docx", &short);
    assert_eq!(
        labels(&short),
        ["Title", "Author", "Created", "Last Changed"]
    );
    assert_eq!(value(&short, "Last Changed"), Some("November 2, 2009"));
    assert_eq!(value(&facts, "Application"), Some("Microsoft Office Word"));
    let created = facts
        .rows
        .iter()
        .find(|row| row.label == "Created")
        .unwrap();
    assert_eq!(created.day, Some((2004, 3, 14)));
    assert_eq!(facts.picture.as_deref(), Some(JPEG));
    assert!(!facts.cut_short);
}

#[test]
fn a_spreadsheet_names_its_sheets() {
    let workbook = r#"<workbook><sheets>
        <sheet name="Budget" sheetId="1" r:id="rId1"/>
        <sheet name="Q1 &amp; Q2" sheetId="2" r:id="rId2"/>
        <sheet name="Scratch" sheetId="3" state="hidden" r:id="rId3"/>
        <sheet name="Notes" sheetId="4" state="visible" r:id="rId4"/>
      </sheets></workbook>"#;
    let file = zip_of(&[("xl/workbook.xml", workbook.as_bytes())]);
    let facts = facts_of("money.xlsx", &file);
    assert_eq!(value(&facts, "Sheets"), Some("Budget, Q1 & Q2, Notes"));
    assert_eq!(facts.kind, Some("Excel Spreadsheet"));
    // Very many of them: the first ones, and how many more.
    let many: String = (0..300)
        .map(|n| format!(r#"<sheet name="Sheet number {n}"/>"#))
        .collect();
    let file = zip_of(&[(
        "xl/workbook.xml",
        format!("<sheets>{many}</sheets>").as_bytes(),
    )]);
    let sheets = facts_of("many.xlsx", &file);
    let sheets = value(&sheets, "Sheets").unwrap();
    assert!(
        sheets.starts_with("Sheet number 0, Sheet number 1, ") && sheets.ends_with(" more"),
        "{sheets}"
    );
    assert!(sheets.chars().count() <= MOST_IN_A_VALUE, "{sheets}");
}

#[test]
fn a_presentation_counts_its_slides() {
    let app = "<Properties><Slides>99</Slides><Application>Microsoft Office PowerPoint</Application></Properties>";
    let file = zip_of(&[
        ("docProps/app.xml", app.as_bytes()),
        ("ppt/slides/slide1.xml", b"<p:sld/>"),
        ("ppt/slides/slide2.xml", b"<p:sld/>"),
        ("ppt/slides/slide10.xml", b"<p:sld/>"),
        ("ppt/slides/_rels/slide1.xml.rels", b"<Relationships/>"),
        ("ppt/slides/slideshow.xml", b"<x/>"),
    ]);
    // The slides that are there count, and not what's written down about them.
    assert_eq!(value(&facts_of("talk.pptx", &file), "Slides"), Some("3"));
    let file = zip_of(&[("docProps/app.xml", app.as_bytes())]);
    assert_eq!(value(&facts_of("talk.pptx", &file), "Slides"), Some("99"));
}

const META: &str = r#"<office:document-meta><office:meta>
  <meta:generator>LibreOffice/7.3.2.2$Windows_X86_64 LibreOffice_project/49f2b1bff42cfccbd8f788c8dc32c1c309559be0</meta:generator>
  <dc:title>Minutes</dc:title>
  <meta:initial-creator>Ann Example</meta:initial-creator>
  <dc:creator>Ben Example</dc:creator>
  <meta:creation-date>2012-06-01T10:00:00.123</meta:creation-date>
  <dc:date>2012-06-03T08:30:00</dc:date>
  <meta:document-statistic meta:table-count="3" meta:page-count="7" meta:word-count="1500"/>
</office:meta></office:document-meta>"#;

#[test]
fn an_opendocument_text_says_the_same_things() {
    let file = zip_of(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("meta.xml", META.as_bytes()),
        ("Thumbnails/thumbnail.png", PNG),
    ]);
    let facts = facts_of("minutes.odt", &file);
    assert_eq!(facts.kind, Some("OpenDocument Text"));
    assert_eq!(value(&facts, "Title"), Some("Minutes"));
    // Who began it, and not who saved it last.
    assert_eq!(value(&facts, "Author"), Some("Ann Example"));
    assert_eq!(value(&facts, "Pages"), Some("7"));
    assert_eq!(value(&facts, "Words"), Some("1,500"));
    assert_eq!(value(&facts, "Created"), Some("June 1, 2012"));
    assert_eq!(value(&facts, "Last Changed"), None, "the seventh");
    assert_eq!(value(&facts, "Application"), Some("LibreOffice 7.3.2.2"));
    assert_eq!(value(&facts, "Sheets"), None, "its tables aren't sheets");
    assert_eq!(facts.picture.as_deref(), Some(PNG));
}

#[test]
fn an_opendocument_spreadsheet_names_its_sheets_from_its_settings() {
    let settings = r#"<office:document-settings><office:settings>
      <config:config-item-set config:name="ooo:view-settings">
        <config:config-item-map-indexed config:name="Views"><config:config-item-map-entry>
          <config:config-item-map-named config:name="Tables">
            <config:config-item-map-entry config:name="Income">
              <config:config-item config:name="CursorPositionX" config:type="int">0</config:config-item>
            </config:config-item-map-entry>
            <config:config-item-map-entry config:name="Costs"/>
          </config:config-item-map-named>
          <config:config-item-map-named config:name="Other">
            <config:config-item-map-entry config:name="Not a sheet"/>
          </config:config-item-map-named>
        </config:config-item-map-entry></config:config-item-map-indexed>
      </config:config-item-set></office:settings></office:document-settings>"#;
    let kind = b"application/vnd.oasis.opendocument.spreadsheet";
    let file = zip_of(&[
        ("mimetype", kind),
        ("meta.xml", META.as_bytes()),
        ("settings.xml", settings.as_bytes()),
    ]);
    let facts = facts_of("money.ods", &file);
    assert_eq!(value(&facts, "Sheets"), Some("Income, Costs"));
    assert_eq!(value(&facts, "Pages"), None);
    // Without such settings, how many there are.
    let file = zip_of(&[("mimetype", kind), ("meta.xml", META.as_bytes())]);
    assert_eq!(value(&facts_of("money.ods", &file), "Sheets"), Some("3"));
}

#[test]
fn an_opendocument_presentation_counts_its_slides() {
    let content = r#"<office:document-content><office:body><office:presentation>
        <draw:page draw:name="page1"><draw:frame/></draw:page>
        <draw:page draw:name="page2"/>
        <draw:page draw:name="page3"><text:page-number/></draw:page>
      </office:presentation></office:body></office:document-content>"#;
    let file = zip_of(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.presentation",
        ),
        ("meta.xml", META.as_bytes()),
        ("content.xml", content.as_bytes()),
    ]);
    assert_eq!(value(&facts_of("talk.odp", &file), "Slides"), Some("3"));
}

#[test]
fn the_picture_a_program_put_in_is_handed_on_as_it_lies_there() {
    // Pages, Numbers and Keynote keep three, and the large one counts.
    let file = zip_of(&[
        ("Index/Document.iwa", b"\0\x01\x02"),
        ("preview-micro.jpg", b"\xFF\xD8\xFFmicro"),
        ("preview-web.jpg", b"\xFF\xD8\xFFweb"),
        ("preview.jpg", JPEG),
    ]);
    let facts = facts_of("Budget.numbers", &file);
    assert_eq!(
        (facts.kind, facts.picture.as_deref()),
        (Some("Numbers Spreadsheet"), Some(JPEG))
    );
    assert!(facts.rows.is_empty());
    // What has a picture's name and isn't a picture that the card's decoder takes is left, and the next is tried:
    // a drawing in words, a TIFF, a BMP's two letters with nothing of a BMP after them.
    let file = zip_of(&[
        ("preview.jpg", b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
        ("QuickLook/Thumbnail.jpg", b"II*\0\x08\0\0\0"),
        (
            "QuickLook/Thumbnail.png",
            b"BM, said the sheep, and nothing more of a picture",
        ),
        ("Thumbnails/thumbnail.png", PNG),
    ]);
    assert_eq!(facts_of("odd.pages", &file).picture.as_deref(), Some(PNG));
    // A GIF, a BMP and a WebP are handed on as well, as the card's decoder takes them.
    let mut bmp = b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
    bmp.extend([0u8; 52]);
    for picture in [
        &b"GIF89a\x01\0\x01\0"[..],
        &bmp,
        &b"RIFF\x20\0\0\0WEBPVP8 "[..],
    ] {
        let file = zip_of(&[("metadata/thumbnails/thumbnail.bmp", picture)]);
        assert_eq!(
            facts_of("logo.cdr", &file).picture.as_deref(),
            Some(picture)
        );
    }
    // FreeCAD's, whose folder has a small letter and whose file a large one.
    let file = zip_of(&[
        ("thumbnails/Thumbnail.png", PNG),
        ("Document.xml", b"<Document/>"),
    ]);
    assert_eq!(facts_of("part.FCStd", &file).picture.as_deref(), Some(PNG));
    let file = zip_of(&[("preview.jpg", b"%PDF-1.4"), ("thumbnail.png", b"MZ\x90\0")]);
    assert_eq!(facts_of("odd.pages", &file).picture, None);
    // One that's too large isn't handed on in part.
    let mut large = JPEG.to_vec();
    large.resize(MOST_IN_A_PICTURE + 1, 7);
    let file = zip_of(&[("preview.jpg", &large), ("preview-web.jpg", JPEG)]);
    assert_eq!(facts_of("large.key", &file).picture.as_deref(), Some(JPEG));
    // And a package of a kind that nobody here knows still has its picture.
    let file = zip_of(&[("preview.png", PNG), ("maindoc.xml", b"<DOC/>")]);
    let facts = facts_of("painting.kra", &file);
    assert_eq!((facts.kind, facts.picture.as_deref()), (None, Some(PNG)));
}

#[test]
fn a_sketch_design_names_its_pages() {
    let note = r#"{"app":"com.bohemiancoding.sketch3","appVersion":"70.3","pagesAndArtboards":{
        "A1":{"name":"Home","artboards":{"B1":{"name":"Desktop"}}},"A2":{"name":"Symbols","artboards":{}}}}"#;
    let file = zip_of(&[
        ("meta.json", note.as_bytes()),
        ("previews/preview.png", PNG),
    ]);
    let facts = facts_of("site.sketch", &file);
    assert_eq!(value(&facts, "Pages"), Some("Home, Symbols"));
    assert_eq!(value(&facts, "Application"), Some("Sketch 70.3"));
    assert_eq!(facts.picture.as_deref(), Some(PNG));
    // Another program's note of the same name says nothing here.
    let file = zip_of(&[("meta.json", br#"{"app":"something else","appVersion":"1"}"#)]);
    assert!(facts_of("site.sketch", &file).rows.is_empty());
}

/// Numbers packed by the bit, each with its width, as Flash packs its stage.
fn bits(fields: &[(u32, usize)]) -> Vec<u8> {
    let (mut out, mut count) = (Vec::new(), 0);
    for &(number, width) in fields {
        for at in (0..width).rev() {
            if count % 8 == 0 {
                out.push(0u8);
            }
            *out.last_mut().unwrap() |= ((number >> at & 1) as u8) << (7 - count % 8);
            count += 1;
        }
    }
    out
}

#[test]
fn a_flash_movie_says_its_size_and_how_it_plays() {
    // A stage of 550 by 400 in twentieths of a pixel, 24 frames a second, 120 frames.
    let mut body = bits(&[(15, 5), (0, 15), (11_000, 15), (0, 15), (8_000, 15)]);
    body.extend([0, 24, 120, 0]);
    body.extend(b"the movie itself");
    let mut plain = b"FWS\x08\0\0\0\0".to_vec();
    plain.extend(&body);
    let mut packed = b"CWS\x0A\0\0\0\0".to_vec();
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    zlib.write_all(&body).unwrap();
    packed.extend(zlib.finish().unwrap());
    for (file, version) in [(&plain, "Flash 8"), (&packed, "Flash 10")] {
        let facts = facts_of("intro.swf", file);
        assert_eq!(facts.kind, Some("Flash Movie"));
        assert_eq!(value(&facts, "Dimensions"), Some("550 × 400"), "{version}");
        assert_eq!(value(&facts, "Frame Rate"), Some("24 fps"));
        assert_eq!(value(&facts, "Frames"), Some("120"));
        assert_eq!(value(&facts, "Version"), Some(version));
    }
    // Half a frame more a second.
    let at = plain.len() - b"the movie itself".len() - 4;
    plain[at] = 128;
    assert_eq!(
        value(&facts_of("intro.swf", &plain), "Frame Rate"),
        Some("24.5 fps")
    );
    // Packed the newer way: which Flash, and no more. And what only has the ending says nothing.
    assert_eq!(
        labels(&facts_of("new.swf", b"ZWS\x0D\0\0\0\0\0\0\0\0")),
        ["Version"]
    );
    assert!(facts_of("not.swf", b"FLV\x01").rows.is_empty());
    assert!(facts_of("short.swf", b"FWS\x08\0\0").rows.len() <= 1);
}

/// A dBASE table of two columns and three records, last changed on the day given.
fn table(year: u8, month: u8, day: u8) -> Vec<u8> {
    let mut file = vec![0x03, year, month, day, 3, 0, 0, 0, 97, 0, 21, 0];
    file.resize(32, 0);
    for name in ["NAME", "CITY"] {
        let mut column = name.as_bytes().to_vec();
        column.resize(11, 0);
        column.push(b'C');
        column.resize(32, 0);
        file.extend(column);
    }
    file.push(0x0D);
    file.resize(97 + 3 * 21, b' ');
    file.push(0x1A);
    file
}

#[test]
fn a_dbase_table_says_how_many_records_it_has() {
    let facts = facts_of("people.dbf", &table(94, 3, 14));
    assert_eq!(facts.kind, Some("dBASE Table"));
    assert_eq!(value(&facts, "Records"), Some("3"));
    assert_eq!(value(&facts, "Columns"), Some("NAME, CITY"));
    assert_eq!(value(&facts, "Last Changed"), Some("March 14, 1994"));
    // The year 2005, written as 105 by one program and as 5 by another.
    for year in [105, 5] {
        assert_eq!(
            value(
                &facts_of("people.dbf", &table(year, 12, 31)),
                "Last Changed"
            ),
            Some("December 31, 2005")
        );
    }
    // A day that there isn't is left out, and the rest stands.
    let facts = facts_of("people.dbf", &table(94, 2, 30));
    assert_eq!(labels(&facts), ["Records", "Columns"]);
    // Numbers that don't fit the file: it's something else with that ending.
    let mut longer = table(94, 3, 14);
    longer[4..8].copy_from_slice(&1_000_000u32.to_le_bytes());
    assert!(facts_of("people.dbf", &longer).rows.is_empty());
    assert!(
        facts_of("people.dbf", b"This is a text about dBASE, of all things.")
            .rows
            .is_empty()
    );
}

#[test]
fn a_midi_song_a_gimp_image_and_a_large_photoshop_document() {
    let song = b"MThd\0\0\0\x06\0\x01\0\x0C\x01\xE0MTrk";
    assert_eq!(value(&facts_of("song.mid", song), "Tracks"), Some("12"));
    assert!(facts_of("song.mid", b"RIFF\0\0\0\0RMID").rows.is_empty());

    let mut image = b"gimp xcf v011\0".to_vec();
    image.extend(1920u32.to_be_bytes());
    image.extend(1080u32.to_be_bytes());
    image.extend(0u32.to_be_bytes());
    let facts = facts_of("poster.xcf", &image);
    assert_eq!(
        (facts.kind, value(&facts, "Dimensions")),
        (Some("GIMP Image"), Some("1920 × 1080"))
    );
    assert!(
        facts_of("poster.xcf", b"gimp xcf v011\0\0\0\0\0\0\0\0\0")
            .rows
            .is_empty(),
        "no width"
    );

    // Photoshop: 40,000 wide and 30,000 high, a table of colours of four bytes, a note about something else with a
    // name of three letters, and the note with the small picture.
    let mut document = b"8BPS\0\x02\0\0\0\0\0\0\0\x03".to_vec();
    document.extend(30_000u32.to_be_bytes());
    document.extend(40_000u32.to_be_bytes());
    document.extend([0, 8, 0, 3]);
    document.extend(4u32.to_be_bytes());
    document.extend([1, 2, 3, 4]);
    let mut notes = b"8BIM\x03\xED\x03abc".to_vec();
    notes.extend(3u32.to_be_bytes());
    notes.extend([9, 9, 9, 0]);
    notes.extend(b"8BIM\x04\x0C\0\0");
    notes.extend((28 + JPEG.len() as u32).to_be_bytes());
    notes.extend([0u8; 28]);
    notes.extend(JPEG);
    document.extend((notes.len() as u32).to_be_bytes());
    document.extend(&notes);
    document.extend(b"the layers and the picture itself");
    let facts = facts_of("mural.psb", &document);
    assert_eq!(facts.kind, Some("Large Photoshop Document"));
    assert_eq!(value(&facts, "Dimensions"), Some("40000 × 30000"));
    assert_eq!(facts.picture.as_deref(), Some(JPEG));
    // Notes that say they go on past the end of the file, or never end: the size stands, and nothing goes wrong.
    let cut = &document[..document.len() - notes.len() - 20];
    let facts = facts_of("mural.psb", cut);
    assert_eq!(
        (value(&facts, "Dimensions"), &facts.picture),
        (Some("40000 × 30000"), &None)
    );
}

#[test]
fn a_value_is_one_line_that_ends() {
    assert_eq!(
        one_line("  Ann\r\n\tExample\u{0}\u{7}  "),
        Some("Ann Example".to_string())
    );
    assert_eq!(one_line(" \n\t\u{200B}\u{FEFF} "), None);
    // The marks that turn the direction of writing around, which would reach into the label: gone.
    assert_eq!(
        one_line("\u{202E}gnp.exe\u{202C}"),
        Some("gnp.exe".to_string())
    );
    let long = one_line(&"word ".repeat(100)).unwrap();
    assert_eq!(long.chars().count(), MOST_IN_A_VALUE + 1);
    assert!(long.ends_with('…'));
    let long = one_line(&"ä".repeat(1000)).unwrap();
    assert_eq!(long.chars().count(), MOST_IN_A_VALUE + 1);
    assert_eq!(with_commas(0), "0");
    assert_eq!(with_commas(999), "999");
    assert_eq!(with_commas(1_000), "1,000");
    assert_eq!(with_commas(1_234_567), "1,234,567");
    // Days that programs write where they have none.
    for text in [
        "1601-01-01T00:00:00Z",
        "0000-00-00",
        "1904-01-01",
        "2004-02-30",
        "2004-13-01",
        "yesterday",
        "2004",
    ] {
        assert_eq!(day_of(text), None, "{text}");
    }
    assert_eq!(day_of(" 2004-02-29T23:59:59+01:00"), Some((2004, 2, 29)));
}

#[test]
fn printed_for_a_log_it_doesnt_say_whose_file_it_is() {
    let file = zip_of(&[
        ("docProps/core.xml", CORE.as_bytes()),
        ("docProps/thumbnail.jpeg", JPEG),
    ]);
    let facts = facts_of("plan.docx", &file);
    let printed = format!("{facts:?} {:?}", facts.rows);
    assert!(
        printed.contains("Author") && printed.contains("Word Document"),
        "{printed}"
    );
    for private in ["Ann", "Ben", "plan", "2004", "March"] {
        assert!(!printed.contains(private), "{private} is in {printed}");
    }
}

/// A file that counts what's asked of it.
struct Counted<'a> {
    file: Cursor<&'a [u8]>,
    read: u64,
    reads: u64,
}

impl Read for Counted<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(into)?;
        (self.read, self.reads) = (self.read + n as u64, self.reads + 1);
        Ok(n)
    }
}

impl Seek for Counted<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(to)
    }
}

#[test]
fn no_more_is_read_than_the_limits_allow() {
    // A package whose parts don't pack at all, so that reading them is reading the file: each has a long title and
    // is two megabytes in all.
    let mut core = format!("<dc:title>{}</dc:title>", "a".repeat(3000)).into_bytes();
    core.resize(2 << 20, b' ');
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in [
        "docProps/core.xml",
        "docProps/app.xml",
        "xl/workbook.xml",
        "meta.xml",
        "settings.xml",
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(&core).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    let stop = AtomicBool::new(false);
    let look = |limits: &Limits| {
        let mut counted = Counted {
            file: Cursor::new(&file[..]),
            read: 0,
            reads: 0,
        };
        let facts = read("a.docx", file.len() as u64, &mut counted, limits, &stop);
        (facts, counted.read)
    };
    // By default each part is read up to a megabyte, and that's noted.
    let (facts, read) = look(&Limits::default());
    assert!(facts.cut_short);
    assert!(value(&facts, "Title").is_some_and(|title| title.ends_with('…')));
    assert!(read <= Limits::default().most_read, "{read}");
    // With less allowed, less is read: to the byte.
    for most_read in [0, 1, 1000, 100_000, 1_500_000] {
        let limits = Limits {
            most_read,
            ..Limits::default()
        };
        let (facts, read) = look(&limits);
        assert!(read <= most_read, "{read} of {most_read}");
        assert!(
            facts.cut_short && facts.kind == Some("Word Document"),
            "{most_read}"
        );
    }
    // And with less unpacked in all, the later parts aren't.
    let limits = Limits {
        most_unpacked: 1 << 20,
        ..Limits::default()
    };
    let (facts, read) = look(&limits);
    assert!(facts.cut_short && read < (2 << 20), "{read}");
}

/// Looking into a file asks it a handful of times, however the library behind it reads: on a drive that takes its
/// time with every question, that's what counts.
#[test]
fn a_file_is_asked_few_times() {
    let stop = AtomicBool::new(false);
    let reads = |name: &str, file: &[u8]| {
        let mut counted = Counted {
            file: Cursor::new(file),
            read: 0,
            reads: 0,
        };
        let facts = read(
            name,
            file.len() as u64,
            &mut counted,
            &Limits::default(),
            &stop,
        );
        assert!(!facts.cut_short, "{name}");
        (counted.reads, counted.read, facts)
    };
    // A document of a few parts.
    let app = "<Properties><Pages>12</Pages></Properties>";
    let file = zip_of(&[
        ("docProps/core.xml", CORE.as_bytes()),
        ("docProps/app.xml", app.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
        ("docProps/thumbnail.jpeg", JPEG),
    ]);
    let (asked, bytes, facts) = reads("plan.docx", &file);
    assert!(facts.picture.is_some() && facts.rows.len() == 5);
    assert!(
        asked <= 40,
        "{asked} reads for {bytes} bytes of {}",
        file.len()
    );
    // One with 5,000 pictures in it: its list alone has 300 KB.
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default();
    zip.start_file("docProps/core.xml", how).unwrap();
    zip.write_all(CORE.as_bytes()).unwrap();
    for n in 0..5000 {
        zip.start_file(format!("word/media/image{n}.png"), how)
            .unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    let (asked, bytes, facts) = reads("album.docx", &file);
    assert!(facts.rows.len() == 4);
    assert!(
        asked <= 120,
        "{asked} reads for {bytes} bytes of {}",
        file.len()
    );
    // A Photoshop document with forty notes before the one with the small picture.
    let mut document = b"8BPS\0\x02\0\0\0\0\0\0\0\x03".to_vec();
    document.extend([0, 0, 0x75, 0x30, 0, 0, 0x9C, 0x40, 0, 8, 0, 3, 0, 0, 0, 0]);
    let mut notes = Vec::new();
    for n in 0..40u16 {
        notes.extend(b"8BIM");
        notes.extend((2000 + n).to_be_bytes());
        notes.extend([0, 0, 0, 0, 0, 100]);
        notes.extend([n as u8; 100]);
    }
    notes.extend(b"8BIM\x04\x0C\0\0");
    notes.extend((28 + JPEG.len() as u32).to_be_bytes());
    notes.extend([0u8; 28]);
    notes.extend(JPEG);
    document.extend((notes.len() as u32).to_be_bytes());
    document.extend(&notes);
    document.resize(document.len() + 100_000, 1);
    let (asked, bytes, facts) = reads("mural.psb", &document);
    assert_eq!(facts.picture.as_deref(), Some(JPEG));
    assert!(
        asked <= 6,
        "{asked} reads for {bytes} bytes of {}",
        document.len()
    );
}

#[test]
fn a_package_that_lists_too_many_files_isnt_opened() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default();
    zip.start_file("docProps/core.xml", how).unwrap();
    zip.write_all(CORE.as_bytes()).unwrap();
    for n in 0..200 {
        zip.start_file(format!("word/media/image{n}.png"), how)
            .unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    let stop = AtomicBool::new(false);
    let look = |most_entries: u64| {
        let limits = Limits {
            most_entries,
            ..Limits::default()
        };
        let mut counted = Counted {
            file: Cursor::new(&file[..]),
            read: 0,
            reads: 0,
        };
        let facts = read("a.docx", file.len() as u64, &mut counted, &limits, &stop);
        (facts, counted.read)
    };
    let (facts, _) = look(201);
    assert!(value(&facts, "Author").is_some() && !facts.cut_short);
    // One too many: the end of the file is read, which says so, and the list isn't.
    let (facts, read) = look(200);
    assert!(facts.rows.is_empty() && facts.cut_short && facts.kind == Some("Word Document"));
    assert!(read <= 70_000 + HEAD as u64, "{read} bytes read");
}

#[test]
fn it_ends_when_its_called_off_or_the_time_is_up() {
    let file = zip_of(&[("docProps/core.xml", CORE.as_bytes())]);
    let look = |limits: &Limits, stop: bool| {
        let stop = AtomicBool::new(stop);
        let mut counted = Counted {
            file: Cursor::new(&file[..]),
            read: 0,
            reads: 0,
        };
        let facts = read("a.docx", file.len() as u64, &mut counted, limits, &stop);
        assert!(
            !stop.swap(false, Ordering::Relaxed) || counted.reads == 0,
            "read after it was called off"
        );
        (facts, counted.reads)
    };
    let (facts, reads) = look(&Limits::default(), false);
    assert!(value(&facts, "Author").is_some() && reads > 0);
    // Called off before it began: the name of the kind, and not one read.
    let (facts, reads) = look(&Limits::default(), true);
    assert_eq!(
        (facts.kind, facts.rows.len(), facts.cut_short, reads),
        (Some("Word Document"), 0, true, 0)
    );
    // No time at all.
    let none = Limits {
        longest: Duration::ZERO,
        ..Limits::default()
    };
    let (facts, reads) = look(&none, false);
    assert_eq!((facts.rows.len(), facts.cut_short, reads), (0, true, 0));
}

#[test]
fn what_isnt_a_package_after_all_says_nothing() {
    // Begins as a ZIP and isn't one; a ZIP with nothing known in it; a ZIP cut off in the middle.
    assert!(
        facts_of("a.docx", b"PK\x03\x04 and then something else entirely")
            .rows
            .is_empty()
    );
    assert!(facts_of("a.docx", &zip_of(&[("readme.txt", b"hello")]))
        .rows
        .is_empty());
    let whole = zip_of(&[("docProps/core.xml", CORE.as_bytes())]);
    for cut in [whole.len() - 1, whole.len() / 2, 30] {
        let facts = facts_of("a.docx", &whole[..cut]);
        assert!(
            facts.rows.is_empty() && facts.kind == Some("Word Document"),
            "{cut}"
        );
    }
    // XML that breaks off, and XML that isn't: what came before the break counts.
    let file = zip_of(&[(
        "docProps/core.xml",
        b"<a><dc:title>Plan</dc:title><dc:creator>Ann Exa",
    )]);
    assert_eq!(labels(&facts_of("a.docx", &file)), ["Title"]);
    let file = zip_of(&[
        ("docProps/core.xml", b"\xFF\xFE\0\0 not XML at all <<<<>>>>"),
        ("meta.xml", b""),
    ]);
    assert!(facts_of("a.docx", &file).rows.is_empty());
}

/// Real files, from a folder that `BLAZE_FACTS_CORPUS` names: none are in the repository. Says of each what kind it
/// is and which facts it has, and their values only with `BLAZE_FACTS_VALUES=1`, as they're somebody's.
#[test]
#[ignore = "needs a folder of real documents in BLAZE_FACTS_CORPUS"]
fn real_files() {
    let root = std::env::var_os("BLAZE_FACTS_CORPUS").expect("BLAZE_FACTS_CORPUS");
    let values = std::env::var_os("BLAZE_FACTS_VALUES").is_some();
    let mut files = Vec::new();
    let mut folders = vec![std::path::PathBuf::from(root)];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => folders.push(entry.path()),
                Ok(kind) if kind.is_file() => files.push(entry.path()),
                _ => {}
            }
        }
    }
    files.sort();
    let stop = AtomicBool::new(false);
    let (mut with_facts, mut with_picture, mut cut) = (0, 0, 0);
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(mut file) = std::fs::File::open(path) else {
            continue;
        };
        let size = file.metadata().map_or(0, |m| m.len());
        let began = std::time::Instant::now();
        let facts = read(&name, size, &mut file, &Limits::default(), &stop);
        let took = began.elapsed();
        with_facts += usize::from(!facts.rows.is_empty());
        with_picture += usize::from(facts.picture.is_some());
        cut += usize::from(facts.cut_short);
        let rows: Vec<String> = facts
            .rows
            .iter()
            .map(|row| match values {
                true => format!("{}: {}", row.label, row.value),
                false => row.label.to_string(),
            })
            .collect();
        let picture = facts.picture.as_ref().map_or(0, Vec::len);
        println!(
            "{name}\t{}\t{}\tpicture {picture}\t{}{:.1} ms",
            facts.kind.unwrap_or("?"),
            rows.join("; "),
            if facts.cut_short { "CUT SHORT\t" } else { "" },
            took.as_secs_f64() * 1000.0
        );
        assert!(took < Limits::default().longest * 2, "{name}: {took:?}");
    }
    println!(
        "{} files: {with_facts} with facts, {with_picture} with a picture, {cut} cut short",
        files.len()
    );
}

const END: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;

/// A container of Office before 2007 with these streams in its root, laid out as a small real one is: the header,
/// one sector of the table, the directory, the small streams' table, the sectors that hold the small streams, and
/// then the streams of 4,096 bytes and more. Sectors of 512 bytes.
pub(super) fn container(streams: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut holder, mut pieces, mut large) = (Vec::new(), Vec::new(), Vec::new());
    // Sector 0 is the table itself, 1 the directory, 2 the small streams' table.
    let mut table = vec![0xFFFF_FFFD, END, END];
    let chain = |table: &mut Vec<u32>, count: usize| {
        let first = table.len() as u32;
        table.extend((1..count as u32).map(|i| first + i));
        table.push(END);
        first
    };
    let mut where_they_are = Vec::new();
    for (_, bytes) in streams.iter().filter(|(_, bytes)| bytes.len() < 4096) {
        where_they_are.push(chain(&mut pieces, bytes.len().div_ceil(64).max(1)));
        holder.extend_from_slice(bytes);
        holder.resize(pieces.len() * 64, 0);
    }
    let small_bytes = holder.len();
    holder.resize(holder.len().div_ceil(512).max(1) * 512, 0);
    let holder_at = chain(&mut table, holder.len() / 512);
    let mut small = where_they_are.into_iter();
    let mut entries = Vec::new();
    for (name, bytes) in streams {
        let first = match bytes.len() < 4096 {
            true => small.next().unwrap(),
            false => {
                large.extend_from_slice(bytes);
                large.resize(large.len().div_ceil(512) * 512, 0);
                chain(&mut table, bytes.len().div_ceil(512))
            }
        };
        entries.push((*name, first, bytes.len()));
    }
    // A table of more than 128 sectors has more sectors of its own, after everything else. The header names them.
    let sectors = table.len();
    let more = sectors.saturating_sub(128).div_ceil(127);
    table.extend(std::iter::repeat_n(0xFFFF_FFFD, more));
    assert!(more <= 108 && pieces.len() <= 128 && entries.len() <= 3);
    let mut file = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
    file.resize(24, 0);
    file.extend([0x3E, 0, 3, 0, 0xFE, 0xFF, 9, 0, 6, 0]);
    file.resize(44, 0);
    // How many sectors the table has, the directory in sector 1, small streams under 4,096 with their table in
    // sector 2, no more sectors of the table than the header names, and those: sector 0 and the ones at the end.
    for n in [1 + more as u32, 1, 0, 4096, 2, 1, END, 0, 0] {
        file.extend(u32::to_le_bytes(n));
    }
    for sector in sectors..sectors + more {
        file.extend((sector as u32).to_le_bytes());
    }
    file.resize(512, 0xFF);
    let sector = |numbers: &[u32]| {
        let mut bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
        bytes.resize(512, 0xFF);
        bytes
    };
    file.extend(sector(&table[..table.len().min(128)]));
    // An entry: its name, what it is, the entry to its right, its first child, where it begins and how long it is.
    let entry = |name: &str, kind: u8, right: u32, child: u32, first: u32, length: usize| {
        let mut entry: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let named = entry.len() as u16 + 2;
        entry.resize(64, 0);
        entry.extend(named.to_le_bytes());
        entry.extend([kind, 1]);
        for n in [FREE, right, child] {
            entry.extend(n.to_le_bytes());
        }
        entry.resize(0x74, 0);
        entry.extend(first.to_le_bytes());
        entry.extend((length as u64).to_le_bytes());
        entry
    };
    let child = if entries.is_empty() { FREE } else { 1 };
    let mut directory = entry("Root Entry", 5, FREE, child, holder_at, small_bytes);
    for (i, (name, first, length)) in entries.iter().enumerate() {
        let right = if i + 1 < entries.len() {
            i as u32 + 2
        } else {
            FREE
        };
        directory.extend(entry(name, 2, right, FREE, *first, *length));
    }
    directory.resize(512, 0);
    file.extend(directory);
    file.extend(sector(&pieces));
    file.extend(holder);
    file.extend(large);
    for rest in table.chunks(128).skip(1) {
        file.extend(sector(rest));
    }
    file
}

/// What a program wrote down about a document: a set of properties, each with its number and its value as it's
/// stored, kind first.
pub(super) fn properties(values: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut stream = vec![0xFE, 0xFF, 0, 0, 6, 0, 2, 0];
    stream.resize(24, 0);
    stream.extend(1u32.to_le_bytes());
    stream.extend([0xE0; 16]);
    stream.extend(48u32.to_le_bytes());
    let begins = 8 + values.len() * 8;
    let (mut places, mut all) = (Vec::new(), Vec::new());
    for (id, value) in values {
        places.extend(id.to_le_bytes());
        places.extend(((begins + all.len()) as u32).to_le_bytes());
        all.extend(value);
        all.resize(all.len().div_ceil(4) * 4, 0);
    }
    stream.extend(((begins + all.len()) as u32).to_le_bytes());
    stream.extend((values.len() as u32).to_le_bytes());
    stream.extend(places);
    stream.extend(all);
    stream
}

/// Words in the set's encoding, a number, the encoding's number, and a time.
pub(super) fn said(words: &[u8]) -> Vec<u8> {
    let mut value = 0x1Eu32.to_le_bytes().to_vec();
    value.extend((words.len() as u32 + 1).to_le_bytes());
    value.extend(words);
    value.push(0);
    value
}

fn counted(n: i32) -> Vec<u8> {
    [3u32.to_le_bytes(), n.to_le_bytes()].concat()
}

fn encoded(page: u16) -> Vec<u8> {
    [&2u32.to_le_bytes()[..], &page.to_le_bytes(), &[0, 0]].concat()
}

/// A time as Windows counts it: ten-millionths of a second since 1601. Here, so many days after 1970 at noon.
fn at_day(days_since_1970: u64) -> Vec<u8> {
    let ticks = (days_since_1970 + 134_774) * 864_000_000_000 + 432_000_000_000;
    [&0x40u32.to_le_bytes()[..], &ticks.to_le_bytes()].concat()
}

/// A bitmap as Windows keeps one in memory: 24 bits a pixel, every pixel the same.
pub(super) fn bitmap(width: u32, height: u32) -> Vec<u8> {
    let mut bitmap = 40u32.to_le_bytes().to_vec();
    bitmap.extend(width.to_le_bytes());
    bitmap.extend(height.to_le_bytes());
    bitmap.extend([1, 0, 24, 0]);
    bitmap.resize(40, 0);
    bitmap.resize(
        40 + (width as usize * 3).div_ceil(4) * 4 * height as usize,
        0x80,
    );
    bitmap
}

/// The small picture as a program stores it: from Windows' clipboard, as the kind with this number.
pub(super) fn small_picture(kind: u32, data: &[u8]) -> Vec<u8> {
    let mut value = 0x47u32.to_le_bytes().to_vec();
    value.extend((data.len() as u32 + 8).to_le_bytes());
    value.extend(u32::MAX.to_le_bytes());
    value.extend(kind.to_le_bytes());
    value.extend(data);
    value
}

/// A metafile of these records, each with what it does and what follows that, after the eight bytes that say how
/// large it's meant to be shown.
pub(super) fn metafile(records: &[(u16, &[u8])]) -> Vec<u8> {
    let mut file = vec![8, 0, 0, 1, 0, 1, 0, 0];
    file.extend([1, 0, 9, 0, 0, 3]);
    file.resize(8 + 18, 0);
    for (does, rest) in records.iter().chain(&[(0u16, &[][..])]) {
        file.extend((((6 + rest.len()) / 2) as u32).to_le_bytes());
        file.extend(does.to_le_bytes());
        file.extend(*rest);
    }
    file
}

#[test]
fn a_word_document_of_1999_says_who_wrote_it() {
    // 14 March 1999 is 10,664 days after 1970, and 2 November 1999 is 10,897.
    let summary = properties(&[
        (1, encoded(1252)),
        (2, said(b"Caf\xE9 Example: plan for 1999")),
        (4, said(b"Ann Example")),
        (8, said(b"Ben Example")),
        (12, at_day(10_664)),
        (13, at_day(10_897)),
        (14, counted(12)),
        (15, counted(3456)),
        (18, said(b"Microsoft Word 8.0")),
    ]);
    let file = container(&[
        ("WordDocument", &[7; 5000]),
        ("\u{5}SummaryInformation", &summary),
    ]);
    let facts = facts_of("PLAN99.DOC", &file);
    assert_eq!(facts.kind, Some("Word Document"));
    assert_eq!(
        labels(&facts),
        [
            "Title",
            "Author",
            "Pages",
            "Words",
            "Created",
            "Application"
        ]
    );
    assert_eq!(value(&facts, "Title"), Some("Café Example: plan for 1999"));
    assert_eq!(value(&facts, "Author"), Some("Ann Example"));
    assert_eq!(value(&facts, "Pages"), Some("12"));
    assert_eq!(value(&facts, "Words"), Some("3,456"));
    assert_eq!(value(&facts, "Created"), Some("March 14, 1999"));
    assert_eq!(value(&facts, "Application"), Some("Microsoft Word 8.0"));
    assert!(!facts.cut_short && facts.picture.is_none());
    // The same file under a name that says nothing: its main stream says what it is.
    let facts = facts_of("PLAN99", &file);
    assert_eq!(
        (facts.kind, value(&facts, "Author")),
        (Some("Word Document"), Some("Ann Example"))
    );
    let sheet = container(&[("Workbook", &[7; 5000])]);
    assert_eq!(facts_of("Budget", &sheet).kind, Some("Excel Spreadsheet"));
    // Words from an old Mac, and words in UTF-16.
    let wide: Vec<u8> = "Ünïcode"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut wide_value = 0x1Fu32.to_le_bytes().to_vec();
    wide_value.extend(7u32.to_le_bytes());
    wide_value.extend(wide);
    let summary = properties(&[(1, encoded(10_000)), (2, said(b"Caf\x8E")), (4, wide_value)]);
    let file = container(&[("\u{5}SummaryInformation", &summary)]);
    let facts = facts_of("old.doc", &file);
    assert_eq!(
        (value(&facts, "Title"), value(&facts, "Author")),
        (Some("Café"), Some("Ünïcode"))
    );
}

#[test]
fn a_powerpoint_presentation_of_1999_shows_its_first_slide() {
    // The first slide as a metafile that's nothing but one bitmap, which is how PowerPoint is said to have kept it.
    let slide = bitmap(96, 72);
    let mut draws = vec![0u8; 22];
    draws.extend(&slide);
    let picture = metafile(&[(0x020B, &[0, 0, 0, 0]), (0x0F43, &draws)]);
    let summary = properties(&[
        (1, encoded(1252)),
        (2, said(b"Quarterly results")),
        (17, small_picture(3, &picture)),
    ]);
    let document = properties(&[(1, encoded(1252)), (7, counted(24))]);
    let file = container(&[
        ("PowerPoint Document", &[7; 5000]),
        ("\u{5}SummaryInformation", &summary),
        ("\u{5}DocumentSummaryInformation", &document),
    ]);
    let facts = facts_of("results.ppt", &file);
    assert_eq!(facts.kind, Some("PowerPoint Presentation"));
    assert_eq!(
        (value(&facts, "Title"), value(&facts, "Slides")),
        (Some("Quarterly results"), Some("24"))
    );
    // The bitmap comes as a BMP file: its own bytes after 14 that say how long it is and where its pixels begin.
    let picture = facts.picture.expect("the first slide");
    assert!(is_a_picture(&picture));
    assert_eq!(&picture[..2], b"BM");
    assert_eq!(picture[2..6], (slide.len() as u32 + 14).to_le_bytes());
    assert_eq!(picture[10..14], 54u32.to_le_bytes());
    assert_eq!(picture[14..], slide[..]);
    // What's handed on is decoded by its own header, so a bitmap whose header says more than is there ends in no
    // picture, in a metafile as well as straight: absurd sizes, more colours than its bits can name, bits that
    // aren't a bitmap's, a packing, a header of another length, and one that's cut off.
    let absurd = |change: &dyn Fn(&mut Vec<u8>)| {
        let mut bitmap = slide.clone();
        change(&mut bitmap);
        let mut draws = vec![0u8; 22];
        draws.extend(&bitmap);
        let in_a_metafile = small_picture(3, &metafile(&[(0x0F43, &draws)]));
        for kept in [in_a_metafile, small_picture(8, &bitmap)] {
            let file = container(&[("\u{5}SummaryInformation", &properties(&[(17, kept)]))]);
            assert_eq!(facts_of("a.ppt", &file).picture, None);
        }
    };
    absurd(&|b| b[4..8].copy_from_slice(&i32::MAX.to_le_bytes()));
    absurd(&|b| b[8..12].copy_from_slice(&i32::MAX.to_le_bytes()));
    absurd(&|b| b[8..12].copy_from_slice(&i32::MIN.to_le_bytes()));
    absurd(&|b| b[4..8].copy_from_slice(&(-96i32).to_le_bytes()));
    absurd(&|b| b[4..8].copy_from_slice(&97u32.to_le_bytes()));
    absurd(&|b| b[8..12].copy_from_slice(&0u32.to_le_bytes()));
    absurd(&|b| {
        b[14] = 4;
        b[32..36].copy_from_slice(&17u32.to_le_bytes());
    });
    absurd(&|b| b[14] = 16);
    absurd(&|b| b[16] = 1);
    absurd(&|b| b[0] = 124);
    absurd(&|b| b.truncate(b.len() - 1));
    absurd(&|b| b.truncate(39));
    // A bitmap straight from the clipboard is one too.
    let summary = properties(&[(17, small_picture(8, &slide))]);
    let file = container(&[("\u{5}SummaryInformation", &summary)]);
    assert_eq!(
        facts_of("a.ppt", &file).picture.map(|p| p.len()),
        Some(slide.len() + 14)
    );
    // A drawing with a small bitmap in it isn't the document's picture, and neither is anything else that's kept.
    let mut logo = vec![0u8; 22];
    logo.extend(bitmap(8, 8));
    let lines = [0u8; 4000];
    let drawing = metafile(&[(0x0213, &lines), (0x0F43, &logo), (0x0213, &lines)]);
    for kept in [
        small_picture(3, &drawing),
        small_picture(14, &slide),
        small_picture(2, &slide),
    ] {
        let summary = properties(&[(2, said(b"A letter")), (17, kept)]);
        let file = container(&[("\u{5}SummaryInformation", &summary)]);
        let facts = facts_of("letter.doc", &file);
        assert_eq!(
            (value(&facts, "Title"), &facts.picture),
            (Some("A letter"), &None)
        );
    }
}

/// No byte of such a file can make the reader go wrong: every byte of the header, the table and the directory set
/// to nothing and to all ones, and the file cut off at every length.
#[test]
fn a_damaged_document_of_1999_says_what_it_can() {
    let summary = properties(&[(1, encoded(1252)), (2, said(b"Plan")), (14, counted(3))]);
    let picture = properties(&[(17, small_picture(8, &bitmap(64, 48)))]);
    let file = container(&[
        ("WordDocument", &[7; 5000]),
        ("\u{5}SummaryInformation", &summary),
        ("\u{5}DocumentSummaryInformation", &picture),
    ]);
    assert_eq!(value(&facts_of("a.doc", &file), "Title"), Some("Plan"));
    let mut damaged = file.clone();
    for at in 0..2048 {
        for byte in [0x00, 0xFF, 0x01, 0x7F] {
            damaged[at] = byte;
            let facts = facts_of("a.doc", &damaged);
            assert!(facts.rows.len() <= MOST_ROWS, "{at}");
        }
        damaged[at] = file[at];
    }
    for cut in (0..file.len()).step_by(5) {
        let facts = facts_of("a.doc", &file[..cut]);
        assert_eq!(facts.kind, Some("Word Document"), "{cut}");
    }
}
