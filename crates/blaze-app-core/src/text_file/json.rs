//! JSON with a line for each value, as somebody reads it. The signs are the file's own: keys keep their order and their doubles, and a number keeps
//! every digit, because nothing is turned into a number or a table on the way. Only the space between them is new.

/// Where it stops being JSON, as a byte of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken(pub usize);

/// The most that's made, in bytes. Deeply nested brackets can take far more room than the file.
pub const MOST: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Broken(Broken),
    TooLarge,
}

struct Reader<'t> {
    text: &'t [u8],
    at: usize,
}

impl Reader<'_> {
    fn space(&mut self) {
        while matches!(self.text.get(self.at), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn take(&mut self, sign: u8) -> bool {
        let is = self.peek() == Some(sign);
        self.at += usize::from(is);
        is
    }

    fn digits(&mut self) -> bool {
        let from = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at > from
    }

    /// Past a string, a number or a word. `None`: it's none of them.
    fn simple(&mut self) -> Option<()> {
        match self.peek()? {
            b'"' => self.string(),
            b'-' | b'0'..=b'9' => self.number(),
            _ => {
                let rest = &self.text[self.at..];
                let word = [&b"true"[..], b"false", b"null"]
                    .into_iter()
                    .find(|w| rest.starts_with(w))?;
                self.at += word.len();
                Some(())
            }
        }
    }

    fn string(&mut self) -> Option<()> {
        self.at += 1;
        loop {
            match self.peek()? {
                b'"' => {
                    self.at += 1;
                    return Some(());
                }
                b'\\' => {
                    self.at += 1;
                    match self.peek()? {
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => self.at += 1,
                        b'u' => {
                            self.at += 1;
                            for _ in 0..4 {
                                if !self.peek()?.is_ascii_hexdigit() {
                                    return None;
                                }
                                self.at += 1;
                            }
                        }
                        _ => return None,
                    }
                }
                0..=0x1F => return None,
                _ => self.at += 1,
            }
        }
    }

    fn number(&mut self) -> Option<()> {
        self.take(b'-');
        if !self.take(b'0') && !self.digits() {
            return None;
        }
        if self.take(b'.') && !self.digits() {
            return None;
        }
        if self.take(b'e') || self.take(b'E') {
            if !self.take(b'+') {
                self.take(b'-');
            }
            if !self.digits() {
                return None;
            }
        }
        Some(())
    }
}

/// `several`: there can be one value after the other, as in JSON Lines.
pub fn formatted(text: &str, several: bool) -> Result<String, Trouble> {
    let mut made = String::with_capacity(text.len() + text.len() / 4);
    let mut r = Reader {
        text: text.as_bytes(),
        at: 0,
    };
    let broken = |at: usize| Trouble::Broken(Broken(at.min(text.len())));
    let mut values = 0;
    loop {
        r.space();
        if r.peek().is_none() {
            // An empty file has nothing to format.
            return if values == 0 {
                Err(broken(r.at))
            } else {
                Ok(made)
            };
        }
        if values > 0 && !several {
            return Err(broken(r.at));
        }
        value(text, &mut r, &mut made).map_err(|e| e.unwrap_or_else(|| broken(r.at)))?;
        made.push('\n');
        values += 1;
    }
}

/// One value with all that's in it. The brackets that are open are in a list, so no file can use up the stack.
fn value(text: &str, r: &mut Reader, made: &mut String) -> Result<(), Option<Trouble>> {
    let mut open: Vec<u8> = Vec::new();
    loop {
        // A value, after its key if it has one.
        r.space();
        if open.last() == Some(&b'{') {
            let from = r.at;
            if r.peek() != Some(b'"') {
                return Err(None);
            }
            r.string().ok_or(None)?;
            made.push_str(&text[from..r.at]);
            r.space();
            if !r.take(b':') {
                return Err(None);
            }
            made.push_str(": ");
            r.space();
        }
        let begins = r.peek().filter(|b| matches!(b, b'{' | b'['));
        if let Some(bracket) = begins {
            r.at += 1;
            r.space();
            let end = if bracket == b'{' { b'}' } else { b']' };
            made.push(bracket as char);
            if r.take(end) {
                made.push(end as char);
            } else {
                open.push(bracket);
                line(made, open.len())?;
                continue;
            }
        } else {
            let from = r.at;
            r.simple().ok_or(None)?;
            made.push_str(&text[from..r.at]);
        }
        // What comes after it: another one, or the end of those around it.
        loop {
            let Some(around) = open.last() else {
                return Ok(());
            };
            r.space();
            if r.take(b',') {
                made.push(',');
                line(made, open.len())?;
                break;
            }
            let end = if *around == b'{' { b'}' } else { b']' };
            if !r.take(end) {
                return Err(None);
            }
            open.pop();
            line(made, open.len())?;
            made.push(end as char);
        }
    }
}

fn line(made: &mut String, depth: usize) -> Result<(), Option<Trouble>> {
    if made.len() + 2 * depth > MOST {
        return Err(Some(Trouble::TooLarge));
    }
    made.push('\n');
    made.extend(std::iter::repeat_n("  ", depth));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn lines(text: &str) -> Vec<String> {
        let made = formatted(text, false).expect("JSON");
        made.lines().map(String::from).collect()
    }

    fn broken_at(text: &str) -> usize {
        match formatted(text, false) {
            Err(Trouble::Broken(Broken(at))) => at,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_value_has_a_line() {
        let text = r#"{"b":[1,2.50,{"x":{}}],"a":[],"a":"\"é\u00e9"}"#;
        let want = [
            "{",
            r#"  "b": ["#,
            "    1,",
            "    2.50,",
            "    {",
            r#"      "x": {}"#,
            "    }",
            "  ],",
            r#"  "a": [],"#,
            r#"  "a": "\"é\u00e9""#,
            "}",
        ];
        assert_eq!(lines(text), want);
    }

    #[test]
    fn a_number_keeps_all_its_digits() {
        for n in [
            "123456789012345678901234567890",
            "1.000000000000000000001",
            "-0",
            "1E+400",
            "0.10",
        ] {
            assert_eq!(lines(n), [n]);
        }
    }

    #[test]
    fn whats_wrong_has_a_place() {
        assert_eq!(broken_at(r#"{"a": 1,}"#), 8);
        assert_eq!(broken_at(r#"{"a": 01}"#), 7);
        assert_eq!(broken_at("[1, 2"), 5);
        assert_eq!(broken_at("[1] 2"), 4);
        assert_eq!(broken_at("{a: 1}"), 1);
        assert_eq!(broken_at("// note\n{}"), 0);
        assert_eq!(broken_at(""), 0);
        assert!(
            formatted("[1] 2\n{}", true).is_ok(),
            "one value after the other"
        );
    }

    #[test]
    fn a_million_brackets_are_no_danger() {
        let deep = "[".repeat(1_000_000) + &"]".repeat(1_000_000);
        assert_eq!(formatted(&deep, false), Err(Trouble::TooLarge));
        let deep = "[".repeat(5000) + &"]".repeat(5000);
        assert!(formatted(&deep, false).is_ok());
    }

    proptest! {
        /// Without the space between the signs, it's the same file. And what's made is JSON itself.
        #[test]
        fn nothing_but_space_is_new(value in any_json()) {
            let text = value.to_string();
            let made = formatted(&text, false).unwrap();
            prop_assert_eq!(&serde_json::from_str::<serde_json::Value>(&made).unwrap(), &value);
            prop_assert_eq!(formatted(&made, false).unwrap(), made);
        }

        #[test]
        fn anything_at_all_has_an_answer(text in "[\\[\\]{}:,\"0-9a-z.\\\\ -]{0,60}") {
            let ours = formatted(&text, false).is_ok();
            let theirs = serde_json::from_str::<serde::de::IgnoredAny>(&text).is_ok();
            prop_assert_eq!(ours, theirs, "{}", text);
        }
    }

    fn any_json() -> impl Strategy<Value = serde_json::Value> {
        use serde_json::Value;
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            ".{0,12}".prop_map(Value::from),
        ];
        leaf.prop_recursive(5, 60, 6, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..6).prop_map(Value::from),
                prop::collection::btree_map(".{0,6}", inner, 0..6)
                    .prop_map(|m| Value::Object(m.into_iter().collect())),
            ]
        })
    }
}
