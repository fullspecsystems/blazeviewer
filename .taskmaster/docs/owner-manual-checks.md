# Manual checks for JD

Things that need a person's eyes, ears or hardware. Nobody has to do all of it, and
nothing here blocks 0.9.0 unless it says so. Do a few whenever you're at the right
machine, starting at the top of each section.

**How to use it.** Tick a box when it looks right. If something is off, don't debug it:
tell Rowan which number, what you did and what you saw.

**How to keep it.** Agents add a check here when something ships that only a person can
judge, and remove it when it's ticked or no longer applies. Say what is already verified,
so JD never repeats a test. This replaces the subtasks of #168. Private file names
and paths go in `.taskmaster/local/notes.md`, never here.

## Pinned by JD

- [ ] **4. Night mode, with a variety of content.** Turn it on in Settings → Video, then
  **reopen the video**: a change only counts from the next time it opens. Use the same volume
  with it on and off. On the Mac use MKV files or discs, because MP4 and MOV play through
  Apple's player and don't change. On Windows any video will do. (#211. Shipped in 0.9.0, off
  by default. Levels are tested. Nobody has listened.)
  - [ ] A film with quiet talk and loud action. *Expect* clearer talk, softer explosions.
  - [ ] A quiet drama or documentary. Listen for hiss or room noise coming up in the pauses.
  - [ ] A concert or music video. Listen for the volume breathing in and out with the beat.
  - [ ] A long silence or fade to black, then something loud. *Expect* no jump or crackle.
  - [ ] A TV episode, which is even already. *Expect* little difference.
  - [ ] An old or home recording, in mono or plain stereo.
  - [ ] Seek and pause a few times. *Expect* no burst of sound when it starts again.

## Start here: shipped, but never seen or heard by a person

- [ ] **1. Windows PC · Live Photos with sound.** Open a real iPhone Live Photo, rest on it
  for two seconds and press **P**. Then press **P** right after arriving on another.
  *Expect* motion at once, sound in step, and a clean return to the photo. Try **M**,
  pause and replay. If it's wrong, start Blaze with `BLAZE_LIVE_PHOTO=animation` to get
  the old player back. (#216. Controls, frames and sound level are checked by agents on
  x64 and ARM64. Nobody has listened.)
- [ ] **2. Studio Display · HDR.** Open an HDR photo and an HDR movie next to an SDR photo.
  *Expect* highlights brighter than the SDR white, natural skin, and no jump in brightness
  between the poster and playback. (Levels are measured by tests. The last checks over
  Screen Sharing could not show HDR.)
- [ ] **3. Windows PC · HDR.** The same, with Windows HDR on. Then move Windows' **SDR
  content brightness** slider. *Expect* Blaze's white to follow it, highlights above it,
  and no crash when you drag the window to an SDR display.
