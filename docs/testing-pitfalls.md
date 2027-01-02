# Testing pitfalls

Things that look like bugs in Blaze Viewer but come from the test setup. Each has cost someone an hour or more. Check
here before chasing a strange result from a screen capture, a timing or a test window.

**Add to it.** When something strange turns out to come from the environment, a tool or a quirk, or a stubborn bug has a cause
others would want to know, write it down here: the symptom as it looked, the real cause, the quick check that tells them
apart, and the date it bit. Keep it general (no paths, names or private details): the repository is public.

## Screen captures

- **A white strip along the bottom of a capture is usually the window going off the screen.** Windows captured with the
  capture API (Windows.Graphics.Capture) come back pure white (255, 255, 255) wherever the window lies outside the desktop.
  Test windows launched one after another cascade 26 px further down each time, so the strip grows by 26 px per launch,
  and on a small desktop (a Remote Desktop session, say) it soon starts. Before suspecting the renderer, compare the
  window's rectangle with `GetSystemMetrics(SM_CYSCREEN)` and `SM_CXSCREEN`, or give the test window a fixed size and place
  that fit. `PrintWindow` with `PW_RENDERFULLCONTENT` asks the window for its own pixels and isn't affected, which makes
  it a good second opinion. (Hit 2026-12-26: it looked like subtitles turning the letterbox white, in 0.8.0 too.)
- **The picture stays at the window's old size, with black to the right and below, after a test moves or sizes the window:**
  the capture API's copy of the window can lag a second or two behind a `SetWindowPos`, while the window has long been
  drawn at its new size. It also hides a message (toast) drawn meanwhile. `PrintWindow` with `PW_RENDERFULLCONTENT` shows
  the window as it is; or wait two seconds after a move before capturing. (Hit 2026-12-30: it looked like the viewer
  stopped drawing after a dialog closed.)
- **The picture area and toolbar white, while the menu and other window parts are drawn:** check which graphics adapter
  drives that monitor (`EnumDisplayDevices`: each `\\.\DISPLAYn` names its adapter). A Vulkan window *made* on a monitor
  of the board's own graphics, while Blaze draws on the card, showed nothing until the fix in `render_monitor.rs`; one made
  on the card's monitor and moved there works. `BLAZE_GPU=dx12` drawing fine tells it apart. It looked like a scale
  problem, as that monitor also had another scale, but a monitor on the card at the same scale was fine. (Hit 2026-12-29.)
- **A window playing a video captures as plain black, toolbar and messages included:** `PrintWindow` gets nothing of a
  window whose picture a video's swap chain presents. Judge a message shown during playback by its effects, or pause first.
  (Hit 2026-12-30: it looked like copying never showed its progress.)
- **Every capture all white:** the Remote Desktop session is disconnected (`query session` says `Disc`). Use the
  headless shots (`--egui-shot`, `--settings-shot`), which render offscreen.
- **Sizes that don't add up:** Remote Desktop replaces the physical display with a virtual one of another size and
  scale, and full screen and windowed sessions differ too. Note which display is active, and its size and scale, before
  comparing captures from different days.

## Driving a test window

- **Reading another process's edit control:** `GetWindowText` returns "" for an edit in another process, and
  `WM_SETTEXT` with a pointer into your own process puts junk there. Send `WM_GETTEXT` into a buffer of the right size,
  type the text as key presses, or judge from a capture. (Hit 2026-12-30: a field looked empty, and a path came out as
  two odd characters.)
- **Posted keys need their scan code** in `lParam` (`MapVirtualKey`): winit goes by it, so arrows posted with `lParam` 1
  do nothing, and a test that "Right doesn't change the photo" proves nothing. (Hit 2026-12-30.)

- **Post input only to windows the test launched**, never the real mouse or keyboard: the machine may be in use.
- **A posted click must arrive in one burst** (mouse move, button down, button up, posted together). With pauses between
  them, Windows reports the pointer leaving the window, because the real cursor is somewhere else, and egui sees no
  click. The same applies to a wheel: post a mouse move with each wheel message.
- **Held modifiers** (Shift, Ctrl) don't come from a posted key-down alone; see the helpers in the test scripts.
- **A posted `WM_LBUTTONDBLCLK` does nothing in the main window**: its class has no `CS_DBLCLKS`, so winit never handles that message,
  and egui makes a double-click out of two clicks. Post two bursts (move, down, up) less than half a second apart. A native child
  control that asks for double-clicks gets them as `WM_LBUTTONDBLCLK`.
- **`kill` in Git Bash doesn't stop a Windows Python process, nor the workers it started.** A load generator built
  with `multiprocessing` kept 32 cores busy after the test had "killed" it, and the next test run failed in unrelated
  places. Give such a script its own time limit, and check `Get-CimInstance Win32_Process -Filter "Name='python.exe'"`
  before trusting a run.
- **A posted key can't stand in for another keyboard layout.** Posting a French key's virtual-key code with the scan code
  of where it sits looks like it should, but winit takes the character from the scan code through the layout that's
  active, and ignores the virtual-key code for letters. The window sees a US key, and a fix for other layouts looks
  as if it does nothing. Test the decision with tables in a unit test, and the real thing with the layout installed.
- **A posted press and move over something that can be dragged starts a real drag**, and a real drag follows the real
  mouse: Windows' drag loop reads the actual button and pointer, not the posted messages, and may end at once as a
  drop on whatever is under the pointer. Never post a press followed by moves over rows that can be dragged out.
  For a box selection, filter the list first so that there's blank space, and hit-test the starting point
  (`LVM_HITTEST` returns -1) before pressing there. A list that's full has no blank space below its last row.
  (Hit 2026-12-29: no drop target was there, as the desk was locked.)
- **A list's field for a name closes as soon as it opens**, with the keyboard still in it and no Escape pressed. The
  ListView cancels its label edit when the list is moved or sized (`SetWindowPos`, even to the same place) or when an
  item's state changes (`LVM_SETITEMSTATE`), and a pane that lays itself out or applies the selection on its next turn
  does both. A backtrace from `LVN_ENDLABELEDIT` shows only system frames. Hold those back while the field is open.
