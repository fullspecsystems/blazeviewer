import AppKit
import BlazeMacFfi

/// The native menu bar (NS1 item 8) — the same structure and Action ids as the winit
/// shell's muda menu (`crates/blaze-app/src/menu.rs`, the macOS `build_menu`): every item
/// fires a stable Action id over the FFI (the same dispatch path as the keyboard), and
/// `CoreEffect::SetMenuState` keeps the checks/enables in sync via `sync(_:)`.
///
/// ⌘-accelerators are real NSMenu key-equivalents (safe: an unbound ⌘-chord never falls
/// through to a bare key — the keymap's logo rule). Bare-key commands (Space, R, `,`/`.`,
/// …) show plain labels — the keymap owns those keys, and an NSMenu key-equivalent would
/// steal them (breaking hold-to-blaze). macOS auto-injects its own "Enter Full Screen"
/// item at the end of View, so the native-fullscreen entry comes for free.
@MainActor
final class MenuBar: NSObject {
    private weak var model: CoreModel?
    private var items: [String: NSMenuItem] = [:]
    /// The menu we installed, retained so `reassert` can recognize a clobber.
    private var menu: NSMenu?
    /// A top-level item we created (the File holder) — the clobber canary. SwiftUI's
    /// scene updates gut the installed menu **in place** (verified with --pb-f-smoke:
    /// `NSApp.mainMenu` keeps its identity while our items vanish), so only a
    /// content check can detect it: if this item is no longer in our menu, SwiftUI
    /// rewrote the bar.
    private var sentinel: NSMenuItem?
    /// The Playback ▸ Subtitle Track and ▸ Audio flyouts (task #99), held so
    /// `menuNeedsUpdate` can tell which one is asking. Rebuilt with the bar on a SwiftUI
    /// clobber, like everything else here.
    ///
    /// ⚠ **Their holder items are deliberately NOT retained, and must never be disabled from
    /// inside `menuNeedsUpdate`.** That is a one-way door: a disabled submenu item cannot be
    /// hovered, so its delegate never fires again — and the delegate is the only thing that
    /// would re-enable it. Both flyouts did exactly that (`holder.isEnabled = false` when no
    /// video was showing), which meant opening Playback once before a video was up greyed
    /// them **permanently**, on every film thereafter. The submenu's own contents say "No
    /// Video" instead; the holder stays enabled and the state is always re-derivable.
    private var subtitlesMenu: NSMenu?
    private var audioMenu: NSMenu?
    private var chaptersMenu: NSMenu?
    private var speedMenu: NSMenu?
    private var titlesMenu: NSMenu?
    /// The File ▸ Quick Sort flyout (task #136) — same `menuNeedsUpdate` pull as the two
    /// above, and for the same reason: the slot list is a property of *settings*, while
    /// `SetMenuState` is a fixed struct, so pushing sixteen titles through it would be
    /// plumbing a generation counter to keep two copies in step. Built at open instead;
    /// nothing to invalidate when the user edits a slot.
    ///
    /// ⚠ Its holder obeys the same one-way-door rule as the flyouts above: **never disabled**.
    /// When there is nothing to sort the *rows* go grey; the holder stays hoverable.
    private var quickSortMenu: NSMenu?
    private var hideToolbar: NSMenuItem?
    private var customizeToolbar: NSMenuItem?
    /// Whether the displayed item is a real file on disk, from the last `SetMenuState`.
    /// Cached because the Quick Sort rows are built in `menuNeedsUpdate`, which gets no
    /// state argument.
    private var canQuickSort = false
    /// The same for File ▸ Move Selected To (task #259).
    private var sortSelectedMenu: NSMenu?
    private var canSortSelected = false
    /// Whether live video owns the Next keys, from the last `SetMenuState` (task #142).
    /// Cached because the badges are also refreshed outside `sync` (install, a Settings
    /// save), and they must agree with the state the menu last applied.
    private var spaceTogglesVideo = false
    private weak var redo: NSMenuItem?
    /// The last `MenuStateFfi.step_keys` applied (0 = the slideshow's `[` / `]`).
    private var stepKeys: UInt8 = 0
    /// Undo as the core last described it: whether there is one, and its name.
    private var fileUndo = (false, "Undo")

    init(model: CoreModel) {
        self.model = model
        super.init()
        install(build())
    }

    /// The currently installed menu object — the model's clobber observer filters
    /// `NSMenu.didRemoveItemNotification` to exactly this instance.
    var currentMenu: NSMenu? { menu }

    /// Whether the main menu is still ours AND still intact (SwiftUI guts the object
    /// in place, so pointer identity alone lies).
    var isInstalled: Bool {
        guard let menu, NSApp.mainMenu === menu else { return false }
        return sentinel?.menu === menu
    }

    private func install(_ menu: NSMenu) {
        self.menu = menu
        // Not items[0]: SwiftUI's default bar also starts with an app menu, so the
        // File holder is the item its rewrite can never legitimately preserve.
        sentinel = menu.items.count > 1 ? menu.items[1] : menu.items.first
        NSApp.mainMenu = menu
        refreshShortcutBadges()
    }

    /// Rebuild + re-install our menu if SwiftUI rewrote the bar. Its scene updates
    /// (the F-mode toggle was the repro — the observable `speedModeFullscreen` flip
    /// re-evaluates the window scene) remove our items from the installed menu IN
    /// PLACE and insert its default set, which also orphans our item tree — so a
    /// clobber means rebuilding from scratch, not re-pointing `NSApp.mainMenu`.
    /// Intact = no-op, so this is cheap to call often. Callers must guard against
    /// open menus (`menuTrackingDepth`) — swapping the main menu mid-tracking snaps
    /// them shut. Returns whether a re-install happened (the model re-syncs state).
    @discardableResult
    func reassert() -> Bool {
        guard !isInstalled else { return false }
        // A new menu is a folder's until it hears otherwise. `sync` does the rest.
        let (library, order, burst, albums) = (inLibrary, albumOrder, burstIn, lastAlbums)
        (inLibrary, albumOrder, burstIn) = (false, Self.noOrder, "")
        install(build())
        syncPlace(library: library, order: order, burstIn: burst)
        albums?()
        return true
    }

    /// Right-aligned shortcut hints for the bare-key commands (Space, R, `[`, …) —
    /// egui-menu parity, where every item shows its key. These keys belong to the
    /// viewer's keymap, so they must NOT be NSMenu key-equivalents (the menu would
    /// steal them from hold-to-blaze, and would fire while another window is key); an
    /// `NSMenuItemBadge` renders the hint without registering anything. Reads the
    /// LIVE keymap's primary slot (the same display the Shortcuts editor shows), so a
    /// rebind updates the menu bar too — called again after a Settings save.
    ///
    /// Context-aware (task #142, `Keymap::menu_hint` in the core): over a live video
    /// Next shows ⇧Space and Play/Pause shows Space, because that's what those keys do
    /// then. `sync` re-runs this when that context flips.
    func refreshShortcutBadges() {
        guard let model else { return }
        for (id, item) in items {
            guard item.keyEquivalent.isEmpty else { continue } // ⌘-items keep the native column
            let hint = model.menuHintDisplay(id: id, spaceTogglesVideo: spaceTogglesVideo)
            let badge = hint.isEmpty ? nil : hint
            // Skip unchanged badges: this now runs whenever playback starts or stops,
            // and reassigning an identical badge is still a menu-item update.
            guard item.badge?.stringValue != badge else { continue }
            item.badge = badge.map { NSMenuItemBadge(string: $0) }
        }
    }