- [ ] **5. Windows PC · film sound.** Play one movie with AC-3 and one with DTS for a minute.
  *Expect* dialogue at a normal level and in step. (#211, #168.6)

## Mac, on any display (Screen Sharing is fine)

- [ ] **6. The `blaze` command.** In Terminal: `blaze ~/Pictures`, `blaze` with a file, and
  `blaze --help`. *Expect* a window every time and nothing extra printed. If you ever get
  menus and no window, tell Rowan before quitting. (#223)
- [ ] **7. PDFs in archives.** Press **P** on a PDF inside a ZIP, page through, **⌘G** to a
  page, drag to select text and copy it, then **⌘↑**. *Expect* to land back on the PDF in
  the archive. Try a locked PDF, and Cancel.
- [ ] **8. Play/Pause key.** Play a movie, switch to another app and press the keyboard's
  Play/Pause. *Expect* the movie to pause and resume. With only photos open, it should
  control your music instead.
- [ ] **9. Movie controls.** In a movie with chapters: jump from the poster, skip with
  **⇧⌘←** and **⇧⌘→**, scrub while playing and while paused, and change audio and
  subtitles. *Expect* the bar to stay put and the Play button to match what happens on release.
- [ ] **10. Subtitles.** One picture track (Blu-ray) and one external `.ass` or `.srt`. Change
  **Picture size**. *Expect* sharp captions that move up clear of the controls.
- [ ] **11. Export.** Export a photo, a paused video frame and an oversized panorama.
  *Expect* the size estimate to be real, and a clear note when JPEG can't hold the size.
  Full script: `export-rung1-manual-test.md`. (#168.2)
- [ ] **12. Quick Look.** Space, column view and Gallery view on a mixed folder, and one file
  through Spotlight. Look hardest at WebM and WMV. (#168.14)
- [ ] **13. 3D models.** A notched mouse wheel zooms, a trackpad swipe turns, a trackpad twist
  rolls. (#168.3)
- [ ] **14. Delete and Undo.** **Delete**, then **⌘Z**, on a photo and on a Live Photo. Press
  Return on the permanent-delete warning. *Expect* the right photo back. (#168.11)
- [ ] **38. The file in the title bar, on a network drive.** From 0.11.2 on. Open a photo on a share and move the pointer onto its name in
  the title bar. *Expect* the small icon within a moment. Drag it into a Finder window or a mail, then **⌘-click** the name. *Expect* the
  list of folders. Then move the pointer away and hold Space through a folder there. *Expect* no hitches. (#345. The icon was seen in a test
  Mac, but nobody could try dragging it or the ⌘-click there.)

## Mac, with real displays or a disc folder

- [ ] **15. Two displays.** Drag the window by its toolbar between displays while a movie
  plays. *Expect* no jump, no lag and no moving 3D model.
- [ ] **16. Interlaced DVD.** Watch something with fast movement. Compare with
  **Settings → Video** automatic deinterlacing off, reopening the title each time.
  *Expect* smoother motion and no combing. (#207)
- [ ] **17. TV disc.** Play the end of an episode. *Expect* **Play Next Title**, and automatic
  play to stop before the extras.
- [ ] **18. Network playback.** Twenty minutes of a large MKV over the network, with a few
  seeks. *Expect* sound and picture still in step at the end. (#133, #168.7)

## Windows PC

- [ ] **19. DVD.** Motion, frame step and sound on an interlaced title. (#206, #207)
- [ ] **20. Delete and Undo.** **Del** then **Ctrl+Z** on a photo you don't mind losing, on a
  drive that uses the Recycle Bin. *Expect* the bin icon, then the photo back under its
  full name. (#220. Checked by agents with extensions hidden, shown and through links.)
- [ ] **21. Thumbnails.** **Shift+T** in your movie folder, then use the path bar to go up a
  folder and back into an archive. (#185, #219)
- [ ] **22. Redrawn icons.** Undo, Recycle Bin, Quick Sort, Muted and Spin at your normal
  scaling, in light and dark. Say which ones look off.
- [ ] **23. PDF text.** Select, copy and press **T**, on a normal page and a rotated one. (#182)
- [ ] **24. Touchpad.** Pinch, two-finger pan and turning a 3D model, with both settings of
  **Scrolling direction**. (#158, #168.5)
- [ ] **25. Big selections.** In Explorer, select several hundred photos and press Enter. Try
  `--new-window`. *Expect* one deck in the right order. (#93, #168.10)
- [ ] **26. AMD graphics, if you have access to one.** An AV1 or VP9 HDR video, smaller than
  full size, and one filmed in portrait. (#218)

- [ ] **32. The Copy question at 100% and 150% scaling.** Copy a photo with Ask first set in
  Settings → General. *Expect* all the text and both buttons to fit. (#107. Seen at 125% and
  175%, in both themes.)
- [ ] **33. New since 0.9.1, five minutes with a build of today's main.**
  - [ ] Right-click a folder in the Folders panel, at 100% and 150% scaling. *Expect* the menu at the
    pointer, and every item to do what it says. (#286. Tried with simulated clicks.)
  - [ ] Select a few photos with the panel closed. Point at the small count in the corner. *Expect* an X
    on its left, a label underneath that says what a click does, and nothing else to move. Click the
    circle: the photo is selected or taken out. Click the X: an Undo in the message. (#283)
  - [ ] Turn on Settings > General > Play videos and Live Photos in slideshows, and run one at 4 s through
    photos, a video and a GIF. *Expect* each video to play to its end, the next slide right after it, and the
    slideshow button to fill up from the left. Space goes on during a video, P pauses it. (#217, #292)
  - [ ] Hold an arrow key in a folder with many photos. *Expect* the date going by when they're too fast to
    see, and gone soon after you let go. (#268)
  - [ ] Copy an animated GIF, and then a JPEG. Paste each into a Teams chat with yourself and into a mail in
    the new Outlook, without sending. *Expect* one still frame of the GIF, and the JPEG as always. Say so if
    the GIF moves. (#282. Word takes the whole GIF, Edge one frame.)

- [ ] **34. A drive that's asleep.** Whenever you come across one: open a photo from a disk or share that has gone to sleep. *Expect*
  the window at once, a small note "Opening ..." with Cancel after a moment, and the photo as soon as the drive is awake, without
  touching the mouse. (#317, #322. Drives that never answer are checked on the Mac and on Windows, with what Blaze says about them.)

- [ ] **35. A window nobody sees.** With Play Folder on and a song playing, cover Blaze with another window for a song's length,
  then lock the PC for one. *Expect* the next song each time. Then open a video with the Transcript tab, minimize Blaze, and come back
  after the video's length. *Expect* "All transcribed". (0.11.1 review. Already seen: Play Folder goes on in a minimized window.)
- [ ] **36. Full screen on the other display.** Move Blaze to a display that isn't the main one, press **F**, quit, and open Blaze
  again, once with Startup set to Remember and once with Full Screen. *Expect* it opens full screen on that display, and doesn't crash.
  (0.11.1 review. Already seen on the main display: six starts in full screen, no crash.)
- [ ] **37. A French keyboard.** Only if you're willing to add the French (AZERTY) layout for a minute; remove it afterwards.
  With it chosen, in a folder of photos press **Ctrl** + the key marked A, then Ctrl + the key marked ",". *Expect*
  everything selected, then Settings. Then
  **AltGr+0** in the Transcript's search field: *expect* "@" typed. (#343. The rule is tested with tables for five
  layouts; posted keys can't simulate a layout, so this is the only check on the real thing.)

## Linux, if you feel like it

- [ ] **27. AppImage.** Open a folder, page through a PDF, copy its text into another app, and
  delete and undo a photo. (#168.12)
- [ ] **31. Linux · movies.** On a real Linux PC, play an MKV and an MP4 with talking for a
  minute, jump around with ← and →, and pause. *Expect* lips and voice together, also right
  after a jump, smooth motion, and a screen that stays on. (Sound, pausing, 5.1 and the
  screen request are tested in containers, where drawing is too slow to judge motion.)

## Low priority

- [ ] **39. Japanese input, Mac.** Only if you have a Japanese, Chinese or Korean input method and a transcript open: type a word in the search
  field, Space, Return. *Expect* Return to confirm the word, and the search not to jump. (#347. Tested without a real input method.)
- [ ] **28. AI-generated images.** Details on a PNG and a JPEG with generation data. (#168.8)
- [ ] **29. Shortcut hints.** They match your key bindings in menus and context menus on both
  systems. (#168.9)
- [ ] **30. Delete warning keys on Windows.** Enter, Esc, Tab and Space each do what the
  highlighted button says. (#168.11)

## Release day (agents do these, JD only if asked)

- Update from 0.8.0 on each platform: offered, installed on quit, right version afterwards.
- Fresh install on Windows x64 and ARM64, the DMG on a Mac, and both AppImages start.
- Help links open the right pages on the live site.

## Hardware or samples nobody has

- A Snapdragon Windows laptop. ARM64 is only tested in a virtual machine.
- A Windows PC that has never had Microsoft's HEVC extension.
- An iPhone Dolby Vision video (Profile 8.4).
- A UHD Blu-ray folder without Dolby Vision.

## Already checked by JD, no need to repeat

- 0.11.0, 2026-12-28, before the launch: podcasts and transcripts, the waveform, sound and panels on Windows, own labels, Apple Photos.
  "I've tried most of them and haven't noticed any issues." Labels on the MacBook in detail: letters, the Text tab and the width are right.

- The concert DVD across its layer change: no audible or visible glitch (2026-12-21, Mac).
- Movies through changing room light on the real displays, with a flashlight (Mac).
