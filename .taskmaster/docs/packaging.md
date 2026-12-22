# Windows packaging for Blaze Viewer

Blaze Viewer ships with Velopack. See the [release checklist](release-checklist.md)
and [signing notes](release-signing.md) for the current process. The original
WiX installer in ADR-018 has been retired.

## What the installer does

- Installs `blazeviewer.exe`, its codec DLLs and update support. Keep the
  `BlazeViewer` package ID and the architecture's update channel stable.
- The application handles per-user file associations and Explorer integration
  in `crates/blaze-app/src/default_app.rs`. Check the registered icon, open
  command, Start menu shortcut and folder action on a clean installation.
  Verify that uninstall removes the application's registrations.
- Check **Open with** for an image, a video and an archive. A user chooses
  the default handler in Windows Settings.

## Build and verify

Use native PowerShell and the matching architecture. The
[release script](../../scripts/release-windows.ps1) stages the app with
its dependent DLLs, notices and licences, then calls `vpk pack`. The
installer, packages and feed files land in `dist\feed`. Keep x64 and
ARM64 staging directories separate. Verify the signatures and the
`win` or `win-arm64` manifest before publication.

## The icon pipeline

- Source art: `crates/blaze-app/icons/blazeviewer.png` (1024²). The sky inside the frame is
  see-through (the unit test `the_app_icon_has_no_fill` checks all three files). Don't re-export
  it from `icons/blazeviewer-icon-v3.svg`, whose flames differ slightly.
  `icons/blazeviewer-icon-v3-windows.png` is a copy for the AppImage.
- `crates/blaze-app/icons/blazeviewer.ico` is a committed multi-size icon
  (16–256 px) generated from the PNG. Regenerate it with any PNG→ICO tool if the
  art changes (the one used was a tiny `image` + `ico` Rust helper).
- `build.rs` embeds the `.ico` + version metadata into the `.exe` (Explorer /
  taskbar / association glyph).
- At runtime the window/taskbar icon is decoded from the embedded PNG
  (`load_window_icon`), so it applies even on a build without a resource compiler.
- Velopack uses the same icon for the installer.
