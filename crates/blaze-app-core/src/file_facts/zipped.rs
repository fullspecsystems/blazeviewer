//! Facts from a document that's a ZIP package: Office since 2007, OpenDocument, Pages, Numbers, Keynote, Sketch, XPS,
//! and whatever else keeps a picture of itself under one of the usual names.
//!
//! A package is opened by the `zip` library, which reads the list of files at the end for itself. Before it gets the
//! file, the end is read by `blaze_source::zip_directory`: how many files the list says it has and how long it is.
//! Over the limits, nothing is opened. And the library gets no more bytes than that list has ([`AROUND_A_LIST`] on top), so that a list which
//! it reads differently can't cost more than the one that was checked.
//!
//! Parts are read by names that stand here. What a package says about where its parts are (the relations of an
//! Office file, the manifest of an OpenDocument) isn't followed.

use std::io::{BufReader, Read, Seek};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::{
    count_row, day_of, day_row, in_a_row, is_a_picture, label, row, FileFacts, Limits, Within,
    MOST_IN_A_PICTURE,
};

/// Where programs keep a picture of the document, in the order they're tried: the larger ones first. A name that no
/// package has costs nothing, so the ones that were only read about are here beside the ones seen in files.
pub(super) const PICTURES: [&str; 19] = [
    // Pages, Numbers and Keynote since 2013.
    "preview.jpg",
    // The same three from 2009, and the programs that do it Apple's way, such as Procreate.
    "QuickLook/Thumbnail.jpg",
    "QuickLook/Thumbnail.png",
    "QuickLook/Preview.jpg",
    "QuickLook/Preview.png",
    // Office, when "Save preview picture" was on, and XPS.
    "docProps/thumbnail.jpeg",
    "docProps/thumbnail.png",
    // OpenDocument, OpenRaster, XMind, MuseScore.
    "Thumbnails/thumbnail.png",
    // FreeCAD.
    "thumbnails/Thumbnail.png",
    // Sketch.
    "previews/preview.png",
    // CorelDRAW since X4, which keeps a BMP or a PNG. The names are as remembered, and not yet seen in a file.
    "metadata/thumbnails/thumbnail.png",
    "metadata/thumbnails/thumbnail.bmp",
    "previews/thumbnail.png",
    // Krita, KOffice, Adobe XD.
    "preview.png",
    "thumbnail.png",
    // OmniGraffle, GeoGebra.
    "preview.jpeg",
    "geogebra_thumbnail.png",
    // The smaller ones that Pages, Numbers and Keynote keep beside the first.
    "preview-web.jpg",
    "preview-micro.jpg",
];

/// The most bytes that a package's list of files may have. Ten thousand files with names of a hundred letters come
/// to a megabyte and a half.
const MOST_IN_A_LIST: u64 = 2 << 20;
/// What the library may read on top of the list: the end of the file, where it looks for the list, twice over.
const AROUND_A_LIST: u64 = 256 << 10;
/// How much is read from the file at a time for the library.
const BUFFER: usize = 16 << 10;
/// The most of a part that holds words about the document. They have a few kilobytes.
const SMALL: usize = 1 << 20;
/// The most of Sketch's own note about the document, which is read whole into a tree.
const SMALL_JSON: usize = 256 << 10;
/// The most names of sheets or pages that are gathered.
const MOST_NAMES: usize = 500;
/// The most letters of one gathered text.
const MOST_WORDS: usize = 2000;

pub(super) fn read<R: Read + Seek>(file: &mut Within<R>, limits: &Limits, facts: &mut FileFacts) {
    // What the end of the file says about the list: how many files, and how many bytes.
    let Some(list) = blaze_source::zip_directory(file) else {
        return;
    };
    if list.entries > limits.most_entries || list.bytes > MOST_IN_A_LIST {
        facts.cut_short = true;
        return;
    }
    // The library reads the list for itself, and is held to the one that was checked.
    let left = file.left;
    let (before, for_the_list) = (left.get(), left.get().min(list.bytes + AROUND_A_LIST));
    left.set(for_the_list);
    // It asks for a few bytes at a time, thousands of times for a long list. They come from a buffer here, so that
    // the file is asked a hundred times and not tens of thousands.
    let zip = zip::ZipArchive::new(BufReader::with_capacity(BUFFER, &mut *file));
    left.set(before - (for_the_list - left.get()));
    let Ok(zip) = zip else {
        return;
    };
    if zip.len() as u64 > limits.most_entries {
        facts.cut_short = true;
        return;
    }
    let mut parts = Parts {
        zip,
        most_in_a_part: limits.most_in_a_part,
        unpacked_left: limits.most_unpacked,
        cut: false,
    };
    // The words first: they're small, and a picture that's too large mustn't use up what they need.
    office(&mut parts, facts);
    open_document(&mut parts, facts);
    sketch(&mut parts, facts);
    xps(&mut parts, facts);
    for name in PICTURES {
        if let Some(bytes) = parts
            .whole(name, MOST_IN_A_PICTURE)
            .filter(|bytes| is_a_picture(bytes))
        {
            facts.picture = Some(bytes);
            break;
        }
    }
    facts.cut_short |= parts.cut;
}

