// What the Quick Look view for music shows (task #303), and the clock that moves it.
import BlazeSong
import Foundation
import Observation
import SwiftUI

@MainActor @Observable
final class MusicModel {
    private(set) var words = Words("")
    private(set) var cover: CGImage?
    private(set) var isPlaying = false
    /// It can't be played, or not any further.
    private(set) var failed = false
    /// In seconds.
    private(set) var length = 0.0
    private(set) var time = 0.0
    private(set) var peaks: [Float] = []
    private(set) var levels: [Float] = []
    /// `nil` for a song without notes, or without room for them.
    private(set) var notes: NoteLayout?
    private(set) var channels: [String] = []

    @ObservationIgnored weak var rowsView: NoteRowsView?
    @ObservationIgnored weak var barsView: LevelBarsView?
    @ObservationIgnored private(set) var rows: [NoteRow] = []
    @ObservationIgnored private(set) var loud: [Float] = []
    @ObservationIgnored private var song: Song?
    @ObservationIgnored private var player: SongPlayer?
    @ObservationIgnored private var clock: Timer?
    @ObservationIgnored private var area = CGSize.zero
    @ObservationIgnored private var key: UInt64 = 0
    @ObservationIgnored private var played = false

    var canPlay: Bool { player != nil && !failed && !played }
    var isModule: Bool { !words.samples.isEmpty || !words.instruments.isEmpty }

    /// The lists with something in them. Many authors wrote their greetings here, a line in each.
    var names: [(title: String, names: [String])] {
        [("Message", words.message), ("Instruments", words.instruments), ("Samples", words.samples)]
            .filter { list in list.1.contains { !$0.trimmingCharacters(in: .whitespaces).isEmpty } }
    }

    func show(_ song: Song) {
        stop()
        self.song = song
        (words, cover, length) = (song.words, song.cover, song.length)
        player = song.sound.flatMap(SongPlayer.init)
        player?.onChange = { [weak self] in self?.tick() }
        failed = player == nil
        tick()
        run()
    }

    func toggle() {
        player?.toggle()
        played = true
        tick()
        run()
    }

    func play() {
        guard !isPlaying else { return }
        toggle()
    }

    func play(from share: Double) {
        guard length > 0 else { return }
        player?.play(from: min(max(share, 0), 1) * length)
        played = true
        tick()
        run()
    }

    func stop() {
        clock?.invalidate()
        clock = nil
        player?.stop()
        player = nil
        isPlaying = false
    }

    /// The room for the notes.
    func fit(_ size: CGSize) {
        guard size != area else { return }
        area = size
        bringNotes()
    }

    /// Tick while something moves: thirty times a second for notes, and less for a line in a waveform.
    private func run() {
        clock?.invalidate()
        let step = isPlaying && notes != nil ? 1.0 / 30 : 0.05
        let clock = Timer(timeInterval: step, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        RunLoop.main.add(clock, forMode: .common)
        self.clock = clock
    }

    private func tick() {
        guard let song else { return }
        let playing = player?.state == .playing
        if player?.state == .failed { failed = true }
        if playing != isPlaying { isPlaying = playing }
        let now = player?.time ?? 0
        if now != time { time = now }
        let (news, more) = song.readOn(played: played)
        if news || peaks.isEmpty, let columns = song.waveform(600) { (peaks, levels) = columns }
        let counted = song.length
        if counted != length { length = counted }
        bringNotes()
        if !playing, !more {
            clock?.invalidate()
            clock = nil
        }
    }

    private func bringNotes() {
        guard let song, area != .zero, let (said, loud) = song.notes(at: time, area) else {
            if notes != nil { notes = nil }
            return
        }
        if said.key != key {
            key = said.key
            let (names, rows) = song.rows()
            if names != channels { channels = names }
            self.rows = rows
            rowsView?.show(rows)
        }
        let layout = NoteLayout(channels: Int(said.channels), cell: Int(said.cell), gap: Int(said.gap))
        if layout != notes { notes = layout }
        self.loud = loud
        barsView?.show(loud)
    }
}
