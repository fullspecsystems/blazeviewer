// Music that macOS can't preview, in Quick Look (task #303): shown and played by Blaze's own readers. It has
// a view of its own, so it's an extension beside BlazeQuickLook, which answers with data.
//
// As there: it writes nothing, says no file's name anywhere, and has the App Sandbox as its only entitlement.
import AppKit
import QuickLookUI
import RustXcframework
import SwiftUI

/// Fixed and without a word about the file, since Quick Look may log it.
struct NothingToHear: Error, CustomStringConvertible {
    var description: String { "preview failed" }
}

@objc(BlazeQuickLookMusicPreview)
final class MusicPreview: NSViewController, QLPreviewingController {
    private let model = MusicModel()
    private var isUp = false
    private static let worker = DispatchQueue(label: "ca.fullspec.BlazeViewer.QuickLook.Music", qos: .userInitiated)

    /// Stray words of a reader go nowhere, and a panic prints nothing.
    private static let setUp: Void = {
        let nowhere = open("/dev/null", O_WRONLY)
        if nowhere >= 0 {
            dup2(nowhere, STDERR_FILENO)
            close(nowhere)
        }
        blaze_preview_init()
    }()

    override func loadView() {
        let view = NSHostingView(rootView: MusicView(model: model))
        view.sizingOptions = []
        view.frame = NSRect(x: 0, y: 0, width: 720, height: 330)
        self.view = view
    }

    func preparePreviewOfFile(at url: URL) async throws {
        _ = Self.setUp
        let song: Song? = await withCheckedContinuation { done in
            Self.worker.async { done.resume(returning: Song(url)) }
        }
        guard let song else { throw NothingToHear() }
        try Task.checkCancellation()
        model.show(song)
        preferredContentSize =
            !model.isModule ? NSSize(width: 720, height: 330)
            : NSSize(width: model.names.isEmpty ? 720 : 940, height: 452)
        startIfWanted()
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        isUp = true
        startIfWanted()
    }

    override func viewWillDisappear() {
        super.viewWillDisappear()
        isUp = false
        model.stop()
    }

    /// Music starts by itself in the Quick Look window, as macOS does it (the owner, 2026-12-25). Finder
    /// shows the same view for a file that's only selected, in its columns and its gallery. There, somebody
    /// has to press Play. That window isn't a floating one.
    private func startIfWanted(tries: Int = 10) {
        guard isUp, model.canPlay, !model.isPlaying else { return }
        if (view.window?.level ?? .normal) > .normal { return model.play() }
        // Quick Look may still be putting its window together.
        guard tries > 0 else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
            self?.startIfWanted(tries: tries - 1)
        }
    }
}
