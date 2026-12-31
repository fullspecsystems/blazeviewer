//! A server that goes silent in the middle of it, without saying that it's gone (task #391): it's asleep, or somebody has pulled the network cable. Nobody hears
//! about it, and whoever asks it for a file waits. The window mustn't. This does everything that a person can do, each with a photo from there on screen, and measures
//! how long the window's thread is held.
//!
//! It's to be run by hand, with a folder on a share and two commands that stop its server and let it go on. `scripts/silent-server.sh` does that in a container.
//! `BLAZE_SILENT_SHARE=/mnt/nas BLAZE_SILENT_STOP="pkill -STOP bindfs" BLAZE_SILENT_GO="pkill -CONT bindfs" cargo test -p blaze-app-core --lib -- --ignored
//! --nocapture a_silent_server`

use super::browse::folder_tests::viewing;
use super::browse::tests::{at, settle};
use super::browse_put::Put;
use super::*;
use std::process::Command;

const PHOTO: &[u8] = include_bytes!("../../tests/fixtures/orient6.jpg");

fn sh(name: &str) {
    let command = std::env::var(name).unwrap_or_else(|_| panic!("{name} is missing"));
    let done = Command::new("sh").arg("-c").arg(command).status();
    assert!(done.unwrap().success(), "{name}");
}

/// The server is silent as long as this is there. If the window is held for good, it answers again after a while, or nobody would hear which command did it.
struct Silent(std::sync::mpsc::Sender<()>);

const FOR_GOOD: Duration = Duration::from_secs(5);

impl Silent {
    fn new() -> Self {
        sh("BLAZE_SILENT_STOP");
        let (over, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if wait.recv_timeout(FOR_GOOD).is_err() {
                sh("BLAZE_SILENT_GO");
            }
        });
        Silent(over)
    }
}

impl Drop for Silent {
    fn drop(&mut self) {
        sh("BLAZE_SILENT_GO");
        let _ = self.0.send(());
    }
}

/// The longest time that the window was held: by the command itself, and by any tick after it.
#[derive(Default, Clone, Copy)]
struct Held {
    command: Duration,
    tick: Duration,
}

