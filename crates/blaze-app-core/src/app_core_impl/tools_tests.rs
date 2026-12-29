//! The tools beside the picture (task #351): how the one panel behaves, and what two tools at once ask of the core.
//!
//! The rules of the panel state itself (Help, Export, Tab) are tested in `overlay.rs`, which tab a file has in
//! `transcript_tab.rs`, and a chapter list that outlives its item in `audio_play.rs` (#341). These are about what
//! the core does for the tools that are on screen.

use super::audio_play::tests::effects;
use super::test_support::{test_core, text_result};
use super::transcript_tab::tests::{film_folder, read, FILM, SAID};
use super::transcription::tests::{playing, until, FakeHost};
use super::*;
use crate::panels::InspectorSnapshot;
use crate::tools::{Shown, Tool};
use crate::transcription::fake::Behaviour;

/// Ticks, a frame apart.
fn ticks(core: &mut AppCore, n: usize) {
    for _ in 0..n {
        core.now += Duration::from_millis(16);
        core.tick();
    }
}

/// How often each tool has been made: Details, Text, Describe, Transcript.
fn counts(core: &AppCore) -> [u32; 4] {
    Tool::ALL.map(|t| core.tools.builds(t))
}

/// The same since `before`.
fn made(core: &AppCore, before: [u32; 4]) -> [u32; 4] {
    let now = counts(core);
    [0, 1, 2, 3].map(|i| now[i] - before[i])
}

/// A photo that stays on, in a shell with an Inspector of its own. Its text and its description are there already.
fn parked() -> AppCore {
    let mut core = test_core();
    core.native_inspector = true;
    core.displayed_item = Some(0);
    let text = text_result(&[], &["A sign that says Ferry"]);
    core.recognized_text.insert(0, text);
    core.descriptions.insert(0, Ok("A ferry at a pier.".into()));
    core
}

fn told(core: &mut AppCore) -> bool {
    let changed = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::PanelsChanged);
    effects(core).iter().any(changed)
}

fn copied(core: &mut AppCore) -> Option<String> {
    effects(core).into_iter().find_map(|e| match e {
        contract::CoreEffect::WriteClipboard(contract::ClipboardPayload::Text { text, .. }) => {
            Some(text)
        }
        _ => None,
    })
}

// MARK: - The one panel, as it is

/// The baseline at main `abe3bf09`, before the tools answered for themselves: the tab that's open is made anew
/// on every tick, only to be compared with the last one. Ten ticks, ten times, whether a photo stays on or a
/// recording plays, and nothing else is made.
#[test]
fn the_open_tab_is_made_on_every_tick_and_no_other() {
    let tabs = [
        (InspectorTab::Details, [10, 0, 0, 0]),
        (InspectorTab::Text, [0, 10, 0, 0]),
        (InspectorTab::Describe, [0, 0, 10, 0]),
    ];
    for (tab, expected) in tabs {
        let mut core = parked();
        core.panels.open_inspector(tab);
        ticks(&mut core, 1);
        let before = counts(&core);
        ticks(&mut core, 10);
        assert_eq!(
            made(&core, before),
            expected,
            "{tab:?}, a photo that stays on"
        );
    }
    let host = FakeHost::new(Behaviour::Answers);
    let tabs = [
        (InspectorTab::Details, [10, 0, 0, 0]),
        (InspectorTab::Transcript, [0, 0, 0, 10]),
    ];
    for (tab, expected) in tabs {
        let (mut core, _on, _) = playing(&host, 12.0);
        core.native_inspector = true;
        core.panels.open_inspector(tab);
        ticks(&mut core, 1);
        let before = counts(&core);
        ticks(&mut core, 10);
        assert_eq!(
            made(&core, before),
            expected,
            "{tab:?}, a recording playing"
        );
    }
    // With the panel closed, or hidden with Tab, nothing is made.
    let mut core = parked();
    core.panels.open_inspector(InspectorTab::Text);
    core.panels.hidden = true;
    let before = counts(&core);
    ticks(&mut core, 10);
    core.panels.inspector = None;
    core.panels.hidden = false;
    ticks(&mut core, 10);
    assert_eq!(made(&core, before), [0, 0, 0, 0]);
}

/// An open Transcript tab wants the whole recording heard, not only the minute ahead (#293). That goes with the
/// tab being chosen and on screen: not under Help or Export, and not hidden with Tab.
#[test]
fn the_whole_recording_is_heard_only_while_the_transcript_is_on_screen() {
    let host = FakeHost::new(Behaviour::Answers);
    let (mut core, _on, _) = playing(&host, 12.0);
    core.native_inspector = true;
    let whole = |core: &mut AppCore| {
        ticks(core, 1);
        core.transcription.whole
    };
    assert!(!whole(&mut core), "nobody asked");
    core.panels.open_inspector(InspectorTab::Details);
    assert!(!whole(&mut core), "Details asks for no words");
    core.panels.open_inspector(InspectorTab::Transcript);
    assert!(whole(&mut core));
    core.panels.toggle_export();
    assert!(!whole(&mut core), "Export covers it");
    core.panels.toggle_export();
    assert!(whole(&mut core), "and it's back");
    core.panels.hidden = true;
    assert!(!whole(&mut core), "hidden with Tab");
    core.panels.hidden = false;
    assert!(whole(&mut core));
    core.toggle_help();
    assert!(!whole(&mut core), "Help takes the Inspector's place");
    core.panels.open_inspector(InspectorTab::Transcript);
    assert!(whole(&mut core));
    core.panels.inspector = None;
    assert!(!whole(&mut core), "closed");
}

