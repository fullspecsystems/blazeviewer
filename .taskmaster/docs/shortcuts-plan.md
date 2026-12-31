# Shortcuts: a second set with Command and Ctrl (task #386)

The owner, 2026-12-30: "For frequently used operations, modifier-based shortcuts are more robust because then regular typing doesn't have to override them."
Since that night, letters typed in Browse's list go to a name (#384), so bare letters are shortcuts only while the photo has the keys.

## Rules

**A combination works everywhere, and a bare key is for viewing** (the owner, 2026-12-30: "a good one"). It's in `AGENTS.md`, so that everybody follows it. Menus show the combination.
A bare letter or number never does anything to a file.

1. **Nothing is taken away.** Bare letters stay for the photo. Whoever has their own keys in `keymap.toml` keeps them.
2. **What's about files, windows, panels and the app also has a combination**, and the menus show that one.
3. **The system's own meaning comes first.** Where Finder, Preview, Explorer or Photos has a shortcut for the same thing, that's the one.
4. **No new command gets only a letter.**
5. Never Ctrl+Alt on Windows and Linux: that's AltGr, which types characters on many keyboards. Never a key that macOS or Windows takes for itself.

## Done on 2026-12-30

| Command | Letter | Mac | Windows and Linux |
|---|---|---|---|
| Open File | O | Command-O (before) | Ctrl+O |
| Open Folder | Shift-O | Shift-Command-O (before) | Ctrl+Shift+O |
| Export | E | Shift-Command-E (before) | Ctrl+E |
| Show Detailed Info | Shift-I | Command-I (before) | Ctrl+I |
| Shortcuts | / | | F1 |
| Check | V | Command-K | Ctrl+K |

## The owner's decisions of 2026-12-30

"I think that Blaze Viewer should always be very fast and immediate to close, which relates somewhat to my privacy mandate."

| Command | Bare key | Mac | Windows and Linux |
|---|---|---|---|
| Zoom in, out | =, - | Command-+, Command-- | Ctrl++, Ctrl+- |
| Actual size **and back** | 0 | Command-0 | Ctrl+0 |
| Fit | 9 (was 8) | Command-9 | Ctrl+9 |
| Crop to Fill | 8 (was 9) | Command-8 | Ctrl+8 |
| Rotate right | R | Command-R | Ctrl+R |
| Rotate left | Shift-R | Command-L | Ctrl+Shift+R |
| Recursive | | Control-R, as before | Alt+R (was Ctrl+R) |
| Last photo | End | | |
| Quit | Esc | Command-Q, as before | Ctrl+Q |

- **Esc closes Blaze at once, with the file browser open too.** That's settled. The exceptions are a dialog, typing, and changes that would be very sad to lose.
- The bare keys stay. 0 going there and back, and R with Shift-R, are the ones the owner uses most. With Command or Ctrl each key does the same as without, so there's one thing to
  learn. That's why it's Ctrl+0 and not Ctrl+1 for actual size on Windows.
- **No Ctrl+W:** Blaze has one window.
- **Command-Return and Ctrl+Enter beside the photo only export in Export mode.** Outside it they do nothing. In Browse's list they're View.
- **Panels get no new keys for now.** That whole system may change a lot.
- **Quick Sort is Shift with 1 to 9 and 0**, for the first ten folders. It was 1 to 7, and Shift with 1 to 7 for folders 8 to 14. The owner: accidentally moving files by typing numbers "would be
  pretty annoying". Not Command or Ctrl, which have other meanings with numbers, such as the view in the browser. Folders 11 to 16 have no key out of the box. A bare number says which
  keys it is now, where a folder is set up, until 1 to 5 mean something else.
- **1 to 5 are kept free for star ratings** (task #405).
- Turning a photo with Command or Ctrl works from Browse's list, and the keys stay there. The button in the toolbar still hands the keys to the photo.
- In Browse's list Command or Ctrl with + and - still changes the size of the pictures, and without it zooms the photo.
- A saved `keymap.toml` gets the new keys where somebody hadn't changed the old ones (version 3 of the file).

## Open, for the owner to decide

- PageUp and PageDown for the pages while a PDF is open. PageUp leaves the document today. Everywhere else they stay with the folders: going from file to file has enough keys (the
  owner asked, 2026-12-30).
- J, K and L for films and songs.
- Whether Quick Sort from the list is wanted at all. Its commands say "This is for the photo on screen. Click the photo first." there today.
- On a French PC keyboard, - is on the 6 key, and the number row goes by its place. So zooming out takes the number pad there, with Ctrl and without. The same was true before.

Only by the photo, so a letter is enough: full screen (F, with F11, Globe-F and Control-Command-F beside it), Compare (Y), Random (X, Z), Slideshow (S, `[`, `]`), text in the
image (T), Describe and Ask (D, Shift-D), Play (P, with Space), Mute (M), Subtitles (C), audio track (A), single frames and speed (`,` `.`).
