//! The tools beside the picture (task #351): how the one panel behaves, and what two tools at once ask of the core.
//!
//! The rules of the panel state itself (Help, Export, Tab) are tested in `overlay.rs`, which tab a file has in
//! `transcript_tab.rs`, and a chapter list that outlives its item in `audio_play.rs` (#341). These are about what
//! the core does for the tools that are on screen.

use super::audio_play::tests::effects;
use super::details_read_tests::a_photo_on_disk;
use super::test_support::{test_core, text_result};
use super::transcript_tab::tests::{film_folder, read, FILM, SAID};
use super::transcription::tests::{playing, until, FakeHost};
use super::*;
use crate::panels::{DescribeBody, InspectorSnapshot, TextBody};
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

/// What a tool on screen costs in ten ticks while nothing changes: how often its content is made.
///
/// At main `abe3bf09` the open tab was made anew on every tick, only to be compared with the last one: ten
/// times each, whether a photo stayed on or a recording played. Now Text and Describe say for themselves that
/// nothing changed, and aren't made. Details read some thirty things that move, and the Transcript is a few
/// numbers, so those two are made and compared as before. Their version stands still all the same, so nobody
/// who goes by it asks again.
#[test]
fn what_a_tool_on_screen_costs_while_nothing_changes() {
    let tabs = [
        (InspectorTab::Details, [10, 0, 0, 0]),
        (InspectorTab::Text, [0; 4]),
        (InspectorTab::Describe, [0; 4]),
    ];
    for (tab, expected) in tabs {
        let mut core = parked();
        core.panels.open_inspector(tab);
        ticks(&mut core, 1);
        let (before, version) = (counts(&core), core.tool_version(tab.into()));
        effects(&mut core);
        ticks(&mut core, 10);
        assert_eq!(
            made(&core, before),
            expected,
            "{tab:?}, a photo that stays on"
        );
        assert_eq!(core.tool_version(tab.into()), version, "{tab:?}");
        assert!(!told(&mut core), "{tab:?}: nothing to tell the shell");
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
/// is of it, and the recording is heard only once somebody asks.
#[test]
fn a_layout_alone_hears_nothing() {
    let host = FakeHost::new(Behaviour::Answers);
    let (mut core, _on, _) = playing(&host, 12.0);
    core.native_inspector = true;
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 3);
    assert!(core.tool_on_screen(Tool::Transcript), "it's there to read");
    assert!(core.transcript_open() && !core.transcript_asked_for());
    assert!(!core.transcription.whole, "nobody asked for all of it");
    assert!(core.transcript_key().is_none(), "nor for the minute ahead");
    assert_eq!(host.sounds_held(), 0);
    // Somebody asks.
    core.present_tools(&[(Tool::Transcript, Shown::ByCommand)]);
    ticks(&mut core, 1);
    assert!(core.transcription.whole && core.transcript_key().is_some());
    let heard = |c: &AppCore| c.current_transcript().is_some_and(|t| t.version() > 0);
    assert!(until(&mut core, heard));
    // What's been heard stays to read when the tool is only laid out again.
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 2);
    assert!(!core.transcription.whole);
    assert!(!core.transcript_page().is_empty());
}

/// Reading a photo's text and describing it are analysis. With Describe by itself switched on, a description
/// may leave the computer, so a layout alone begins neither. Somebody who chooses the tool does.
#[test]
fn a_layout_alone_reads_and_describes_nothing() {
    let (_folder, _path, mut core) = a_photo_on_disk("Canon");
    core.settings.describe_auto = true;
    core.settings.describe_backend = crate::settings::DescribeBackend::LocalEndpoint;
    core.settings.describe_endpoint = "http://127.0.0.1:9/v1".into(); // nobody listens there
    core.panels.inspector = None;
    let (text, describe) = (Tool::Text, Tool::Describe);
    core.present_tools(&[(text, Shown::ByLayout), (describe, Shown::ByLayout)]);
    ticks(&mut core, 5);
    assert!(core.tool_on_screen(text) && core.tool_on_screen(describe));
    assert!(core.text_scan.is_none() && core.describe_scan.is_none());
    assert!(core.recognized_text.is_empty() && core.descriptions.is_empty());
    // The text is asked for, and only the text is read.
    core.present_tools(&[(text, Shown::ByCommand), (describe, Shown::ByLayout)]);
    ticks(&mut core, 1);
    assert!(core.text_scan.is_some() || core.recognized_text.contains_key(&0));
    assert!(core.describe_scan.is_none() && core.descriptions.is_empty());
    // The description is asked for.
    core.present_tools(&[(describe, Shown::ByCommand)]);
    ticks(&mut core, 1);
    assert!(core.describe_scan.is_some() || core.descriptions.contains_key(&0));
}

