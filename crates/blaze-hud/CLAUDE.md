# blaze-hud — overlay compositing & the toast-icon workflow (crate-local context)

See the [shared guide](../../AGENTS.md) for style and asset policy.

## How the compositor works

Overlay panels (`hud.rs`) composite white outlined text **and optional icons**
into one software RGBA8 pill, drawn as a single alpha-blended quad — rebuilt only
on change, never per frame (off the photo hot path). Icons are FA `solid` SVGs: a
single `currentColor` path tinted white, with the text's black-outline pass for
legibility. They're vendored into `icons/` and rasterized via the same
`resvg`/`usvg`/`tiny-skia` stack `blaze-decode` uses (`icon::rasterize`). Text is
`fontdue`; subtitles have their own module (`subtitle.rs`).

> **Style decision (2026-06-28, owner):** we tried `duotone` first but switched to
> **solid** — "boring but reliable and effective." Duotone's 40%-opacity secondary
> layer muddied at toast size. Use **solid** for any new icon; don't reintroduce
> duotone without a reason.

## To add a toast icon

1. Find it in the local FA library:
   `D:\Media\fontawesome-pro-plus-7.3.0-web\svgs\solid\<name>.svg`
   (`ls svgs/solid | grep <kw>` to search; always the `solid` weight).
2. Copy it **verbatim** into `crates/blaze-hud/icons/<name>.svg`.
3. Add `pub const <NAME>: &str = include_str!("../icons/<name>.svg");` to
   `icon::assets` (`src/icon.rs`).
4. Show it: `show_toast_icon(msg, Some(icon::assets::<NAME>), ..)` for icon+text, or
   `show_toast_icon("", Some(..), ..)` for an icon-only square pill (e.g. rotate).

**Bundling.** `include_str!` embeds the SVG text. Check source redistribution
rights before adding artwork and use a redistributable solid glyph where possible.
The [Font Awesome notice](../../THIRD-PARTY-NOTICES.md#font-awesome-pro-icons)
describes build-time rasterisation. Reconcile that statement with the sources
embedded by `src/icon.rs` when reviewing the release bundle.
