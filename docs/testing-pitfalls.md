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
- **Every capture all white:** the Remote Desktop session is disconnected (`query session` says `Disc`). Use the
  headless shots (`--egui-shot`, `--settings-shot`), which render offscreen.
- **Sizes that don't add up:** Remote Desktop replaces the physical display with a virtual one of another size and
  scale, and full screen and windowed sessions differ too. Note which display is active, and its size and scale, before
  comparing captures from different days.

## Driving a test window

- **Post input only to windows the test launched**, never the real mouse or keyboard: the machine may be in use.
- **A posted click must arrive in one burst** (mouse move, button down, button up, posted together). With pauses between
  them, Windows reports the pointer leaving the window, because the real cursor is somewhere else, and egui sees no
  click. The same applies to a wheel: post a mouse move with each wheel message.
- **Held modifiers** (Shift, Ctrl) don't come from a posted key-down alone; see the helpers in the test scripts.

## Timings

- **A CI build on the same machine spoils any measurement.** The self-hosted runners build and test on the development
  machines. Check `gh run list` (and that no job is `in_progress`) before timing anything, and note it with the result. A
  push of your own starts one.
- **The first run of a GPU model is slow once.** ggml's Vulkan backend builds its GPU programs the first time a model runs
  on a PC (6 to 8 s), and the driver caches them, so later runs start in a fraction of a second. Don't compare a first run
  with a later one.
- **Release and debug builds differ by an order of magnitude** for decoders and speech engines. Time release builds.

## Builds

- **A running app keeps its DLLs**, so a rebuild can't refresh them and may leave an old one beside the new exe (the build
  warns "Could not refresh"). Close every Blaze Viewer the tests started before building.
- **Tests and test runs use disposable profiles.** Point `APPDATA` and `LOCALAPPDATA` at a scratch folder; a test that
  reached the real settings once wiped them.
