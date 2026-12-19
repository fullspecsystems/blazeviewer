import AppKit
import SwiftUI

/// The info-line **playback row** for a video (task 79.9 phase 5): a play/pause button,
/// elapsed time, a click/drag scrubber, and the total — the macOS twin of the winit/egui
/// row. Play/pause routes through the core action (so it matches `P`/the toolbar); the
/// scrubber seeks the native `AVPlayer` (which owns the clock). Position/duration come
/// from the player's periodic observer via `CoreModel`.
struct VideoPlaybackRow: View {
    let model: CoreModel

    private func chapterButton(forward: Bool) -> some View {
        let label = forward ? "Next chapter" : "Previous chapter"
        return Button { model.menuAction(forward ? "chapter_next" : "chapter_prev") } label: {
            Image(systemName: forward ? "forward.end.fill" : "backward.end.fill")
                .font(.system(size: 12))
                .frame(width: 18, height: 20)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(forward ? !model.canNextChapter : !model.canPreviousChapter)
        .help(label)
        .accessibilityLabel(label)
    }

    private func transport(withChapters: Bool) -> some View {
        HStack(spacing: 6) {
            if withChapters { chapterButton(forward: false) }
            Button(action: { model.toggleVideoPlay() }) {
                Image(systemName: model.videoPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 15))
                    .foregroundStyle(.primary)
                    .frame(width: 20, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(model.videoPlaying ? "Pause" : "Play")
            .accessibilityLabel(model.videoPlaying ? "Pause" : "Play")

            if withChapters {
                chapterButton(forward: true)
                Divider().frame(height: 14)
            }
            // Skip to the next item (task #94): with Space now the pause/resume toggle
            // over a live clip, this is the on-screen escape forward — the same
            // `skip_next` action ⇧Space dispatches. No prev twin: Backspace still
            // navigates backward unchanged (owner call, 2026-07-24).
            Button(action: { model.menuAction("skip_next") }) {
                // One triangle to a stop skips a chapter, two skip the file.
                // Keep this distinct even on a narrow bar or a chapterless clip.
                Image(systemName: "forward.end.alt.fill")
                    .font(.system(size: 12))
                    .foregroundStyle(.primary)
                    .frame(width: 24, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Next item (⇧Space)")
            .accessibilityLabel("Next item")
        }
        .fixedSize()
    }

    var body: some View {
        HStack(spacing: 11) {
            ViewThatFits(in: .horizontal) {
                transport(withChapters: model.chapterButtons)
                if model.chapterButtons {
                    transport(withChapters: false)
                }
            }

            // Elapsed time — its width is RESERVED to the total's width (the widest it can
            // ever be) so the string changing (e.g. "28:00" → "1:12:34" when you seek past the
            // hour, or "9:59" → "10:00") can't reflow the HStack and slide the scrubber
            // sideways. That reflow was a feedback loop: a click seeks → the label grows → the
            // scrubber shifts under the still-held cursor → SwiftUI reports a new local x →
            // `onChanged` re-fires → it re-seeks (owner, 2026-07-15: "the knob drifts off my
            // pointer and the film seeks while I'm just holding"). monospacedDigit keeps digits
            // uniform; the hidden total pins the slot, and `.hidden()` keeps it in the layout.
            ZStack(alignment: .trailing) {
                Text(model.videoTotal.isEmpty ? model.videoElapsed : model.videoTotal)
                    .font(.callout)
                    .monospacedDigit()
                    .hidden()
                Text(model.videoElapsed)
                    .font(.callout)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }

            VideoScrubber(model: model)

            if !model.videoTotal.isEmpty {
                Text(model.videoTotal)
                    .font(.callout)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }

            TrackPickerButton(model: model)
        }
        // Width is governed by the info-line pill (min/max); the scrubber fills what's left.
    }
}

/// One row of the subtitle track picker (task #99). `id` is the row's index in the core's
/// list — the currency `selectSubtitleTrack` takes, not a display detail.
struct SubtitleTrackRow: Identifiable {
    let id: Int
    let label: String
    let active: Bool
}

/// One row of the **audio** track picker (task #99). Menu-only, by owner call
/// (2026-07-15): audio language is a once-per-film choice, unlike subtitles which get
/// toggled constantly — so it doesn't earn a button on the playback bar.
struct AudioTrackRow: Identifiable {
    let id: Int
    let label: String
    let active: Bool
}

/// The track picker (task #99, owner placement 2026-07-15): a button to the **right of the
/// total runtime**, complementing the play button on the left, opening the subtitle track
/// list.
///
/// The list is pulled on open and never cached — it is per-file, and a cached one is stale
/// exactly when the user navigates.
struct TrackPickerButton: View {
    let model: CoreModel

    @State private var open = false
    @State private var rows: [SubtitleTrackRow] = []
    @State private var known = false

    var body: some View {
        // The rows are loaded HERE, before `open` flips — not in `.onChange`, which fires
        // after the popover has begun presenting and would show a frame of "Reading tracks…"
        // over a list we already had.
        Button(action: {
            if !open { reload() }
            open.toggle()
        }) {
            // Filled = on, outline = off — the button reports its own state, the same way
            // the play/pause icon on the far left of this row does.
            Image(systemName: model.subtitlesOn ? "captions.bubble.fill" : "captions.bubble")
                .font(.system(size: 14))
                .foregroundStyle(.primary)
                .frame(width: 20, height: 20)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Subtitles")
        .accessibilityLabel("Subtitle track")
        .accessibilityValue(model.subtitlesOn ? "On" : "Off")
        // `.top`: the playback bar lives at the *bottom* of the window, so the list opens
        // upward, over the picture. (AppKit only treats the edge as a preference and would
        // flip it anyway for want of room — but the preference should still say what we mean.)
        .popover(isPresented: $open, arrowEdge: .top) {
            TrackPickerPopover(rows: rows, known: known) { row in
                model.selectSubtitleTrack(row)
                reload()
            }
        }
        .onChange(of: open) { _, isOpen in
            // Pin the controls up for as long as the popover is anchored to them, and
            // re-arm the fade on close. Without this the bar decays out from under an open
            // popover on its 1.8s timer. (Also catches a dismiss-by-clicking-outside, which
            // never runs the button's action.)
            model.pickerOpenChanged(isOpen)
        }
    }

    private func reload() {
        rows = model.subtitleTrackRows()
        known = model.subtitleTracksKnown
    }
}

/// The picker's list. Deliberately dumb — it draws the rows it is handed and reports a
/// click; every decision about *what* the rows are lives in the core.
struct TrackPickerPopover: View {
    let rows: [SubtitleTrackRow]
    let known: Bool
    let select: (Int) -> Void

    /// Films carry mind-boggling subtitle counts (a 30-track Blu-ray rip is unremarkable),
    /// so the list scrolls past this rather than growing a popover taller than the display.
    private let maxHeight: CGFloat = 320

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Subtitles")
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 12)
                .padding(.top, 10)

            if rows.isEmpty {
                // 0 rows never means "no tracks" — the Off row would be there if we knew.
                // It means the probe hasn't landed, so say *that*.
                Text(known ? "No subtitle tracks" : "Reading tracks…")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 10)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(rows) { row in
                            TrackPickerRow(row: row) { select(row.id) }
                        }
                    }
                    .padding(.horizontal, 6)
                }
                .frame(maxHeight: maxHeight)
                .scrollBounceBehavior(.basedOnSize)
                .padding(.bottom, 6)
            }
        }
        .frame(minWidth: 220)
        // SwiftUI focuses the first button when a popover opens and draws a focus ring at the
        // *button's* bounds — outside the row's rounded highlight, and then clipped by the
        // ScrollView, so it came out a different width on every side. This is a pointer
        // affordance whose keyboard paths are `C`, `Shift+C` and the Playback menu, so the
        // ring buys nothing here; the hover highlight is the feedback. (VoiceOver is
        // unaffected — that reads the accessibility labels, not the focus effect.)
        .focusEffectDisabled()
    }
}

