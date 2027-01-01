//! Which language a file is written in: by its name, or by what its first line says it's run with.

use std::sync::OnceLock;

use syntect::parsing::{SyntaxReference, SyntaxSet};

/// The grammars that `bat` ships. It takes a millisecond to load them, so that's done by whoever is first.
pub fn all() -> &'static SyntaxSet {
    static ALL: OnceLock<SyntaxSet> = OnceLock::new();
    ALL.get_or_init(two_face::syntax::extra_newlines)
}

/// Endings that the grammars don't know themselves, and whose they are.
const SAME_AS: &[(&str, &str)] = &[
    ("jsonc", "json"),
    ("json5", "json"),
    ("jsonl", "json"),
    ("ndjson", "json"),
    ("geojson", "json"),
    ("webmanifest", "json"),
    ("ipynb", "json"),
    ("xcstrings", "json"),
    ("cts", "ts"),
    ("mts", "ts"),
    ("cjs", "js"),
    ("mjs", "js"),
    ("vue", "vue"),
    ("plist", "xml"),
    ("csproj", "xml"),
    ("vbproj", "xml"),
    ("vcxproj", "xml"),
    ("props", "xml"),
    ("targets", "xml"),
    ("resx", "xml"),
    ("xaml", "xml"),
    ("storyboard", "xml"),
    ("xib", "xml"),
    ("entitlements", "xml"),
    ("gpx", "xml"),
    ("kml", "xml"),
    ("atom", "xml"),
    ("svg", "xml"),
    // No grammar has OpenSCAD. Its words, comments and numbers are like these.
    ("scad", "js"),
    ("ps1xml", "xml"),
    ("fsx", "fs"),
    ("fsi", "fs"),
    ("csx", "cs"),
    ("hh", "cpp"),
    ("inl", "cpp"),
    ("ipp", "cpp"),
    ("ino", "cpp"),
    ("cu", "cpp"),
    ("cuh", "cpp"),
    ("metal", "cpp"),
    ("hlsl", "glsl"),
    ("fx", "glsl"),
    ("vert", "glsl"),
    ("frag", "glsl"),
    ("geom", "glsl"),
    ("comp", "glsl"),
    ("gdshader", "glsl"),
    ("cfg", "ini"),
    ("conf", "ini"),
    ("cnf", "ini"),
    ("config", "ini"),
    ("properties", "properties"),
    ("desktop", "ini"),
    ("service", "ini"),
    ("inf", "ini"),
    ("reg", "ini"),
    ("xcconfig", "ini"),
    ("rc", "ini"),
    ("command", "sh"),
    ("ksh", "sh"),
    ("gradlew", "sh"),
    ("configure", "sh"),
    ("mak", "make"),
    ("mk", "make"),
    ("gradle", "groovy"),
    ("bazel", "py"),
    ("bzl", "py"),
    ("pyx", "py"),
    ("pxd", "py"),
    ("pyi", "py"),
    ("markdown", "md"),
    ("mdown", "md"),
    ("mkd", "md"),
    ("patch", "diff"),
    ("lock", "toml"),
    ("psql", "sql"),
    ("ltx", "tex"),
    ("sty", "tex"),
    ("hcl", "tf"),
    ("tfvars", "tf"),
    ("brewfile", "rb"),
    ("podfile", "rb"),
    ("fastfile", "rb"),
    ("vagrantfile", "rb"),
    ("containerfile", "dockerfile"),
    ("zshrc", "sh"),
    ("bashrc", "sh"),
    ("profile", "sh"),
    ("editorconfig", "ini"),
];

/// The grammar for a file with this name whose text begins like this. `None`: it's left as it is, as a note is.
pub fn of(name: &str, first_line: &str) -> Option<&'static SyntaxReference> {
    let all = all();
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .to_ascii_lowercase();
    let ending = name.rsplit_once('.').map_or("", |(_, e)| e);
    let known = |token: &str| {
        let syntaxes = all.syntaxes().iter().rev();
        let mut same = syntaxes.filter(|s| {
            s.file_extensions
                .iter()
                .any(|e| e.eq_ignore_ascii_case(token))
        });
        same.next()
    };
    let alias = |token: &str| {
        let (_, other) = SAME_AS.iter().find(|(from, _)| *from == token)?;
        known(other)
    };
    // The whole name first: a `Makefile`, or `CMakeLists.txt`, which isn't a note.
    let found = known(&name)
        .or_else(|| alias(&name))
        .or_else(|| known(ending))
        .or_else(|| alias(ending))
        .or_else(|| all.find_syntax_by_first_line(first_line));
    found.filter(|s| s.name != "Plain Text")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(file: &str, first: &str) -> &'static str {
        of(file, first).map_or("", |s| s.name.as_str())
    }

    #[test]
    fn a_file_gets_its_language() {
        for (file, language) in [
            ("main.rs", "Rust"),
            ("src/App.tsx", "TypeScriptReact"),
            ("app.ts", "TypeScript"),
            ("data.JSON", "JSON"),
            ("tsconfig.jsonc", "JSON"),
            ("Makefile", "Makefile"),
            ("CMakeLists.txt", "CMake"),
            ("Dockerfile", "Dockerfile"),
            ("view.swift", "Swift"),
            ("site.css", "CSS"),
            ("Info.plist", "XML"),
            ("README.md", "Markdown"),
            ("Cargo.lock", "TOML"),
            ("setup.cfg", "INI"),
            ("fix.patch", "Diff"),
            (".gitignore", "Git Ignore"),
            ("notes.txt", ""),
            ("group.nfo", ""),
        ] {
            assert_eq!(name(file, ""), language, "{file}");
        }
        assert_eq!(name("run", "#!/usr/bin/env python3"), "Python");
        assert_eq!(name("run", "hello"), "");
    }

    /// Every name in the list leads somewhere.
    #[test]
    fn nothing_in_the_list_is_wrong() {
        for (from, to) in SAME_AS {
            let to_known = all()
                .syntaxes()
                .iter()
                .any(|s| s.file_extensions.iter().any(|e| e.eq_ignore_ascii_case(to)));
            assert!(to_known, "{from}: {to}");
        }
    }

    /// The licences that ship with Blaze are those of the grammars in use. After an update, `BLAZE_WRITE_NOTICES=1` writes them anew.
    #[test]
    fn the_notices_are_those_of_the_grammars() {
        let mut want = String::from("# The grammars that colour program code\n\nFrom `two-face`, which has them from `bat`.\n");
        for license in two_face::acknowledgement::listing().for_syntaxes() {
            want.push('\n');
            license.write_md(&mut want);
        }
        let lines: Vec<&str> = want.lines().map(str::trim_end).collect();
        let want = lines.join("\n").trim_end().to_string() + "\n";
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../licenses/syntax-grammars-LICENSES.md"
        );
        if std::env::var_os("BLAZE_WRITE_NOTICES").is_some() {
            std::fs::write(file, &want).unwrap();
        }
        let has = std::fs::read_to_string(file)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        assert!(has == want, "run this test with BLAZE_WRITE_NOTICES=1");
    }
}
