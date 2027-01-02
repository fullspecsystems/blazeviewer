import AppKit
import SwiftUI

/// Same slots as the egui bar. The title and timeline each get their own
/// full row. Missing chapters leave the outer item buttons where they were.
struct PlaybackLayout {
    let chapterOffset: CGFloat
    let itemOffset: CGFloat
    let side: CGFloat
    let volumeWidth: CGFloat
    // Three 22pt buttons, two 4pt gaps and breathing room next to Next.
    var fitsTitles: Bool { side >= 78 }

    /// What the buttons for a film's tracks take, and the speed next to them.
    func tracks(titles: Bool, song: Bool, words: Bool = false) -> CGFloat {
        song ? (words && side >= 48 ? 28 : 0) : titles && fitsTitles ? 78 : 52
    }
    func fitsSpeed(beside tracks: CGFloat) -> Bool { side >= tracks + SpeedControl.number + 4 }
    func fitsArrows(beside tracks: CGFloat) -> Bool { side >= tracks + SpeedControl.withArrows + 4 }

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
        Button {
            model.browse.leave()
            model.menuAction(action)
        } label: {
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
                        .accessibilityLabel(model.songPlaying ? "Volume" : "Movie volume")
                        .accessibilityValue("\(model.movieLevel)%")
                        .help("Volume \(model.movieLevel)%")
                    }
                    Spacer(minLength: 0)
                    let tracks = layout.tracks(titles: model.hasTitlePicker, song: model.songPlaying, words: model.offersSongWords)
                    if layout.fitsSpeed(beside: tracks) {
                        SpeedControl(model: model, arrows: layout.fitsArrows(beside: tracks))
                    }
                    // A song has no tracks to choose from.
                    if !model.songPlaying {
                        if layout.fitsTitles && model.hasTitlePicker {
                            TrackPickerButton(model: model, kind: .titles)
                        }
                        if layout.side >= 48 {
                            TrackPickerButton(model: model, kind: .audio)
                        }
                        TrackPickerButton(model: model, kind: .subtitles)
                    } else if model.offersSongWords && layout.side >= 48 {
                        // There's one kind for a recording, so it only goes on and off.
                        control(model.subtitlesOn ? "captions.bubble.fill" : "captions.bubble", "Subtitles",
                                "toggle_subtitles", size: 14)
                            .accessibilityValue(model.subtitlesOn ? "On" : "Off")
                    }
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
    enum Kind { case audio, subtitles, titles }
    let kind: Kind
    @State private var extrasStart: Int?
    @State private var open = false
    @State private var rows: [TrackRow] = []
    @State private var session: UInt64 = 0

    var body: some View {
        let label = kind == .titles ? "Titles" : kind == .audio ? "Audio track" : "Subtitles"
        let captions = model.subtitlesOn ? "captions.bubble.fill" : "captions.bubble"
        Button {
            if !open {
                session = kind == .titles ? model.discMenuID : model.chapterSessionID
                reload()
            }
            open.toggle()
        } label: {
            Image(systemName: kind == .titles ? "list.bullet" : kind == .audio ? "waveform" : captions)
                .font(.system(size: 14))
                .frame(width: 22, height: 26)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
        .accessibilityValue(kind != .subtitles ? "" : (model.subtitlesOn ? "On" : "Off"))
        .popover(isPresented: $open, arrowEdge: .top) {
            TrackPickerPopover(title: label, rows: rows, known: model.movieTracksKnown, extrasStart: extrasStart) { row in
                if kind == .titles {
                    model.playDiscTitle(deck: session, row: row)
                    open = false
                    return
                }
                guard session != 0, model.chapterSessionID == session else { open = false; return }
                if kind == .audio {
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
        switch kind {
        case .titles:
            rows = model.discTitleRows()
            extrasStart = model.extrasStart
        case .audio: rows = model.audioTrackRows()
        case .subtitles: rows = model.subtitleTrackRows()
        }
    }
}

/// The picker's list. Deliberately dumb — it draws the rows it is handed and reports a
/// click; every decision about *what* the rows are lives in the core.
struct TrackPickerPopover: View {
    let title: String
    let rows: [TrackRow]
    let known: Bool
    let extrasStart: Int?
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
                            if row.id == extrasStart {
                                Divider().padding(.vertical, 4)
                                Text("Extras").font(.caption).foregroundStyle(.secondary).padding(.leading, 6)
                            }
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

/// The button can be down during a precise seek (the initial click).
/// Releasing on an already requested position only needs to free the audio.
struct MovieScrub {
    enum Step: Equatable {
        case press(Double), preview(Double), land(Double), release
    }

    private var last: (fraction: Double, time: TimeInterval)?
    var active: Bool { last != nil }

    mutating func change(to fraction: Double, at time: TimeInterval) -> Step? {
        let first = !active
        if let last, time - last.time < 0.06 { return nil }
        last = (fraction, time)
        return first ? .press(fraction) : .preview(fraction)
    }

    mutating func end(at fraction: Double) -> Step {
        defer { last = nil }
        return fraction == last?.fraction ? .release : .land(fraction)
    }
}

/// The knob follows the pointer independently of the player's clock.
struct VideoScrubber: View {
    let model: CoreModel

    @State private var hoverFraction: Double?
    @State private var scrub = MovieScrub()
    @State private var dragFraction = 0.0

    private let trackHeight: CGFloat = 4
    private let knobRadius: CGFloat = 7

    var body: some View {
        GeometryReader { geo in
            let width = max(1, geo.size.width)
            // The knob center travels [knobRadius, width − knobRadius], so it never overhangs.
            let usable = max(1, width - knobRadius * 2)
            let fraction = scrub.active ? dragFraction : model.videoFraction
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
                    .fill(scrub.active ? Color.accentColor : Color.primary)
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
                        if !scrub.active { model.scrubbingChanged(true) }
                        if let step = scrub.change(to: f, at: CACurrentMediaTime()) {
                            model.scrubVideo(step)
                        }
                    }
                    .onEnded { value in
                        let f = clamp((value.location.x - knobRadius) / usable)
                        model.scrubVideo(scrub.end(at: f))
                        model.scrubbingChanged(false)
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
                if let f = scrub.active ? dragFraction : hoverFraction, model.chapterDuration > 0,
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
            // A slider for assistive programs. As an element without a kind it could be read and not moved.
            .accessibilityRepresentation {
                Slider(
                    value: Binding(get: { model.videoFraction }, set: { model.seekVideoFraction($0) }),
                    in: 0...1
                ) {
                    Text("Playback position")
                }
                .accessibilityValue("\(model.videoElapsed) of \(model.videoTotal)")
            }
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
