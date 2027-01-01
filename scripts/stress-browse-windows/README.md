# Stress tests for Browse on Windows

These scripts start Blaze on made-up pictures, use Browse's native pane the way somebody in a hurry would, and check
that Blaze still answers, that the right files changed, and how it closed. Run them before a release and after changes
in `crates/blaze-app/src/browse_native/`.

They post messages to their own test window only and never empty the Recycle Bin. Only `front.ps1`, `contrast.ps1`, `contrast-look.ps1`, `filetypes.ps1`, `narrator.ps1`, `karaoke.ps1`, `across.ps1 -Case drag`, `packed-names.ps1 -Part drag`, `lyrics.ps1`, `panels-read.ps1`, `trashed.ps1 -ForGood`, `drag-out.ps1`, `drag-long.ps1`, `behind.ps1`, `after.ps1`, `settings-pages.ps1`, `pickers.ps1`, `full-display.ps1`, and `between.ps1`, `far.ps1` and `toolbar.ps1` with `-Mouse` move the real mouse. The clipboard
belongs to whoever uses the PC, so only `commands.ps1 -Case copy`, `across.ps1 -Case cut`, `far.ps1 -Case paste`, `batches`, `soon`, `after` or `close`, `kinds.ps1 -Case late` and some cases of `unmeant.ps1` use it: ask first. They put
back what was there as well as they can. Blaze gets a profile of its own, and it's muted.
The test windows do appear on the screen and take the keyboard, so tell whoever is using the PC first. On a PC that somebody works
on, start only after 20 minutes without a key or a move of the mouse, and set `BF_STOP_ON_INPUT` to 1: a test then stops
halfway as soon as somebody is back, puts back the clipboard and closes its window.

## Before a release

1. Build with assertions, overflow checks and symbols. In Git Bash, from the repository root:

   ```sh
   CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true \
   CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
   pwsh -NoProfile -File scripts/build-windows.ps1 -Release
   ```

2. Copy `blazeviewer.exe`, `blazeviewer.pdb` and the DLLs from `target/release` to a folder named after the commit, so
   that the next build doesn't replace them. Then, in PowerShell 7:

   ```powershell
   $env:BF_EXE = 'D:\builds\abc1234\blazeviewer.exe'   # required
   $env:BF_WORK = 'D:\browse-tests'                     # optional; a temporary folder otherwise
   ```

   Each script prints the name of the build's folder. Check it: a run on the wrong build looks like any other.

3. The random part, at least four seeds, with new numbers each time. These may run side by side:

   ```powershell
   .\random.ps1 -Seed 201 -Seconds 40 -Big 300 -Address
   .\random.ps1 -Seed 205 -Seconds 40 -Big 300 -Address -Outside   # while another program changes files
   ```

