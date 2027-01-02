//! The little that Blaze takes from a book's style sheets: what's italic, bold, struck out, set like a typewriter, or hidden. Many books say that nowhere else (71
//! of 352 would lose most of their italics, Rachula, 2027-01-01). Colours, sizes, margins and fonts are ours.

use std::collections::HashMap;

/// More than this in all style sheets of a part isn't read.
pub const MOST: usize = 2 << 20;
/// Rules that are kept. A book has a few hundred.
const MOST_RULES: usize = 20_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Looks {
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
    pub code: bool,
    pub hidden: bool,
    pub raised: bool,
    pub lowered: bool,
}

impl Looks {
    fn and(self, other: Looks) -> Looks {
        Looks {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            struck: self.struck || other.struck,
            code: self.code || other.code,
            hidden: self.hidden || other.hidden,
            raised: self.raised || other.raised,
            lowered: self.lowered || other.lowered,
        }
    }

    /// What `font-style: italic` and the like say, as in a `style` attribute.
    pub fn said(declarations: &str) -> Looks {
        let mut looks = Looks::default();
        for one in declarations.split(';') {
            let Some((name, value)) = one.split_once(':') else {
                continue;
            };
            let value = value.to_ascii_lowercase();
            let mut words = value.split([' ', ',', '\t', '\n', '\r', '!', '"', '\'']);
            let mut says = |all: &[&str]| words.any(|w| all.contains(&w));
            match &*name.trim().to_ascii_lowercase() {
                "font-style" => looks.italic |= says(&["italic", "oblique"]),
                "font-weight" => {
                    looks.bold |= says(&["bold", "bolder", "600", "700", "800", "900"])
                }
                "text-decoration" | "text-decoration-line" => {
                    looks.struck |= says(&["line-through"])
                }
                "font-family" => {
                    looks.code |= says(&["monospace", "courier", "consolas", "monaco"])
                }
                "display" => looks.hidden |= says(&["none"]),
                "vertical-align" | "font-variant-position" => {
                    looks.raised |= value.contains("super");
                    looks.lowered |= value.trim_start().starts_with("sub");
                }
                "font" => {
                    let all: Vec<&str> = words.collect();
                    let has = |one: &[&str]| one.iter().any(|w| all.contains(w));
                    looks.italic |= has(&["italic", "oblique"]);
                    looks.bold |= has(&["bold", "bolder", "700", "800", "900"]);
                    looks.code |= has(&["monospace", "courier"]);
                }
                _ => {}
            }
        }
        looks
    }
}

/// Rules for `tag`, `.class` and `tag.class`. Any other kind of rule is left out.
#[derive(Clone, Debug, Default)]
pub struct Styles {
    /// By the tag and the class, either of which may be empty.
    rules: HashMap<(String, String), Looks>,
    read: usize,
}

impl Styles {
    /// One more style sheet. Later ones only add to what the earlier ones say.
    pub fn read(&mut self, css: &str) {
        let room = MOST.saturating_sub(self.read);
        let css = &css[..css.floor_char_boundary(room.min(css.len()))];
        self.read += css.len();
        let css = without_comments(css);
        let mut rest = &css[..];
        while let Some(open) = rest.find('{') {
            let selectors = rest[..open].rsplit([';', '}']).next().unwrap_or_default();
            let body = &rest[open + 1..];
            // For screens, for print or for a font. The rules inside one for a medium are read like the others.
            if selectors.trim_start().starts_with('@') {
                let skips = selectors.trim_start().starts_with("@font-face");
                let to = if skips {
                    body.find('}').map_or(body.len(), |n| n + 1)
                } else {
                    0
                };
                rest = &body[to..];
                continue;
            }
            let end = body.find('}').unwrap_or(body.len());
            let looks = Looks::said(&body[..end]);
            rest = &body[(end + 1).min(body.len())..];
            if looks == Looks::default() {
                continue;
            }
            for one in selectors.split(',') {
                let one = one.trim();
                let (tag, class) = one.split_once('.').unwrap_or((one, ""));
                let name = |s: &str| s.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
                if one.is_empty() || !name(tag) || !name(class) || self.rules.len() >= MOST_RULES {
                    continue;
                }
                let of = (tag.to_ascii_lowercase(), class.to_string());
                let was = self.rules.entry(of).or_default();
                *was = was.and(looks);
            }
        }
    }

    /// How an element looks with these classes, and with what its own `style` says.
    pub fn of(&self, tag: &str, classes: &str, own: &str) -> Looks {
        let mut looks = Looks::said(own);
        if self.rules.is_empty() {
            return looks;
        }
        let mut add = |tag: &str, class: &str| {
            let rule = self.rules.get(&(tag.to_string(), class.to_string()));
            looks = looks.and(rule.copied().unwrap_or_default());
        };
        add(tag, "");
        // Nobody gives an element more classes than that.
        for class in classes.split_ascii_whitespace().take(16) {
            add("", class);
            add(tag, class);
        }
        looks
    }
}

fn without_comments(css: &str) -> String {
    let (mut all, mut rest) = (String::with_capacity(css.len()), css);
    while let Some(at) = rest.find("/*") {
        all.push_str(&rest[..at]);
        match rest[at + 2..].find("*/") {
            Some(end) => rest = &rest[at + 2 + end + 2..],
            None => return all,
        }
    }
    all.push_str(rest);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_little_is_taken() {
        let mut styles = Styles::default();
        styles.read(
            "@charset \"utf-8\"; @font-face { font-family: X; src: url(x) }
             /* .no { font-style: italic } */ .it, p.also { font-style: italic; color: red }
             @media print { .b { font-weight: 700 } } EM { font-weight: bold }
             div > .deep { font-style: italic } .gone { display:none } .m { font-family: \"Courier New\", monospace }
             .s { text-decoration: line-through } .n { font-weight: normal } .f { font: italic bold 1em serif }",
        );
        let of = |tag, class| styles.of(tag, class, "");
        assert!(of("span", "x it").italic && !of("span", "no").italic);
        assert!(of("p", "also").italic && !of("span", "also").italic);
        assert!(of("i", "b").bold && of("em", "").bold && !of("i", "n").bold);
        assert!(!of("span", "deep").italic);
        assert!(of("p", "gone").hidden && of("p", "m").code && of("p", "s").struck);
        assert!(of("p", "f").italic && of("p", "f").bold);
        assert!(styles.of("p", "", "font-style:italic").italic);
    }

    #[test]
    fn whatever_is_in_there_it_ends() {
        for css in [
            "{",
            "}",
            "a{",
            "a{b:",
            "/*",
            "@media{",
            "@font-face{",
            ",,{;:;}",
            "..a{font-style:italic}",
        ] {
            Styles::default().read(css);
        }
        let mut styles = Styles::default();
        styles.read(&"a{font-style:italic}".repeat(200_000));
        assert!(styles.read <= MOST && styles.of("a", "", "").italic);
    }
}