- **A core test with a film in its deck passes on the Mac and on Linux, and fails on Windows**, in different places from
  run to run. Only on Windows does the core have a film's picture chosen by a worker of its own
  (`poster_select_supported`), and that worker's answer about a made-up film arrives in the middle of the test. Run the
  tests that way on any system with `BLAZE_WINDOWS_POSTERS=1 cargo test -p blaze-app-core --lib`. A test that hands in
  its pictures itself replaces `core.results`, so that nothing else arrives. (Hit 2026-12-30.)
- **A letter posted to a name's field is lost now and then while the field ends and opens again**, as Browse's does when
  files come in around it: one in five runs lost one letter of a word typed while files kept arriving. A posted key
  belongs to the window it was posted to, and when that window is destroyed before the key is read, the key goes with it.
  A key from the keyboard belongs to no window until it's read, and goes to whichever has the keyboard then. To tell
  them apart, note the window each letter was posted to and ask `IsWindow` a moment later: the lost letters went to a
  field that was gone. The app's own share (a key in the gap between two fields) was real, and fixed; what's left is the
  test's. (Hit 2026-12-30.)
- **A posted mouse move is undone at once when the real pointer is elsewhere**: Windows follows with `WM_MOUSELEAVE`,
  which winit turns into `CursorLeft`, so state set by the move ("where the pointer is") is cleared before the posted
  click arrives. A test of a click by position needs what the move left that a leave doesn't clear, or the click's own
  coordinates.
- **Clean up test copies by their path, not their name.** `Get-Process blazeviewer | Stop-Process` also ends the
  owner's own Blaze. Filter on `$_.Path` under the test's folder.
- **A menu's check mark moves when the item is chosen**, before the player has done anything. To see whether a
  track switch was confirmed, read `PB_AUDIO_TRACE=1` output ("active row -> N") from the redirected stderr.
- **A question is a huge pane of glass with its words in one corner (macOS 27):** the test gave the window another size while the
  question hung from it. Nobody can do that by hand, since a window with a question can't be resized. The Mac keeps the question's own
  window at its size and place, and stretches what's drawn. Size the window before anything can ask, or start the app with a saved size.
  The quick check: the same steps without the resize. (Hit 2026-12-29: a helper that sizes the window some seconds after the start,
  and a question that comes up at the start.)

- **No tooltip after a click, in anything egui draws, when the pointer jumps.** egui counts a pointer as moved only when it has a speed. A tool that puts it
  somewhere in one step (`xdotool mousemove X Y`) gives it none, and after a click egui waits for a movement before it shows any tooltip, so none ever comes. Go there in
  a dozen small steps some 10 ms apart, as a hand does. Before the first click a jump is enough, which makes it look as if the click had broken something. (Hit
  2026-12-30, in the Linux app on Xvfb.)
- **Some files of a big move, or of its Undo, stay behind, a different number each time:** the test was comparing the files' hashes in
  a loop while it waited, and on Windows a file that's open for reading can't be moved or deleted. Only count names until the app is
  done, then compare. The app's own message on stderr says "Bringing back … failed". (Hit 2026-12-31: 32 of 200 files.)
- **The Recycle Bin grows by a gigabyte in a few minutes:** Undo of a copy puts the copies there, as it should. Count the bin's items
  and bytes before and after a test, and use a move where many files are needed. (Hit 2026-12-31.)
- **The Recycle Bin's folder has far more `$I` files than the bin has items:** Windows leaves the `$I` file (old path, size, time of the delete) behind when
  something is put back, by Undo in Blaze or by the shell's own Restore. The bin neither shows nor counts those. Count the `$R` files, or ask
  `SHQueryRecycleBin`. (Hit 2026-12-31: 2,246 `$I` for 885 items.)
- **In a PowerShell script, a condition is never true inside `Wait-Until`, though it is outside:** a function sees the variables of whoever calls it, and
  `Wait-Until`'s own parameters are `$c` and `$ms`. A block that uses a `$c` of the script gets the helper's instead. Give the script's variables longer names.
  (Hit 2026-12-31.)
- **One press of Space moves two photos, in a virtual Mac only.** Keys sent to a Parallels machine as press, a pause of 80 ms and release can arrive held for a third of a second,
  which is longer than the quarter after which Blaze goes on by itself. It looks like a key that counts twice. Send press and release back to back, and log the key events inside the
  machine: one key-down without repeats means that it was held. (Hit on macOS 15, 2026-12-31.)

- **A size or date in Browse's list on Windows reads as empty, and never comes:** the row may be out of sight. The list only
  fills in the rows on the screen, so `LVM_GETITEMTEXT` gives nothing for the others. It also keeps its top row when rows
  come in above it, so a folder that returns can be above the first one in sight. `LVM_ENSUREVISIBLE` first, then read.
  (Hit 2026-12-31: a large folder seemed never to get its size back.)
- **A posted Ctrl+letter sometimes does nothing:** Ctrl isn't really down, and another window's keys can put the borrowed key
  state back in between. Look whether the command had its effect, and send it through the menu otherwise. (Hit 2026-12-31:
  Browse stayed closed, and all that followed looked wrong.)
- **After a change of Windows' theme, Blaze is one step behind, or half light and half dark:** the script wrote `AppsUseLightTheme` and sent
  `WM_SETTINGCHANGE` once. The answer that programs ask Windows for (`ShouldAppsUseDarkMode`) can be the old one at that moment. Switch it as a
  person does: choose Light or Dark in the box "Choose your mode" of Windows' Settings, through UI Automation. Three rounds of that were right in
  every part of the window. (Hit 2026-12-31.)
- **Words typed into the rename window arrive with letters missing, or its tabs ignore a click:** posted ones only. With `SendInput` every letter
  arrived, also with 5 ms between them. (Hit 2026-12-31.)
- **Blaze ends at once with exit code 0, and no window comes:** another Blaze is open, perhaps the owner's. A second start hands its files to that
  one and ends, also with a profile of its own, so the test may also have changed what the open one shows. Start the tested build with
  `--new-window`, unless the hand-over itself is being tested. (Hit 2026-12-31.)
- **A real click on a window of the test script's own process hangs the script, with the button down.**
  The press is handled on the same thread that still has to send the release.
  Give the window a process of its own, and a watchdog that lets go of the button. The same script
  works with posted messages, so it looks like Blaze hanging. (Hit 2026-12-31.)
