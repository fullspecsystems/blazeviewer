import Foundation

/// Tells when another program puts something into one of these folders, or takes it out (task #362). The Mac says so for a folder that's open only for its
/// events, which costs nothing while nothing happens and doesn't keep anybody from ejecting the drive.
@MainActor
final class BrowseWatch {
    /// One folder. It's opened on a queue, because a drive can take its time.
    private final class Folder: @unchecked Sendable {
        private let queue: DispatchQueue
        /// Only on the queue.
        private var source: (any DispatchSourceFileSystemObject)?
        private var over = false

        init(_ path: String, on queue: DispatchQueue, changed: @escaping @Sendable () -> Void) {
            self.queue = queue
            queue.async { [self] in
                guard !over else { return }
                let file = open(path, O_EVTONLY | O_CLOEXEC)
                guard file >= 0 else { return }
                let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: file, eventMask: [.write, .delete, .rename], queue: queue)
                source.setEventHandler(handler: changed)
                source.setCancelHandler { close(file) }
                source.resume()
                self.source = source
            }
        }

        func end() {
            queue.async { [self] in
                over = true
                source?.cancel()
                source = nil
            }
        }
    }

    private let queue = DispatchQueue(label: "browse-watch", qos: .utility)
    private var folders: [String: Folder] = [:]
    private let changed: (String) -> Void

    init(changed: @escaping (String) -> Void) { self.changed = changed }

    var paths: Set<String> { Set(folders.keys) }

    func watch(_ now: Set<String>) {
        for (path, folder) in folders where !now.contains(path) {
            folder.end()
            folders[path] = nil
        }
        for path in now where folders[path] == nil {
            folders[path] = Folder(path, on: queue) { [weak self] in
                DispatchQueue.main.async { MainActor.assumeIsolated { self?.tell(path) } }
            }
        }
    }

    /// It may have been let go of since.
    private func tell(_ path: String) {
        if folders[path] != nil { changed(path) }
    }
}