4. The fixed part, one after the other:

   | Script | Cases | What it checks |
   |---|---|---|
   | `delete.ps1 -Case` | `one`, `several`, `field`, `fielddel`, `sortfilter`, `reverse` | Delete and Undo, with an open field and while the order changes. Leaves a few made-up files in the Recycle Bin. |
   | `rename.ps1 -Only` | `1` to `4` | A rename never lands on another file or folder |
   | `fields.ps1 -Case` | `theme`, `gone`, `stay` | Light and dark with a field open, a network drive that goes away, a server that never answers |
   | `watch.ps1 -Case` | `shows`, `hidden`, `naming`, `newfolder`, `address`, `menu`, `select`, `folder`, `grow`, `twins`, `camera`, `return`, `scrollbar`, `confirm`, `shrink`, `waiting`, `gapkeys`, `gapends` | Files that other programs add, delete, rename or go on writing, while something is going on in Browse. `grow` takes `-Grow` seconds, `-Name`, `-Above` files and `-Stall from,to`, `camera` takes `-Control` (no files) and `-Pace` in ms, `scrollbar` takes `-Type` to type half the name before and the rest after. `waiting` presses random keys (`-Seed`, `-Presses`, `-Extra Arrows`, `Emoji`, `Tab` or `Esc`) while files keep coming in, `gapkeys` compares keys in an open field with the same keys while it waits to open again. `-Front` puts Blaze in front first |
   | `rename-window.ps1 -Seed` | any number | Random use of the window that renames several files at once. `-Outside`: another program moves some of them away and back. `-Regex`: with regular expressions |
   | `rename-cases.ps1 -Case` | `gone`, `long`, `many`, `leak` | The same window: files that go or whose new name is taken meanwhile, very long names, thousands of files, what Windows counts after 30 openings |
   | `drive-gone.ps1 -Case` | `copyto`, `moveto`, `copyfrom`, `movefrom`, `keys`, `film`, `song`, `photos`, `step`, `slides`, `list`, `grid`, `pdf`, `zip`, `browse` | A network drive that goes away in the middle and comes back. It's a folder of this PC as drive Q:. `-Media`: a folder with a `film.mp4` of about 100 MB and a `song.wav`. Look at the pictures it takes for the messages. `browse` asks whether Browse notices both by itself, also with `-By subst` |
   | `word-back.ps1` | none | Ctrl+Backspace in the filter, the address and a name in the sidebar |
   | `sidebar.ps1 -Case` | `look`, `random`, `clicks`, `fold`, `stay` | The sidebar with thousands of folders (`-Folders`) while another program makes, deletes and renames some, and somebody clicks, folds, renames and climbs. The rows must be the folders on the disk, in order, none twice. `random` takes `-Seed` and `-Seconds`, `clicks` measures how long a click keeps the window busy (`-Names f14,f7000`: between those). `fold` clicks the arrows. `stay` scrolls to the middle and looks whether the rows in sight stay there. After a click, the highlight, the arrow and the rows under the folder are checked too. |
   | `put-checked.ps1 -Case` | `here`, `named`, `grid`, `clash`, `gone`, `places`, `newfolder`, `bar` | Move and Copy Checked Files, from the File menu, beside the rows and on a folder's row: the words, where the files go, names that are taken, Undo, and places that aren't a folder |
   | `together.ps1 -Case` | `eye`, `fold`, `order`, `files`, `outside`, `newfile`, `gone`, `overlap`, `grid`, `tip`, `jump`, `keys`, `lost`, `bydate`, `eyegone`, `three`, `unfold`, `grey`, `rename`, `menus`, `filemenu` | Several folders viewed together, as rows with their files below. Look at the sheet of pictures it makes: the eye is painted, and no program can ask for it. `tip` reads the tooltips, `jump` looks whether the list moves while folders are being selected, `keys` who has the keyboard after a rename, `lost` presses Delete just after another program deleted the selected file. `grey` looks for what takes the blue from the selected row, `menus` right-clicks every row, `filemenu` uses the menu bar while something else is selected than the photo on screen. `-Flat` views folders without their subfolders |
   | `commands.ps1 -Case` | `delete`, `rename`, `advanced`, `copy`, `forever` | One command, every way to give it: the key, the menu bar, the row's menu, the toolbar and the photo's menu, with a folder, one file or two selected while another photo is on screen. `-In checked` and `-In viewed` do it among the checked files and in folders viewed together. `-Only "menu bar,toolbar"` runs only those |
   | `unmeant.ps1 -Case` | `rowmenu`, `busy`, `lastfolder`, `filter`, `start`, `swap`, `treename`, `undosoon` | Nothing goes that nobody meant: files come, go or are replaced between choosing and the command, while a menu, a question or a name's field is open. `lastfolder`: another program deletes the selected file. `swap`: another file of the same size and time takes its place |
   | | `undocopy`, `undomove`, `open`, `undolong`, `forgood` | Undo of what was pasted, after somebody has worked in it, put something else there, or has it open. **Uses the clipboard**, and deletes made-up files for good |
   | | `long`, `big`, `share` | Delete at a path of more than 260 characters, and of folders with 2000 files, a deep path, or an open file in them: into the bin as one item, and back by Undo. `share`: Delete and Undo of a copy on this PC's own share, where there's no bin, so Blaze must ask, and Undo removes only what the original still has. The account must be able to open `\\localhost\C$`. It deletes made-up files for good and stops unless Blaze lists exactly the folder it has made. It uses the **clipboard** |
   | | `twin`, `own`, `later` | Paste of what Blaze, Explorer or a plain list of files has put on the **clipboard**: exactly those files, moved or copied as the last of them said |
   | `shortcuts.ps1 -Case` | `photo`, `list`, `field`, `recursive`, `sort`, `oldkeys`, `close`, `enter` | Keys with Ctrl, Shift and Alt by the photo, from the list and in a text field: zoom, fit, 1:1, rotate, End, Recursive, Quick Sort. It reads the photo's direction and size from the window. `oldkeys`: a `keymap.toml` from before 0.12. `close`: closing with a half typed name never gives it, also while Blaze asks about five checked files (`-Checked 5`) |
   | `fullscreen.ps1 -Case` | `keys`, `field`, `turns` | Full screen and back with Browse open: the window, the list and an open name are as before. **It takes the whole screen** for some seconds |
   | `address-bar.ps1` | none | Clicks all along the address bar and says which folder each spot leads to |
   | `busy.ps1 -Case` | `new`, `filter` | No core stays busy after New Folder |
   | `front.ps1 -Case` | `drop`, `start`, `dialog`, `side` | Whether Blaze comes to the front and gets the keys: a photo dropped from Explorer, a second start, Settings, the mouse's side buttons. **It moves the real mouse and presses real keys** |
   | `across.ps1 -Case` | `key`, `cut`, `drag`, `pinned`, `stuck` | Moves between two drives (this PC's own share is the second one) with Undo. At every moment each file has to be whole on one side. `cut` uses the **clipboard**, `drag` the real mouse. It deletes its own files on the share for good |
   | `far.ps1 -Case` | `share`, `dialogs`, `gone`, `paste`, `batches`, `soon`, `after`, `close`, `drag`, `start` | Whether the window ever stands still for a folder on another computer, also one that doesn't answer. `batches` pastes lists with files from several computers and checks where each one arrives, `soon` how fast, `after` whether later pastes wait for a dead address. `drag -Mouse` **moves the real mouse** and opens `source.ps1`, a small window to drag from. Take another `-Nobody` (192.0.2.1 to .254) for each run: Windows remembers for a while that an address didn't answer |
   | `drag-out.ps1 -Case` | `same`, `keys`, `seen`, `off`, `taken`, `leave`, `others`, `inside`, `sidebar`, `archive`, `library`, `look` | Files dragged out of Browse to an Explorer window of the test's own and to other programs: moved on the same drive, copied to another, Ctrl, Shift, Esc, names that are taken, Explorer's own Undo. Every made-up file is compared by its content after each drag. `library` has folders in Apple photo libraries: whatever is in one is only copied, and with Shift Explorer takes nothing. `look` only takes pictures of what's at the pointer. **It moves the real mouse and presses real keys** |
   | `drag-long.ps1 -Case ... -Film` | `stands`, `soon`, `closed`, `asked`, `second`, `rename`, `delete`, `undo` | 1,500 small files and a large film, dragged to another drive (this PC's own share), with `-Move` moved there: how long Blaze stands still, and what becomes of them if Blaze is closed meanwhile or the same film is renamed or deleted in it. Needs 2.4 GB free for a while. **It moves the real mouse** |
   | `gone-next.ps1 -Gone` | numbers | The photo on screen and its neighbours are moved away by another program: the title, the count and the arrow keys |
   | `elsewhere.ps1` | none | A double-click on files that Blaze can't show: a document only after a yes, a program or a script never. `-NoShow` leaves out the file manager |
   | `arrows.ps1 -Case` | `list`, `sidebar` | The arrows of folders, for empty ones and for drives |
   | `many.ps1 -On` | `share`, `drive` | Delete with thousands of files selected: how long until the question. It's only ever answered with Esc |
   | `targets.ps1 -Case` | `rename`, `eye`, `all`, `trash`, `look` | Which files a command takes, by key, menu, context menu and button, with checked files here and elsewhere. It writes down what happened and judges nothing |
   | `rules.ps1 -Seed` | any number, `-Grid` | Random states and commands for the photo, the blue rows and the checked files, each compared with the rule: which files may go or get a name, and how many are checked afterwards |
   | `between.ps1 -Case` | `question`, `fast`, `held`, `sidebar`, `button`, `menu`, `refused`, `forgood`, `space`, `letters`, `mouse`, `message`, `typing` | Something changes between choosing, the command and the answer: a question stays open, Space or Return is held, the bin refuses a file. `-Mouse` with `button` or `mouse` **moves the real mouse**, and `mouse` presses a real key |
   | `selection.ps1 -Case` | `select`, `all`, `batch`, `space`, `full` | What stays selected after a filter, another order, folder or layout, and what Delete takes then. Checks that change while 200 files move. `full` **takes the whole screen** |
   | `kinds.ps1 -Case` | `pairs`, `late`, `pages`, `odd`, `again` | A photo with its `.xmp`, a film with its subtitles, All Files switched midway, a PDF, a ZIP, an empty folder, a read-only photo, a second start with other keys. `-Fixtures`: `crates\blaze-decode\tests\fixtures`. `late` uses the **clipboard** |
   | `tree.ps1 -Case` | `closed`, `checked`, `parts`, `live`, `pdf`, `quit` | Commands after a folder in the list was closed, on some rows of Checked, on a folder and a file in it, on a Live Photo and on a page of a PDF. `quit`: a key held while Blaze asks before it closes |
   | `marks.ps1 -Case` | `marks`, `soon`, `after` | Checks after Undo, and Undo right after a new name |
   | `trashed.ps1 -Case` | `back`, `keep`, `go`, `undo`, `stays`, `late` | File > Permanently Delete Trashed Items with the real Recycle Bin. `back` and `keep` delete nothing for good. The others need `-ForGood`: they click Delete Permanently with the real mouse, on made-up files of their own only, so **ask the owner of the PC first**. Every run compares the rest of the bin before and after |
   | `toolbar.ps1 -Case` | `names`, `press`, `focus`, `mouse`, `flash`, `reader`, `tip`, `live`, `rekey` | The toolbar as a screen reader gets it (`uia.cs`), in narrow windows, who has the keyboard after a press, how soon a change can be read, and whether the slideshow button is ever white. With `-Mouse`: hover, click and hold, `tip` (a tooltip open while the window changes) and `rekey` (another key in Settings). `reader` plays a screen reader that works inside the program: build `reader.dll` from `reader.rs` into the work folder first, as the case says. `BLAZE_TOOLBAR=egui` brings the older strip back to compare; `mouse` then needs `BF_NEXT_X` and `BF_INFO_X`, the middle of those two buttons in points from the left |
   | `contrast.ps1 -Theme "High Contrast #1" -Go` | the four contrast themes | Switched on and off while Blaze is open (`contrast.cs`): only the theme's colours on the toolbar's buttons, each icon at least 3 to 1 against what it's drawn on, and the same look as before afterwards. It changes the look of the whole PC for half a minute. |
   | `contrast-look.ps1 -Theme ... -Go` | the four contrast themes | The rest of Blaze in such a theme: round the photo, Browse's names, heading and arrows, Settings. Switched on while Blaze runs, and started with it. Versions without Browse or the toolbar work too, to compare. `-Off` switches the theme off again while Blaze runs, and compares with before. |
   | `cards.ps1 -Files ...` | `-Theme`, `-Button` | The card of an archive with what's in it: pictures of eight archives, in low and narrow windows. `-Button` counts the cards without their Open button, `-Resize 1500x760` after the window has had another size. `cards-7z.rs` makes the 7z whose names are encrypted, with the crate `sevenz-rust2`. |
   | `replaced.ps1 -How ...` | `inplace`, `renamed` | Another program changes the photo that Blaze shows: when does the new picture come? By itself, after another window was in front, after going on and back, or with F5 (`-Refresh`)? Works with old versions too. |
   | `packed.ps1 -Part ...` | `look`, `commands`, `again`, `wild` | Folders inside an open archive: into them and back out, every command for files in there (none may change the disk), back into the archive that's still open, and an archive with odd names, 3000 photos and 60 folders inside each other under random use. |
   | `packed-names.ps1 -Part ...` | `go`, `typed`, `more`, `commands`, `drag`, `export` | Archives with names that a path on Windows takes for something else, such as a folder `C:`. Every way in has to stay in the archive, and nothing outside it may change: compared are the test's folder, C:\, the user's folder, the scripts and the program's folder. `drag` moves the real mouse. |
   | `packed-big.ps1` | `deep`, `many`, `signs`, `wsl` | Archives that are small files but large inside: a photo in -Levels folders inside each other, 200,000 files, names with signs that end a text or turn it round, and a folder with the sign that WSL writes for a colon. Does the window answer, and does the memory stay small? |
   | `lyrics.ps1 -Song <folder>` | `-At`, `-Click`, `-Copy` | The words of a karaoke song in the Transcript tab: pictures at given seconds, clicks on words, and what Copy gives. |
   | `panels-read.ps1 -File ...` | `-Panel`, `-Words`, `-Late`, `-Lines`, `-Bar` | The panels that Blaze draws itself, as a screen reader gets them (through UI Automation, without Narrator): is a panel there with no input, also when the reader comes late, can its words be read, does every field have a name, and does pressing a line of a transcript go there, as a click does? `-Lines` also asks where the focus goes, and whether hidden panels are gone for a screen reader too. `-Bar`: the same for the playback bar. Moves the real mouse. |
   | `filetypes.ps1 -Part ... -Go` | `ask`, `menu` | Blaze registered as its installer does it (`filetypes.cs`): does a double-click in Explorer do what it did, or does Windows ask which program? Who is under Open with? (`-Choose`: and under Choose another app?) It takes Blaze out again and compares the registry. |
   | `narrator.ps1 -Part ... -Go` | `walk`, `press`, `toggles`, `after`, `quiet`, `control`, `panel` | Narrator itself, with the sound off (`sound.cs`): what it reads out for each button, and what its own Enter does. `toggles`: is a button's new state said after its press (`-Of` names the buttons)? `panel`: what it says about each line of a transcript (`-File`), and does its Enter go there? `after`: does Narrator stop at the text that says the new state when it walks on? `quiet` tries five ways to have such a text in a window of its own. `control` tries announcements from a window of its own (`notify.cs`): through a control's provider and from a live region Narrator says them, through Windows' own provider for a window it doesn't. It takes over the screen and the keyboard for half a minute. |
   | `closing.ps1 -With ...` | `nothing`, `uia`, `narrator` | How long Blaze takes to end while somebody reads its windows, and where it stands if it doesn't. |
   | `karaoke.ps1 -Case ... -Files ...` | `controls`, `words`, `zip`, `new`, `swap`, `playing`, `renamed`, `bin`, `iso`, `copying` | Songs with a `.cdg`, karaoke ZIPs, raw rips and disc images, whole, broken, replaced and half copied. `discs.ps1` makes the files. `playing` also needs `other\song.zip`, a second song. |
   | `from-older.ps1 -Case ...` | `first`, `settings`, `keys`, `begin`, `back` | Somebody updates from an older version (`BF_OLD`: its blazeviewer.exe, which writes the profile itself): the window, all settings, keys of their own (`keymap-0.11.2.toml` was saved by 0.11.2), where Browse begins, and going back. |
   | `honest.ps1 -Case ...` | `inuse`, `taken`, `twice`, `along`, `onename`, `readonly`, `renames`, `swap` | What Blaze says and does when moving, deleting, renaming or Undo only half works: a file held open, a name that's taken, two questions about deleting at once, a changed `.xmp`, a folder that lets nothing go, and two folders that swap names. |
   | `undo-bin.ps1 -Case ...` | `back`, `names`, `taken`, `junction`, `window` | Undo of Delete with the real Recycle Bin: permissions, dates, attributes and content as before, nothing left in the bin, nothing changed behind a junction, and what an open Recycle Bin window shows. |
   | `packed-new.ps1 -Only ...` | `move`, `replace`, `aside`, `write`, `gone`, `same` | Another program replaces an archive while Blaze is in it. The photos are red in the old one and blue in the new one, so a mixture of both shows. |
   | `nobin.ps1 -Case ...` | `share`, `moved`, `off`, `big`, `subst` | Delete where there's no Recycle Bin, or where a film is too large for it: does Blaze ask before it deletes for good? `off` switches this drive's bin off and puts the setting back. |
   | `behind.ps1 -Case ...` | `keys`, `viewer`, `toolbar`, `row`, `menu`, `title`, `space`, `free`, `acts`, `next`, `other`, `answer` | What still works behind an open question, with real keys and clicks. `acts` tries the toolbar, the menu bar, the rows and going up, and names each effect (`-Only` picks some by their name). `free` is the control: the same keys with no question. `-Over rename` has the rename window open as well, `-Over settings` has Settings open instead. |
   | `after.ps1 -Case ...` | `photo`, `list`, `full`, `message`, `password`, `hold`, `rename`, `away`, `share`, `second` | What comes after a question: is the viewer switched off during it and on again afterwards, does the next key arrive, and did another program come to the front (Windows' own reports)? `password` needs `-Rar` with the test fixture `encrypted.rar`. `share` opens the test folder over this PC's own share, where there's no Recycle Bin. `second` has one question follow another. |
   | `settings-pages.ps1 -Listen ...` | `no`, `uia`, `narrator` | From every page of Settings to every other, with nobody listening, with a program that asks for the window's parts, and with Narrator (`-Go`: it turns the sound off meanwhile). Its places are for a scale of 200 %. |
   | `nested.ps1 -With ...` | `dialog`, `menu`, `none` | Something asks Blaze to draw itself anew while Windows runs a message loop of its own: do the toolbar, the list and the dialog still get drawn, or does Blaze run in circles? `-By paint,minimize,size`. |
   | `full-display.ps1 -Steps 150%,125%` | `-Chain`, `-Minimized`, `-HalfOff`, `-Window`, `-Fresh` | In full screen while the display's scale or resolution changes: does the window fill the screen, how soon, is the photo as sharp as after going full screen anew, does Blaze rest afterwards, and where does F lead back to? It refuses resolutions in a virtual machine. |
   | `pickers.ps1 -Case ... -With ...` | `clicks`, `after`; `open`, `folder`, `export`, `sort`, `start` | Windows' own dialogs, with real clicks and keys. `clicks`: Next, Trash and a row are clicked while the dialog is up, and what that did is looked at before and after it closes. `after`: it closes with Esc, Cancel and a choice, and the next key comes at once. `sort` and `start` are the two folders in Settings. For `after -With start`, give one way at a time with `-How`. At 200 % only. |
   | `stuck.ps1` | `-Dialog`, `-Hidden`, `-Steps 200,150,100,200` | The same while a GIF plays and the display's scale changes (`scale.cs`, put back afterwards). |
   | `starved.ps1` | `-Beat 0,100,20`, `-With dialog`, `-With menu`, `-Film ...` | How long the toolbar, the list and the sidebar wait to be drawn while something plays. |
   | `rights.ps1 -Case ...` | `in`, `out`, `same`, `several`, `renamed`, `time` | Permissions after a move on the same drive, compared with a twin that the shell moves, after Undo, and how long a large folder takes. `several` moves nine checked files out of three folders, `renamed` renames photos into a shared folder that is there already (it uses the real mouse and keyboard). |
   | `sizes.ps1 -Part ...` | `numbers`, `links`, `drive`, `cloud`, `ask`, `share` | How large folders are, against made-up folders whose right size is known: hidden, compressed, hard links, over 4 GB, one that may not be read, junctions out of the folder and round in circles, a `subst` drive, a cloud drive of our own (`cloud.cs`), a share, and Calculate size. |
   | `sizes-busy.ps1 -Part ...` | `unseen`, `hold`, `sort`, `changes`, `away` | The same while there is much to add up: 100,000 files in 20,000 folders, made once and kept. Is anything added up that nobody can see, does a held key feel it, is the order right, and what happens after a change, a Refresh or a folder that goes away? |

## Reading the results

- `EXITED 0xC000041D`: a panic or a bad call inside a window procedure. Windows may keep no crash record of it.
- `HANG`: the main thread didn't answer for several seconds.
- `slow-<seed>.txt` in the work folder: the main thread's stacks at the first answer slower than 400 ms (ARM64 only).
- `gone`, `new`, `other content`: every file compared with how it was before. Each one has content of its own, so two
  files that swapped names show up.
- `script:` lines and `SCRIPT BROKEN` are faults of the script. Whatever came after them wasn't tested.

A seed repeats the same choices, but not the same timing, so a crash may need a few tries to come back.

## Traps

- **Prove that a test can fail.** The random part was tried on a build from before a known crash. Four seeds of four
  crashed it, but some other seeds didn't, so a single clean run says little.
- **A test that quietly does nothing looks like a pass.** Renames were skipped for many runs, and arrow keys did nothing,
  before anybody looked at whether they had any effect. Check the effect, not only that nothing broke.
- Two fixed tests at once take the keyboard from each other, and the address field closes when that happens.
- Leave the PC alone meanwhile. With a build running beside them, clicks get lost and closing takes seconds.
- Keys need a scan code and the extended bit, or winit ignores them: use `[B]::Key`, `[B]::Down` and `[B]::Up`.
- winit drops a pointer move to where the pointer already was. For egui windows, post the move, the press and the release
  together, at a slightly different spot each time.
- Places in Settings are written for 100% and multiplied by the window's own scale. Ask the window for it: a scale that
  was assumed sent every click a little beside its target. `fields.ps1` checks that each click did something.
- The list ends a name's field by itself when its scroll bar appears and whenever it scrolls, also when files come in above
  the first visible row. Whether a test sees that depends on how many rows fit, so `scrollbar` asks the list for its room.
  `-Ways "wheel;window lower"` runs only those. Set `BF_SYNC` to a time in Unix ms to run
  `camera`, `return`, `twins` or `scrollbar` in several windows at once: they begin and end together.
- To type into an egui window, use `Type-In`: the key must go up a little after it went down, or winit gives it no letter.
- Esc in an empty filter closes Blaze, by design. Type something first.
- "No field opened" can mean that another menu came up. Print the menu's items before looking for the reason elsewhere.
- `Wait-Until` has a parameter `$c`, and what it's given runs inside it: write `$script:c` in there for your own.
- With five checked files or more, Blaze asks before it closes, which looks as if it were stuck. Uncheck them first.
- While the pane's edge is held, Windows sends the real pointer's place in between the posted moves. Change the window's width instead: the picture keeps 240 points.
- The clipboard may be in another program's hands for a moment, above all in a virtual machine that shares it. Any call can fail
  then, `Clear` as well: try again, and never let such a failure skip the rest of the cleaning up. It cost somebody what they
  had copied.
- A posted click on something that Blaze draws itself (the toolbar, an egui window) gets lost now and then: the real pointer is somewhere else,
  and Windows says so right after the posted move. `[B]::Tap` posts many moves right before it, which helps, but not every time. After a lost click
  the photo may have the keys, so set everything up again before the next try.
- `InvokeVerb` with an empty verb opens the file in its program. A list handed over as one argument did that, and seven windows with a made-up
  picture were on somebody's screen. Say which verbs are allowed and stop at any other.
- `[B]::CtrlKey` sends Ctrl for the test window alone, and now and then Blaze sees only the letter: it lets go too early, because a sent message overtakes
  the posted ones. `[B]::Chord` waits, and does Shift and Alt as well. Look at the effect in any case. V alone checks the photo.
- + and - without Ctrl zoom for as long as they're held, so a key that goes down and up at once does nothing.
- Return in "Quit Blaze Viewer?" is Keep Browsing. Uncheck the files to close Blaze: Edit > Uncheck All is there while the photo has the keys. From the list the same entry is
  Deselect All, about the rows.
- Windows' own dialogs (Save As) are `#32770` windows, which `Dialog` doesn't see. Blaze can't close while one is open.
- The Recycle Bin writes the folder of a file with a path of more than 260 characters in another way, so a search for that folder finds nothing.
  Count the items, or better, see whether Undo brings the file back.
- A file that takes a deleted one's name within 15 seconds gets its time of birth, too. Wait 20 seconds for one that's really new.
- Files that are gone from the disk don't mean that Blaze is done: the next Undo may still be about the step before. Wait for the Edit menu to say it.
- A command that a menu doesn't have looks like one that did nothing. Look at the menu's items first.
- `Get-FileHash` needs `-LiteralPath`: `[0-9]` in a name is a wildcard otherwise, and three files that were there looked lost.
- To see whether a picture is out of date, read the window's own pixels (`[B]::Copy`) and compare them with a forced redraw.
- Text that a script sets in a field isn't typing: Blaze notes the field's text after a key or a caret move. `Put` sets the
  text and then the caret, so that a field which comes back has it.
- Click in the sidebar only on folders of your own, found by name: a fixed spot was somebody's Desktop once. `Rename-Key` does
  nothing when the file isn't in the list.
- Whether Blaze is in front matters: leaving it for another program gives a name only if it was in front when the field opened.
  Test windows mostly stay behind. `-Front` asks Windows for it, which can refuse (it did when another program was in
  front), so trust only a run that says `Blaze in front: True`. It takes the screen: not while
  somebody is working there.
- A field that the list ends stays shut only for a moment, so a key posted "in the gap" mostly comes too late. `gapkeys` puts
  the message that ends the field and the key into the queue one right after the other.
- A menu takes the keyboard from every other test window, which ends a name's field there. A key posted to a field that
  has just been closed is lost, which a real key wouldn't be: `camera` counts those and sends them again.
- A test window that closes hands the keyboard to the next one, and Blaze reads its folder again when it comes to the front.
  So something that should happen by itself is tested alone, or the log says when Blaze came to the front, as in `grow`.
- Windows keeps a growing file's size in its folder as it was until the file is closed, or until somebody opens it.
  Asking the file for its size in a test would change what Blaze sees, so `grow` only lists the folder.
- `PrintWindow` shows a control's unpainted corners black. That can be a real fault: look at the screen.
- `subst` makes a drive letter that Windows announces like a real drive's, coming and going, and needs no admin rights.
  `drive-gone.ps1 -Case browse -By subst` uses it. What's open on it stays open, so for a drive torn away use the share.
- Blaze watches the listed folder and those open in the list. A folder that's only open in the sidebar is read again when
  somebody goes there, so `sidebar.ps1` compares it with the disk only then.
- Read a tree with thousands of rows in one go in C# (`[B]::Walk`), and don't pipe the rows one by one.
- `-ceq` and `-cne` in PowerShell pass over invisible characters such as U+007F. Compare names with
  `[string]::Equals($a,$b,"Ordinal")` where those matter.
- In PowerShell an alias wins over a function, names ignore case (`$c` and `$C` are one, and a parameter `-Also` is the same as a variable `$also` further down), and `'x'*30,'y'` isn't the list
  that it looks like.
- Explorer answers no script while it drags, so everything that needs an answer from it has to be asked before.
- In a narrow Explorer window the middle of the title bar is the button for a new tab. Click to the left of the window's three buttons to bring it to the front.
- Explorer shows its progress window only after about a second, and holds neither of the two files open while it's paused. Whether it's still at work shows in the size of the copy.
- Explorer takes `\\localhost\...` for this PC and shows an error box, and the script that asked waits until somebody closes it. Give it `\\127.0.0.1\...`.
- A program that sends real input may bring any window to the front. A test of who comes to the front has to let the input come from another program.
- A test that's cut off by a time limit may leave the script, its Blaze and its Explorer window running. Look for them before the next one, and end only your own.
- Start Blaze with a folder when a test needs Browse: with a photo the pane stays closed.
- `fields.ps1 -Case gone` connects drive Q: to a folder of this PC and disconnects it again. It stops if Q: is in use. It
  needs an account that may open `\\localhost\C$`.
- Undo of a copy puts every copy into the Recycle Bin, as it should. A test that copied 200 files of 2 MB three times left 1.2 GB there. Move files
  where a test needs many of them, and count the bin before and after.
- A file that a test has open for its hash can't be moved or deleted meanwhile. `Snap` in a waiting loop made Undo of a big move fail. While Blaze works
  on files, only count their names.
- A picture of the window has the title and the menu bar in it, client coordinates don't. `In-Picture` turns a spot in the picture into the right one.
- Windows' focus doesn't say whether the list or the photo has the keys. The Edit menu does: Select All is the list, Check All the photo.
- Alt and a letter opens a menu with its first item chosen already, a context menu opens with none. So the same number of Downs lands one item lower.
- In full screen there is no menu bar to read or to use.
- A held key repeats after 250 ms to a second, and the repeats go to whichever window has the keyboard by then, also to a question that has just opened.
- Windows takes no input from a script while one of Narrator's own windows is in front, neither the mouse nor its closing keys. So the welcome window is switched off first (and that setting put back), and
  Narrator is ended by force if it stays.
- What Narrator says can be read back with "copy the last phrase" once it has been said to the end. So wait two seconds and read twice. Where it is shows the box that it draws, a window of the class `HighlightCursorClass`.
- A script that presses the real mouse on the title bar of a window of its own waits for itself for ever, with the button held down.
- Whatever a script changes on the PC (sound, theme, a held key) stays when a time limit cuts it off. Give it a limit of its own that's shorter, and print each line at once.
- `UiaRaiseNotificationEvent` with the provider from `UiaHostProviderFromHwnd` returns S_OK, and Narrator says nothing. Try a new way of telling a screen reader something in a window of the test's own first.
- Windows' question which program should open a file isn't among the top-level windows that `EnumWindows` shows as visible. Look for the process `OpenWith`, and look at a picture.
- Explorer closes its window when the drive it shows is ejected. Go back to a folder first.
- A posted click beside a card doesn't always give the photo the keyboard. Then P goes to the list. A real click and a real key do what a person's do.
- 0.11.2 sends an input itself when it opens Settings, which looks like somebody at the PC.
- `[B]::Front()` is the process in front, not the window. Compare it with `$P.Id`.
- Explorer hides the extensions, so two test files that differ only there look the same to `Name-At`. Take one at a time.
- The first announcement from a window that a script has just opened isn't heard, whichever way it's made. Repeat a comparison in another order.
- Keys for the list go to the main window (`$Main`), not to the list itself: posted there, they do nothing. The first runs of the archive commands "changed nothing" for that reason. Press the same keys once where they have to work.
- `Cmd` returns "no menu item like ..." instead of stopping. Write down what it returns: a wrong name for Next Photo looked like a list that doesn't follow the photo.
- Start Blaze in a folder of the test's own (`Set-Location` before `Start-Bf`): a path such as `C:name` leads to the current folder.
- The Recycle Bin's records (`$I...`) name a path of more than 260 letters with `\\?\` before it. A search for the plain path finds nothing.
- A file in the Recycle Bin has the bin's inherited permissions, not its folder's. Compare permissions (SDDL) before and after, not only content.
- Explorer's Recycle Bin window shows what the shell has been told, not what is on the disk. Look at the window and at `$Recycle.Bin`: either can be right alone.
- Blaze takes a `.cdg` along with its song only if there are graphics in it. A made-up one full of zeros stays behind, as it should.
- A row that is also in the previous folder is found before the new folder is listed, and the test cuts or clicks the wrong one. Go through a folder without it first.
- Windows refuses to rename a file over an archive that Blaze has open, but ReplaceFile, writing over it and moving it aside first all work. Try more than one way.
