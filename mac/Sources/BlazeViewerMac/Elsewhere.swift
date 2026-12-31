import AppKit
import BlazeMacFfi
import UniformTypeIdentifiers

/// Opening a file from Browse that Blaze can't show, in the program it usually opens with (task #411). `blaze-app-core/src/elsewhere.rs` has the words and
/// decides; this is what the Mac knows. It goes by the name's ending alone, so no drive is asked anything.
enum Elsewhere {
    struct Usual: Equatable {
        var app: URL?
        /// Opening it starts something: a program, a script, or a page or a share that a link leads to.
        var starts = false
        /// As people know it. The name of its bundle, without asking the disk for another one.
        var name: String { app?.deletingPathExtension().lastPathComponent ?? "" }
    }

    static func usual(for name: String, opener: (UTType) -> URL? = NSWorkspace.shared.urlForApplication(toOpen:)) -> Usual {
        let ending = (name as NSString).pathExtension
        guard !ending.isEmpty, let type = UTType(filenameExtension: ending) else { return Usual() }
        guard let app = opener(type) else { return Usual(starts: starts(type)) }
        // Blaze itself can't, or nobody would be asked.
        let own = app.lastPathComponent == Bundle.main.bundleURL.lastPathComponent
        return Usual(app: own ? nil : app, starts: starts(type) || runs.contains(app.lastPathComponent))
    }

    /// Whoever gets a file to run it, whatever its type says.
    private static let runs: Set = ["Terminal.app", "Script Editor.app", "Automator.app", "Installer.app", "Shortcuts.app", "Python Launcher.app", "iTerm.app"]

    static func starts(_ type: UTType) -> Bool {
        let bad: [UTType] = [
            .executable, .script, .application, .applicationExtension, .internetLocation, .framework, .pluginBundle, .systemPreferencesPane,
        ]
        let more = ["com.apple.installer-package-archive", "com.apple.installer-package", "com.apple.terminal.settings", "com.apple.mobileconfig"]
        return bad.contains(where: type.conforms) || more.contains { UTType($0).map(type.conforms) ?? false }
    }

    static func alert(_ ask: ElsewhereFfi) -> NSAlert {
        let alert = NSAlert()
        alert.messageText = ask.title.toString()
        alert.informativeText = ask.text.toString()
        let open = ask.open.toString()
        if !open.isEmpty { alert.addButton(withTitle: open) }
        alert.addButton(withTitle: ask.show.toString())
        alert.addButton(withTitle: "Cancel")
        return alert
    }

    /// 0 open it, 1 show it in Finder, 2 neither.
    static func answer(_ response: NSApplication.ModalResponse, opens: Bool) -> UInt8 {
        switch response {
        case .alertFirstButtonReturn: return opens ? 0 : 1
        case .alertSecondButtonReturn: return opens ? 1 : 2
        default: return 2
        }
    }
}
