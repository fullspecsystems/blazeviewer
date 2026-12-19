import AppKit
import SwiftUI

/// Same slots as the egui bar. The title and timeline each get their own
/// full row. Missing chapters leave the outer item buttons where they were.
struct PlaybackLayout {
    let chapterOffset: CGFloat
    let itemOffset: CGFloat
    let side: CGFloat
    let volumeWidth: CGFloat

    init(width: CGFloat) {
        chapterOffset = width < 300 ? 26 : 30
        itemOffset = chapterOffset * 2
        side = max(0, width / 2 - itemOffset - 14)
        volumeWidth = min(84, max(0, side - 28))
    }
}

struct VideoPlaybackRow: View {
    let model: CoreModel

    private func control(_ symbol: String, _ label: String, _ action: String,
                         size: CGFloat = 12, enabled: Bool = true) -> some View {
        Button { model.menuAction(action) } label: {
            Image(systemName: symbol)
                .font(.system(size: size))
                .frame(width: 24, height: 26)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .help(label)
        .accessibilityLabel(label)
    }

    private var speaker: String {
        switch model.movieLevel {
        case 0: "speaker.slash.fill"
        case 1...33: "speaker.wave.1.fill"
        case 34...66: "speaker.wave.2.fill"
        default: "speaker.wave.3.fill"
        }
    }

    private var controls: some View {
        GeometryReader { geo in
            let layout = PlaybackLayout(width: geo.size.width)
            ZStack {
                HStack(spacing: 4) {
                    control(speaker, model.movieLevel == 0 ? "Unmute" : "Mute", "mute_live_audio", size: 14)
                        .accessibilityValue(model.movieLevel == 0 ? "Muted" : "\(model.movieLevel)%")
                    if layout.volumeWidth >= 32 {
                        Slider(value: Binding(
                            get: { Double(model.movieLevel) },
                            set: { model.setMovieLevel(UInt8($0.rounded())) }
                        ), in: 0...100, onEditingChanged: model.scrubbingChanged)
                        .labelsHidden()
                        .controlSize(.small)
                        .frame(width: layout.volumeWidth)
                        .accessibilityLabel("Movie volume")
                        .accessibilityValue("\(model.movieLevel)%")
                        .help("Volume \(model.movieLevel)%")
                    }
                    Spacer(minLength: 0)
                    if layout.side >= 48 {
                        TrackPickerButton(model: model, audio: true)
                    }
                    TrackPickerButton(model: model, audio: false)
                }
                control(model.movieShowsPause ? "pause.fill" : "play.fill",
                        model.movieShowsPause ? "Pause" : "Play", "play_pause", size: 18)
                if model.chapterButtons {
                    control("backward.end.fill", "Previous chapter", "chapter_prev",
                            enabled: model.canPreviousChapter)
                        .offset(x: -layout.chapterOffset)
                    control("forward.end.fill", "Next chapter", "chapter_next",
                            enabled: model.canNextChapter)
                        .offset(x: layout.chapterOffset)
                }
                if model.hasOtherItems && layout.side >= 26 {
                    control("backward.end.alt.fill", "Previous item", "prev")
                        .offset(x: -layout.itemOffset)
                    control("forward.end.alt.fill", "Next item", "skip_next")
                        .offset(x: layout.itemOffset)
                }
            }
        }
        .frame(height: 26)
    }

    var body: some View {
        controls
        HStack(spacing: 9) {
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
        }
        // Width is governed by the info-line pill (min/max); the scrubber fills what's left.
    }
}

struct TrackRow: Identifiable {
    let id: Int
    let label: String
    let active: Bool
}

/// Resolve active tracks on open, just like the Playback menu. A popover
/// cannot apply a row from one movie to the next.
struct TrackPickerButton: View {
    let model: CoreModel
    let audio: Bool
    @State private var open = false
    @State private var rows: [TrackRow] = []
    @State private var session: UInt64 = 0

    var body: some View {
        let label = audio ? "Audio track" : "Subtitles"
        Button {
            if !open {
                session = model.chapterSessionID
                reload()
            }
            open.toggle()
        } label: {
            Image(systemName: audio ? "waveform" : (model.subtitlesOn ? "captions.bubble.fill" : "captions.bubble"))
                .font(.system(size: 14))
                .frame(width: 22, height: 26)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
        .accessibilityValue(audio ? "" : (model.subtitlesOn ? "On" : "Off"))
        .popover(isPresented: $open, arrowEdge: .top) {
            TrackPickerPopover(title: label, rows: rows, known: model.movieTracksKnown) { row in
                guard session != 0, model.chapterSessionID == session else { open = false; return }
                if audio {
                    model.selectAudioTrack(row)
                    open = false
                } else {
                    model.selectSubtitleTrack(row)
                    reload()
                }
            }
        }
        .onChange(of: model.movieSession) { _, _ in open = false }
        .onChange(of: model.movieTracksKnown) { _, ready in
            if ready && open { reload() }
        }
        .onChange(of: open) { _, isOpen in model.pickerOpenChanged(isOpen) }
        .onDisappear { if open { model.pickerOpenChanged(false) } }
    }

    private func reload() {
        rows = audio ? model.audioTrackRows() : model.subtitleTrackRows()
    }
}

/// The picker's list. Deliberately dumb — it draws the rows it is handed and reports a
/// click; every decision about *what* the rows are lives in the core.
struct TrackPickerPopover: View {
    let title: String
    let rows: [TrackRow]
    let known: Bool
    let select: (Int) -> Void

    /// Films carry mind-boggling subtitle counts (a 30-track Blu-ray rip is unremarkable),
    /// so the list scrolls past this rather than growing a popover taller than the display.
    private let maxHeight: CGFloat = 320

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.caption)
                .foregroundStyle(.secondary)
                .padding(.horizontal, 12)
                .padding(.top, 10)

            if rows.isEmpty {
                // 0 rows never means "no tracks" — the Off row would be there if we knew.
                // It means the probe hasn't landed, so say *that*.
                Text(known ? "No tracks available" : "Reading tracks…")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 10)
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(rows) { row in
                            TrackPickerRow(row: row) { select(row.id) }
                                .disabled(row.label.hasSuffix("Unsupported"))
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
    let row: TrackRow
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
                                model.seekVideoFraction(f, dragging: true)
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
            // The track is inset by a knob radius on both sides. Center
            // the preview over the full row so its clock stays over Play
            // while the pointer moves and the chapter title changes width.
            .frame(width: width, alignment: .leading)
            .overlay(alignment: .bottom) {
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
                    .offset(y: -78)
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