/// Until a shell says otherwise, the tools on screen are the Inspector's one tab.
#[test]
fn without_a_word_from_the_shell_its_the_one_tab() {
    let mut core = parked();
    let on_screen = |core: &AppCore| Tool::ALL.map(|t| core.tool_on_screen(t));
    assert_eq!(on_screen(&core), [false; 4]);
    core.panels.open_inspector(InspectorTab::Text);
    assert_eq!(on_screen(&core), [false, true, false, false]);
    core.panels.hidden = true;
    assert_eq!(on_screen(&core), [false; 4], "hidden with Tab");
    core.panels.hidden = false;
    core.panels.toggle_export();
    assert_eq!(on_screen(&core), [false; 4], "under Export");
    core.panels.toggle_export();
    // A song that can be transcribed has no Text tab. Details stands in, and the choice waits for a file that has one.
    let host = FakeHost::new(Behaviour::Answers);
    let (mut core, _on, _) = playing(&host, 0.0);
    core.native_inspector = true;
    core.panels.open_inspector(InspectorTab::Text);
    assert_eq!(on_screen(&core), [true, false, false, false]);
    assert_eq!(core.panels.inspector, Some(InspectorTab::Text));
}

// MARK: - Two tools at once

/// Somebody reads the transcript while the chapters and tracks are beside it. Both are served, and each has its
/// own Copy.
#[test]
#[ignore = "two tools at once: #351 slice 2"]
fn details_and_the_transcript_are_served_side_by_side() {
    let host = FakeHost::new(Behaviour::Answers);
    let (mut core, _on, _) = playing(&host, 12.0);
    core.native_inspector = true;
    core.panels.open_inspector(InspectorTab::Details);
    core.present_tools(&[
        (Tool::Details, Shown::ByCommand),
        (Tool::Transcript, Shown::ByCommand),
    ]);
    assert!(core.tool_on_screen(Tool::Details) && core.tool_on_screen(Tool::Transcript));
    let heard = |c: &AppCore| c.current_transcript().is_some_and(|t| t.version() > 0);
    assert!(until(&mut core, heard), "it's heard beside Details");
    ticks(&mut core, 1);
    assert!(!core.transcript_page().is_empty());
    let InspectorSnapshot::Details(details) = core.tool_snapshot(Tool::Details) else {
        panic!("Details are Details");
    };
    assert!(!details.rows.is_empty());
    // Copy in the transcript copies the transcript, whichever tab the Inspector calls its own.
    let said = core.transcript_page().paragraphs[0].text();
    effects(&mut core);
    core.copy_transcript();
    let words = copied(&mut core).expect("the transcript is copied");
    assert!(words.contains(&said));
    assert_ne!(details.copy_text(), words);
}

/// What hasn't changed isn't made again. Today a long text is copied out of the cache sixty times a second,
/// to be compared with itself.
#[test]
#[ignore = "an unchanged tool builds nothing: #351 slice 2"]
fn a_tool_that_hasnt_changed_isnt_made_again() {
    let mut core = parked();
    core.panels.open_inspector(InspectorTab::Text);
    ticks(&mut core, 1);
    let before = counts(&core);
    ticks(&mut core, 10);
    assert_eq!(made(&core, before), [0; 4], "nothing changed");
    // It's made again when it does.
    let text = text_result(&[], &["Another sign"]);
    core.recognized_text.insert(0, text);
    ticks(&mut core, 3);
    assert_eq!(made(&core, before), [0, 1, 0, 0]);

    // Beside a transcript that comes in bits, the text is made once.
    let files: &[(&str, &[u8])] = &[("f.mp4", FILM), ("f.en.srt", SAID)];
    let (mut core, _host) = film_folder("tools-quiet", false, files);
    let text = text_result(&[], &["A sign"]);
    core.recognized_text.insert(0, text);
    core.present_tools(&[
        (Tool::Transcript, Shown::ByCommand),
        (Tool::Text, Shown::ByCommand),
    ]);
    let before = counts(&core);
    read(&mut core, |c| {
        c.transcript_status() == "From the video's subtitles"
    });
    ticks(&mut core, 10);
    assert_eq!(made(&core, before)[1], 1, "the text, once");
}

/// The shell is told when any tool on screen has something new, not only the one the Inspector calls its tab.
#[test]
#[ignore = "two tools at once: #351 slice 2"]
fn a_change_in_any_tool_on_screen_is_told() {
    let mut core = parked();
    core.descriptions.clear();
    core.panels.open_inspector(InspectorTab::Details);
    core.present_tools(&[
        (Tool::Details, Shown::ByCommand),
        (Tool::Describe, Shown::ByLayout),
    ]);
    ticks(&mut core, 2);
    effects(&mut core);
    ticks(&mut core, 2);
    assert!(!told(&mut core), "nothing new");
    core.descriptions.insert(0, Ok("A ferry at a pier.".into()));
    ticks(&mut core, 1);
    assert!(told(&mut core), "a description came");
}

/// A window that puts its panels back has asked for nothing. The transcript is there to read, with what there
/// is of it, and the whole recording is heard only once somebody asks.
#[test]
#[ignore = "how a tool came on screen: #351 slice 2"]
fn a_layout_alone_starts_nothing() {
    let host = FakeHost::new(Behaviour::Answers);
    let (mut core, _on, _) = playing(&host, 12.0);
    core.native_inspector = true;
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 3);
    assert!(core.tool_on_screen(Tool::Transcript), "it's there to read");
    assert!(!core.transcription.whole, "and nobody asked for all of it");
    assert!(core.describe_scan.is_none() && core.text_scan.is_none());
    // Somebody asks.
    core.present_tools(&[(Tool::Transcript, Shown::ByCommand)]);
    ticks(&mut core, 1);
    assert!(core.transcription.whole);
}