/// A film's own subtitles can be read as its transcript. The film may be big and far away, so a layout alone
/// doesn't begin that either, and doesn't keep looking for what nobody reads.
#[test]
fn a_layout_alone_reads_no_subtitles_off_the_film() {
    let files: &[(&str, &[u8])] = &[("f.mp4", FILM), ("f.en.srt", SAID)];
    let (mut core, _host) = film_folder("tools-layout", false, files);
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    // What the film has is found out all the same: that's what says whether there's a transcript at all.
    read(&mut core, |c| c.transcript_open());
    for _ in 0..20 {
        core.now = Instant::now();
        core.tick();
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!core.reads_own_subtitles() && core.transcript_page().is_empty());
    assert_eq!(core.tick_transcript_tab(), None, "nothing to look for");
    core.present_tools(&[(Tool::Transcript, Shown::ByCommand)]);
    read(&mut core, |c| {
        c.transcript_status() == "From the video's subtitles"
    });
    assert!(!core.transcript_page().is_empty());
    // A read that was going on, or is done, stays when the tool is only laid out again.
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 2);
    assert!(core.reads_own_subtitles() && !core.transcript_page().is_empty());
}

/// The button that reads the text in a picture, with this key.
fn reads(key: &str) -> crate::panels::Offer {
    crate::panels::Offer {
        label: "Read Text",
        key: key.into(),
        action: Action::ShowImageText,
    }
}

/// A tool that a layout brought has begun nothing. So it mustn't say that something is being read: it says
/// how to begin. In the one tab that can't happen, since a tab is on screen because somebody chose it.
#[test]
fn text_that_a_layout_brought_says_how_to_read_it_and_not_that_its_being_read() {
    let (_folder, _path, mut core) = a_photo_on_disk("Canon");
    core.panels.inspector = None;
    core.present_tools(&[(Tool::Text, Shown::ByLayout)]);
    ticks(&mut core, 3);
    assert!(core.text_scan.is_none() && core.recognized_text.is_empty());
    let how = TextBody::Idle(reads("T"));
    assert_eq!(core.text_panel().body, how);
    let shown = |core: &AppCore| match core.tool_shown(Tool::Text) {
        Some(InspectorSnapshot::Text(panel)) => panel.body.clone(),
        other => panic!("the tool shows {other:?}"),
    };
    assert_eq!(shown(&core), how, "and that's what the shell was given");
    // A read that's going on all the same is said: Copy Text began one.
    let (_coming, rx) = std::sync::mpsc::channel();
    core.text_scan = Some(crate::image_text::TextScan {
        gen: core.text_gen,
        item: 0,
        frame: Default::default(),
        copy_when_done: true,
        rx,
    });
    assert_eq!(core.text_panel().body, TextBody::Scanning);
    core.text_scan = None;
    // Without a key for it, it still doesn't say that it's reading.
    core.keymap.clear_slot(Action::ShowImageText, 0);
    assert!(core.shortcut_for(Action::ShowImageText).is_empty());
    let unread = TextBody::Idle(reads(""));
    assert_eq!(core.text_panel().body, unread);
    ticks(&mut core, 1);
    assert_eq!(shown(&core), unread, "the shell has the new line");
    // Somebody chooses the tool: now it's read, and the shell hears of it.
    let _ = told(&mut core);
    core.present_tools(&[(Tool::Text, Shown::ByCommand)]);
    ticks(&mut core, 1);
    assert!(core.text_scan.is_some() || core.recognized_text.contains_key(&0));
    assert!(!matches!(shown(&core), TextBody::Idle(_)));
    assert!(told(&mut core));
}

/// The same for a film's own subtitles: nobody reads them for a layout alone, so the line under the transcript
/// doesn't say they're being read.
#[test]
fn subtitles_that_nobody_asked_for_arent_said_to_be_read() {
    let files: &[(&str, &[u8])] = &[("f.mp4", FILM), ("f.en.srt", SAID)];
    let (mut core, _host) = film_folder("tools-layout-says", false, files);
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    read(&mut core, |c| c.transcript_open());
    ticks(&mut core, 3);
    assert!(!core.reads_own_subtitles());
    let how = "Press W to read this video's subtitles.";
    assert_eq!(core.transcript_status(), how);
    // Somebody asks, and they're read. Then they stay, however the tool is on screen.
    core.present_tools(&[(Tool::Transcript, Shown::ByCommand)]);
    ticks(&mut core, 1);
    assert_ne!(core.transcript_status(), how);
    read(&mut core, |c| {
        c.transcript_status() == "From the video's subtitles"
    });
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 2);
    assert_eq!(core.transcript_status(), "From the video's subtitles");
}

/// And for a recording that would have to be heard: for a layout alone nothing listens, so it doesn't say
/// "Listening…".
#[test]
fn a_recording_that_nobody_asked_to_hear_isnt_said_to_be_listened_to() {
    let host = FakeHost::new(Behaviour::Answers);
    let (mut core, _on, _) = playing(&host, 12.0);
    core.native_inspector = true;
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 3);
    assert_eq!(host.sounds_held(), 0);
    let how = "Press W to make a transcript.";
    assert_eq!(core.transcript_status(), how);
    assert_eq!(core.transcript_progress(), None, "and no bar for it");
    // Somebody asks: now it listens, and says so until there are words.
    core.present_tools(&[(Tool::Transcript, Shown::ByCommand)]);
    ticks(&mut core, 1);
    assert_eq!(core.transcript_status(), "Listening…");
    let heard = |c: &AppCore| c.current_transcript().is_some_and(|t| t.version() > 0);
    assert!(until(&mut core, heard));
    // What's been heard is said as it is, also when the tool is only laid out again.
    core.present_tools(&[(Tool::Transcript, Shown::ByLayout)]);
    ticks(&mut core, 2);
    assert_ne!(core.transcript_status(), how);
    assert_ne!(core.transcript_status(), "Listening…");
}

