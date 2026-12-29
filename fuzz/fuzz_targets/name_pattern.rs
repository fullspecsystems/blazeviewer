#![no_main]
//! A pattern for file names and what a file's tags say, from anywhere: no name leaves its folder (task #369).
use blaze_pattern::{fit, parse, tidy, Fields, Rules, Value};
use libfuzzer_sys::fuzz_target;

struct File<'a>(&'a str);

impl Fields for File<'_> {
    fn field(&self, id: &str) -> Value<'_> {
        match id {
            "title" | "artist" => Value::Has(self.0.into()),
            "disc" => Value::Missing,
            _ => Value::Unknown,
        }
    }
    fn found(&self, _: usize) -> Option<&str> {
        Some(self.0)
    }
}

fuzz_target!(|input: (&str, &str)| {
    let Ok(pattern) = parse(input.0) else { return };
    for part in pattern.fill(&File(input.1)).parts {
        for rules in [Rules::MAC, Rules::LINUX, Rules::WINDOWS, Rules::EVERYWHERE] {
            let Some(name) = tidy(&part, rules) else {
                continue;
            };
            let Some((name, _)) = fit(&name, ".jpg", rules) else {
                continue;
            };
            assert!(!name.contains(['/', '\0']) && !name.starts_with('.') && name.len() <= 1024);
        }
    }
});
