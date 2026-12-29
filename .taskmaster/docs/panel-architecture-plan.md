# Several Tools, One Viewing Session

Rafael · 2026-12-28 · Source review at `bd0f1f85` · [Workflows and trial brief](viewer-workflows.md) · [Existing presenter decision, ADR-023](decisions.md#adr-023--hud-split-keep-the-cpu-compositor-for-ephemeral-overlays-move-rich-panels-to-real-ui-presenters)

**Proposed 0.12.0 scope, #351.** Let two tools describe one displayed item independently without slowing down ordinary viewing. Prove Details beside Transcript first. Keep the current one-tab presentation available on both hosts. The owner wants the underlying work in the next feature release after 0.11.x. The complete window design, Search integration and shipping every gesture are outside that commitment.

**Why now.** The first Mac trial showed the value of separating tabs. A user wants to read a transcript while checking tracks or chapters, or browse folders beside thumbnails. The real application uses the selected tab to decide what data exists, what work to start and where a command goes. Drawing another copy of today's inspector can clear a working transcript, point Copy at the wrong tool or start expensive work just because someone moved a window.

## Audit at This Revision

| Boundary | What the current code does | First regression to catch |
|---|---|---|
| [Panel state](../../crates/blaze-app-core/src/overlay.rs) and [presenter selection](../../crates/blaze-app-core/src/app_core_impl/panels.rs) | `Panels.inspector` holds one optional choice. `content()` resolves hidden, Help, Export and a single tab. `inspector_snapshot()` serves that effective tab. | Focus changes must not dismiss another visible tool. Preserve the current Help, Export, Escape and Tab rules in the legacy layout. |
| [Core tick](../../crates/blaze-app-core/src/app_core_impl.rs#L1938) | The selected tab gates metadata, OCR and auto-description. Outside that guarded block the tick constructs a visible snapshot before comparing with `last_inspector_snap`. Suppressing a notification still pays for building it. | An unchanged Text pane alongside a moving transcript must cause zero repeated Text builds. Never loop the old snapshot path once per visible tool per tick. |
| [Transcript](../../crates/blaze-app-core/src/app_core_impl/transcript_tab.rs#L228), [speech](../../crates/blaze-app-core/src/app_core_impl/transcription.rs) and [Describe](../../crates/blaze-app-core/src/app_core_impl/describe.rs#L504) | The preferred tab can fall back to Details. Opening Transcript can request the whole recording for speech. Waiting for a description model checks the chosen tab, backend and frame. | Reparenting does not cancel a valid wait or start a new job. A passive layout restore cannot request whole-file work. Test rapid navigation with #339. |
| [Mac bridge](../../crates/blaze-mac-ffi/src/lib.rs#L856) and [chapter links](../../crates/blaze-mac-ffi/src/lib.rs#L987) | One refresh replaces the row buffer, inline actions and listed chapters. #341 checks the item associated with a chapter action. | Refreshing another pane cannot replace a chapter's action table. Clicking an old row cannot seek a new recording. |
| [Mac host](../../mac/Sources/BlazeViewerMac/CoreModel.swift#L1403) | `refreshInspector` pulls the current rows. [Copy](../../mac/Sources/BlazeViewerMac/CoreModel.swift#L1620) and its label switch on `inspectorTab`. [`refreshTranscript`](../../mac/Sources/BlazeViewerMac/CoreModel.swift#L1640) clears presentation data away from tab 3. Following speech, Find and PDF text also test the single tab. | Copy, Find, selectable text, chapter seeks and live highlighting keep their own targets as first responder moves. |
| [Windows and Linux](../../crates/blaze-app/src/panels_ui.rs#L542) | `PanelFrame::snapshot` builds one inspector and conditionally a transcript view. | The existing presenter must stay functional during Mac exploration. Check both initializers, menu state and redraw after restore (#348). |
| [Folders](../../crates/blaze-app-core/src/app_core_impl/tree.rs#L344) and [thumbnails](../../crates/blaze-app-core/src/app_core_impl/thumbs.rs#L17) | Each tests a different value of one `left_tab`. The strip also defers work during held navigation. | Future Browse can need both. Keep tree expansion, viewport budgets, visibility checks and the hidden tree's ability to sleep. |

## Proposed Contract

Keep the small set of tools in [blaze-app-core](../../crates/blaze-app-core/src/panels.rs). Put deterministic policy in a testable module and orchestration in the matching `app_core_impl/` concern, following [Where code goes](../../docs/where-code-goes.md). Leave OS windows, coordinates, tab hit testing and first-responder handling to the host.

| Question | Owner and rule |
|---|---|
| Which item is this about? | Bind the viewer's displayed item to its source/session generation and relevant revision. Include page, frame, track or model when the result depends on it. Keep navigation target, browser highlight, playing item, compare pin and checked selection distinct. Never key actions by a filename or mutable list offset alone. |
| What can this item show? | Shared eligibility by media and source. Preserve a remembered preference across temporary unavailability. A detached tool may explain that a transcript is unavailable while another tool continues showing Details. |
| What is visible? | Each host reports its presented tools for the session. A collapsed group contributes only its selected tab. Apply a move or join atomically in one update. Compute a small union of current needs. Start with at most one presented instance per tool. |
| What work is authorized? | Distinguish a direct tool command, a user-enabled automatic policy, an existing job and a passive layout change. Read already available content freely within the session. A restore or new container alone cannot opt into analysis. |
| Which command goes where? | Scope toolbar and menu actions to the owning window, tool and item generation. Local text selection and normal editing shortcuts win. A panel button targets its panel even when another tool last had focus. Invalid targets disable or safely reject the action. |
| Where is it drawn? | The shell owns overlay, native panel, split pane and secondary window placement. Use session-only layout during trials. Moving a tool preserves scroll, selection and playback. The core receives no display geometry unless required to request content of a particular size. |

### Requests and Updates

1. On item change, retire stale action targets immediately. Show new facts, pending, unavailable or failure for the new item. A retained fade-out frame cannot receive input. Reject arrivals from another session, item or generation, including replacement under the same name.
2. Coalesce per-item requests across tools. Share existing facts and in-flight jobs. A direct Transcript command keeps its established whole-recording semantics where applicable. Preserve explicit Copy Text, Describe, subtitle and auto-describe behaviours. A passive restore can show “Transcribe” or “Describe” when there is no existing result. Do not turn a visibility update into a fresh user command. No extra off-device transfer.
3. Track changes where content is produced. A stable per-tool version plus binding lets the presenter skip unchanged data **before** constructing rows, flattening strings or crossing FFI. Split the transcript body from playback position and progress. A clock tick should move the highlight without rebuilding paragraphs. Include actions, eligibility, error state and chapter changes in invalidation tests.
4. A coalesced [`PanelsChanged`](../../crates/blaze-app-core/src/contract.rs) signal can remain during migration. Read only changed, visible payloads. Keep a bounded latest snapshot per tool and release obsolete data, including old Swift buffers. Never retain decoded media per window. Hiding the last consumer stops presentation-only work. Playback subtitles, deliberate tasks and already authorized exports have their own lifetimes.
5. Use the existing worker budgets and priorities. Held navigation and uninterrupted playback win. Avoid new allocations, blocking locks, I/O, model loads or thumbnail sweeps on the navigation path. No timer per window. A hidden tool may receive completion of work already requested but must not keep the app waking. Preserve the [privacy and source rules](../../AGENTS.md#privacy), including `ItemSource::beside`.

## Implementation Order and Exit Tests

| Slice | Build and prove before proceeding |
|---|---|
| 1. Characterize | Record the baseline at the actual implementation parent. Add failing tests for Details plus Transcript, two independent Copy targets, chapter links, passive restoration and content rebuild counts. Capture today's single-panel interactions as compatibility tests. |
| 2. Shared policy | Add tool-specific reads and explicit demand while retaining the old active-tab interface as an adapter. Exercise both `AppCore::new_host` and the [winit initializer](../../crates/blaze-app/src/main.rs#L1104). Keep HUD, Help and Export working. No change to default layout. |
| 3. Mac proof | Regenerate the bridge. Keep row actions, content versions and view state per tool. In an opt-in trial show Details alongside a live Transcript. Seek from each, switch focus, select text, copy, hide, rejoin and change files while playing. Repeat with Text and Describe waiting or unavailable. |
| 4. Compatibility | Exercise winit with one tool and the shared policy. Verify keyboard routing, modal blocking, FFI results, device playback, privacy and the measurements below. Only then consider the [tear-off interaction](viewer-workflows.md#make-separation-discoverable) for production (#352). Mac lab work can run independently. |
| Later | Extend visibility to Folders and Thumbnails for #260 after proving both sources remain bounded. Compare secondary layouts and Search reuse separately. Avoid a general docking engine or extracting a UI framework before a second consumer has demonstrated the same needs. |

### Performance and Privacy Gates

Use the [existing measurement discipline](pre-1.0/measurements.md) and [testing pitfalls](../../docs/testing-pitfalls.md). Run matched optimized builds on the same machine with synthetic inputs, disposable HOME and identical settings. Report hardware, refresh, fit, cold/prepared state, sample counts and p50/p95/p99. Keep submission, presentation and measured display latency separate. These are proposed checks, with no production timings from the lab.

| Trial | Evidence required |
|---|---|
| Closed, Tab-hidden, one tool, then two | Count wakes, row builds, FFI strings/bytes, requests and allocations over the same idle interval. Expect zero new presentation work from absent tools and zero repeated builds for unchanged payloads. Include a long Text result and a large expanded folder. |
| Hold Space, reverse, stop, zoom | Measure navigation cadence, first response and time to full quality separately. Aim for a ready frame within one refresh (about 8.3 ms at 120 Hz). No new disk queries on either UI thread or per-step work proportional to text or folder size. |
| Play, scrub, drag and resize | Measure frame drops, audio interruptions, position updates, body rebuilds and peak RAM/VRAM. Include a long transcript, a waiting model, a blocked source alongside a local one and late results after replacement. No duplicate jobs on detach or move. |
| Hide, close, switch display and reopen | Verify no lost windows, stuck keys, unbounded memory growth or stale actions. Check native and Quick Full Screen, both themes, VoiceOver, monitor removal, scale changes and both winit platforms. Verify existing no-write tests and observe off-device calls with automatic features disabled. |

**Roll back** if ordinary viewing regresses reproducibly beyond baseline variation, playback breaks, a move starts costly work, an action reaches the wrong item, or privacy changes. Keep a reversible switch to the single-panel presenter while experimenting. If shared scheduling regresses with that presenter, revert that slice too. Retire the switch only after matched results and interaction checks on both shells.

## Handoff

- **2026-12-28 · Rowan · parent `3d9fea88`.** The owner has put the filtered view of the open folder first ([Browse](selection-and-overview-plan.md#browse-the-open-folder-filtered-first-slice-2026-12-28), #260). Its core is built and doesn't touch panels, tabs or the inspector. The order of slices above holds for what comes after: tool visibility, with Folders beside Thumbnails and Details beside Transcript. #339 is done since this review: the speech model is kept for a minute between recordings, by the name it was asked for. #347 changed who keeps the keyboard when Blaze comes back to the front (`TextFocus.keepsKeyboard`) and leaves Return, Esc and the arrows to an input method (`TranscriptKey.kind`). Both have to survive.
- **2026-12-28 · Rafael · Viewer `1cc5c6d2`, rechecked at `bd0f1f85` after #342, Mac source review.** Traced the shared active-tab checks, Mac bridge and host, winit presenter and current chapter routing. #351 proposes the 0.12.0 foundation. #352 records the interaction work. Coordinate with #339 on speech model reuse and #260 on browser selection. No production change, benchmark, OS build or device check in this pass. The first implementation step is a failing two-tool test and a fresh baseline.