- **Delete sent with `SendInput` or `keybd_event` arrives as the number pad's key** unless it's marked as
  extended (`KEYEVENTF_EXTENDEDKEY`). With it, Shift+Delete brings its question; without it, it didn't. By Windows'
  documentation the arrows, Home, End, Page Up and Page Down are extended keys too. (Hit 2026-12-31.)
- **A virtual machine's resolution belongs to the program that shows it.** A test asked Windows for 1920 x 1200 without
  saving it. The program put in a size of its own, saved that, and the old resolution was gone from the list, so nothing
  inside the machine could bring it back. Change only the scale there, and try resolutions on a real PC. (Hit 2026-12-31.)
- **After a change of scale, a script may measure the screen in scaled units.** The screen seemed to be 1067 pixels wide
  instead of 1600 while the window was measured in real ones. `SetThreadDpiAwarenessContext(-4)` once more after the
  change puts that right. (Hit 2026-12-31.)
- **A test window outside the screen isn't asked to draw when it's shown.** On the screen, `ShowWindow` brings a
  `WM_PAINT`. Far outside it brings none, so a test that counts them gets 0. `InvalidateRect`, or `RedrawWindow` with
  `RDW_INTERNALPAINT`, brings one there too. (Hit 2026-12-31.)
- **A test that waits for `WM_PAINT` passes on every desktop and fails in CI with 0 messages:** the runner is a service, and in a session without a screen Windows never asks a window to draw,
  not with `RedrawWindow` either. Send `WM_PAINT` with `SendMessageW` for what the window's own code does with it, and check the message loop only where a first count shows that windows are drawn.
- **A window switched off with `EnableWindow` still gets posted messages.** `PostMessage` with a key or a click
  goes round the lock, so a test that posts reports a fault that nobody can cause by hand. Test what's
  behind a question with real input. (Hit 2026-12-31.)

- **A button works in one build and not in another, always:** look at which window was in front before looking at the builds. A press gives the window the focus, and
  some things happen just then, such as Browse reading its folder again. Here the debug build's console was in front, so its window got no focus from the test's
  press, and the button worked. In the release build it never did, which looked like a fault of the optimizer and was one of ours. A test that presses a button does it
  once with the window in front, and with a tenth of a second between down and up, as a hand does. (Hit 2027-01-02.)

## Updates (Velopack)

- **Update.exe `apply` ends every process running from the install folder** before it swaps files, other
  Update.exe processes included ("Killing process" in its `--verbose --log` output). Something meant to outlive an
  update, such as a process waiting to start Blaze afterwards, has to run from outside that folder: a copy of
  Update.exe with `start --rootDir <install>` works.
- **Velopack writes no log unless asked.** Pass `--verbose --log <file>` to Update.exe to see what it did.

## On a Mac

- **A finished build "still shows the old app":** `open` brings a running copy to the front and never replaces it. Look at when the
  process started, quit it, and open it again. (Hit 2026-07.)
- **A launch or window problem that only one Mac has,** and that a scratch `HOME` doesn't bring back: macOS keeps preferences and saved
  window state for the signed-in user under the app's bundle identifier, whatever `HOME` says. Test launches and the
  installed app share them. To start clean, copy the app, give it another `CFBundleIdentifier` and sign it ad hoc. (Hit 2026-12-21: over a
  hundred clean launches passed, and then every one opened without a window.)
- **Quick Look shows old behaviour, or another copy's:** each copy of the app that was ever launched may have registered its own
  extension. `pluginkit -m -v -i <identifier>` shows which one is used. Unregister the copy (`pluginkit -r <appex>`) before deleting it. (Hit
  2026-12-10.)
- **No Neural Engine in a virtual Mac.** Core ML then uses the processor, which rounds a little differently, so a close
  decision can turn out otherwise. Apple's SpeechTranscriber isn't there at all. To tell: run the same thing on the real Mac with
  `computeUnits = .cpuOnly`. (Hit 2026-12-26: two voices in the virtual Mac and three on the real one, for the same recording.)
- **A panel looks washed out over something white, in a virtual Mac:** it may be drawn paler there than on a real screen. The gray names
  in Details had a contrast of 1.9:1 in the virtual Mac at the default opacity, and about that on a MacBook only at the lowest one. The cause
  isn't known. Measure colors and contrast of the system's materials on a real Mac. (Hit 2026-12-27.)
- **A command in a Windows VM prints nothing, or only its first lines:** `prlctl exec` can come back before a hidden process has written
  its output. Let the command write to a file and a marker after it, and wait for the marker. (Hit 2026-12-28.)
- **A capture of a Windows app's window shows only its upper left corner:** the capturing process isn't aware of the display's scaling.
  Call `SetProcessDpiAwarenessContext(-4)` before `GetWindowRect` and `PrintWindow`. (Hit 2026-12-28.)
- **`prlctl exec` says "PrlJob_GetRetCode: Invalid argument":** a long command lost its connection, or it never ran. Look at what it should have
  changed before starting it again.
- **The window stands still on a slow or dead share, and no Rust code is waiting:** Apple's own calls ask the disk, too.
  `URL(fileURLWithPath:)` looks whether the path is a folder (say `isDirectory: false`, or use `URL.media`), and
  `NSWindow.representedURL` fetches the file's icon, both right there on the app's own thread. `scripts/fs-trace` shows who asks.
  (Hit 2026-12-27: every step to the next photo did both.)
- **A pretend dead share that only holds up `open`** proves little: `stat`, `getattrlist` and `faccessat` went on answering, and
  the freezes above passed the test. Hold up every call that takes a path. (Hit 2026-12-27.)
- **Tests that decode a picture or open a film wait out their 10 seconds, only in the first run after a build, and never when you
  look:** the first call into Apple's frameworks asks which bundle the program belongs to, and for a bare program macOS reads the whole
  folder it's in. That's `target/debug/deps`, and with 400,000 files in it this took 5 to 15 s, with everybody else waiting for the
  same lock. `ls -f target/debug/deps | wc -l` tells. Run `scripts/clean-caches.sh --delete`. The app isn't affected, since it has a
  bundle. Take a `sample` of the hanging test, and look for `CFBundleGetMainBundle`. (Hit 2026-12-27.)
