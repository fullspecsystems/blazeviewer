use super::super::text_file::tests::files;
use super::*;
use crate::action::Action;

const SMALL: &str = r#"{"b":1,"a":[2.50]}"#;

#[test]
fn json_has_a_line_for_each_value_and_its_source_again() {
    let mut b = files(&[("a.json", SMALL), ("b.json", SMALL), ("c.txt", "c")]);
    assert_eq!(b.texts(), [SMALL]);
    assert_eq!(b.core.text_shows_source(), Some(true));
    let source = b.details();
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(
        b.texts(),
        ["{", r#"  "b": 1,"#, r#"  "a": ["#, "    2.50", "  ]", "}"]
    );
    assert_eq!(b.core.text_shows_source(), Some(false));
    assert_eq!(b.details(), source, "Details are about the file");
    // The next one opens in the same way.
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(b.texts().len(), 6);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(b.texts(), [SMALL]);
    b.core.mark_resolved(0);
    b.settle();
    assert_eq!(b.texts(), [SMALL]);
    b.core.mark_resolved(2);
    b.settle();
    assert_eq!(b.core.text_shows_source(), None);
    b.core.dispatch_action(Action::ShowSource);
    assert!(b.core.toast_native.is_some());
}

#[test]
fn what_isnt_json_says_where() {
    let mut b = files(&[("a.json", "{\n  \"a\": 1,\n  oops\n}")]);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(
        b.core.toast_native.as_ref().unwrap().message,
        "Line 3 isn't valid JSON"
    );
    assert_eq!(b.core.text_shows_source(), Some(true));
    let frame = b.core.text_frame().unwrap();
    assert_eq!(frame.lines[2].selected, Some((2, 3)), "and shows it");
}

/// Another encoding is about the file, and what was made from it goes.
#[test]
fn an_encoding_leads_back_to_the_source() {
    use crate::text_file::encoding::Encoding;
    let mut b = files(&[("a.json", r#"["é"]"#)]);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(b.texts().len(), 3);
    b.core.choose_text_encoding(Some(Encoding::Windows1252));
    b.settle();
    assert_eq!(b.texts(), [r#"["Ã©"]"#]);
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert_eq!(b.texts()[1], r#"  "Ã©""#);
}

#[test]
fn markdown_opens_as_a_page() {
    let mut b = files(&[("a.md", "# One\n\ntwo"), ("b.md", "three")]);
    let page = b.core.text_page().expect("a page").clone();
    assert_eq!(page.blocks.len(), 2);
    assert_eq!(b.core.text_shows_source(), Some(false));
    // The keys are for the host, and no folder changes.
    b.key(BlazeKey::PageDown);
    b.key(BlazeKey::ArrowUp);
    assert_eq!(
        b.core.take_page_moves(),
        [PageMove::Pages(1), PageMove::Lines(-1)]
    );
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert!(b.core.text_page().is_none());
    assert_eq!(b.texts(), ["# One", "", "two"]);
    // The next one shows its source as well, until somebody wants a page again.
    b.core.mark_resolved(1);
    b.settle();
    assert_eq!(
        (b.core.text_page().is_none(), b.texts()),
        (true, vec!["three".into()])
    );
    b.core.dispatch_action(Action::ShowSource);
    b.settle();
    assert!(b.core.text_page().is_some());
}

#[test]
fn a_link_in_a_page_opens_a_file_in_its_folder() {
    let mut b = files(&[("a.md", "[x](sub/../b%20c.md)"), ("b c.md", "")]);
    assert_eq!(
        b.core.follow_link("https://example.invalid/"),
        Leads::Out("https://example.invalid/".into())
    );
    assert_eq!(b.core.follow_link("#top"), Leads::Here("top".into()));
    b.core.effects.clear();
    b.core.follow_link("sub/../b%20c.md");
    let to = b.core.effects.iter().find_map(|e| match e {
        contract::CoreEffect::BeginDirScan { cursor, .. } => Some(cursor.clone()),
        _ => None,
    });
    let Some(blaze_core::open::Cursor::At(to)) = to else {
        panic!("nothing opens");
    };
    assert_eq!(to.file_name().unwrap(), "b c.md");
}
