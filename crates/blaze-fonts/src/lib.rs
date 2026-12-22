//! The fonts a PC already has for scripts its interface font lacks.
//!
//! Segoe UI and DejaVu Sans hold no Chinese, Japanese, Korean or Thai, so a file name in one of
//! them showed as a row of boxes. Windows and Linux desktops do come with fonts for them. This
//! finds those, for the panels and for on-screen messages.
//!
//! They are large, so they are mapped, not read: only the parts holding the letters on screen
//! ever reach memory. Nothing is downloaded or written.

/// One font: the file's bytes, and which face of a collection to use.
#[derive(Clone, Copy)]
pub struct Face {
    pub data: &'static [u8],
    pub index: u32,
}

/// The fonts to try, in order, for a letter the interface font doesn't have. Empty on the Mac,
/// and on a PC without any.
pub fn fallbacks() -> &'static [Face] {
    #[cfg(target_os = "macos")]
    return &[];
    #[cfg(not(target_os = "macos"))]
    imp::fallbacks()
}

/// The interface font itself, which on most PCs holds Arabic and Hebrew. The panels and messages
/// load it in their own way. This is for shaping whole names. Its regular face, then the heavier
/// one that headers use.
pub fn interface() -> &'static [Face] {
    #[cfg(target_os = "macos")]
    return &[];
    #[cfg(not(target_os = "macos"))]
    imp::interface()
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::Face;
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    pub fn fallbacks() -> &'static [Face] {
        static FACES: OnceLock<Vec<Face>> = OnceLock::new();
        FACES.get_or_init(|| {
            let locale = sys_locale::get_locale().unwrap_or_default();
            files(Script::of(&locale)).iter().filter_map(open).collect()
        })
    }

    pub fn interface() -> &'static [Face] {
        static FACES: OnceLock<Vec<Face>> = OnceLock::new();
        FACES.get_or_init(|| {
            #[cfg(windows)]
            let pairs = [["segoeui.ttf", "seguisb.ttf"].map(|file| windows_fonts().join(file))];
            #[cfg(not(windows))]
            let pairs = [
                ("truetype/dejavu/DejaVuSans", ""),   // Debian, Ubuntu
                ("TTF/DejaVuSans", ""),               // Arch
                ("dejavu-sans-fonts/DejaVuSans", ""), // Fedora
                ("truetype/noto/NotoSans", "-Regular"),
            ]
            .map(|(file, regular)| {
                [regular, "-Bold"].map(|w| PathBuf::from(format!("/usr/share/fonts/{file}{w}.ttf")))
            });
            let open_pair = |pair: [PathBuf; 2]| {
                let faces: Vec<Face> = pair.into_iter().filter_map(|f| open(&(f, 0))).collect();
                (!faces.is_empty()).then_some(faces)
            };
            pairs.into_iter().find_map(open_pair).unwrap_or_default()
        })
    }

    #[cfg(windows)]
    fn windows_fonts() -> PathBuf {
        let windir = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
        Path::new(&windir).join("Fonts")
    }

    /// Chinese characters look different in Japan, Korea, Taiwan and China. The user's own form
    /// comes first. Otherwise it's mainland China's font, which has the most of all of them, so
    /// one name rarely mixes two styles.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Script {
        Simplified,
        Traditional,
        Japanese,
        Korean,
    }

    impl Script {
        pub(super) fn of(locale: &str) -> Script {
            let locale = locale.to_ascii_lowercase().replace('_', "-");
            let traditional = ["zh-tw", "zh-hk", "zh-mo", "zh-hant"];
            match locale.split('-').next() {
                Some("ja") => Script::Japanese,
                Some("ko") => Script::Korean,
                _ if traditional.iter().any(|t| locale.starts_with(t)) => Script::Traditional,
                _ => Script::Simplified,
            }
        }
    }

    /// The faces to look for: a file, and the face in it.
    #[cfg(windows)]
    fn files(first: Script) -> Vec<(PathBuf, u32)> {
        let fonts = windows_fonts();
        // The second face of each collection is the narrower one made for interfaces.
        let mut han = [
            (Script::Simplified, "msyh.ttc", 1),
            (Script::Japanese, "YuGothM.ttc", 1),
            (Script::Korean, "malgun.ttf", 0),
            (Script::Traditional, "msjh.ttc", 1),
        ];
        han.sort_by_key(|(script, ..)| *script != first);
        // Thai, Lao and Khmer. India's scripts, in its two packagings. Burmese. Symbols.
        let others = [
            ("LeelawUI.ttf", 0),
            ("Nirmala.ttc", 0),
            ("Nirmala.ttf", 0),
            ("mmrtext.ttf", 0),
            ("seguisym.ttf", 0),
        ];
        han.iter()
            .map(|(_, file, index)| (*file, *index))
            .chain(others)
            .map(|(file, index)| (fonts.join(file), index))
            .collect()
    }

    /// Every distribution keeps its fonts somewhere else, so look for the files by name.
    #[cfg(not(windows))]
    fn files(first: Script) -> Vec<(PathBuf, u32)> {
        // A Noto CJK collection has a face for each: Japan, Korea, mainland China, Taiwan.
        let cjk = match first {
            Script::Japanese => 0,
            Script::Korean => 1,
            Script::Simplified => 2,
            Script::Traditional => 3,
        };
        let wanted = [
            ("NotoSansCJK-Regular.ttc", cjk),
            ("NotoSansCJK-VF.ttc", cjk),
            ("NotoSansCJK.ttc", cjk),
            ("DroidSansFallbackFull.ttf", 0),
            ("DroidSansFallback.ttf", 0),
            ("wqy-microhei.ttc", 0),
            ("NanumGothic.ttf", 0),
        ];
        // The rest come one script to a file, under one of three names.
        let scripts = [
            "Thai",
            "Arabic",
            "Hebrew",
            "Devanagari",
            "Bengali",
            "Gujarati",
            "Gurmukhi",
            "Kannada",
            "Malayalam",
            "Oriya",
            "Sinhala",
            "Tamil",
            "Telugu",
            "Khmer",
            "Lao",
            "Myanmar",
        ];
        let named = |script: &&str| {
            [
                format!("NotoSans{script}-Regular.ttf"),
                format!("NotoSans{script}[wght].ttf"),
                format!("Lohit-{script}.ttf"),
            ]
        };
        let wanted: Vec<(String, u32)> = wanted
            .map(|(file, index)| (file.to_string(), index))
            .into_iter()
            .chain(scripts.iter().flat_map(named).map(|file| (file, 0)))
            .collect();
        let mut found = vec![None; wanted.len()];
        let home = std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share/fonts"));
        let system = ["/usr/share/fonts", "/usr/local/share/fonts"].map(PathBuf::from);
        for root in system.into_iter().chain(home) {
            look(&root, 0, &mut |path| {
                let name = path.file_name().and_then(|n| n.to_str());
                if let Some(at) = wanted.iter().position(|(file, _)| Some(&**file) == name) {
                    found[at].get_or_insert_with(|| path.to_path_buf());
                }
            });
        }
        let files = found.into_iter().zip(wanted);
        files
            .filter_map(|(path, (_, index))| Some((path?, index)))
            .collect()
    }

    /// Names only, and only a few folders deep: a few milliseconds.
    #[cfg(not(windows))]
    fn look(dir: &Path, depth: usize, each: &mut impl FnMut(&Path)) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(t) if t.is_dir() && depth < 4 => look(&entry.path(), depth + 1, each),
                Ok(t) if !t.is_dir() => each(&entry.path()),
                _ => {}
            }
        }
    }

    /// More than any font needs: Noto's largest collection is 30 MB.
    const MAX_READ: u64 = 64 << 20;

    /// Whether a file belongs to the system, which updates a font by putting a new file in its
    /// place. A person's own fonts can be written over, and a mapped file that gets shorter
    /// stops the app.
    fn from_the_system(path: &Path) -> bool {
        cfg!(windows) || path.starts_with("/usr")
    }

    /// Map one font for the life of the app, or read it, if it can be read as one.
    pub(super) fn open((path, index): &(PathBuf, u32)) -> Option<Face> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None; // opening a pipe would wait for its other end
        }
        let data: &'static [u8] = if from_the_system(path) {
            let file = std::fs::File::open(path).ok()?;
            // SAFETY: a system font, which nothing shortens in place while it's in use. fontdb
            // maps the same files for subtitles.
            let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
            Box::leak(Box::new(map))
        } else if meta.len() <= MAX_READ {
            Box::leak(std::fs::read(path).ok()?.into_boxed_slice())
        } else {
            return None;
        };
        // egui stops the app on a face it can't read, so check with the reader it uses.
        let readable = |i: &u32| ab_glyph::FontRef::try_from_slice_and_index(data, *i).is_ok();
        let index = [*index, 0].into_iter().find(readable)?;
        Some(Face { data, index })
    }
}