/// A single selectable row: a checkmark gutter (always reserved, so labels don't shift as
/// the tick moves) and the track's shared `track_summary` line.
private struct TrackPickerRow: View {
    let row: SubtitleTrackRow
    let action: () -> Void

    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Image(systemName: "checkmark")
                    .font(.system(size: 11, weight: .semibold))
                    .opacity(row.active ? 1 : 0)
                    .frame(width: 12)
                Text(row.label)
                    .font(.callout)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 4)
            .contentShape(Rectangle())
            .background(
                RoundedRectangle(cornerRadius: 4)
                    .fill(hovering ? Color.primary.opacity(0.1) : .clear)
            )
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(row.active ? [.isSelected] : [])
    }
}

/// A click/drag seek bar. Mousedown seeks immediately (a click responds at once); while
/// dragging, the knob follows the pointer locally (a periodic AVPlayer update must not yank it
/// away) and seeks are throttled for a live preview; release lands the exact end point, but
/// only when it differs from the last seek already sent — so a plain click doesn't seek twice.
/// The bar's displayed fraction is the player's when idle, the pointer's while dragging. The
/// track is inset by the knob radius so the knob stays within the bar's bounds at 0 % / 100 %.
struct VideoScrubber: View {
    let model: CoreModel

    @State private var hoverFraction: Double?
    @State private var dragging = false
    @State private var dragFraction = 0.0
    @State private var lastSeek = Date.distantPast
    /// The fraction of the most recent seek we actually sent, so the release can skip a
    /// redundant identical seek — a plain click already seeked on mousedown, and firing the
    /// same seek again on mouseup was a visible quirk (owner, 2026-07-15). `nil` between
    /// gestures.
    @State private var lastSeekedFraction: Double?

    private let trackHeight: CGFloat = 4
    private let knobRadius: CGFloat = 7
    /// At most ~16 live seeks/s while scrubbing (AVPlayer also coalesces). The release sends a
    /// final seek only when the release point differs from the last one already sent.
    private let seekInterval: TimeInterval = 0.06

