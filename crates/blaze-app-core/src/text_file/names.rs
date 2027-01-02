//! Which files hold text, going by their names alone: listing a folder must not open what's in it. What a file really is, only a look
//! into it can say, and that's taken once somebody lands on it ([`super::encoding::sniff`]).

/// What a text file was written for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextKind {
    /// For a person to read.
    Document,
    Code,
    Data,
}

impl TextKind {
    /// Shown among pictures, whatever else is in the folder.
    pub fn is_document(self) -> bool {
        self == TextKind::Document
    }
}

const DOCUMENTS: &[&str] = &[
    "txt", "text", "md", "markdown", "mdown", "mkd", "rst", "adoc", "asciidoc", "org", "nfo",
    "diz", "asc", "1st", "me", "rtf",
];

const DATA: &[&str] = &[
    "json",
    "jsonl",
    "ndjson",
    "json5",
    "jsonc",
    "geojson",
    "webmanifest",
    "ipynb",
    "xml",
    "xsd",
    "xsl",
    "xslt",
    "dtd",
    "rss",
    "atom",
    "plist",
    "opml",
    "gpx",
    "kml",
    "yaml",
    "yml",
    "toml",
    "log",
    "csv",
    "tsv",
    "ini",
    "cfg",
    "conf",
    "config",
    "cnf",
    "properties",
    "env",
    "reg",
    "inf",
    "desktop",
    "service",
    "srt",
    "vtt",
    "ass",
    "ssa",
    "lrc",
    "cue",
    "m3u",
    "m3u8",
    "pls",
    "ics",
    "vcf",
    "ldif",
    "bib",
    "ris",
    "strings",
    "xcstrings",
    "po",
    "pot",
    "lock",
    "sum",
    "md5",
    "sha1",
    "sha256",
    "sfv",
    "pem",
    "crt",
    "csr",
    "pub",
    "eml",
    "mbox",
    "ps1xml",
    "resx",
    "xaml",
    "storyboard",
    "xib",
    "entitlements",
    "xcconfig",
    "pbxproj",
    "sln",
    "csproj",
    "vbproj",
    "vcxproj",
    "props",
    "targets",
    "gradle",
    "cmake",
    "mk",
    "mak",
    "ninja",
    "bazel",
    "bzl",
    "tf",
    "tfvars",
    "hcl",
    "nix",
    "rc",
];

const CODE: &[&str] = &[
    "rs",
    "c",
    "h",
    "cc",
    "cpp",
    "cxx",
    "c++",
    "hh",
    "hpp",
    "hxx",
    "h++",
    "inl",
    "ipp",
    "ino",
    "m",
    "mm",
    "swift",
    "java",
    "kt",
    "kts",
    "scala",
    "sc",
    "groovy",
    "clj",
    "cljs",
    "cljc",
    "edn",
    "cs",
    "csx",
    "fs",
    "fsi",
    "fsx",
    "vb",
    "vbs",
    "bas",
    "frm",
    "cls",
    "pas",
    "dpr",
    "pp",
    "ada",
    "adb",
    "ads",
    "go",
    "zig",
    "nim",
    "d",
    "v",
    "sv",
    "svh",
    "vhd",
    "vhdl",
    "cr",
    "jl",
    "r",
    "rmd",
    "lua",
    "tcl",
    "pl",
    "pm",
    "pod",
    "t",
    "py",
    "pyw",
    "pyi",
    "pyx",
    "pxd",
    "rb",
    "erb",
    "rake",
    "gemspec",
    "php",
    "phtml",
    "php3",
    "js",
    "mjs",
    "cjs",
    "jsx",
    "ts",
    "cts",
    "tsx",
    "vue",
    "svelte",
    "astro",
    "coffee",
    "html",
    "htm",
    "xhtml",
    "shtml",
    "asp",
    "aspx",
    "jsp",
    "cfm",
    "cfc",
    "css",
    "scss",
    "sass",
    "less",
    "styl",
    "hbs",
    "mustache",
    "ejs",
    "pug",
    "jade",
    "haml",
    "liquid",
    "twig",
    "j2",
    "jinja",
    "tmpl",
    "tpl",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ksh",
    "csh",
    "command",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "ahk",
    "applescript",
    "awk",
    "sed",
    "sql",
    "psql",
    "graphql",
    "gql",
    "proto",
    "thrift",
    "capnp",
    "fbs",
    "hs",
    "lhs",
    "elm",
    "purs",
    "ml",
    "mli",
    "re",
    "rei",
    "ex",
    "exs",
    "erl",
    "hrl",
    "lisp",
    "lsp",
    "cl",
    "el",
    "scm",
    "ss",
    "rkt",
    "f",
    "for",
    "f77",
    "f90",
    "f95",
    "f03",
    "f08",
    "cob",
    "cbl",
    "asm",
    "s",
    "nasm",
    "glsl",
    "vert",
    "frag",
    "geom",
    "comp",
    "tesc",
    "tese",
    "hlsl",
    "fx",
    "metal",
    "wgsl",
    "cu",
    "cuh",
    "cl",
    "ll",
    "mlir",
    "wat",
    "sol",
    "move",
    "cairo",
    "dart",
    "gd",
    "gdshader",
    "as",
    "hx",
    "tex",
    "sty",
    "ltx",
    "typ",
    "diff",
    "patch",
    "vim",
    "qml",
    "pro",
    "lean",
    "agda",
    "idr",
    "prolog",
    "plist5",
    "y",
    "l",
    "yy",
    "ll",
    "g4",
    "pest",
    "gcode",
    "nc",
];