#[cfg(all(test, not(target_os = "macos")))]
mod tests {
    use super::{imp::Script, *};
    use ab_glyph::Font;

    #[test]
    fn the_users_own_style_of_characters_comes_first() {
        for (locale, script) in [
            ("ja-JP", Script::Japanese),
            ("ko_KR.UTF-8", Script::Korean),
            ("zh-TW", Script::Traditional),
            ("zh-Hant-HK", Script::Traditional),
            ("zh-CN", Script::Simplified),
            ("en-CA", Script::Simplified),
            ("", Script::Simplified),
        ] {
            assert_eq!(Script::of(locale), script, "{locale}");
        }
    }

    /// In a person's own font folder anything can carry a font's name.
    #[cfg(unix)]
    #[test]
    fn what_is_not_a_font_is_passed_over() {
        let dir = std::env::temp_dir().join(format!("blaze_fonts_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [pipe, text] = ["NotoSansThai-Regular.ttf", "wqy-microhei.ttc"].map(|n| dir.join(n));
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        std::fs::write(&text, "not a font").unwrap();
        for path in [pipe, text, dir.clone(), dir.join("missing.ttf")] {
            assert!(super::imp::open(&(path, 0)).is_none());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows always has them. A Linux without any can't show the names, and says so here.
    #[test]
    fn names_in_other_scripts_have_letters() {
        if cfg!(not(windows)) && fallbacks().is_empty() {
            eprintln!("no fonts for other scripts here: skipped");
            return;
        }
        let faces = fallbacks().iter();
        let fonts: Vec<_> = faces
            .map(|f| ab_glyph::FontRef::try_from_slice_and_index(f.data, f.index).unwrap())
            .collect();
        for c in "한국어東京タワー长城照片臺灣".chars() {
            assert!(fonts.iter().any(|f| f.glyph_id(c).0 != 0), "{c}");
        }
    }
}
