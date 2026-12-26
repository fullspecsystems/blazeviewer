// The Quick Look view for music (task #303), after the drawing that the owner chose: the notes of a tracker
// module and its sample names, or a cover with a few facts, and the waveform under it.
import AppKit
import BlazeSong
import SwiftUI

struct MusicView: View {
    let model: MusicModel
    private static let sides: CGFloat = 18

    var body: some View {
        GeometryReader { room in
            // Finder's preview pane can be as narrow as its column.
            let small = room.size.width < 420 || room.size.height < 260
            VStack(alignment: .leading, spacing: small ? 10 : 14) {
                if model.isModule || small { Header(model: model, small: small) }
                if model.isModule {
                    if !small { Notes(model: model, names: room.size.width >= 760) }
                } else if !small {
                    Album(model: model)
                }
                if small { Spacer(minLength: 0) }
                Controls(model: model, small: small)
            }
            .padding(small ? 12 : Self.sides)
            .frame(width: room.size.width, height: room.size.height, alignment: .top)
        }
    }
}

private struct Header: View {
    let model: MusicModel
    let small: Bool

    var body: some View {
        HStack(spacing: 14) {
            if let cover = model.cover {
                Cover(image: cover, side: small ? 44 : 60)
            } else {
                Tile(format: model.words.format, side: small ? 44 : 60)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(model.words.title).font(small ? .headline : .title3.weight(.semibold)).lineLimit(1)
                Text(line).font(.callout).foregroundStyle(.secondary).lineLimit(small ? 2 : 1)
            }
            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .combine)
    }

    private var line: String {
        let words = model.words
        let parts = [words.artist, model.isModule ? words.fact("Format") : words.fact("Album"), clock(model.length)]
        return parts.compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

/// For a song without a cover.
private struct Tile: View {
    let format: String
    let side: CGFloat

    var body: some View {
        VStack(spacing: side * 0.05) {
            Image(systemName: "waveform")
                .font(.system(size: side * 0.4, weight: .medium))
                .foregroundStyle(.tint)
            Text(format).font(.system(size: max(side * 0.18, 9), weight: .bold)).lineLimit(1).minimumScaleFactor(0.6)
        }
        .padding(4)
        .frame(width: side, height: side)
        .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: side * 0.16))
        .accessibilityLabel(format)
    }
}

private struct Cover: View {
    let image: CGImage
    let side: CGFloat

    var body: some View {
        Image(decorative: image, scale: 1)
            .resizable()
            .aspectRatio(contentMode: .fit)
            .frame(width: side, height: side)
            .clipShape(RoundedRectangle(cornerRadius: min(side * 0.08, 8)))
    }
}

/// A cover, and what's known about the song.
private struct Album: View {
    let model: MusicModel

    var body: some View {
        GeometryReader { room in
            HStack(spacing: 24) {
                let side = min(room.size.height, room.size.width * 0.45)
                if let cover = model.cover {
                    Cover(image: cover, side: side)
                } else {
                    Tile(format: model.words.format, side: min(side, 140))
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(model.words.title).font(.title2.weight(.semibold)).lineLimit(2)
                    if !model.words.artist.isEmpty {
                        Text(model.words.artist).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 18, verticalSpacing: 5) {
                        ForEach(facts, id: \.label) { fact in
                            GridRow {
                                Text(fact.label).foregroundStyle(.secondary)
                                Text(fact.value).lineLimit(1).truncationMode(.middle)
                            }
                        }
                    }
                    .padding(.top, 11)
                }
                Spacer(minLength: 0)
            }
            .frame(height: room.size.height)
        }
    }

    /// Finder has the file's name and size.
    private var facts: [(label: String, value: String)] {
        model.words.facts.filter { $0.label != "File" && $0.label != "Size" }
    }
}

private struct Notes: View {
    let model: MusicModel
    /// Whether there's room for the names beside them.
    let names: Bool

    var body: some View {
        HStack(alignment: .top, spacing: 18) {
            GeometryReader { room in
                notes
                    .frame(width: room.size.width, height: room.size.height)
                    .onChange(of: room.size, initial: true) { _, size in model.fit(size) }
            }
            .accessibilityHidden(true)
            if names, !model.names.isEmpty {
                Divider()
                Names(lists: model.names).frame(width: 236)
            }
        }
    }

    @ViewBuilder private var notes: some View {
        if let layout = model.notes {
            VStack(spacing: 0) {
                ZStack(alignment: .topLeading) {
                    ForEach(Array(model.channels.enumerated()), id: \.offset) { i, name in
                        Text(layout.cell == 13 ? "Channel \(name)" : name)
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(.secondary)
                            .fixedSize()
                            .offset(x: layout.x(ofChannel: i))
                    }
                    Bars(model: model, layout: layout)
                }
                .frame(width: layout.width, height: NoteLayout.head, alignment: .topLeading)
                Rows(model: model, layout: layout)
                    .frame(width: layout.width, height: CGFloat(model.rows.count) * NoteLayout.row)
            }
        }
    }
}

/// Quick Look's full screen is dark in light mode too, which SwiftUI knows and the views' window doesn't say.
private func appearance(_ scheme: ColorScheme) -> NSAppearance? {
    NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
}

private struct Rows: NSViewRepresentable {
    let model: MusicModel
    let layout: NoteLayout
    @Environment(\.colorScheme) private var scheme

    func makeNSView(context: Context) -> NoteRowsView {
        let view = NoteRowsView()
        model.rowsView = view
        return view
    }