/// Describe's offer names the key that describes as the user has it: also when that's changed while the tool is
/// on screen, and without a promise about a key when the command has none.
#[test]
fn the_offer_to_describe_names_the_users_key() {
    let mut core = test_core();
    core.native_inspector = true;
    core.displayed_item = Some(0);
    core.panels.open_inspector(InspectorTab::Describe);
    ticks(&mut core, 2);
    let shown = |core: &AppCore| match core.tool_shown(Tool::Describe) {
        Some(InspectorSnapshot::Describe(panel)) => panel.body.clone(),
        other => panic!("the tool shows {other:?}"),
    };
    let offer = |key: &str| {
        let (label, key) = ("Describe", key.into());
        let action = Action::DescribeImage;
        DescribeBody::Idle(crate::panels::Offer { label, key, action })
    };
    assert_eq!(shown(&core), offer("D"));
    let _ = told(&mut core);
    let key = crate::keymap::KeyChord::parse("F6").unwrap();
    core.keymap.set_slot(Action::DescribeImage, 0, key);
    ticks(&mut core, 1);
    assert_eq!(shown(&core), offer("F6"));
    assert!(told(&mut core), "the shell hears of the new line");
    core.keymap.clear_slot(Action::DescribeImage, 0);
    ticks(&mut core, 1);
    assert_eq!(shown(&core), offer(""));
}

/// The shell says what's on screen, and the core still knows a few things better.
#[test]
fn a_tool_the_file_hasnt_got_begins_nothing_and_tab_hides_them_all() {
    let mut core = parked();
    let on_screen = |core: &AppCore| Tool::ALL.map(|t| core.tool_on_screen(t));
    core.present_tools(&[
        (Tool::Text, Shown::ByCommand),
        (Tool::Transcript, Shown::ByCommand),
    ]);
    // A photo has no transcript. The tool is on screen all the same, to say so.
    assert_eq!(on_screen(&core), [false, true, false, true]);
    assert!(!core.transcript_open() && !core.transcript_asked_for());
    ticks(&mut core, 2);
    assert!(!core.transcription.whole);
    let nothing = core.tool_snapshot(Tool::Transcript);
    assert!(matches!(nothing, InspectorSnapshot::Transcript(_)));
    // Tab hides them all, whoever put them there, and the shell hears that they went.
    effects(&mut core);
    core.panels.hidden = true;
    assert_eq!(on_screen(&core), [false; 4]);
    ticks(&mut core, 1);
    assert!(told(&mut core));
    assert!(
        Tool::ALL.iter().all(|&t| core.tools.seen(t).is_none()),
        "nothing is kept of them"
    );
    core.panels.hidden = false;
    ticks(&mut core, 1);
    assert!(told(&mut core), "and that they're back");
    // Without the shell's word it's the Inspector's tab again, and that's closed.
    core.present_one_panel();
    assert_eq!(on_screen(&core), [false; 4]);
}

/// Each tool says which item it's about. The next photo is another item, also when its text reads the same, so
/// its rows are never taken for the last one's. The shell isn't asked to draw the same thing again for that.
#[test]
fn the_next_photo_is_another_item_for_a_tool() {
    let mut core = parked();
    core.source = super::test_support::five_photos();
    let same = text_result(&[], &["A sign that says Ferry"]);
    core.recognized_text.insert(1, same);
    core.panels.open_inspector(InspectorTab::Text);
    ticks(&mut core, 2);
    let (before, version) = (counts(&core), core.tool_version(Tool::Text));
    assert_eq!(core.tool_about(Tool::Text), core.listed_item());
    assert_eq!(core.tool_about(Tool::Text).map(|a| a.1), Some(0));
    // What it showed is kept, and reading that makes nothing.
    let kept = core.tool_shown(Tool::Text).cloned();
    assert_eq!(counts(&core), before);
    assert_eq!(kept, Some(core.tool_snapshot(Tool::Text)));
    assert!(core.tool_shown(Tool::Describe).is_none(), "off screen");
    let before = counts(&core);
    effects(&mut core);
    core.displayed_item = Some(1);
    ticks(&mut core, 5);
    assert_eq!(
        made(&core, before),
        [0, 1, 0, 0],
        "made once for the new photo"
    );
    assert_eq!(core.tool_about(Tool::Text).map(|a| a.1), Some(1));
    assert_eq!(core.tool_version(Tool::Text), version + 1);
    assert!(!told(&mut core), "the same words: nothing to draw");
    // Other words on the next one are news.
    core.recognized_text
        .insert(2, text_result(&[], &["Pier 4"]));
    core.displayed_item = Some(2);
    ticks(&mut core, 1);
    assert!(told(&mut core));
}