- **AVPlayer doesn't get ready in a test:** it needs the main run loop to turn. Waiting on a semaphore there blocks it.
- **Nothing from a `Task` arrives in a Swift test, and it times out after a loop with `usleep`.** What a main-actor task does after its
  `await` needs the main run loop. Wait with `RunLoop.main.run(until:)`; a loop that only ticks the core and sleeps never gets there.
  A test that ends a second later with `RunLoop` says that the code was right.
- **A crash on the first start that never comes back:** wiping the preferences, the settings and the graphics cache wasn't enough to
  see it again. It took a snapshot of a new Mac. With the Mac on for two minutes, a normal `open` crashed in three of three tries, and
  right after its startup in none of six, so three good tries there said nothing. The timing of a cold start decides.
  So try a release's first start on a clean snapshot several times, with different waits, in the front and in the background. (Hit 2026-12-28: the toolbar.)

- **A crash that looks like quitting:** Blaze was to close, and it was gone, so the test passed. Count the crash reports in
  `~/Library/Logs/DiagnosticReports` before and after. And after a crash or a `kill -9`, macOS asks whether to reopen the windows. That
  question takes the next key presses, so later tries look fine. In a test VM, `ApplePersistenceIgnoreState` turns it off, and
  `defaults write com.apple.CrashReporter DialogType none` does the same for "quit unexpectedly". (Hit 2026-12-28.)
- **The same app crashes on every start under one bundle identifier and never under another:** macOS keeps window state for each
  identifier outside the home folder (on macOS 27 with its `talagent`, under `~/Library/Daemon Containers`), so a throwaway `HOME`
  doesn't reset it and deleting the preferences doesn't either. When it remembers the app as having had no window, AppKit opens none
  and Blaze makes its own a moment later (`openViewerIfMissing`), in another turn of the run loop, where a view that's let go of is
  freed on the spot. A new test copy always gets its window the first way. So keep the identifier that showed a crash
  (`scripts/mac-launch-check.sh -i`), and before calling something fixed or gone, compare how the window was made: a call stack at
  the first `setStyleMask:` tells. (Hit 2026-12-28: a start into full screen died 3 of 3 under one identifier, 0 of 3 under two new ones.)