    func updateNSView(_ view: NoteRowsView, context: Context) {
        if view.appearance?.name != appearance(scheme)?.name { view.appearance = appearance(scheme) }
        view.arrange(cell: layout.cell, gap: layout.gap)
        view.show(model.rows)
    }
}

private struct Bars: NSViewRepresentable {
    let model: MusicModel
    let layout: NoteLayout
    @Environment(\.colorScheme) private var scheme

    func makeNSView(context: Context) -> LevelBarsView {
        let view = LevelBarsView()
        model.barsView = view
        return view
    }

    func updateNSView(_ view: LevelBarsView, context: Context) {
        if view.appearance?.name != appearance(scheme)?.name { view.appearance = appearance(scheme) }
        view.arrange((0..<layout.channels).map(layout.x), width: CGFloat(layout.cell) * NoteLayout.letter)
        view.show(model.loud)
    }
}

/// The author's words, as they were typed: each line in its place.
private struct Names: View {
    let lists: [(title: String, names: [String])]

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 2) {
                ForEach(lists, id: \.title) { list in
                    Text(list.title)
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.secondary)
                        .padding(.top, list.title == lists.first?.title ? 0 : 10)
                        .padding(.bottom, 3)
                    ForEach(Array(list.names.enumerated()), id: \.offset) { i, name in
                        HStack(alignment: .firstTextBaseline, spacing: 9) {
                            if list.title != "Message" {
                                Text(String(format: "%02d", i + 1)).foregroundStyle(.secondary)
                            }
                            Text(name.isEmpty ? " " : name).textSelection(.enabled)
                        }
                        .font(.system(size: 12, design: .monospaced))
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

private struct Controls: View {
    let model: MusicModel
    let small: Bool

    var body: some View {
        HStack(spacing: 13) {
            Button(action: model.toggle) {
                Image(systemName: model.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: 36, height: 36)
                    .background(.tint, in: Circle())
            }
            .buttonStyle(.plain)
            .disabled(model.failed)
            .accessibilityLabel(model.isPlaying ? "Pause" : "Play")
            if model.failed {
                Text("This file can't be played.").foregroundStyle(.secondary)
                Spacer(minLength: 0)
            } else {
                time(model.time, .trailing)
                Wave(model: model)
                if !small { time(model.length, .leading) }
            }
        }
        .frame(height: 56)
    }

    private func time(_ seconds: Double, _ side: Alignment) -> some View {
        Text(clock(seconds) ?? "")
            .font(.callout)
            .monospacedDigit()
            .foregroundStyle(.secondary)
            .frame(minWidth: 34, alignment: side)
    }
}

/// The waveform, played part first. A click goes there.
private struct Wave: View {
    let model: MusicModel

    var body: some View {
        GeometryReader { room in
            let size = CGSize(width: room.size.width, height: min(room.size.height - 12, 44))
            let share = model.length > 0 ? min(model.time / model.length, 1) : 0
            let place = (share * size.width * 2).rounded() / 2
            ZStack(alignment: .leading) {
                shape(size, .tint, 0.45, 1).mask(alignment: .leading) { Rectangle().frame(width: place) }
                shape(size, .primary, 0.3, 0.45)
                    .mask(alignment: .trailing) { Rectangle().frame(width: size.width - place) }
                Capsule().fill(.primary).frame(width: 2, height: size.height + 12).offset(x: place - 1)
            }
            .frame(width: room.size.width, height: room.size.height)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0).onEnded { model.play(from: $0.location.x / room.size.width) })
        }
        .accessibilityElement()
        .accessibilityLabel("Position")
        .accessibilityValue(clock(model.time) ?? "")
        .accessibilityAdjustableAction { way in
            let step = model.length > 0 ? 5 / model.length : 0
            let now = model.length > 0 ? model.time / model.length : 0
            model.play(from: way == .increment ? now + step : now - step)
        }
    }

    private func shape(_ size: CGSize, _ color: some ShapeStyle, _ faint: Double, _ strong: Double) -> some View {
        Outline(peaks: model.peaks, levels: model.levels, size: size, color: AnyShapeStyle(color), faint: faint, strong: strong)
            .equatable()
    }
}

/// Drawn once for each new part of the song, not for each step of the line.
private struct Outline: View, Equatable {
    let peaks: [Float]
    let levels: [Float]
    let size: CGSize
    let color: AnyShapeStyle
    let faint: Double
    let strong: Double

    nonisolated static func == (a: Self, b: Self) -> Bool {
        a.peaks == b.peaks && a.levels == b.levels && a.size == b.size && a.strong == b.strong
    }

    var body: some View {
        let start = CGPoint(x: 0, y: size.height / 2)
        ZStack {
            waveformOutline(peaks, at: start, size).fill(color).opacity(faint)
            waveformOutline(levels, at: start, size).fill(color).opacity(strong)
        }
        .frame(width: size.width, height: size.height)
        .opacity(peaks.isEmpty ? 0 : 1)
    }
}

/// "4:12". `nil` for what isn't known.
func clock(_ seconds: Double) -> String? {
    guard seconds.isFinite, seconds >= 0 else { return nil }
    let all = Int(seconds)
    let (hours, minutes, rest) = (all / 3600, all / 60 % 60, all % 60)
    return hours > 0 ? String(format: "%d:%02d:%02d", hours, minutes, rest) : String(format: "%d:%02d", minutes, rest)
}
