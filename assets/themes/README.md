# Text themes

`jDracula.tmTheme` (dark) and `jAlucard.tmTheme` (light), by JD Lien. For the text viewer, #173. Not shipped yet. See the [plan](../../.taskmaster/docs/text-files-plan.md).

Both have the same 108 rules, so a piece of code has the same role in light and dark. They are variants of [Dracula](https://draculatheme.com), and seven of jAlucard's colours come straight from its [Alucard Classic palette](https://draculatheme.com/spec). Ship `LICENSE-dracula.txt` with them.

Converted from Sublime colour schemes. Load them with `syntect`'s `ThemeSet::get_theme`.