    @objc private func fire(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        if TextFocus.isLeftover(id, event: NSApp.currentEvent) { return }
        if let text = TextFocus.view {
            let key = NSApp.currentEvent.flatMap { $0.type == .keyDown ? $0 : nil }
            if TextFocus.take(id, event: key, in: text) { return }
        }
        if let panel = NSApp.keyWindow as? RenamePanel, panel.takes(id, byKey: NSApp.currentEvent?.type == .keyDown) { return }
        model?.menuAction(id)
    }

    /// The Mac's own full screen, from the menu or its shortcut. The viewer's goes through the model, which knows
    /// about Blaze's F mode (#342). Another window's stays its own affair.
    @objc func toggleFullScreen(_ sender: Any?) {
        if let key = NSApp.keyWindow, let model, key !== model.hostWindow {
            key.toggleFullScreen(sender)
            return
        }
        model?.toggleNativeFullScreen()
    }

    /// Where Edit > Paste goes. In a field that's being typed in it's the text's, as ever. While Browse has the keys
    /// it's about files (task #360): the clipboard's go into the folder that's listed, as with Command-V there.
    /// Anywhere else it's for whoever has the keyboard, which is nobody by the photo.
    enum PasteTo: Equatable { case text, files }

    static func pasteGoes(typing: Bool, browse: BrowseState) -> PasteTo {
        !typing && browse.visible && browse.hasKeys ? .files : .text
    }

