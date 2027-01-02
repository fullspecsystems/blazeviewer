// What a text file's menus have (task #173): View ▸ Text, and the same in the menu of a right-click. Filled when it opens, as the encoding
// that Blaze has found belongs to the file on the screen.

import AppKit
import BlazeMacFfi

@MainActor final class TextMenu: NSObject, NSMenuDelegate {
    private weak var model: CoreModel?

    init(model: CoreModel?) { self.model = model }

    /// For a menu bar: a flyout that's filled when it opens.
    func flyout() -> NSMenuItem {
        let menu = NSMenu(title: "Text")
        menu.autoenablesItems = false
        menu.delegate = self
        let holder = NSMenuItem(title: "Text", action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        // The picture of a text with colour codes, such as a group's .nfo: its text is one command away, and that's all there is to say.
        if let model, !model.textVisible, model.text.core.text_shows_source() == 2 {
            menu.addItem(sourceItem(on: false))
            return
        }
        guard let model, model.textVisible else {
            let none = NSMenuItem(title: "No Text File", action: nil, keyEquivalent: "")
            none.isEnabled = false
            menu.addItem(none)
            return
        }
        items(model, forBar: true).forEach(menu.addItem)
    }

    /// `forBar`: with the commands that somebody at a right-click doesn't look for.
    func items(_ model: CoreModel, forBar: Bool) -> [NSMenuItem] {
        let core = model.text.core
        var all: [NSMenuItem] = []
        if forBar {
            all += [item("Find…", #selector(find), key: "f"), item("Find Next", #selector(findNext), key: "g"), item("Find Previous", #selector(findPrevious), key: "G")]
            for next in all.dropFirst() { next.isEnabled = (model.textFinder.search?.count ?? 0) > 0 }
            all.append(.separator())
        }
        // A page has no lines. Where commands have their place, they're dimmed then, and a right-click leaves them out.
        let isPage = core.text_page_number() != 0
        let lines = [
            item("Wrap Lines", #selector(wrap), on: core.text_wraps() && !isPage),
            item("Line Numbers", #selector(numbers), on: core.text_has_numbers() && !isPage),
        ]
        for line in lines { line.isEnabled = !isPage }
        all += isPage && !forBar ? [] : lines
        let encodings = encodings(core)
        if encodings.isEnabled || forBar { all.append(encodings) }
        let source = core.text_shows_source()
        if source != 0 {
            all += [.separator(), sourceItem(on: source == 1)]
        }
        if !core.text_for_a_browser().toString().isEmpty {
            all += [.separator(), item("Open in Web Browser", #selector(browser))]
        }
        return all
    }

    /// Show Source, checked while the source is what's on the screen. Also for the picture that a text with colour codes opens as.
    func sourceItem(on: Bool) -> NSMenuItem {
        let item = item("Show Source", #selector(source(_:)), key: "u", on: on)
        item.keyEquivalentModifierMask = [.command, .option]
        return item
    }

    private func item(_ title: String, _ act: Selector, key: String = "", on: Bool = false) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: act, keyEquivalent: key)
        item.target = self
        item.state = on ? .on : .off
        return item
    }

    private func encodings(_ core: AppCoreHandle) -> NSMenuItem {
        let menu = NSMenu(title: "Text Encoding")
        menu.autoenablesItems = false
        let chosen = core.text_encoding_chosen()
        for number in UInt32(0)... {
            let name = core.text_encoding_name(number).toString()
            if name.isEmpty { break }
            let entry = item(name, #selector(choose(_:)), on: number == chosen)
            entry.tag = Int(number)
            menu.addItem(entry)
            if number == 0 { menu.addItem(.separator()) }
        }
        let holder = NSMenuItem(title: "Text Encoding", action: nil, keyEquivalent: "")
        holder.submenu = menu
        // A book says for itself what its parts are in.
        holder.isEnabled = menu.numberOfItems > 0
        return holder
    }

    private func change(_ act: (AppCoreHandle) -> Void) {
        guard let model, model.textVisible else { return }
        act(model.text.core)
        model.kick()
    }

    @objc private func find() { model?.textFinder.open() }
    @objc private func findNext() { model?.textFinder.next() }
    @objc private func findPrevious() { model?.textFinder.next(back: true) }
    @objc private func source(_ sender: NSMenuItem) { model?.menuAction("show_source") }
    @objc private func wrap() { change { $0.toggle_text_wrap() } }
    @objc private func numbers() { change { $0.toggle_text_numbers() } }
    @objc private func choose(_ sender: NSMenuItem) { change { $0.choose_text_encoding(UInt32(sender.tag)) } }

    /// The program for web pages, not the one that edits them. It's the person's own click, and nothing else leads here.
    @objc private func browser() {
        guard let model, let web = URL(string: "https://example.com") else { return }
        let path = model.text.core.text_for_a_browser().toString()
        guard !path.isEmpty, let program = NSWorkspace.shared.urlForApplication(toOpen: web) else { return }
        NSWorkspace.shared.open([URL(filePath: path, directoryHint: .notDirectory)], withApplicationAt: program, configuration: NSWorkspace.OpenConfiguration())
    }
}
