import MediaPlayer

/// A poster, a loading clip or a new player that hasn't played yet must leave
/// other apps' music alone. Once playing, stay available across a pause.
struct MediaPlaybackState: Equatable {
    private(set) var session: UInt64 = 0
    private(set) var playing = false

    mutating func update(session id: UInt64, playing: Bool) -> Bool {
        let active = id != 0 && (playing || session == id)
        let next = active ? Self(session: id, playing: playing) : Self()
        guard self != next else { return false }
        self = next
        return true
    }
}

enum MediaCommand: Sendable {
    case toggle, play, pause

    /// Commands can arrive after navigation. Recheck against the live player
    /// on the main actor before invoking the same toggle as the playback row.
    func shouldToggle(session: UInt64, current: UInt64, playing: Bool) -> Bool {
        guard session != 0, session == current else { return false }
        switch self {
        case .toggle: return true
        case .play: return !playing
        case .pause: return playing
        }
    }
}

@MainActor
final class MediaPlaybackControls {
    private var state = MediaPlaybackState()
    private var targets: [(MPRemoteCommand, Any)] = []
    private let deliver: @MainActor (UInt64, MediaCommand) -> Void

    init(deliver: @escaping @MainActor (UInt64, MediaCommand) -> Void) {
        self.deliver = deliver
    }

    func update(session: UInt64, playing: Bool, song: Bool = false) {
        let previous = state.session
        guard state.update(session: session, playing: playing) else { return }

        let info = MPNowPlayingInfoCenter.default()
        if previous != state.session {
            for (command, target) in targets { command.removeTarget(target) }
            targets.removeAll()
            guard state.session != 0 else {
                info.playbackState = .stopped
                info.nowPlayingInfo = nil
                return
            }
            let commands = MPRemoteCommandCenter.shared()
            bind(commands.togglePlayPauseCommand, .toggle)
            bind(commands.playCommand, .play)
            bind(commands.pauseCommand, .pause)
            // Only the type goes to Now Playing. No filename, URL, artwork or timeline.
            let type: MPNowPlayingInfoMediaType = song ? .audio : .video
            info.nowPlayingInfo = [MPNowPlayingInfoPropertyMediaType: type.rawValue]
        }
        info.playbackState = state.playing ? .playing : .paused
    }

    private func bind(_ command: MPRemoteCommand, _ action: MediaCommand) {
        let id = state.session
        let target = command.addTarget { @Sendable [weak self] _ in
            Task { @MainActor in
                guard let self, self.state.session == id else { return }
                self.deliver(id, action)
            }
            return .success
        }
        targets.append((command, target))
    }
}