    private func pasteItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Paste", action: #selector(pasteThere), keyEquivalent: "v")
        item.target = self
        return item
    }

    @objc private func pasteThere(_ sender: Any?) {
        guard let model else { return }
        switch Self.pasteGoes(typing: TextFocus.view?.isEditable == true, browse: model.browse.state) {
        case .text: NSApp.sendAction(#selector(NSText.paste(_:)), to: nil, from: sender)
        case .files: model.browse.pasteByKey()
        }
    }

    /// A standard text command. It goes to whatever has the keyboard, so it only does something
    /// in a text field.
    private func textItem(
        _ title: String, _ action: Selector, key: String, mods: NSEvent.ModifierFlags = [.command]
    ) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = mods
        return item
    }

    /// What some commands are called in a folder and in a photo library (task #88). They do the same
    /// in both, with albums for folders.
    static let titles: [String: (folder: String, library: String)] = [
        "reveal": ("Show in Finder", ApplePhotos.showTitle),
        "folder_tree": ("Show Folder Tree", "Show Albums"),
        "open_parent": ("Enclosing Folder", "All Photos"),
        "prev_folder": ("Previous Folder", "Previous Album"),
        "next_folder": ("Next Folder", "Next Album"),
        "go_to_page": ("Go to Page…", "Go to Date/Time…"),
        "go_to_first": ("First Photo", "Newest Photo"),
        "go_to_last": ("Last Photo", "Oldest Photo"),
    ]
    /// Commands that make no sense in a photo library, or don't work there yet.
    static let notInLibrary: Set<String> = [
        "recursive", "show_archives", "show_audio", "play_folder", "copy_path", "describe", "ask_image", "copy_description",
    ]
    private var inLibrary = false
    private static let noOrder: UInt8 = 2
    private var albumOrder = noOrder
    /// The album that the open burst is in. Empty = none is open.
    private var burstIn = ""
    /// The last `syncAlbums`, for a menu that had to be built again.
    private var lastAlbums: (() -> Void)?

    /// The two month commands go along the list, like Previous and Next. Where that leads in time
    /// depends on how the list is sorted: 0 = newest first, 1 = oldest first, 2 = neither.
    static func monthTitles(order: UInt8) -> (previous: String, next: String) {
        switch order {
        case 0: ("Later Month", "Earlier Month")
        case 1: ("Earlier Month", "Later Month")
        default: ("Previous Month", "Next Month")
        }
    }

    /// A photo library was opened, another of its albums, or something else after one.
    func syncPlace(library: Bool, order: UInt8, burstIn: String) {
        if order != albumOrder {
            albumOrder = order
            let titles = Self.monthTitles(order: order)
            items["prev_month"]?.title = titles.previous
            items["next_month"]?.title = titles.next
        }
        guard library != inLibrary || burstIn != self.burstIn else { return }
        (inLibrary, self.burstIn) = (library, burstIn)
        for id in ["prev_month", "next_month"] {
            items[id]?.isHidden = !library
        }
        for (id, title) in Self.titles {
            items[id]?.title = library ? title.library : title.folder
        }
        if !burstIn.isEmpty {
            // Up is where the burst is, and it starts with its first photo.
            items["open_parent"]?.title = burstIn
            for id in ["go_to_first", "go_to_last"] { items[id]?.title = Self.titles[id]?.folder ?? "" }
        }
        for id in Self.notInLibrary {
            items[id]?.isEnabled = !library
        }
    }

    private var canChangeAlbums = false
    private var fileMenu: NSMenu?
    private static let albumCommands = [
        "toggle_favorite", "add_to_album", "new_album", "rename_album",
        "favorite_selected", "add_selected_to_album", "remove_selected_from_album",
    ]

    /// The commands that change a photo library. In a folder, and in a library that can't be changed,
    /// nothing of them shows.
    func syncAlbums(
        change: Bool, remove: Bool, favorite: Bool, selected: Int, allFavorites: Bool,
        delete: [String], sort: String
    ) {
        lastAlbums = { [weak self] in
            self?.syncAlbums(
                change: change, remove: remove, favorite: favorite, selected: selected,
                allFavorites: allFavorites, delete: delete, sort: sort)
        }
        canChangeAlbums = change
        // The same number keys, for folders or for albums.
        sortSelectedMenu?.supermenu?.items.first { $0.submenu === sortSelectedMenu }?.title =
            change ? "Add Checked To" : sort
        (deleteInLibrary, selectedCount) = (delete, selected)
        syncDelete()
        for id in Self.albumCommands { items[id]?.isHidden = !change }
        guard change else { return }
        items["toggle_favorite"]?.title = favorite ? "Remove from Favorites" : "Favorite"
        items["rename_album"]?.isEnabled = remove
        items["favorite_selected"]?.isEnabled = selected > 0
        items["favorite_selected"]?.title =
            allFavorites ? "Remove Checked from Favorites" : "Favorite Checked"
        items["add_selected_to_album"]?.isEnabled = selected > 0
        items["remove_selected_from_album"]?.isEnabled = selected > 0 && remove
    }

    private var deleteInLibrary: [String] = []
    private var selectedCount = 0

    struct DeleteCommand: Equatable {
        let id: String
        /// Empty = hidden.
        let title: String
        let enabled: Bool
    }

    /// The delete commands: about files, or with the core's own titles (`library`) about the photo
    /// library that's open. There they have to be enabled, because a disabled menu item swallows its
    /// key, and ⌘⌫ would do nothing without a word.
    ///
    /// `browsing`: how many rows are selected in Browse while it has the keys. Then Delete is about those, whatever the viewer
    /// shows, and the other two, which are about that, do nothing.
    nonisolated static func deleteCommands(
        library: [String], file: Bool, selectedFiles: Bool, selected: Int, elsewhere: Bool = false, browsing: Int? = nil
    ) -> [DeleteCommand] {
        let ids = ["delete", "delete_permanent", "delete_selected"]
        // How many that is, for some of them may be in a folder that nobody thinks of. Then it asks first, which the dots say.
        let counts = selectedFiles && selected > 0 && browsing == nil
        let checked = counts ? "Move \(selected.formatted()) Checked \(selected == 1 ? "File" : "Files") to Trash" : "Move Checked to Trash"
        let titles = ["Move to Trash", "Delete Immediately…", checked + (counts && elsewhere ? "…" : "")]
        if let browsing {
            return ids.indices.map { DeleteCommand(id: ids[$0], title: titles[$0], enabled: $0 == 0 && browsing > 0) }
        }
        let inLibrary = library.count == ids.count
        let enabled =
            inLibrary ? [true, true, selected > 0] : [file, file, selectedFiles]
        return ids.indices.map {
            DeleteCommand(
                id: ids[$0], title: inLibrary ? library[$0] : titles[$0], enabled: enabled[$0])
        }
    }

    /// Rename and Advanced Rename in the File menu. By the photo a small dialog asks for the name, so that has the dots, and in Browse the row has the
    /// field. For several there's only the one item, as in a row's right-click menu.
    ///
    /// `browsing`: how many files and folders are selected in Browse while it has the keys. `checked`: by the photo, Rename is about those with a check,
    /// if there are any, and says so, for some of them may be in a folder that nobody thinks of.
    nonisolated static func renameCommands(file: Bool, checked: Int = 0, browsing: Int? = nil, onlyFiles: Bool = true) -> [DeleteCommand] {
        func only(_ title: String) -> [DeleteCommand] {
            [DeleteCommand(id: "rename", title: title, enabled: true), DeleteCommand(id: "advanced_rename", title: "", enabled: false)]
        }
        if let browsing, browsing > 1 { return only("Rename \(browsing.formatted()) \(onlyFiles ? "Files" : "Items")…") }
        if browsing == nil, checked > 0 { return only("Rename \(checked.formatted()) Checked \(checked == 1 ? "File" : "Files")…") }
        let one = browsing.map { $0 > 0 } ?? file
        return [
            DeleteCommand(id: "rename", title: browsing == nil ? "Rename…" : "Rename", enabled: one),
            DeleteCommand(id: "advanced_rename", title: "Advanced Rename…", enabled: one),
        ]
    }

    static func allTitle(rows: Bool, text: Bool) -> String { rows || text ? "Select All" : "Check All" }
    /// And its counterpart: in the list it's about the blue rows, and the checks stay (Fabio, 2026-12-30: it said Uncheck All there and didn't).
    static func noneTitle(rows: Bool) -> String { rows ? "Deselect All" : "Uncheck All" }

    private func syncRename() {
        let browse = model?.browse
        // With no blue row it's about the photo that has the eye in the list, if it's in there.
        let inBrowse = browse?.state.hasKeys == true && model?.onlyTheEyeIsMeant != true
        let browsing = browse.flatMap { inBrowse ? ($0.state.selected > 1 ? $0.pickedCount : $0.state.selected) : nil }
        let commands = Self.renameCommands(
            file: canQuickSort, checked: browsing == nil ? model?.checkedToRename ?? 0 : 0, browsing: browsing, onlyFiles: browse?.onlyFilesPicked ?? true)
        for command in commands {
            guard let item = items[command.id] else { continue }
            item.isHidden = command.title.isEmpty
            if !command.title.isEmpty { item.title = command.title }
            item.isEnabled = command.enabled
        }
    }

    private func syncDelete() {
        let commands = Self.deleteCommands(
            library: deleteInLibrary, file: canQuickSort, selectedFiles: canSortSelected,
            selected: selectedCount, elsewhere: model?.selectedElsewhere.isEmpty == false,
            browsing: model.flatMap { $0.browse.state.hasKeys ? $0.browse.state.selected : nil })
        for command in commands {
            guard let item = items[command.id] else { continue }
            item.isHidden = command.title.isEmpty
            if !command.title.isEmpty { item.title = command.title }
            item.isEnabled = command.enabled
        }
    }

    /// Apply a fresh `SetMenuState`: check marks, enabled flags, the Undo label.
    func sync(_ s: MenuStateFfi) {
        let check = { (id: String, on: Bool) in
            self.items[id]?.state = on ? .on : .off
        }
        check("scale_fit", s.scale == 0)
        check("scale_fill", s.scale == 1)
        check("scale_original", s.scale == 2)
        check("info", s.info_basic)
        check("full_exif", s.info_full)
        check("toggle_panels", s.panels_hidden)
        items["toggle_panels"]?.isEnabled = s.hide_panels_enabled
        check("recursive", s.recursive)
        check("show_archives", s.show_archives)
        check("show_audio", s.show_audio)
        items["show_audio"]?.isHidden = !s.has_audio
        check("play_folder", s.play_folder)
        items["play_folder"]?.isHidden = !s.has_audio
        check("fullscreen", s.fullscreen)
        check("slideshow", s.slideshow)
        check("export_mode", s.export_mode)
        // `[` / `]` step the quality in Export mode (task #89): the two items say so.
        if s.step_keys != stepKeys {
            stepKeys = s.step_keys
            let titles: (String, String)
            switch s.step_keys {
            case 1, 3: titles = ("Lower Quality", "Higher Quality")
            case 2: titles = ("Compress Faster", "Compress Smaller")
            default: titles = ("Slideshow Faster", "Slideshow Slower")
            }
            items["slideshow_faster"]?.title = titles.0
            items["slideshow_slower"]?.title = titles.1
            items["slideshow_faster"]?.isEnabled = s.step_keys != 3
            items["slideshow_slower"]?.isEnabled = s.step_keys != 3
        }
        check("mute_live_audio", s.mute_live_audio)
        // The on/off half only. WHICH track is the flyout's business, and it is pulled at
        // open rather than pushed through this fixed struct.
        check("toggle_subtitles", s.subtitles)
        check("compare_pin", s.compare_pinned_here)
        items["compare_pin"]?.isEnabled = s.compare_pin_enabled
        items["compare_toggle"]?.isEnabled = s.compare_toggle_enabled
        items["save_rotation"]?.isEnabled = s.save_rotation_enabled
        items["export"]?.isEnabled = s.export_enabled
        items["reveal_last_export"]?.isEnabled = s.reveal_last_export_enabled
        items["reveal"]?.isEnabled = s.reveal_enabled
        items["go_to_page"]?.isEnabled = s.go_to_page_enabled
        canQuickSort = s.file_actions_enabled
        items["cancel_scan"]?.isEnabled = s.cancel_scan_enabled
        // Selecting (task #259).
        items["toggle_selected"]?.title = s.selected_here ? "Uncheck" : "Check"
        items["toggle_selected"]?.isEnabled = s.compare_pin_enabled
        check("show_selected", s.selected_only)
        items["deselect_all"]?.isEnabled = s.selected_count > 0
        canSortSelected = s.selected_files
        syncDelete()
        fileUndo = (s.undo_enabled, s.undo_label.toString())
        refreshUndo()
        // Contextual: only offered while a video is in playback (task #94).
        items["skip_next"]?.isHidden = !s.space_toggles_video
        // The same context swaps the Next / Play/Pause badges (task #142).
        if s.space_toggles_video != spaceTogglesVideo {
            spaceTogglesVideo = s.space_toggles_video
            refreshShortcutBadges()
        }
    }

    /// Only text has one so far (task #370). It could always be chosen and did nothing (Fabio, 2026-12-30).
    private func redoItem() -> NSMenuItem {
        let item = textItem("Redo", Selector(("redo:")), key: "z", mods: [.command, .shift])
        item.isEnabled = false
        redo = item
        return item
    }

    static func nameRedo(_ redo: NSMenuItem, _ text: NSTextView?) {
        let typed = text.flatMap { $0.isEditable ? $0.undoManager : nil }
        redo.isEnabled = typed?.canRedo ?? false
        redo.title = typed?.redoMenuItemTitle ?? "Redo"
    }

    /// Undo belongs to the text being edited while there is some, and to files otherwise.
    private func refreshUndo() {
        if let redo { Self.nameRedo(redo, TextFocus.view) }
        guard let undo = items["undo"] else { return }
        if let text = TextFocus.view, text.isEditable {
            undo.isEnabled = text.undoManager?.canUndo ?? false
            undo.title = text.undoManager?.undoMenuItemTitle ?? "Undo"
        } else {
            (undo.isEnabled, undo.title) = fileUndo
        }
    }

    // MARK: - Construction

    private func item(
        _ id: String,
        _ title: String,
        key: String = "",
        mods: NSEvent.ModifierFlags = [.command],
        enabled: Bool = true
    ) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: #selector(fire(_:)), keyEquivalent: key)
        item.keyEquivalentModifierMask = key.isEmpty ? [] : mods
        item.target = self
        item.representedObject = id
        item.isEnabled = enabled
        items[id] = item
        return item
    }

    /// The file browser beside the picture (task #260). The model checks it while that's open.
    private func browseItem() -> NSMenuItem {
        let item = item("browse", "Browse")
        model?.browse.menuItem = item
        return item
    }

    /// Finder's Command-1 and Command-2, from the keymap (the owner, 2026-12-29).
    private func browseLayoutItems() -> [NSMenuItem] {
        let (grid, list) = (item("browse_grid", "Browse as Grid"), item("browse_list", "Browse as List"))
        model?.browse.gridItem = grid
        model?.browse.listItem = list
        return [grid, list]
    }

    /// In Browse the checked files are one thing and the selected rows another, which the commands are about (task #361).
    private func pickCheckedItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Select Checked Files", action: #selector(pickCheckedFiles), keyEquivalent: "")
        item.target = self
        item.isHidden = !BrowseModel.isOn
        item.isEnabled = false
        pickChecked = item
        return item
    }

    private var pickChecked: NSMenuItem?
    @objc private func pickCheckedFiles() { model?.browse.pickChecked() }

    /// View > Hide Sidebar with Finder's key: Browse's column with Favorites, pins, drives and folders goes, and the list
    /// gets its room (the owner, 2026-12-29). The model keeps the title, and whether there's a Browse to have a sidebar.
    private func sidebarItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Hide Sidebar", action: #selector(toggleSidebar), keyEquivalent: "s")
        item.keyEquivalentModifierMask = [.control, .command]
        item.target = self
        item.isHidden = !BrowseModel.isOn
        item.isEnabled = false
        model?.browse.sidebarItem = item
        return item
    }

    @objc private func toggleSidebar() { model?.browse.toggleSidebar() }

    /// A folder in the one Browse lists, with the field for its name open on it (task #360). Finder's key for it (the
    /// owner, 2026-12-29). While Browse has the keys the core does it by itself; this is for when the photo has them.
    private func newFolderItem() -> NSMenuItem {
        let item = NSMenuItem(title: "New Folder", action: #selector(makeNewFolder), keyEquivalent: "N")
        item.keyEquivalentModifierMask = [.command, .shift]
        item.target = self
        item.isHidden = !BrowseModel.isOn
        item.isEnabled = false
        newFolder = item
        return item
    }

    /// Finder's command and Finder's key for it (the owner, 2026-12-29).
    private func emptyTrashItem() -> NSMenuItem {
        let item = NSMenuItem(title: "Empty Trash…", action: #selector(emptyTrash), keyEquivalent: "\u{8}")
        item.keyEquivalentModifierMask = [.command, .shift]
        item.target = self
        return item
    }

    @objc private func emptyTrash() {
        // While somebody types, the key is the text's, like Command-Backspace.
        if let event = NSApp.currentEvent, event.type == .keyDown {
            if let text = TextFocus.view, text.isEditable { return text.keyDown(with: event) }
            if event.isARepeat { return }
        }
        model?.emptyTrash()
    }

    private var newFolder: NSMenuItem?

    /// Move and Copy for the checked files, into the folder that's selected in Browse or the one it lists (task #396). They're called what they do each time the menu
    /// opens.
    private func putCheckedItem(moving: Bool) -> NSMenuItem {
        let item = NSMenuItem(title: "", action: #selector(putChecked(_:)), keyEquivalent: "")
        item.target = self
        item.tag = moving ? 1 : 0
        putCheckedItems.append(item)
        syncPutChecked()
        return item
    }
    private var putCheckedItems: [NSMenuItem] = []

    private func syncPutChecked() {
        let titles = model?.browse.putCheckedTitles()
        for item in putCheckedItems {
            let moving = item.tag == 1
            item.title = titles.map { moving ? $0.move : $0.copy } ?? (moving ? "Move Checked Files Here" : "Copy Checked Files Here")
            item.isEnabled = titles != nil
        }
    }

    @objc private func putChecked(_ sender: NSMenuItem) { model?.browse.putChecked(moving: sender.tag == 1) }
    @objc private func makeNewFolder() { model?.browse.makeFolder() }

    private func submenu(_ title: String, _ children: [NSMenuItem]) -> NSMenuItem {
        let menu = NSMenu(title: title)
        if ["Playback", "Edit", "View"].contains(title) { menu.delegate = self }
        menu.autoenablesItems = false // SetMenuState owns the enabled flags
        children.forEach(menu.addItem)
        let holder = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    /// The Playback ▸ Subtitles flyout (task #99).
    ///
    /// Its rows are **pulled in `menuNeedsUpdate(_:)`**, never pushed: the track list is
    /// per-file, while `SetMenuState` is a fixed struct, so pushing it would mean plumbing a
    /// catalog generation through the menu state and keeping the two in sync. AppKit already
    /// answers this — the delegate fires just before the menu opens, so the list is built
    /// from the file that is on screen *at that moment*. No push, no sync, never stale.
    private func subtitlesFlyout() -> NSMenuItem {
        let menu = NSMenu(title: "Subtitle Track")
        menu.autoenablesItems = false
        menu.delegate = self
        subtitlesMenu = menu
        let holder = NSMenuItem(title: "Subtitle Track", action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    /// The Playback ▸ Audio flyout (task #99) — same `menuNeedsUpdate` pull as the subtitle
    /// one, for the same reason: the track list belongs to the file on screen, not to the
    /// fixed `SetMenuState` struct.
    private func audioFlyout() -> NSMenuItem {
        let menu = NSMenu(title: "Audio")
        menu.autoenablesItems = false
        menu.delegate = self
        audioMenu = menu
        let holder = NSMenuItem(title: "Audio", action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    /// Playback ▸ Speed (task #201), filled when it opens, like the tracks.
    private func speedFlyout() -> NSMenuItem {
        let menu = NSMenu(title: "Speed")
        menu.autoenablesItems = false
        menu.delegate = self
        speedMenu = menu
        let holder = NSMenuItem(title: "Speed", action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    /// The File ▸ Quick Sort flyout (task #136) — one row per configured slot, pulled at
    /// open (see `quickSortMenu`).
    private func quickSortFlyout() -> NSMenuItem {
        let menu = NSMenu(title: "Quick Sort")
        menu.autoenablesItems = false
        menu.delegate = self
        quickSortMenu = menu
        let holder = NSMenuItem(title: "Quick Sort", action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    /// File ▸ Move Selected To: the same folders, for everything that's selected.
    private func sortSelectedFlyout() -> NSMenuItem {
        let menu = NSMenu(title: "Move Checked To")
        menu.autoenablesItems = false
        menu.delegate = self
        sortSelectedMenu = menu
        let holder = NSMenuItem(title: "Move Checked To", action: nil, keyEquivalent: "")
        holder.submenu = menu
        return holder
    }

    @objc private func sortSelected(_ sender: NSMenuItem) {
        model?.sortSelected(sender.tag)
    }

    /// Build the Quick Sort rows, shared by the menu bar and the photo context menu so the
    /// two can't drift. `target`/`selector` differ between the two call sites (each has its
    /// own fired-handler), but both read the Action id off `representedObject`.
    ///
    /// The digit is an **`NSMenuItemBadge`, never a key equivalent** — the same rule the
    /// bare-key commands already follow (`refreshShortcutBadges`). A real key equivalent on
    /// `1` would let the menu swallow the digit from every text field in the app and fire
    /// while another window is key. The badge is read from the LIVE keymap, so rebinding a
    /// slot in Shortcuts updates the menu with no extra plumbing.
    /// The number keys stand for albums in a photo library that can be changed.
    static func noSlots(_ model: CoreModel) -> String {
        model.canChangeLibrary ? "No Albums Configured" : "No Folders Configured"
    }

    static func quickSortRows(
        model: CoreModel, enabled: Bool, target: AnyObject, selector: Selector
    ) -> [NSMenuItem] {
        let rows = model.quickSortMenuRows()
        guard !rows.isEmpty else {
            let none = NSMenuItem(title: noSlots(model), action: nil, keyEquivalent: "")
            none.isEnabled = false
            return [none]
        }
        return rows.map { row in
            let item = NSMenuItem(title: row.title, action: selector, keyEquivalent: "")
            item.target = target
            item.representedObject = row.actionId
            // Grey — not hidden — when the current item has no file on disk (an archive
            // entry, the empty deck): the slots still exist, they just can't act right now.
            item.isEnabled = enabled
            if !row.badge.isEmpty {
                item.badge = NSMenuItemBadge(string: row.badge)
            }
            return item
        }
    }

    /// An audio row was chosen. Carries the row index, like the subtitle rows — the core
    /// turns it into whichever locator this file's backend speaks.
    @objc private func pickAudioTrack(_ sender: NSMenuItem) {
        guard let row = sender.representedObject as? Int else { return }
        model?.selectAudioTrack(row)
    }

    /// A non-firing informational row ("Reading tracks…").
    private func note(_ title: String) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.isEnabled = false
        return item
    }

    /// A subtitle row was chosen. Carries the row **index** in `representedObject` — the
    /// currency the core's picker takes (`select_subtitle_track`) — rather than
    /// string-encoding a track id into the `fire(_:)` Action-id path, which that path has
    /// no way to express.
    @objc private func pickSubtitleTrack(_ sender: NSMenuItem) {
        guard let row = sender.representedObject as? Int else { return }
        model?.selectSubtitleTrack(row)
    }

    private func closeWindowItem() -> NSMenuItem {
        let item = system("Close Window", #selector(WindowCloser.close(_:)), key: "w")
        item.target = WindowCloser.shared
        return item
    }

    private func system(_ title: String, _ action: Selector, key: String = "") -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = nil // first responder / NSApp
        return item
    }

    /// The Sparkle "Check for Updates…" item, or nothing when the updater is inert (a
    /// bare-binary dev run with no feed URL). Targets the updater controller directly — our
    /// submenus set `autoenablesItems = false`, so no validation runs; Sparkle tolerates a
    /// second check while one is in flight.
    private func updateMenuItems() -> [NSMenuItem] {
        guard Updater.shared.isEnabled else { return [] }
        let item = NSMenuItem(
            title: "Check for Updates…",
            action: Updater.shared.checkForUpdatesAction,
            keyEquivalent: ""
        )
        item.target = Updater.shared.checkForUpdatesTarget
        return [.separator(), item]
    }

    private func build() -> NSMenu {
        let main = NSMenu()
        let sep = { NSMenuItem.separator() }
        let backspace = "\u{8}" // renders as the ⌫ glyph in the key-equivalent column

        // 1) The application menu: About / Settings / Quit per convention. Quit routes
        //    through our Action id (→ clean Esc-style teardown, privacy #6), not
        //    terminate: directly.
        main.addItem(submenu(appName, [
            item("about", "About \(appName)"),
            // Sparkle's manual "Check for Updates…" (task #65) — only in a Sparkle-configured
            // .app (a bare-binary dev run has no feed). Targets the updater controller directly
            // (not the responder chain) since it isn't a first responder. The convention slot is
            // right below About.
        ] + updateMenuItems() + [
            sep(),
            item("settings", "Settings…", key: ","),
            // The opt-in `blaze` CLI symlink (task #78.14) — host-native
            // target-action (like Check for Updates), not a core Action id: it's pure
            // shell-side filesystem work. Below Settings, the iTerm convention.
            CliTool.shared.menuItem(),
            sep(),
            system("Hide \(appName)", #selector(NSApplication.hide(_:)), key: "h"),
            {
                let hideOthers = system(
                    "Hide Others",
                    #selector(NSApplication.hideOtherApplications(_:)),
                    key: "h"
                )
                hideOthers.keyEquivalentModifierMask = [.command, .option]
                return hideOthers
            }(),
            system("Show All", #selector(NSApplication.unhideAllApplications(_:))),
            sep(),
            item("quit", "Quit \(appName)", key: "q"),
        ]))

        main.addItem(submenu("File", [
            item("open_file", "Open File…", key: "o"),
            item("open_folder", "Open Folder…", key: "O", mods: [.command, .shift]),
            item("open_library", "Open Photos Library"),
            item("cancel_scan", "Stop Scanning", enabled: false),
            newFolderItem(),
            sep(),
            // Standard ⌘W: closes the key window (Settings, About, the viewer). Routed
            // through the responder chain via performClose:, so it targets whichever
            // window is key — the custom NSMenu replaced SwiftUI's default File menu,
            // which had supplied this for free (its absence is why ⌘W stopped closing
            // Settings). Placed after the Open group per convention (Preview, TextEdit).
            closeWindowItem(),
            sep(),
            item("save_rotation", "Save Rotation", key: "s", enabled: false),
            // Image export (task #89). ⇧⌘E is Photos' Export shortcut: it enters Export mode,
            // or — in it — exports (⌘↩ does that, too, through the keymap); bare E toggles the
            // mode.
            item("export", "Export…", key: "e", mods: [.command, .shift], enabled: false),
            // The menu route to the export notice's click — works after the pill is gone.
            item("reveal_last_export", "Show Last Export in Finder", enabled: false),
            item("reveal", "Show in Finder", enabled: false),
            // Quick Sort (task #136) sits with the other on-disk verbs and ABOVE the trash
            // group: "Move to Portraits" is the same verb as "Move to Trash" with a different
            // destination, and convention puts the destructive one last.
            quickSortFlyout(),
            sortSelectedFlyout(),
            putCheckedItem(moving: true),
            putCheckedItem(moving: false),
            // Only in a photo library that can be changed (task #258).
            item("toggle_favorite", "Favorite"),
            item("add_to_album", "Add to Album…"),
            item("favorite_selected", "Favorite Checked"),
            item("add_selected_to_album", "Add Checked to Album…"),
            item("remove_selected_from_album", "Remove Checked from Album"),
            item("new_album", "New Album…"),
            item("rename_album", "Rename Album…"),
            sep(),
            // About the photo, or about what's selected in Browse, like Move to Trash below it (the owner, 2026-12-29).
            item("rename", "Rename…", enabled: false),
            item("advanced_rename", "Advanced Rename…", enabled: false),
            sep(),
            // Finder idioms: Move to Trash = ⌘⌫, Delete Immediately = ⌥⌘⌫ (⇧⌘⌫ is
            // Finder's Empty Trash). ⌘-chords, so no double-fire vs the bare Del keys.
            item("delete", "Move to Trash", key: backspace),
            item("delete_selected", "Move Checked to Trash", enabled: false),
            item("delete_permanent", "Delete Immediately…", key: backspace, mods: [.command, .option]),
            emptyTrashItem(),
        ]))

        fileMenu = main.items.last?.submenu
        fileMenu?.delegate = self
        syncAlbums(
            change: false, remove: false, favorite: false, selected: 0, allFavorites: false,
            delete: [], sort: "Move Checked To")
        main.addItem(submenu("Edit", [
            item("undo", "Undo", key: "z"),
            redoItem(),
            sep(),
            textItem("Cut", #selector(NSText.cut(_:)), key: "x"),
            item("copy", "Copy", key: "c"),
            pasteItem(),
            sep(),
            // The photos with a checkmark (task #259). The keys V, ⇧V and ⇧⌘A are the keymap's. In
            // text, Select All is about the text (`TextFocus`).
            item("toggle_selected", "Check", enabled: false),
            item("show_selected", "Show Checked"),
            item("select_all", "Select All", key: "a"),
            item("deselect_all", "Uncheck All", enabled: false),
            pickCheckedItem(),
            sep(),
            item("copy_path", "Copy File Path", key: "C", mods: [.command, .shift]),
            // Owner request: also reachable here, not just the photo context menu
            // (copies filename/dimensions/codec/size + all non-blob EXIF as text).
            item("copy_image_details", "Copy Image Details"),
            // AI-generation metadata (task #137): also on the Details "Generation" heading as
            // buttons, but a menu home makes them discoverable + keyboard-reachable. Generic
            // dispatch (menuAction id → Action), so no bespoke FFI. No-op on non-AI images,
            // matching the winit Edit menu.
            item("copy_gen_prompt", "Copy Generation Prompt"),
            item("copy_gen_data", "Copy Generation Data"),
            // On-device OCR (Apple Vision) + QR payloads (task #45). Unbound by default; the
            // core keymap owns any user binding (`T` shows the same text in the HUD panel).
            item("copy_text", "Copy Text from Image"),
            // AI image description (task #44). Keys (D / ⇧D) live in the core keymap, so no
            // ⌘-accelerator here; these are for discoverability.
            .separator(),
            item("describe", "Describe Image"),
            item("ask_image", "Ask About Image…"),
            item("copy_description", "Copy AI Description"),
        ]))

        main.addItem(submenu("View", [
            item("scale_fit", "Fit"),
            item("scale_fill", "Crop to Fill"),
            item("scale_original", "Original 1:1"),
            sep(),
            item("zoom_in", "Zoom In"),
            item("zoom_out", "Zoom Out"),
            sep(),
            item("fullscreen", "Quick Full Screen"),
            // Native (Spaces) fullscreen — the ⌃⌘F / green-button behavior, a deliberate
            // alternative to the borderless speed mode above (winit-menu parity). Providing
            // an item with this action stops AppKit auto-injecting a duplicate at the end of
            // View, and AppKit turns its shortcut into Globe-F where the keyboard has that key.
            // It comes to us and not straight to the window, which can't go while it's in
            // Blaze's F mode (#342).
            {
                let fs = system(
                    "Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), key: "f"
                )
                fs.keyEquivalentModifierMask = [.command, .control]
                fs.target = self
                return fs
            }(),
            item("recursive", "Recursive (This Folder)"),
            // What a folder shows besides photos and videos. More kinds are to come (#290).
            submenu("Show", [
                item("show_archives", "Archives"),
                item("show_audio", "Audio Files"),
            ]),
            item("refresh", "Refresh"),
            item("slideshow", "Slideshow"),
            item("slideshow_faster", "Slideshow Faster"),
            item("slideshow_slower", "Slideshow Slower"),
            sep(),
            item("info", "Show Image Info"),
            item("full_exif", "Show Detailed Info", key: "i"),
            item("folder_tree", "Show Folder Tree"),
            item("thumbnails", "Show Thumbnails"),
        ] + (BrowseModel.isOn ? [browseItem()] + browseLayoutItems() : []) + [
            // Export mode takes the Inspector's place (task #89); E toggles it.
            item("export_mode", "Export Mode"),
            item("toggle_panels", "Hide Panels"),
            sep(),
            // The toolbar (task #55): the standard Mac affordances (⌥⌘T is the system-wide chord).
            // `runToolbarCustomizationPalette:` opens the drag-to-customize sheet. Both route through
            // the responder chain to whichever window is key, so they're system(...) items with no
            // Action id. AppKit would name them while it validates a menu, which ours don't have
            // (`autoenablesItems` is off), so `nameToolbarItems` does it before the menu opens.
            sidebarItem(),
            {
                let hide = system(
                    "Hide Toolbar", #selector(NSWindow.toggleToolbarShown(_:)), key: "t"
                )
                hide.keyEquivalentModifierMask = [.command, .option]
                hideToolbar = hide
                return hide
            }(),
            {
                let customize = system("Customize Toolbar…", #selector(NSWindow.runToolbarCustomizationPalette(_:)))
                customizeToolbar = customize
                return customize
            }(),
        ]))

        // Go — folder navigation (Finder's chords: ⌘↑ Enclosing Folder; ⌘←/⌘→ step
        // between sibling folders — Blaze Viewer has no back/forward history to shadow).
        main.addItem(submenu("Go", [
            item("go_to_page", "Go to Page…", enabled: false),
            item("go_to_first", "First Photo"),
            item("go_to_last", "Last Photo"),
            sep(),
            {
                let up = item("open_parent", "Enclosing Folder", key: "\u{F700}")
                up.keyEquivalentModifierMask = [.command]
                return up
            }(),
            sep(),
            {
                let prev = item("prev_folder", "Previous Folder", key: "\u{F702}")
                prev.keyEquivalentModifierMask = [.command]
                return prev
            }(),
            {
                let next = item("next_folder", "Next Folder", key: "\u{F703}")
                next.keyEquivalentModifierMask = [.command]
                return next
            }(),
        ] + (BrowseModel.isOn ? [sep(), item("go_to_folder", "Go to Folder…")] : []) + [
            {
                let prev = item(
                    "prev_month", "Previous Month", key: "\u{F702}", mods: [.command, .option])
                prev.isHidden = true // only in a photo library
                return prev
            }(),
            {
                let next = item(
                    "next_month", "Next Month", key: "\u{F703}", mods: [.command, .option])
                next.isHidden = true
                return next
            }(),
        ]))

        main.addItem(submenu("Image", [
            item("next", "Next"),
            item("prev", "Previous"),
            item("random", "Random"),
            item("random_prev", "Previous Random"),
            sep(),
            item("rotate_cw", "Rotate Right"),
            item("rotate_ccw", "Rotate Left"),
            sep(),
            // Flicker compare (task #43): bare keys (Y / ⇧Y) — badges, never
            // key-equivalents. SetMenuState drives enabled + the pin's checkmark.
            item("compare_pin", "Pin for Compare", enabled: false),
            item("compare_toggle", "Compare with Pinned", enabled: false),
        ]))

        // Playback (task #99) — everything time-based, in one place: the transport, and the
        // track choices beside it. The owner's call (2026-07-15) over a View ▸ Subtitles
        // flyout, and for the reason IINA and VLC both land here: audio and subtitle track
        // pickers belong side by side, and "View" is where neither of them belongs. The
        // transport items moved here from Image, which keeps the still-image verbs.
        main.addItem(submenu("Playback", [
            item("play_pause", "Play/Pause"),
            // When a song has played to its end, the next one in the folder starts (task #179).
            item("play_folder", "Play Folder"),
            // Skip to the next item while a video is up (task #94) — the menu twin of
            // ⇧Space and the scrubber's skip button. Hidden unless playback is live
            // (`SetMenuState.space_toggles_video`): with no video, Image ▸ Next covers it.
            {
                let skip = item("skip_next", "Skip to Next Item")
                skip.isHidden = true
                return skip
            }(),
            {
                let menu = NSMenu(title: "Titles")
                menu.autoenablesItems = false
                menu.delegate = self
                titlesMenu = menu
                let holder = NSMenuItem(title: "Titles", action: nil, keyEquivalent: "")
                holder.submenu = menu
                return holder
            }(),
            {
                let menu = NSMenu(title: "Chapters")
                menu.autoenablesItems = false
                menu.delegate = self
                chaptersMenu = menu
                let holder = NSMenuItem(title: "Chapters", action: nil, keyEquivalent: "")
                holder.submenu = menu
                return holder
            }(),
            speedFlyout(),
            item("frame_next", "Next Frame"),
            item("frame_prev", "Previous Frame"),
            sep(),
            // Two items, because they answer two different questions and neither may
            // clobber the other (owner, 2026-07-15): "Subtitles" is on/off — the `C` key's
            // twin — and "Subtitle Track" is *which*. Fusing them (an Off row inside the
            // flyout, and no toggle) was the defect: turning subtitles off had to forget
            // the track you had picked, so picking Chinese and toggling twice gave English.
            // Audio and subtitles side by side — the reason this menu exists rather than a
            // View ▸ Subtitles flyout. There is no audio toggle to pair with the subtitle
            // one: you cannot turn audio *off* from a track list (that is Mute, below).
            audioFlyout(),
            item("toggle_subtitles", "Subtitles"),
            subtitlesFlyout(),
            // What's said, in the sidebar (task #293): a film's subtitles, or what an engine hears.
            item("show_transcript", "Transcript"),
            sep(),
            item("mute_live_audio", "Mute"),
        ]))

        // The standard Window menu: native selectors give Minimize ⌘M / Zoom / Bring All
        // to Front for free; registering it as the windows menu appends the live window list.
        let window = submenu("Window", [
            system("Minimize", #selector(NSWindow.performMiniaturize(_:)), key: "m"),
            system("Zoom", #selector(NSWindow.performZoom(_:))),
            sep(),
            system("Bring All to Front", #selector(NSApplication.arrangeInFront(_:))),
        ])
        main.addItem(window)
        NSApp.windowsMenu = window.submenu

        let help = submenu("Help", [
            item("documentation", "Blaze Viewer Documentation ↗"),
            item("help", "Keyboard Shortcuts"),
        ])
        main.addItem(help)
        NSApp.helpMenu = help.submenu

        return main
    }
}

// MARK: - The Subtitles flyout's live track list (task #99)

extension MenuBar: NSMenuDelegate {
    /// Fires immediately before a menu opens — which is the whole mechanism behind the
    /// Subtitles flyout. The track list is a property of the file on screen, so it is built
    /// **here**, at open, instead of being pushed through `SetMenuState` and kept in sync
    /// with a catalog generation. There is nothing to invalidate.
    ///
    /// The rows come from the same core list the playback bar's popover and `Shift+C` use,
    /// so the three cannot disagree; row 0 is always Off.
    /// What they do now: it said "Hide Toolbar" with the toolbar hidden (the owner, 2026-12-30). A window without one, like Settings, has nothing for them.
    static func nameToolbarItems(_ hide: NSMenuItem?, _ customize: NSMenuItem?, toolbar: NSToolbar?) {
        hide?.title = toolbar?.isVisible == false ? "Show Toolbar" : "Hide Toolbar"
        hide?.isEnabled = toolbar != nil
        customize?.isEnabled = toolbar.map { $0.isVisible && $0.allowsUserCustomization } ?? false
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        if menu === fileMenu {
            model?.syncAlbumCommands() // whether the photo on screen is a favorite
            syncDelete() // whether it's about that photo at all
            syncRename()
            // Where Browse lists a folder, and not what the viewer has open or the inside of an archive.
            newFolder?.isEnabled = model.map { $0.browse.state.visible && $0.browse.canMakeFolder } ?? false
            syncPutChecked()
            return
        }
        if menu === hideToolbar?.menu {
            Self.nameToolbarItems(hideToolbar, customizeToolbar, toolbar: NSApp.keyWindow?.toolbar)
            return
        }
        guard let model else { return }
        // Asked before Edit opens, and before ⌘Z looks for its item.
        if menu === items["undo"]?.menu {
            refreshUndo()
            let browse = model.browse.state
            pickChecked?.isEnabled = browse.hasKeys && browse.checked > 0
            // By the photo Command-A checks them all. In Browse it selects rows, and in a field text.
            items["select_all"]?.title = Self.allTitle(rows: browse.hasKeys, text: TextFocus.view != nil)
            items["deselect_all"]?.title = Self.noneTitle(rows: browse.hasKeys)
            items["deselect_all"]?.isEnabled = browse.hasKeys ? browse.selected > 0 : selectedCount > 0
            return
        }
        if let titlesMenu, menu === titlesMenu.supermenu {
            menu.items.first { $0.submenu === titlesMenu }?.isHidden = model.discMenuID == 0
            return
        }
        if menu === titlesMenu {
            menu.removeAllItems()
            let deck = model.discMenuID
            let rows = model.discTitleRows()
            let extras = model.extrasStart
            var target = menu
            for title in rows {
                if title.id == extras {
                    target = NSMenu(title: "Extras")
                    let holder = NSMenuItem(title: "Extras", action: nil, keyEquivalent: "")
                    holder.submenu = target
                    menu.addItem(.separator())
                    menu.addItem(holder)
                }
                let item = NSMenuItem(title: title.label, action: #selector(pickTitle(_:)), keyEquivalent: "")
                item.target = self
                item.representedObject = deck
                item.tag = title.id
                item.state = title.active ? .on : .off
                target.addItem(item)
            }
            return
        }
        if menu === chaptersMenu {
            chaptersNeedsUpdate(menu, model)
            return
        }
        if menu === audioMenu {
            audioNeedsUpdate(menu, model)
            return
        }
        if menu === speedMenu {
            speedNeedsUpdate(menu, model)
            return
        }
        if menu === sortSelectedMenu {
            menu.removeAllItems()
            let rows = model.quickSortMenuRows()
            if rows.isEmpty { menu.addItem(note(Self.noSlots(model))) }
            for row in rows {
                let item = NSMenuItem(
                    title: row.title, action: #selector(sortSelected(_:)), keyEquivalent: "")
                item.target = self
                item.tag = row.slot
                // What's selected in the viewer isn't what somebody looks at in Browse.
                let browsing = model.browse.state.hasKeys
                item.isEnabled = !browsing && (canSortSelected || (canChangeAlbums && selectedCount > 0))
                menu.addItem(item)
            }
            menu.addItem(.separator())
            let configure = NSMenuItem(
                title: "Configure Slots…", action: #selector(fire(_:)), keyEquivalent: "")
            configure.target = self
            configure.representedObject = CoreModel.configureSlots
            menu.addItem(configure)
            return
        }
        if menu === quickSortMenu {
            menu.removeAllItems()
            for row in Self.quickSortRows(
                model: model, enabled: canQuickSort || canChangeAlbums, target: self,
                selector: #selector(fire(_:))
            ) {
                menu.addItem(row)
            }
            menu.addItem(.separator())
            // Always present, even with every slot configured: this is how the feature is
            // discovered at all. Someone who has never pressed a digit finds it here.
            let configure = NSMenuItem(
                title: "Configure Slots…", action: #selector(fire(_:)), keyEquivalent: "")
            configure.target = self
            configure.representedObject = CoreModel.configureSlots
            menu.addItem(configure)
            return
        }
        guard menu === subtitlesMenu else { return }
        menu.removeAllItems()

        // Three distinct answers, and they must not be collapsed: no video at all, a video
        // whose tracks we haven't read yet, and a video we've read and which genuinely has
        // none. Saying "Reading tracks…" over a photograph would be nonsense.
        guard model.movieShowing else {
            menu.addItem(note("No Video"))
            return
        }

        // Row 0 is Off, which the "Subtitles" toggle above this item owns — so it is
        // dropped here while every other row KEEPS ITS CANONICAL INDEX. Hiding a row is
        // fine; renumbering would silently select the wrong track, since `row.id` is the
        // index the core applies.
        let rows = model.subtitleTrackRows().filter { $0.id != 0 }
        guard !rows.isEmpty else {
            menu.addItem(note(model.trackCatalogReady ? "No Subtitle Tracks" : "Reading Tracks…"))
            return
        }
        for row in rows {
            let item = NSMenuItem(
                title: row.label, action: #selector(pickSubtitleTrack(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = row.id
            item.state = row.active ? .on : .off
            item.isEnabled = true
            menu.addItem(item)
            // A rule off the Automatic row: it is a different kind of answer from the
            // tracks under it ("you choose" vs "this one"), so it gets a divider.
            if row.label == "Automatic" {
                menu.addItem(.separator())
            }
        }
    }

    @objc private func pickTitle(_ sender: NSMenuItem) {
        guard let deck = sender.representedObject as? UInt64 else { return }
        model?.playDiscTitle(deck: deck, row: sender.tag)
    }

    @objc private func pickChapter(_ sender: NSMenuItem) {
        guard let session = sender.representedObject as? UInt64 else { return }
        model?.selectChapter(session: session, row: sender.tag)
    }

    @objc private func pickSpeed(_ sender: NSMenuItem) {
        guard let speed = sender.representedObject as? Float else { return }
        model?.setPlaybackSpeed(speed)
    }

    private func speedNeedsUpdate(_ menu: NSMenu, _ model: CoreModel) {
        menu.removeAllItems()
        let shown = model.playingSpeed
        for (id, title) in [("speed_slower", "Slower"), ("speed_faster", "Faster")] {
            let row = item(id, title, enabled: shown != nil)
            let hint = model.menuHintDisplay(id: id, spaceTogglesVideo: spaceTogglesVideo)
            if !hint.isEmpty { row.badge = NSMenuItemBadge(string: hint) }
            menu.addItem(row)
        }
        menu.addItem(.separator())
        for speed in playback_speeds() {
            let row = NSMenuItem(
                title: SpeedControl.label(speed), action: #selector(pickSpeed(_:)), keyEquivalent: "")
            row.target = self
            row.representedObject = speed
            row.state = speed == shown ? .on : .off
            row.isEnabled = shown != nil
            menu.addItem(row)
        }
    }

    private func chaptersNeedsUpdate(_ menu: NSMenu, _ model: CoreModel) {
        menu.removeAllItems()
        model.refreshChapters()
        let session = model.chapterMenuID
        guard session != 0, !model.chapters.isEmpty else {
            let empty = session == 0 ? "No Video" : "No Chapters"
            menu.addItem(note(model.chaptersLoading ? "Reading Chapters…" : empty))
            return
        }
        menu.addItem(item("chapter_prev", "Previous Chapter", enabled: model.canPreviousChapter))
        menu.addItem(item("chapter_next", "Next Chapter", enabled: model.canNextChapter))
        for id in ["chapter_prev", "chapter_next"] {
            let hint = model.menuHintDisplay(id: id, spaceTogglesVideo: spaceTogglesVideo)
            if !hint.isEmpty { items[id]?.badge = NSMenuItemBadge(string: hint) }
        }
        menu.addItem(.separator())
        let current = model.activeChapter
        let font = NSFont.monospacedDigitSystemFont(ofSize: NSFont.menuFont(ofSize: 0).pointSize, weight: .regular)
        for index in model.chapters.indices {
            let label = model.chapterMenuLabel(index)
            let row = NSMenuItem(
                title: label, action: #selector(pickChapter(_:)), keyEquivalent: "")
            row.attributedTitle = NSAttributedString(string: label, attributes: [.font: font])
            row.target = self
            row.representedObject = session
            row.tag = index
            row.state = index == current ? .on : .off
            menu.addItem(row)
        }
    }

    /// The Audio flyout's rows. No Off and no Automatic: you cannot turn audio off from a
    /// track list (that is Mute), and "no choice" already *is* one of these rows — the
    /// container's default, which the tick will be sitting on.
    private func audioNeedsUpdate(_ menu: NSMenu, _ model: CoreModel) {
        menu.removeAllItems()
        guard model.movieShowing else {
            menu.addItem(note("No Video"))
            return
        }

        let rows = model.audioTrackRows()
        guard !rows.isEmpty else {
            menu.addItem(note(model.trackCatalogReady ? "No Audio Tracks" : "Reading Tracks…"))
            return
        }
        for row in rows {
            let item = NSMenuItem(
                title: row.label, action: #selector(pickAudioTrack(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = row.id
            item.state = row.active ? .on : .off
            // A track we cannot play is still listed (it is a fact about the file) but must
            // not read as an offer — the same rule that keeps PGS out of the subtitle rows,
            // except here the row stays visible because Details shows it too.
            item.isEnabled = !row.label.hasSuffix("Unsupported")
            menu.addItem(item)
        }
        // One track is not a choice — say so rather than offer a menu that does nothing.
        if rows.count == 1 {
            menu.addItem(.separator())
            menu.addItem(note("Only one audio track"))
        }
    }
}
