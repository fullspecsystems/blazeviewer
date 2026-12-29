# Keys by what they print (task #353)

A shortcut is the key that prints its letter, on every keyboard. This is the plan for that, with what the
Windows and Linux shell still has to do.

## Why

Most of Blaze's keys are initials: M mutes, S starts the slideshow, R rotates. Through 0.11.2 a key without Ctrl or
Command went by its place on the keyboard, so that Z and X would sit side by side everywhere. On a US keyboard
nobody can tell the difference. On others the initials were gone:

| Keyboard | Command | The key it was on |
|---|---|---|
| French (Apple) | Mute | the one that prints `,` |
| French (Apple) | Zoom in / out | the ones that print `-` and `)` |
| German | Zoom in / out | an accent key and `ß` |

Menus, Settings and Help said "M", "=" and "-" all the while, the US names. The first half of this task made the
names truthful, and that's when it showed. The owner, 2026-12-28: single-letter shortcuts go by what the key
prints, on every keyboard.

Shortcuts with Ctrl or Command have gone by the printed letter since 0.11.2 (task #343). This makes it one rule.

## The rule for a press

`crates/blaze-app-core/src/shortcut_key.rs`, and its module comment is the reference. A key counts as what it prints
without Shift:

1. The digit row, the number pad and keys that print nothing keep their place.
2. A key that prints an ASCII letter counts as that letter.
3. A key that prints one of `, . / ; = - [ ] ' \` or a backquote counts as that sign, and `+` counts as `=`.
4. Everything else keeps its place: letters that aren't Latin, accented letters, keys that start an accent.

Rule 4 is what keeps the two keys right of P a pair on every keyboard. A French keyboard prints `^` and `$` there
and no `[` or `]` anywhere, so Slideshow Faster and Slower stay where a US keyboard has them.

A key keeps the name it was pressed with until it's let go (`PressedKeys`), also when somebody changes the
keyboard layout in between. Otherwise a key held to blaze would never be let go.

## The names people see

A key that's reached by what it prints is called that already, which is its US name. Only a key that still goes by
its place needs the name that's on it there, and only if no other key prints its sign. `shortcut_key::names` works
that out from what the whole keyboard prints, and a chord spells its key with it (`KeyChord::word_label`,
`mac_symbol`). So Slideshow Faster reads `^` on a French keyboard and `Ü` on a German one. A key that's reached by
a sign that only counts as its own is called by that sign: Zoom In reads `+` on a German keyboard, which has no
key that prints `=`.

- The keymap file keeps the US names, so it can go from one computer to another.
- A chord with Ctrl or Command keeps the US name: a keyboard may print something else with them.
- `<` and `>` for Shift with the comma and the period are shown only where no key has another name. A French
  comma types `?` with Shift.

The table is one for the whole process, in `keymap.rs`. A chord spells itself with no core in reach, at some 25
places in three shells, and there's one keyboard. In `blaze-app-core`'s own tests it's one for each thread.

## What a shell does

1. At the start and whenever the keyboard layout changes, call `AppCore::set_keyboard` with one
   `shortcut_key::Printed` for each of the 37 letter and punctuation keys (those `may_follow_its_print` lists):
   - `place`: the key's position, as for a press.
   - `prints`: exactly what the shell passes as `printed` for a press of that key without Shift, Ctrl or Alt.
     `None` for a key that starts an accent.
   - `shown`: what to call that key if it has to be called by what's on it: its letter as a capital (`Ü`), its
     sign (`$`), or the accent it starts (`^`). Empty if the shell can't tell.
2. Afterwards spell the menus' shortcut texts and the tooltips anew, and reload whatever keeps labels of its own,
   as a Shortcuts editor may. The core spells Help anew itself. A search in the editor goes by `word_label`.
3. For every press, pass what the key prints, as before. `shortcut_key`'s third argument, whether Ctrl or Command
   is held, decides nothing any more. It's still in the signature so that both shells compile, and goes when
   neither passes it.

An empty list, or no call at all, means the names of a US keyboard.

## What it costs

- A key that a keyboard doesn't print, and whose place prints another key's sign, can't be reached there at all.
  Apple's French keyboard: `/` (Keyboard Shortcuts). German: `]` (Slideshow Slower) and `/`. Their places print
  `=`, `+` and `-`, which zoom. A test pins this
  (`a_key_whose_place_prints_another_keys_sign_cant_be_reached`). The commands are in the menus, and somebody can
  give them another key. A second default key that every keyboard has would cure it. Not decided.
- Z and X, Previous Random and Random, aren't side by side on a French keyboard any more. They are two keys that
  work, and are called Z and X.
- A plain key that somebody recorded on another keyboard before this change is in their keymap file under the US
  name of its place, and moves to the key that prints that letter. The file has every command, defaults included,
  so it can't say which keys somebody chose. It isn't translated: that would rewrite a person's file on a guess
  about their keyboard. It gets a line in the changelog, as task #343 did.

## Handoff

### Fabio · 2026-12-28 · shared rule and macOS · branch `fabio/printed-keys`

- **Done:** the rule for every press, `Printed`, `names` and `AppCore::set_keyboard` in the core. On the Mac,
  `KeyPrint.swift` reads the keyboard layout's own table once for each layout, so a press never asks the keyboard,
  and `CoreModel.tellWhatKeysPrint` tells the core at the first menu install and on the system's notice that the
  layout changed. For a letter that isn't Latin the Mac passes the Latin one the layout prints with Command, so M
  still mutes on a Russian keyboard.
- **Checks:** `cargo test --locked -p blaze-core -p blaze-app-core` 2,525 passed, `-p blaze-mac-ffi --features
  ffvideo` 81, clippy with `-D warnings` and fmt clean, `swift test --package-path mac` 138 passed. The Swift tests
  read Apple's US, French, German, Dvorak and Russian layouts by name, so none changes the keyboard in use.
- **Tried in a macOS 27.3.1 test Mac**, release build, French layout, real key presses: the key that says M mutes
  and the one where US has M doesn't. X and Z step at random. `^` and `$` change the slideshow interval. The key
  that says `=` zooms in, the one that says `-` zooms out, and so does the one where US has `-`, by its place. A
  key recorded in Settings > Shortcuts is saved and shown as the letter on it, and works. Menu hints, tooltips,
  Help and Settings follow a change of the layout while Blaze runs, also with Settings open. A tap on a zoom key
  moves the picture very little: hold it, or compare with View > Zoom In, before reading it as nothing.
- **Also seen there:** Play Slower and Faster read `<` and `>` on a US and a Dvorak layout, `⇧ ,` and `⇧ :` on a
  French one, `⇧ ,` and `⇧ .` on a German one.
- **Not seen in the app yet:** `+` for Zoom In on a German keyboard. That came after the last build and has a core
  test.
- **Still owed on Windows and Linux:** the three steps under "What a shell does". Presses need no change there:
  winit already passes `key_without_modifiers` for every press, so with this core they go by print at once. Worth
  a look: a Russian or Greek layout gives no Latin letter, so those keys keep their place by rule 4, which on
  those keyboards is the Latin letter's own place. And AltGr, which arrives as Ctrl and Alt together.
- **Still owed everywhere:** the changelog line and the website handoff, with the two points under "What it costs"
  that people on other keyboards will notice.

### Ember · 2026-12-29 · Windows

- **Done:** `src/keyboard_layout.rs` reads the layout in use with `ToUnicodeEx` (flag 4, so an accent asked about doesn't land
  on the next real key) for each of the 37 places (`shortcut_key::printed_places`, new in the core), from winit's scan code
  for that place. `prints` is what a press passes: one character, `None` for an accent or more than one character. `shown`
  is the capital of a letter or the sign; the accent itself for a key that starts one; empty for a letter that isn't Latin,
  so a Russian or Greek keyboard keeps the Latin names, as on the Mac. `App::tell_keyboard` calls `set_keyboard` at the
  start and, when `GetKeyboardLayout` differs, before the next key event or when the window gets the focus back, then
  spells the menu hints anew (`KeyHints::refresh`) and re-asserts the menu state. Toolbar tips and the Shortcuts editor
  read the keymap live.
- **Checks:** clippy with `-D warnings`, the core's and `blaze-app`'s tests, and four of `keyboard_layout`'s own: the names
  (capitals, signs, none for Cyrillic and Greek), a Russian table renaming nothing and keeping places, all 37 told on the
  layout in use, and on a US layout every key printing its US name, so nothing visible changes there.
- **Not tried:** a real French or German layout on Windows (that's owner check 37, which needs the layout added for a
  minute). AltGr: the right Alt key arrives without Ctrl or Alt on a layout that has AltGr (winit leaves them out), and
  the table is read with no modifier held, so AltGr changes neither the names nor which key a press counts as.
- **Still owed:** Linux. winit has no layout table on X11 or Wayland; that needs xkb's keymap, so Linux shows the US
  names (presses already go by print there).