- **A crash in AppKit's layout with none of our code on the stack** (`-[NSView _layoutSubtreeWithOldSize:]`, `objc_msgSend`): something
  of ours ran inside that layout earlier and freed a view it was working on. `viewDidMoveToWindow` and `layout()` are called from
  there. Start the app with `NSZombieEnabled=YES`: it names the freed object. (Hit 2026-12-28: the window's frame view.)
- **A menu made for a test loses the Globe key from its shortcuts:** AppKit takes `NSEvent.ModifierFlags.function` only on items it
  knows, such as the one for the Mac's own full screen, and drops it from any other with a line in the log ("only supported for
  system-provided menu items"). So a test of what a press with the Globe key does can't build the Edit or Window menu as macOS fills
  them. Test the decision on the key and its modifiers. (Hit 2026-12-28.)
- **Fill and Center are in the Window menu on one run and missing on the next,** when a check reads the menu's items or asks it to
  perform a shortcut: macOS adds them, with Move & Resize, when the menu is opened, and again after the menu bar has been rebuilt.
  `NSMenu.update()` doesn't bring them. To see what a person sees, open the menu (`popUp(positioning:at:in:)` shows the same items)
  and look at a capture. (Hit 2026-12-28: Globe-Control-C still copied the photo, because the item for Center wasn't there yet.)
- **A menu item's title is right in the list and wrong on screen, or the other way round:** AppKit renames some items, like Enter and
  Exit Full Screen, when the menu validates its items, and a menu with `autoenablesItems` off never does. The accessibility title is
  what VoiceOver reads, and Help's search shows what a person finds. Look at all three. (Hit 2026-12-28.)
- **A command is done many times for one key press, though the core does nothing with a repeated press:** a ⌘ chord that's in the
  menu bar and not in the keymap gets its command from AppKit, and AppKit does a menu item for every repeat it's given. To see what
  the app gets, log `keyCode` and `isARepeat` in a local monitor that's installed before the app's own. A key held in a test Mac is
  a real held key: one press sent with `prlctl send-key-event --event press` makes the Mac in the VM repeat it by itself, with
  `isARepeat` true. (Hit 2026-12-29: a held ⌘⌫ moved eleven photos to the Trash in 2.5 seconds.)
- **A test menu says it has done a shortcut's command and has done nothing:** `performKeyEquivalent` sends the item's action through
  the application, and a test that runs alone has none until something asks for `NSApplication.shared`. With the whole suite it
  passes, because an earlier test made one. (Hit 2026-12-29.)
- **A test menu doesn't know ⌘⌫ from a key event made with `NSEvent.keyEvent`,** whatever characters it's given: AppKit matches the
  key above Return by what the keyboard event itself says. Make the event as the keyboard does, `CGEvent(keyboardEventSource:
  virtualKey:keyDown:)` with its flags and `.keyboardEventAutorepeat`, and wrap it with `NSEvent(cgEvent:)`. Letters match either
  way, but a key code means another letter on another keyboard layout. (Hit 2026-12-29.)
- **The window comes back from the Mac's full screen at a size nobody set, in one test and not in the next:** it depends on how the
  app was started. After a start without a file, SwiftUI shows the window at its own size and Blaze moves it afterwards. AppKit keeps
  where a window first appeared, or where a person last put it, and goes back to that when the screens change, which going into full
  screen is. With a file, Blaze's frame is there before the window appears, and the test passes. So try window sizes after a start
  without a file, too, and don't move the window by hand first. To see who sets a frame, replace `-[NSWindow setFrame:display:]` in a
  test library and print the call stack. (Hit 2026-12-28: 900 x 450 after every trip into full screen.)
- **The app forgets every setting, but only in the test VM:** it was opened with `launchctl asuser 501 sudo -u test open …`, so its `HOME`
  was `/`, where it can't write. `sudo -H` sets it right. `ps eww -p PID` shows what the app got. (Hit 2026-12-28.)
- **An update "didn't install":** the key that was to quit the app never reached it, and Sparkle installs only when it ends. Check
  that the process is gone before looking at the version. (Hit 2026-12-28.)
- **Works until you look away:** on the Mac the display link is silent for a window that's hidden, covered or minimized, and a test with
  the window in front never shows it. Try anything that goes on by itself with the window hidden, too. (Hit 2026-12-28: Play Folder.)
- **A drag can't be made in a test Mac without a person:** a program may not post pointer events there until somebody has allowed it
  by hand, and events put into the app's own queue begin no drag, because the Mac follows the real pointer during one. Hand the
  window's own table a made-up drag instead: an object that answers as `NSDraggingInfo`, with the files on `NSPasteboard.withUniqueName()`,
  to `draggingEntered`, `draggingUpdated`, `performDragOperation` and `draggingEnded`, in that order. That tries the app's own code in its
  real window. It doesn't try the sign at the pointer or what a real source allows, which stay for a person. (Hit 2026-12-29.)
- **Tests of a drop pass, and every real drag ends in "unrecognized selector":** the tests called the table's data source, and the fault
  was in a method only AppKit calls. A subclass of `NSTableView` had `draggingEnded` and called `super`. Swift compiles that, since every
  view is declared to have the method, but a table has none of its own. Check `instancesRespond(to:)` before such a call, and let a test
  go through the view's own methods to the end of a drag. (Hit 2026-12-29.)
- **A made-up drag "leaves" the table by itself:** the target was found with `hitTest`, and the table's ring for a drop is a view over
  the table. AppKit goes by who has registered for dragged types, not by who is on top. (Hit 2026-12-29.)
- **A test of "this view is drawn again" passes with and without the fix:** in a test's window, which isn't on the screen, AppKit marks
  a table's own views for display whenever the table's size changes, and a view's `needsDisplay` always answers no there (its layer's
  doesn't). In the real window AppKit left the stripe below a list's last row as it was drawn in the other theme, for the part a narrow
  window had hidden. Try such a fix in the real app with the steps that show the fault, before and after, and write no test that can't
  fail. (Hit 2026-12-29: a white strip under the list in the dark theme.)
- **A deliberate mistake did for real what the test only pretends:** the Mac's Swift tests load the core as it ships, so what keeps
  the core's own tests out of the Trash (`cfg!(test)`) doesn't hold in them. A test of "three files ask first" was tried against the
  mistake "always one file", one file needs no question, and a made-up picture went to the Trash of the Mac it ran on. A Swift test's
  core now refuses the Trash (`delete::leave_the_trash_alone`). A deliberate mistake that can delete, move or overwrite only runs with
  that guard in the built library: `strings` on the library finds "tests leave the real Trash alone". (Hit 2026-12-29.)
- **Two key logs, one added before the app's own `addLocalMonitorForEvents` and one after it, don't say what the app let through.** AppKit asks its monitors in no fixed order:
  with the same code one run asked the last one first and another run the app's own. Log inside the app's own monitor, what comes in and what it hands on. (Hit 2026-12-31.)
- **A button says "Expand Trip" in the code and in its test, and a screen reader hears "Forward":** a name set on an AppKit control doesn't reach
  assistive programs. For a button, a text field, a search field or an image view the system asks the control's cell, so
  `button.setAccessibilityLabel(…)` and `field.setAccessibilityElement(false)` change nothing that VoiceOver gets, and a test that asks the button
  passes all the same. A button with a symbol is then called by the symbol's name ("Forward", "go down", "add"), one with a drawn image by nothing.
  Name controls with `says(…)` and hide them with `saysNothing()` (`Says.swift`), which tell the cell, and let tests ask `said`. To see what really
  arrives without VoiceOver: ask the application as the system does, `NSApp.accessibilityHitTest(point)`, and read the label of what it returns. A
  walk over `accessibilityChildren` alone misleads the other way: SwiftUI forms give a control its name through `accessibilityTitleUIElement`, and
  rows and cells of a table only answer the older `accessibilityAttributeValue(_:)`. (Hit 2026-12-31: triangles, a + and a filter field in Browse.)
- **One Swift test about a song is skipped, or the Mac's tests "can't play anything":** `swift test` uses the core as `build-swift-host.sh` built it
  last. After `--no-ffvideo` that core knows no songs and no MKV, and a test that waits for a song used to fail after thirty seconds with "never: the
  song". Build with `--ffvideo` before running the Mac's tests, and read the number of skipped tests in the last line. (Hit 2026-12-31.)
- **"Failed to open test bundle", and not one Swift test ran:** a Rust test or clippy run with other features has put another core library in the place the tests load
  theirs from. Build the host once more, then test. And look for the line "Executed … tests": without it nothing has been tested, whatever else is printed. (Hit 2026-12-31.)
- **Tests that wait give up on the CI's machine, now and then, and never on your own:** it looks like a busy computer. Before believing that, compare the same test over several runs, the green
  ones too: `gh api …/jobs/ID/logs` has a time on each line. One that needs 29 of its 30 seconds every time isn't unlucky. Here the account's temporary folder was the suspect, as it's
  never emptied and tests of the file browser read the folder around their own. Give the tests a fresh one for each run. (Hit 2026-12-31, and on a developer's Mac two days before.)
- **macOS asks for the photo library in a virtual Mac, in the name of the tool that runs your commands, and nobody clicked anything:** a command sent into
  the machine walked a home folder. `find`, `du` or `ls -R` over `~/Pictures` goes into the photo library, and over the home folder into Desktop, Documents
  and Downloads as well. The question then names the tool (with Parallels, "prltoolsd"), not the app under test. The command hangs until its timeout and
  returns nothing, and the question stays up while a script reads text and looks at no picture; keys sent meanwhile may land on it. Never walk a home
  folder there: name the made-up folders one by one. After any command that walks folders, take a picture of the screen before the next key. If a
  question is up, leave it unanswered and put the machine back to its snapshot. (Hit 2026-12-31: a check that an archive had written nothing ran `find`
  over `~/Pictures`, and the question stood for four minutes before a picture showed it.)
- **The same question, for the music library, and the command only walked your own test folder:** the folder wasn't your own. A Mac's disk doesn't tell
  capitals from small letters, so a folder of made-up songs copied to `~/music` is `~/Music`, with the music library beside your files, and `~/movies`,
  `~/pictures`, `~/documents`, `~/public` and `~/library` are the system's as well. Copying into it asks nothing, which is why it goes unnoticed for days;
  the first helper that compares what arrived (`find … -exec shasum`) walks into the library. Put everything you send into one folder with a name that's
  nobody else's, never directly into the home folder, and let the copying helper refuse any other destination. A count gives it away early: the folder
  holds one entry more than you sent. (Hit 2026-12-31, hours after the entry above: four songs sent, five entries there, and the question stood for ten
  minutes behind a command that waited for its timeout.)
- **The same with a network drive that's connected in a virtual Mac:** even an `ls` of it through the tool that runs your commands hangs, and macOS asks whether that tool may
  "access files on a network volume". An `ls` of Desktop, Documents or Downloads asks the same way. Don't read a share from in there. Send the files in from the host instead, as a `tar` over the command channel. (Hit 2026-12-31.)

- **A table's headings look right drawn off screen (`cacheDisplay`) and wrong in the window, or the other way round.** In a window, AppKit blends the headings with what's behind them, so a small view in
  the table's own colour comes out as a lighter bar. Drawn off screen there's no blending: the same view is invisible, and a mask that's right in the window turns the headings black in dark. And a header
  view with a `draw` of its own gets an older look altogether. Anything about a table's headings needs a picture of a real window, in dark and in light. (Hit 2026-12-31.)

- **A fault that one person sees "often" and no test run ever shows, with a logger or without.** The window's title blinked with every photo, on one
  Mac, in some sittings. Three hundred changes of file in a test Mac showed nothing, and neither did three logged runs on that Mac: in none of them had
  anybody been in full screen before. SwiftUI repeats whatever `titleVisibility` it once found on its window, so after the first F the title was hidden
  again with every update and shown again a frame later, for the rest of the sitting. When a fault comes in some sittings and not in others, it's
  something done earlier in that sitting: ask for everything since the app was started, and try those things one at a time before the step that shows
  the fault. Here a recording read frame by frame said that no new title was needed, which ruled out everything about files. And anything set on a
  SwiftUI window "only for a while" may be written back by SwiftUI later: look at who calls the setter, with its stack
  (`scripts/mac-title-log.m`). (Hit 2027-01-01, task #463.)

- **A blink that somebody sees while dragging never shows in the test Mac.** Made-up drags with an event every 6 ms keep the virtual Mac so busy that it draws hardly any frames in between, and a watcher on a
  timer hardly runs. With one every 30 ms everything is drawn. Before trusting a run that shows nothing, put the fault in on purpose and see that the watcher finds it. (Hit 2026-12-31.)

## When something only appears after a click

- **Work is done, but the screen shows it once the mouse moves or a key is pressed.** That's a real bug, and tests rarely see
  it. The app sleeps until the core asks to be woken (`SetWake`). A tick looks at the panels first and takes in new results after that,
  so whatever arrives in a tick has to ask for one more. A recording that plays hides this, because every frame is a tick. Try such things
  paused, with nobody touching anything. For a test, only look when the part itself has asked (see
  `the_names_appear_without_touching_anything`). (Hit 2026-12-26.)

- **Something gives up, or says it's slow, right after a key press, but only when the app had been left alone.** `AppCore::now`
  only moves with a tick, so after a rest it's as old as the rest was long, and a wait that's measured from it is over at
  once. A test that ticks all the time can't show that. Set `core.now` back a minute before the command (see
  `a_copy_after_a_long_rest_has_all_its_time`). (Hit 2026-12-26.)

- **Something that a worker has finished shows up on the Mac and never on Windows, until the mouse moves.** The winit shell sets
  its alarm from the tick's `SetWake`, and the tick decides that before the shell has started what the tick asked for. So a
  tick that ends by starting a scan or an archive has to ask for one more. The Mac asks `work_pending` again afterwards,
  which hides it (see `the_app_stays_awake_for_what_the_answer_starts`). (Found in review 2026-12-27.)

- **A part does ask to be woken for its worker's answer, and the answer still waits for the mouse.** The part that waits had its
  turn earlier in the tick than the part that started the work, so at its turn there was nothing to wait for yet. Let the part that
  starts the work come back for it as well, and test by driving that part's tick alone, with nothing else to wake it (see
  `its_letters_dont_flash_up_before_the_picture`). In a test VM it never showed: a wake was never far. (Hit 2027-01-01.)

## Timings

- **A CI build on the same machine spoils any measurement.** The self-hosted runners build and test on the development
  machines. Check `gh run list` (and that no job is `in_progress`) before timing anything, and note it with the result. A
  push of your own starts one.
- **The first run of a GPU model is slow once.** ggml's Vulkan backend builds its GPU programs the first time a model runs
  on a PC (6 to 8 s), and the driver caches them, so later runs start in a fraction of a second. Don't compare a first run
  with a later one.
- **An egui animation throttled to 30 fps runs at 60.** egui takes a predicted frame (1/60 s) off every
  `request_repaint_after`, so 33 ms becomes 16. Add `predicted_dt` to the delay when the rate matters, and check
  `repaint_delay` in a test. (2026-12-26.)
- **Release and debug builds differ by an order of magnitude** for decoders and speech engines. Time release builds.
- **Over Remote Desktop, a held key draws a frame only every 33 ms, and anything that redraws more often looks faster.**
  The session's display isn't the monitor's. Held Space through 200 photos gave 27 photos a second without a toolbar and
  30 with the egui toolbar, whose redraw each photo kept the frames coming; on the 120 Hz monitor itself it was 54 and 56,
  and the loop woke on time (`PB_WAKE_DIAG=1` logs each timed wake against the one asked for). Time playback and blazing
  on the physical display: from an RDP session, `tscon <session> /dest:console` hands the session back to the monitor.
  `GetSystemMetrics(SM_REMOTESESSION)` says which you have. (2026-12-31.)
- **A test passes alone and fails in the whole run, with a count of 0 where 1 was expected.** It counted what a worker
  thread had done right after asking for it. Alone the thread is there in time. With every test running at once it's late.
  Run the whole crate's tests before trusting a new test, and wait for the count to move (with a limit) before checking
  that it doesn't move further. (2026-12-28.)
- **The median and p95 of a frame are fine, and one in a hundred takes ten times as long:** look for a lock that the drawing
  thread takes right after it has woken the workers. They all want it at that moment. The sum of all steps shows nothing,
  so time each function of a slow tick. Something that's only looked after on each tick can use `try_lock` and come back.
- **The headless navigation benchmark can show a photo in a fraction of a millisecond and report "MB at most".**
  Check `examples/nav_bench.rs` in `blaze-app-core`. Its counting renderer acknowledges a slot without a display,
  and `peak_mb()` samples RSS once at the end on Unix. Use the host for presentation timing and a high-water
  measurement for peak memory. Compare tick cost separately from the time spent sleeping between ticks. (2026-12-26.)
- **The tests' own count of memory doesn't see what FFmpeg takes, or any other C library.** `test_memory` in
  `blaze-app-core` counts what goes through Rust's allocator, which is what the attack tests print as "peak". FFmpeg's
  pictures come from the system directly, so most of what a film takes isn't in that number. For those, run a small
  program that does only that one thing under `/usr/bin/time -l` and read "maximum resident set size", once with an
  ordinary file for what the program takes by itself. A Flash file of 394 bytes took 2.3 GB that way, found by
  fuzzing and not by an attack test. (2027-01-02.)

## Builds

- **A running app keeps its DLLs**, so a rebuild can't refresh them and may leave an old one beside the new exe (the build
  warns "Could not refresh"). Close every Blaze Viewer the tests started before building.
- **`cargo` sits there for minutes with a throwaway `HOME`:** it's installing its own toolchain there. Set `CARGO_HOME` and
  `RUSTUP_HOME` to the real ones, too. (Hit 2026-12-26: 2 GB, and it looked like a test that hangs.)
- **Tests and test runs use disposable profiles.** Point `APPDATA` and `LOCALAPPDATA` at a scratch folder; a test that
  reached the real settings once wiped them.
- **A Windows build from task #338 on takes the installed release's speech models with it.** At its first start it moves
  `%LOCALAPPDATA%\BlazeViewer\models` and `\components` to `%LOCALAPPDATA%\BlazeViewer Data`, and the older installed Blaze
  then can't find them and offers to download them again. On a PC with a release installed, start such a build only with
  `LOCALAPPDATA` pointed at a scratch folder; copy a model into the scratch `BlazeViewer\models` to see the move too.
- **"Found invalid metadata files for crate" on Windows, for a crate that has just been built:** read the note below it. With "The paging file is too small for
  this operation to complete (os error 1455)", nothing is wrong with the file: the computer had no memory left to give while many programs were linked at once.
  See what else is running there, and run it again. The
  first sign is "memory allocation of ... bytes failed", and the compiler may say that it has a bug. The CI's Windows job now runs at most 16 compilers at once,
  since it used up the memory by itself. (Hit 2026-12-29 and 2026-12-31.)
- **A few tests of the core time out, always the same ones, and pass by themselves:** look how many entries `$TMPDIR` has. Tests that show a folder's
  neighbours list the folder around their own, and with 65,000 leftovers of earlier runs and many tests at once that takes too long ("no answer: ... tree
  true"). Run with an empty one: `TMPDIR=$(mktemp -d)/ cargo test ...`. (Hit 2026-12-29.)
- **`cargo check | tail` succeeds when the check fails,** since the shell reports the last command of a pipe. A second run is
  quiet too, because nothing is compiled again. Look for `error` in the output, or use `set -o pipefail`. (Hit 2026-07-14.)
- **A test break can stay on `main` unseen:** the winit app doesn't build on a Mac, and `cargo check` without `--tests` leaves tests out.
- **"Access is denied" on Windows for a file you've just made, and never on a Mac:** a file opened with `append(true)` may only grow there, so
  `set_len(0)` fails. Open it with `write(true).truncate(false)` and seek. Mac and Linux tests can't show it, so wait for the Windows run
  before anyone builds on new file code. (Hit 2026-12-26: every download failed there.)
- **`swift test` can't open its test bundle, "Library not loaded: @rpath/libavutil":** the last host build was `--release --bundle-ffmpeg`,
  whose libraries are only inside the app. Run `scripts/build-swift-host.sh --debug --ffvideo` first. (Hit 2026-12-28.)
- **A build carries the commit of another working copy:** two worktrees with the same `CARGO_TARGET_DIR`. Cargo tells the crates of a
  workspace apart by their place in it, not by where it lies, so both copies share one build-script result, and
  `rerun-if-changed` watches the `HEAD` of whichever copy was built first. The release script refuses such a program before
  signing; a local build just shows the wrong commit in About. Look for both commits in the exe
  (`grep -a -c <hash> blazeviewer.exe`). Give a second copy its own target folder, or run `cargo clean --release -p <crate>`
  for the workspace's crates before the build that counts. (Hit 2027-01-01, packing 0.12.0.)
- **A C file put back after a debug print still behaves like the debug build:** Cargo's `rerun-if-changed` compares times, and
  PowerShell's `Copy-Item` (like `cp -p`) keeps the copy's old modification time, so the C library isn't compiled again. A build that
  finishes in under a second after a C change is the sign. Look for a string of the change in the built DLL, and touch the file
  (`(Get-Item f).LastWriteTime = Get-Date`) before building. (Hit 2026-12-28 with the speech engine's shim.)

- **A folder's date is wrong on Windows, though nobody has touched the folder:** `DirEntry::metadata()` there comes from the listing of the
  folder above, which NTFS brings up to date some time later. Two looks at the same folder a moment apart differ. Ask the folder itself
  (`std::fs::symlink_metadata(path)`). (Hit 2026-12-29: a copy looked as if it hadn't kept its dates.)
- **A path loses the slash at its end on Windows:** a temporary folder's canonical path begins with `\\?\`, and joining `"trip/in/"` to such a
  one takes the text apart and drops the last slash. Join the name, and then an empty one: `root.join("in").join("")`. (Hit 2026-12-29.)

- **The test program ends with an access violation in `ucrtbase.dll` about once in four runs, after every other test has passed, and never with
  `--test-threads=1`:** two tests made a graphics device at the same moment with `wgpu::Instance::default()`. That asks for every interface, OpenGL
  too, and the OpenGL driver of a Parallels VM can't bear it. The app never asks for OpenGL. Make the instance with `blaze_render::gpu::backends()`, as
  the app does. To tell it from a fault in the code, let the two run at once 40 times with each choice. (Hit 2027-01-01: 6 of 20 before, 0 of 40 after.)

- **Tests that have nothing to do with each other time out together, and each passes alone:** several whole test runs at once. All of them make
  and remove their files in the same temporary folder, and with some 60,000 leftovers in there (`ls -f "$TMPDIR" | wc -l`) a listing that takes
  0.1 s took 8. Run one whole suite at a time beside a build, or two with few files. (Hit 2026-12-29: three Rust sets and the Swift tests at once.)
- **One test times out on the Windows runner after a change that has nothing to do with it:** look at how long the whole suite took. Here it had gone from 8
  to 21 seconds, because new tests forced a small file onto the disk (`sync_all`) thousands of times, and everybody else on that disk waited. The failed
  test's message named a reader that was still at work, so no answer had been lost. A flush is for a power failure, which no test can tell, so leave it
  out under `cfg!(test)`. (Hit 2026-12-29.)
- **A file that was just closed still seems locked, once in thousands of runs:** a program that another test starts has a copy of every open file until it
  really runs, and the lock goes with it. It never happens when the test runs alone. Try again for a moment in the test. (Hit 2026-12-30, with the
  list of an interrupted renaming, on the Mac.)
- **On the Mac, tests that decode a picture or open a film time out, but only while other suites run, and each run takes two or three times as long:** macOS
  looks for translations in the folder that the program is in, and for a test that's `target/debug/deps`. With 243,000 old files in there, a small PNG took
  more than ten seconds. `sample PID` shows threads in `CFBundleCopyLProjDirectories`. Count with `ls -f target/debug/deps | wc -l`, and clean with
  `scripts/clean-caches.sh --delete`. The app has a bundle of its own and isn't affected. (Hit 2026-12-30.)
- **A fix that passes its tests fails in the test machine, every single time, and builds that only differ by a log line hold.** The package that ran there was the one from
  before the fix. It has the same name and the same folder, and the copy that somebody had compared was the one on the host. Two people looked for a fault in the compiler and
  in AppKit for an hour. So read the build id **inside** the test machine right before each run (`PBBuildID` in the Info.plist, About on Windows), with a hash of the
  executable, and write both down with the result. (Hit 2026-12-31.)
- **A crate passes `cargo clippy -p blaze-app -p blaze-app-core` and `cargo test --workspace`, but `cargo test -p blaze-app-core` alone doesn't
  compile: "no `ILFree` in `Win32::UI::Shell`".** Cargo unifies a dependency's features across everything it builds at once, so the `windows`
  crate came with the features `blaze-app` asks for, and the core used a function behind one it doesn't ask for itself (`Win32_UI_Shell_Common`).
  Built on its own, or by another crate that leaves `blaze-app` out, it breaks. Check a change to one crate with `-p` for that crate alone, and
  add the feature to its own `Cargo.toml` or declare the call by hand. The compiler names the gating feature (`the item is gated behind`).
  (Hit 2026-12-31.)

- **Two builds that should differ in Browse's small pictures come out the same.** While Browse lists the folder that the viewer has open, it takes the pictures from the viewer's own
  strip, and what's measured is the strip. To see Browse make its own, view a photo in one folder and list another one, by its row in the sidebar or the address bar. The same
  goes for black or empty tiles that one person sees and another doesn't. (Hit 2026-12-31.)

- **A macOS test machine in Parallels stands still: clicks do nothing, and every picture of it is the same.** The display of the Mac around it had gone to sleep,
  and the machine's own window server waits for it. `caffeinate -d -i` on the Mac before the test, and look at the clock in the picture. (Hit 2027-01-01.)
- **A build fails, or an app has half of a change, and the code is fine.** Somebody, often the same person, changed files while it was being built. Long builds and
  checks go into a second working copy at a commit (`git worktree add --detach`), and work goes on in the first one. (Hit 2027-01-01.)
- **An app that was copied for a test lacks the change it was built for.** The build was still going on, and the old app was in its place. Wait for the
  build's own last line, and look for a word of the change in the program (`strings APP | grep WORD`). (Hit 2027-01-01.)
- **A font that's right by every test is drawn with its letters moved to the left.** The test read the outlines only. Systems move each glyph to the left side bearing
  in `hmtx`, and it was 0 for all of them. (Hit 2027-01-01.)

- **Hundreds of gigabytes of build output were deleted on a Mac, and the drive is as full as before.** Time Machine keeps a snapshot of each of the
  last 24 hours on the drive itself, and what was in one of them still takes its room. `tmutil listlocalsnapshots /` lists them, and Finder counts the
  room as free, while `df` doesn't. It comes back within a day. Build output that changes a lot belongs on a drive that isn't backed up
  (`CARGO_TARGET_DIR`). (Hit 2027-01-01.)

- **A test program on Windows ends with 0xC0000005, once in thirty runs and without a failed test.** A test draws something that asks Windows
  for a file type's name or icon (`SHGetFileInfoW`) or whether it's dangerous (`AssocIsDangerous`), and its thread has no COM. Other tests' threads have it and give it back, and the call
  lands in between. The window's thread always has it. Call `OleInitialize` at the start of the test, or better, let the
  function that asks hold COM itself (`open_with::Com`). To find such a place without a
  debugger: `AddVectoredExceptionHandler` in the test, printing `Backtrace::force_capture()`, and the suspects again and again. To be sure of the
  cause, let a third thread start and end COM in a loop meanwhile: then it crashes every time (`another_thread_may_end_com_while_windows_is_asked`). (Hit twice 2027-01-01.)

## Comparing pictures with a reference

- **Nearly every picture matches its reference, and real files still come out wrong.** Three things together hid that most labels were
  drawn a metre long: the references had the same mistake, since they came from an engine that leaves the length to the program around it.
  The comparison cut both pictures to the same size without a word. And all files made for the tests had the one setting that worked.
  So a wrong size has to fail on its own, a reference needs a second source now and then (the real program's window), and before a format
  is called done, somebody looks at a folder of real files, every one of them. For labels that's `label_png` in `blaze-decode/examples`.
  (Hit 2026-12-27.)