/// The names of documents that go without an ending, also with a dash and something more (`README-de`, `LICENSE-MIT`).
const DOCUMENT_NAMES: &[&str] = &[
    "readme",
    "license",
    "licence",
    "copying",
    "notice",
    "changelog",
    "changes",
    "news",
    "history",
    "authors",
    "contributors",
    "credits",
    "install",
    "todo",
    "faq",
];

const CODE_NAMES: &[&str] = &[
    "makefile",
    "gnumakefile",
    "dockerfile",
    "containerfile",
    "gemfile",
    "rakefile",
    "vagrantfile",
    "jenkinsfile",
    "justfile",
    "procfile",
    "brewfile",
    "podfile",
    "fastfile",
    "cmakelists.txt",
    "build",
    "workspace",
    "codeowners",
    "gradlew",
    "configure",
];

/// Ebooks that Blaze reads (task #461). To the rest of Blaze they're documents.
const BOOKS: &[&str] = &["epub", "fb2", "fbz", "mobi", "azw", "azw3", "prc"];

/// Whether a file called `name` is a book. What's in it is no text, so nobody reads it as one.
pub fn is_book(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    BOOKS.iter().any(|b| b.eq_ignore_ascii_case(ending))
}

/// What the Open dialog offers beside photos and films: documents, books and scene art, and with `all`, code and data as well. There,
/// somebody who wants those can have all files. Empty while texts are off.
pub fn to_open(all: bool) -> Vec<&'static str> {
    if !super::enabled() {
        return Vec::new();
    }
    let mut some: Vec<_> = match all {
        true => endings().collect(),
        false => [DOCUMENTS, BOOKS].concat(),
    };
    some.extend(crate::scene_art::PICTURE_ENDINGS);
    some
}

/// Every ending that a text or a book is known by.
pub fn endings() -> impl Iterator<Item = &'static str> {
    let all = [DOCUMENTS, DATA, CODE, BOOKS];
    all.into_iter().flatten().copied()
}

/// What a file called `name` holds, if that's text. `name` may have folders in front. It doesn't know about pictures, songs or films
/// that share an ending with a program's source, so ask about those first.
pub fn kind_of(name: &str) -> Option<TextKind> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let small = name.to_ascii_lowercase();
    if CODE_NAMES.contains(&small.as_str()) {
        return Some(TextKind::Code);
    }
    let Some((stem, ending)) = small.rsplit_once('.') else {
        let whole = small.split(['-', '_']).next().unwrap_or(&small);
        return DOCUMENT_NAMES
            .contains(&whole)
            .then_some(TextKind::Document);
    };
    if DOCUMENTS.contains(&ending) || BOOKS.contains(&ending) {
        Some(TextKind::Document)
    } else if CODE.contains(&ending) {
        Some(TextKind::Code)
    } else if DATA.contains(&ending) {
        Some(TextKind::Data)
    } else if stem.is_empty() {
        // `.gitignore`, `.editorconfig`, `.zshrc`. The Mac writes one that isn't text into every folder.
        (!["", "ds_store", "localized"].contains(&ending)).then_some(TextKind::Code)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_dialog_offers_texts() {
        {
            let _off = super::super::force(false);
            assert!(to_open(true).is_empty());
        }
        let _on = super::super::force(true);
        for (ending, code) in [
            ("txt", false),
            ("epub", false),
            ("ans", false),
            ("rs", true),
        ] {
            assert!(to_open(true).contains(&ending), "{ending}");
            assert_eq!(to_open(false).contains(&ending), !code, "{ending}");
        }
    }

    #[test]
    fn a_name_says_what_it_was_written_for() {
        use TextKind::*;
        for (name, kind) in [
            ("how-we-got-here.txt", Some(Document)),
            ("trip/README.1ST", Some(Document)),
            (r"c:\games\READ.ME", Some(Document)),
            ("file_id.diz", Some(Document)),
            ("LICENSE", Some(Document)),
            ("LICENSE-MIT", Some(Document)),
            ("README_de", Some(Document)),
            ("Changelog", Some(Document)),
            ("main.RS", Some(Code)),
            ("old.php", Some(Code)),
            ("paper.tex", Some(Code)),
            ("Makefile", Some(Code)),
            ("CMakeLists.txt", Some(Code)),
            (".gitignore", Some(Code)),
            ("data.json", Some(Data)),
            ("server.log", Some(Data)),
            ("film.srt", Some(Data)),
            (".DS_Store", None),
            ("letter.rtf", Some(Document)),
            ("notes.docx", None),
            ("IMG_1234", None),
            ("readmes", None),
            ("photo.jpg", None),
            ("", None),
            (".", None),
            ("a.", None),
        ] {
            assert_eq!(kind_of(name), kind, "{name}");
        }
    }

    /// What Blaze shows already goes on being that.
    #[test]
    fn no_ending_of_a_picture_or_film_is_taken() {
        for ending in DOCUMENTS.iter().chain(DATA).chain(CODE) {
            let taken = blaze_decode::is_supported_extension(ending)
                || crate::video::VideoContainer::from_extension(ending).is_some();
            assert!(!taken, "{ending}");
        }
    }
}