fn try_it(root: &Path, what: impl FnOnce(&mut AppCore, &Path)) -> Held {
    let _ = std::fs::remove_dir_all(root);
    for (folder, count) in [("trip", 9), ("trip/in", 2), ("other", 3)] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        for i in 0..count {
            std::fs::write(root.join(folder).join(format!("{i}.jpg")), PHOTO).unwrap();
        }
    }
    let mut core = viewing(root, "trip", 1);
    core.native_toast = true;
    core.settings.quick_sort = vec![crate::quick_sort::QuickSortSlot {
        folder: Some(root.join("other")),
        ..Default::default()
    }];
    // Something to undo.
    core.browse_focus(at(&core, "8.jpg", 0));
    core.browse_trash_picked();
    settle(&mut core);
    let mut held = Held::default();
    {
        let _silent = Silent::new();
        let since = Instant::now();
        what(&mut core, root);
        held.command = since.elapsed();
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end {
            core.now = Instant::now();
            let since = Instant::now();
            core.tick();
            let _ = (core.browse_view(), core.work_pending());
            held.tick = held.tick.max(since.elapsed());
            core.effects.clear();
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    if core.dialog_open {
        core.dialog_open = false;
        core.answer_delete_confirm(false);
    }
    // It answers again, and what was asked for is done.
    let end = Instant::now() + Duration::from_secs(20);
    while core.batch_running() || core.quick_sort_queue().busy() {
        assert!(Instant::now() < end, "it never came back");
        core.now = Instant::now();
        core.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    held
}

#[test]
#[ignore = "needs a share whose server can be stopped: scripts/silent-server.sh"]
fn a_silent_server_never_holds_the_window() {
    crate::file_stamp::late::as_in_the_app();
    type Act = Box<dyn FnOnce(&mut AppCore, &Path)>;
    let share = std::env::var_os("BLAZE_SILENT_SHARE").expect("BLAZE_SILENT_SHARE: a folder there");
    let root = PathBuf::from(share).join("blaze-silent");
    let away = matches!(
        crate::readers::Place::of(&root),
        crate::readers::Place::Drive(_)
    );
    assert!(away, "it has to count as another drive");

    // What asks somebody else, or leaves for another program.
    let not = [
        Action::DescribeImage,
        Action::AskImage,
        Action::Documentation,
        Action::OpenLibrary,
    ];
    let actions = Action::ALL.iter().copied().filter(|a| !not.contains(a));
    let mut all: Vec<(String, Act)> = actions
        .map(|a| -> (String, Act) {
            let act: Act = Box::new(move |c: &mut AppCore, _: &Path| {
                if a == Action::SaveRotation {
                    c.rotations.insert(1, Rotation::R90);
                }
                c.dispatch_action(a);
            });
            (format!("{a:?}"), act)
        })
        .collect();
    let mut also = |name: &str, act: Act| all.push((name.to_string(), act));
    also("nothing", Box::new(|_, _| {}));
    also("Quick Sort", Box::new(|c, _| c.quick_sort_to_slot(0)));
    also(
        "Browse: into a folder",
        Box::new(|c, r| c.browse_to(r.join("other"))),
    );
    also("Browse: up", Box::new(|c, _| _ = c.browse_up()));
    also(
        "Browse: into a folder and back",
        Box::new(|c, r| {
            c.browse_to(r.join("other"));
            c.browse_back();
        }),
    );
    also(
        "Browse: click a photo",
        Box::new(|c, _| _ = c.browse_click(at(c, "5.jpg", 0))),
    );
    also(
        "Browse: open a photo",
        Box::new(|c, _| _ = c.browse_open(at(c, "5.jpg", 0))),
    );
    also(
        "Browse: check",
        Box::new(|c, _| _ = c.browse_check(at(c, "5.jpg", 0), false)),
    );
    also(
        "Browse: delete one",
        Box::new(|c, _| {
            c.browse_focus(at(c, "5.jpg", 0));
            c.browse_trash_picked();
        }),
    );
    also(
        "Browse: delete a folder",
        Box::new(|c, _| {
            c.browse_focus(at(c, "in", 0));
            c.browse_trash_picked();
        }),
    );
    also(
        "Browse: delete two",
        Box::new(|c, _| {
            c.browse_focus(at(c, "5.jpg", 0));
            c.browse_pick(at(c, "6.jpg", 0), crate::browse_picks::Pick::Toggle);
            c.browse_trash_picked();
        }),
    );
    also(
        "Browse: menu on a row",
        Box::new(|c, _| _ = c.browse_to_trash(at(c, "5.jpg", 0))),
    );
    also(
        "Browse: rename",
        Box::new(|c, _| _ = c.browse_rename(at(c, "5.jpg", 0), "x.jpg")),
    );
    also(
        "Browse: new folder",
        Box::new(|c, _| _ = c.browse_new_folder()),
    );
    also(
        "Browse: copy into a folder",
        Box::new(|c, r| {
            _ = c.browse_put(vec![r.join("trip/5.jpg")], &r.join("other"), Put::Copy);
        }),
    );
    also(
        "Browse: paste",
        Box::new(|c, r| {
            _ = c.browse_paste_from(vec![r.join("other/0.jpg")], true, false);
        }),
    );
    also(
        "Browse: all files",
        Box::new(|c, _| c.browse_set_all_files(true)),
    );
    also(
        "Browse: view the folder",
        Box::new(|c, _| _ = c.browse_view_folder(None)),
    );
    also(
        "Browse: typing a path",
        Box::new(|c, r| {
            c.browse_open_address();
            c.browse_address_typed(&format!("{}/", r.display()));
            c.browse_address_go();
        }),
    );
    also(
        "open the photo again",
        Box::new(|c, r| c.open_paths(vec![r.join("trip/3.jpg")], None)),
    );
    also(
        "open two folders",
        Box::new(|c, r| {
            c.open_paths(vec![r.join("trip"), r.join("other")], None);
        }),
    );
    also(
        "another window in front, and back",
        Box::new(|c, _| c.came_to_front()),
    );
    also("quitting", Box::new(|c, _| _ = c.may_quit()));

    let mut slow = Vec::new();
    let count = all.len();
    for (name, act) in all {
        let held = try_it(&root, act);
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let line = format!(
            "{:6.1} ms, then {:6.1} ms at most: {name}",
            ms(held.command),
            ms(held.tick)
        );
        // A second is what `ask_within` waits. A tick asks nothing at all.
        let much =
            held.command > Duration::from_millis(1300) || held.tick > Duration::from_millis(100);
        if much || held.command > Duration::from_millis(100) {
            println!("{line}");
        }
        if much {
            slow.push(line);
        }
    }
    println!("{count} things to do, with a server that didn't answer");
    let _ = std::fs::remove_dir_all(&root);
    assert!(slow.is_empty(), "the window was held:\n{}", slow.join("\n"));
}