/// The parts of an opened package, within the limits for what's unpacked.
struct Parts<Z: Read + Seek> {
    zip: zip::ZipArchive<Z>,
    most_in_a_part: usize,
    /// What may still be unpacked, of all parts together.
    unpacked_left: usize,
    /// A part was longer than was read of it.
    cut: bool,
}

impl<Z: Read + Seek> Parts<Z> {
    /// A part by its name: its beginning up to `most`, and whether that's all of it. None: the package has none of
    /// that name, or it can't be unpacked.
    fn part(&mut self, name: &str, most: usize) -> Option<(Vec<u8>, bool)> {
        let most = most.min(self.most_in_a_part).min(self.unpacked_left);
        let entry = self.zip.by_name(name).ok()?;
        let mut bytes = Vec::new();
        // What comes out is counted, and what the package says about its size isn't believed.
        let read = entry.take(most as u64 + 1).read_to_end(&mut bytes);
        if read.is_err() && bytes.is_empty() {
            return None;
        }
        let all = bytes.len() <= most && read.is_ok();
        bytes.truncate(most);
        self.unpacked_left -= bytes.len();
        Some((bytes, all))
    }

    /// A part as text. One that's longer than `most` has its beginning read, and that's noted.
    fn text(&mut self, name: &str, most: usize) -> Option<String> {
        let (bytes, all) = self.part(name, most)?;
        self.cut |= !all;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// A part that's of use only whole, like a picture. None if it's longer than `most`.
    fn whole(&mut self, name: &str, most: usize) -> Option<Vec<u8>> {
        let (bytes, all) = self.part(name, most)?;
        all.then_some(bytes)
    }

    /// How many parts have a name of `before`, a number and `after`: `ppt/slides/slide12.xml`.
    fn numbered(&self, before: &str, after: &str) -> u64 {
        let names = self.zip.file_names().flatten();
        let fits = |name: &str| {
            let number = name
                .strip_prefix(before)
                .and_then(|rest| rest.strip_suffix(after));
            number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        names.filter(|name| fits(name)).count() as u64
    }
}

/// Word, Excel and PowerPoint since 2007: who, when, and how much, as the program wrote it down when it saved.
fn office<Z: Read + Seek>(parts: &mut Parts<Z>, facts: &mut FileFacts) {
    if let Some(text) = parts.text("docProps/core.xml", SMALL) {
        let found = words_in(&text, &["title", "creator", "created", "modified"]);
        let [title, author, created, changed] = &found[..] else {
            return;
        };
        row(facts, label::TITLE, title.as_deref().unwrap_or_default());
        row(facts, label::AUTHOR, author.as_deref().unwrap_or_default());
        if let Some(day) = created.as_deref().and_then(day_of) {
            day_row(facts, label::CREATED, day);
        }
        if let Some(day) = changed.as_deref().and_then(day_of) {
            day_row(facts, label::LAST_CHANGED, day);
        }
    }
    let mut slides = parts.numbered("ppt/slides/slide", ".xml");
    if let Some(text) = parts.text("docProps/app.xml", SMALL) {
        let found = words_in(&text, &["pages", "words", "slides", "application"]);
        let [pages, words, said, application] = &found[..] else {
            return;
        };
        let count = |text: &Option<String>| text.as_deref().map_or(0, number);
        count_row(facts, label::PAGES, count(pages));
        count_row(facts, label::WORDS, count(words));
        if slides == 0 {
            slides = count(said);
        }
        if let Some(application) = application {
            row(facts, label::APPLICATION, &program(application));
        }
    }
    count_row(facts, label::SLIDES, slides);
    if let Some(text) = parts.text("xl/workbook.xml", SMALL) {
        let mut names = Vec::new();
        walk(&text, |event| {
            let (Event::Start(tag) | Event::Empty(tag)) = event else {
                return;
            };
            let hidden = || attribute(&tag, "state").is_some_and(|state| state != "visible");
            if local(&tag) == "sheet" && names.len() < MOST_NAMES && !hidden() {
                names.extend(attribute(&tag, "name"));
            }
        });
        if let Some(line) = in_a_row(&names) {
            row(facts, label::SHEETS, &line);
        }
    }
}

/// OpenDocument, and OpenOffice's files before it: the same kind of note, in `meta.xml`.
fn open_document<Z: Read + Seek>(parts: &mut Parts<Z>, facts: &mut FileFacts) {
    let Some(text) = parts.text("meta.xml", SMALL) else {
        return;
    };
    // The author is who began it. `creator` is who saved it last, which is another thing than in Office.
    let found = words_in(
        &text,
        &[
            "title",
            "initial-creator",
            "creation-date",
            "date",
            "generator",
        ],
    );
    let [title, author, created, changed, generator] = &found[..] else {
        return;
    };
    row(facts, label::TITLE, title.as_deref().unwrap_or_default());
    row(facts, label::AUTHOR, author.as_deref().unwrap_or_default());
    if let Some(day) = created.as_deref().and_then(day_of) {
        day_row(facts, label::CREATED, day);
    }
    if let Some(day) = changed.as_deref().and_then(day_of) {
        day_row(facts, label::LAST_CHANGED, day);
    }
    if let Some(generator) = generator {
        row(facts, label::APPLICATION, &program(generator));
    }
    let (mut pages, mut words, mut tables) = (0, 0, 0);
    walk(&text, |event| {
        let (Event::Start(tag) | Event::Empty(tag)) = event else {
            return;
        };
        if local(&tag) == "document-statistic" {
            let count = |name: &str| attribute(&tag, name).map_or(0, |n| number(&n));
            (pages, words, tables) = (
                count("page-count"),
                count("word-count"),
                count("table-count"),
            );
        }
    });
    // What kind of document it is stands in a part of its own, as one line.
    let kind = parts.text("mimetype", 200).unwrap_or_default();
    if kind.contains("spreadsheet") {
        // The sheets' names are in the settings, with where each was scrolled to. The sheets themselves can be long.
        let settings = parts.text("settings.xml", SMALL).unwrap_or_default();
        match in_a_row(&sheets_of(&settings)) {
            Some(line) => row(facts, label::SHEETS, &line),
            None => count_row(facts, label::SHEETS, tables),
        }
    } else if kind.contains("presentation") {
        // Nothing counts the slides but the slides. If they're longer than is read, their number isn't known.
        if let Some(slides) = parts.whole("content.xml", usize::MAX) {
            let slides = String::from_utf8_lossy(&slides);
            let mut count = 0;
            walk(&slides, |event| {
                if let Event::Start(tag) | Event::Empty(tag) = event {
                    count += u64::from(local(&tag) == "page");
                }
            });
            count_row(facts, label::SLIDES, count);
        } else {
            parts.cut = true;
        }
    } else {
        count_row(facts, label::PAGES, pages);
        count_row(facts, label::WORDS, words);
    }
}

/// The names of a spreadsheet's sheets, from the settings of an OpenDocument: the entries of the map called "Tables".
fn sheets_of(settings: &str) -> Vec<String> {
    let mut names = Vec::new();
    // How deep inside the first "Tables" the walk is, in maps that have a name. Once it's left, it's done.
    let (mut inside, mut done) = (None::<usize>, false);
    walk(settings, |event| match event {
        Event::Start(tag) if !done => {
            let name = local(&tag);
            if name == "config-item-map-named" {
                inside = match inside {
                    Some(depth) => Some(depth + 1),
                    None => (attribute(&tag, "name").as_deref() == Some("Tables")).then_some(0),
                };
            } else if name == "config-item-map-entry"
                && inside == Some(0)
                && names.len() < MOST_NAMES
            {
                names.extend(attribute(&tag, "name"));
            }
        }
        // A sheet with nothing written down about it.
        Event::Empty(tag) if !done && inside == Some(0) && names.len() < MOST_NAMES => {
            if local(&tag) == "config-item-map-entry" {
                names.extend(attribute(&tag, "name"));
            }
        }
        Event::End(tag) if !done && ends_a_named_map(&tag) => {
            (inside, done) = match inside {
                Some(0) => (None, true),
                Some(depth) => (Some(depth - 1), false),
                None => (None, false),
            };
        }
        _ => {}
    });
    names
}

/// Whether this is the end of a map that has a name, in an OpenDocument's settings.
fn ends_a_named_map(tag: &quick_xml::events::BytesEnd) -> bool {
    let name = tag.local_name();
    name.as_ref().eq_ignore_ascii_case("config-item-map-named")
}

/// Sketch: the names of the document's pages, and which Sketch wrote it.
fn sketch<Z: Read + Seek>(parts: &mut Parts<Z>, facts: &mut FileFacts) {
    let Some(text) = parts.whole("meta.json", SMALL_JSON) else {
        return;
    };
    let Ok(serde_json::Value::Object(note)) = serde_json::from_slice::<serde_json::Value>(&text)
    else {
        return;
    };
    let words = |name: &str| note.get(name).and_then(|value| value.as_str());
    if !words("app").is_some_and(|app| app.contains("sketch")) {
        return;
    }
    if let Some(serde_json::Value::Object(pages)) = note.get("pagesAndArtboards") {
        let names = pages.values().filter_map(|page| page.get("name")?.as_str());
        let names: Vec<String> = names.take(MOST_NAMES).map(str::to_string).collect();
        if let Some(line) = in_a_row(&names) {
            row(facts, label::PAGES, &line);
        }
    }
    if let Some(version) = words("appVersion") {
        row(facts, label::APPLICATION, &format!("Sketch {version}"));
    }
}

/// XPS: its pages are parts of the package, one each.
fn xps<Z: Read + Seek>(parts: &mut Parts<Z>, facts: &mut FileFacts) {
    let pages = parts.zip.file_names().flatten();
    let pages = pages.filter(|name| name.starts_with("Documents/") && name.ends_with(".fpage"));
    let pages = pages.count() as u64;
    count_row(facts, label::PAGES, pages);
}

/// "LibreOffice/7.3.2.2$Windows_X86_64 LibreOffice_project/49f2…" as "LibreOffice 7.3.2.2": the program and its
/// version, without the computer it ran on and the number of its build.
fn program(said: &str) -> String {
    let name = said.split('$').next().unwrap_or_default();
    name.replace('/', " ").chars().take(60).collect()
}

/// A number as a program wrote it down. What isn't one counts as none.
fn number(text: &str) -> u64 {
    text.trim().parse().unwrap_or(0)
}

/// Goes through XML. Where it breaks off or stops being XML the walk ends, and what came before counts.
fn walk(text: &str, mut each: impl FnMut(Event)) {
    let mut xml = Reader::from_str(text);
    let config = xml.config_mut();
    (config.check_end_names, config.allow_unmatched_ends) = (false, true);
    loop {
        match xml.read_event() {
            Ok(Event::Eof) | Err(_) => return,
            Ok(event) => each(event),
        }
    }
}

/// An element's name without what stands before a colon, in small letters.
fn local(tag: &BytesStart) -> String {
    tag.local_name().as_ref().to_ascii_lowercase()
}

/// An attribute by its name, without regard to what stands before a colon.
fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    let mut all = tag.attributes();
    let mut all = all
        .with_checks(false)
        .flatten()
        .filter(|a| a.key.local_name().as_ref() == name);
    Some(plain(&all.next()?.value))
}

/// `&amp;` and the like as the signs they stand for. What isn't one of XML's own stays as it's written.
fn plain(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    quick_xml::escape::unescape(text).map_or_else(|_| text.to_string(), |t| t.into_owned())
}

/// The words inside the first element of each of these names, by the part of the name after the colon in small
/// letters. As many answers as names, in their order.
fn words_in(text: &str, names: &[&str]) -> Vec<Option<String>> {
    let mut found: Vec<Option<String>> = vec![None; names.len()];
    // Which of them is open, and its words so far.
    let mut open: Option<(usize, String)> = None;
    let add = |open: &mut Option<(usize, String)>, more: &str| {
        if let Some((_, words)) = open.as_mut().filter(|(_, words)| words.len() < MOST_WORDS) {
            words.push_str(more);
        }
    };
    walk(text, |event| match event {
        Event::Start(tag) if open.is_none() => {
            let name = local(&tag);
            let which = names.iter().position(|n| *n == name);
            open = which
                .filter(|&i| found[i].is_none())
                .map(|i| (i, String::new()));
        }
        Event::Text(words) => add(&mut open, &words),
        Event::CData(words) => add(&mut open, &words),
        Event::GeneralRef(sign) => add(&mut open, &plain(&format!("&{};", &*sign))),
        Event::End(tag) => {
            let name = tag.local_name().as_ref().to_ascii_lowercase();
            if open.as_ref().is_some_and(|(i, _)| names[*i] == name) {
                if let Some((i, words)) = open.take() {
                    found[i] = Some(words);
                }
            }
        }
        _ => {}
    });
    found
}