    var body: some View {
        GeometryReader { geo in
            let width = max(1, geo.size.width)
            // The knob center travels [knobRadius, width − knobRadius], so it never overhangs.
            let usable = max(1, width - knobRadius * 2)
            let fraction = dragging ? dragFraction : model.videoFraction
            let knobX = knobRadius + usable * CGFloat(fraction)

            ZStack(alignment: .leading) {
                Capsule()
                    .fill(Color.secondary.opacity(0.35))
                    .frame(width: usable, height: trackHeight)
                    .offset(x: knobRadius)
                Capsule()
                    .fill(Color.accentColor)
                    .frame(width: max(trackHeight, knobX - knobRadius), height: trackHeight)
                    .offset(x: knobRadius)
                if !model.chapters.isEmpty {
                    ChapterTicks(marks: model.chapters, duration: model.chapterDuration, width: usable)
                        .equatable()
                        .frame(width: usable, height: trackHeight + 4)
                        .offset(x: knobRadius)
                }
                Circle()
                    .fill(dragging ? Color.accentColor : Color.primary)
                    .frame(width: knobRadius * 2, height: knobRadius * 2)
                    .offset(x: knobX - knobRadius)
            }
            .frame(maxHeight: .infinity)
            // The glide comes from the model (it animates only normal forward playback steps
            // via withAnimation; jumps snap). No implicit animation here — that would glide the
            // jump-to-0 on a new video/replay too.
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in
                        let f = clamp((value.location.x - knobRadius) / usable)
                        dragFraction = f
                        if !dragging {
                            // Mousedown: seek immediately so a click responds instantly.
                            dragging = true
                            model.scrubbingChanged(true) // pin the controls up
                            lastSeek = Date()
                            lastSeekedFraction = f
                            model.seekVideoFraction(f)
                        } else {
                            // Dragging: throttled live preview of where you're scrubbing to.
                            let now = Date()
                            if now.timeIntervalSince(lastSeek) >= seekInterval {
                                lastSeek = now
                                lastSeekedFraction = f
                                model.seekVideoFraction(f)
                            }
                        }
                    }
                    .onEnded { value in
                        let f = clamp((value.location.x - knobRadius) / usable)
                        dragging = false
                        model.scrubbingChanged(false) // let the reveal fade on its normal timer
                        // Land the exact release point — but skip it when we already seeked
                        // there (a plain click, or a drag whose last preview is the release
                        // point), so mouseup doesn't fire a second identical seek.
                        let alreadyThere = lastSeekedFraction.map { abs(f - $0) <= 1e-4 } ?? false
                        if !alreadyThere { model.seekVideoFraction(f) }
                        lastSeekedFraction = nil
                    }
            )
            .onContinuousHover { phase in
                switch phase {
                case .active(let point):
                    if hoverFraction == nil { NSCursor.pointingHand.set() }
                    hoverFraction = clamp((point.x - knobRadius) / usable)
                case .ended:
                    NSCursor.arrow.set()
                    hoverFraction = nil
                }
            }
            .overlay(alignment: .bottomLeading) {
                if let f = dragging ? dragFraction : hoverFraction, model.chapterDuration > 0,
                   !model.chapters.isEmpty {
                    let seconds = f * model.chapterDuration
                    VStack(spacing: 1) {
                        if let title = model.chapterLabel(at: seconds) {
                            Text(verbatim: title).font(.callout.weight(.medium)).lineLimit(1)
                        }
                        Text(verbatim: CoreModel.formatTime(seconds.rounded(.down)))
                            .font(.caption.monospacedDigit())
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
                    .frame(maxWidth: min(270, width))
                    .fixedSize()
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
                    .shadow(color: .black.opacity(0.2), radius: 3, y: 1)
                    .alignmentGuide(.leading) { size in
                        -MovieChapters.previewX(
                            pointer: knobRadius + f * usable, width: size.width, track: width)
                    }
                    .offset(y: -52)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
            .accessibilityElement()
            .accessibilityLabel("Playback position")
            .accessibilityValue("\(model.videoElapsed) of \(model.videoTotal)")
        }
        .frame(height: knobRadius * 2)
        .frame(minWidth: 120)
    }

    private func clamp(_ x: CGFloat) -> Double {
        Double(min(1, max(0, x)))
    }
}


/// Keep the tick path independent of the continuously moving knob.
private struct ChapterTicks: View, Equatable {
    let marks: [MovieChapter]
    let duration: Double
    let width: CGFloat

    var body: some View {
        Path { path in
            for x in MovieChapters.ticks(marks, duration: duration, width: width) {
                path.move(to: CGPoint(x: x, y: 0))
                path.addLine(to: CGPoint(x: x, y: 8))
            }
        }
        .stroke(.primary.opacity(0.75), lineWidth: 1.5)
        .allowsHitTesting(false)
    }
}
