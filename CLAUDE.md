@AGENTS.md

# Blaze Viewer in Claude Code

[AGENTS.md](AGENTS.md) is the shared project guide. If imports are disabled,
read it before starting. Edit shared rules there so Ember and Rowan stay in sync.

- [Where code goes](docs/where-code-goes.md) maps changes to subsystems and shells.
- [Testing pitfalls](docs/testing-pitfalls.md): results that come from the test setup, not the app
  (a white strip in a capture, a CI build spoiling a timing). Add each new one you find and solve.
- [Build and test](AGENTS.md#build-and-test) covers the Mac host, Windows codecs,
  Linux container and media checks.
- [Active tasks](.taskmaster/tasks/tasks.json) and the relevant plan's Handoff in
  [.taskmaster/docs](.taskmaster/docs/) show who is working on what.
- [Licensing and releases](AGENTS.md#licensing-and-releases) links the local release procedure.

Keep crate-specific guidance in the nearest `CLAUDE.md`. Check it against the
current implementation when editing that crate.
