// Browse on the Mac (task #260): what the pane knows and what it asks for. The core has the folders, the rows, their
// order and what a key means. This takes over what it says, and asks for a row only when that's drawn.
//
// What the owner has decided about it is in `.taskmaster/docs/browse-plan.md`.

import AppKit
import BlazeMacFfi

/// One row of the list, as it's drawn.
struct BrowseRow: Equatable {
    let name: String
    let isFolder: Bool
    /// The folder it's in, when files of several are listed together.
    let folder: String
    let checked: Bool
    /// It's the one on screen, or the one playing.
    let here: Bool
    /// `nil` until it's known.
    let size: Int64?
    /// A folder that's larger than that: some of it couldn't be read.
    var more = false
    let modified: Date?
    /// How many open folders it's in, and whether it's one itself.
    var depth = 0
    var isOpen = false
    /// Others are packed in it, so it has an icon and no picture.
    var isArchive = false
    /// The next command is about it. There can be several.
    var selected = false
    /// How much somebody would see in this folder (task #365). `nil` until it's known, for a folder that nobody may look into unasked, and for a file.
    var count: Int?
}

/// A type of file that can be filtered by, as the core tells them apart.
struct BrowseKind: Equatable, Identifiable {
    let id: Int
    let name: String
    /// How many there are in the folder, whether or not they're listed.
    let count: Int
    let listed: Bool
    /// Whether the viewer stops on them. `nil`: it can't.
    let viewed: Bool?

    init(id: Int, name: String, count: Int, listed: Bool, viewed: Bool?) {
        (self.id, self.name, self.count, self.listed, self.viewed) = (id, name, count, listed, viewed)
    }

    init(_ it: BrowseKindFfi) {
        self.init(
            id: Int(it.media), name: media_name(it.media).toString(), count: Int(it.count), listed: it.listed,
            viewed: it.has_eye ? it.viewed : nil)
    }
}

/// One row of the tree beside it.
struct BrowseTreeRow: Equatable {
    let name: String
    let path: String
    let depth: Int
    let expanded: Bool
    let loading: Bool
    let hasChildren: Bool
    /// The folder that's listed.
    let here: Bool
    /// The way up, on top of the tree. It has no path.
    var isUp = false
    /// The archive that the viewer has open, in its folder.
    var isArchive = false
}

/// A row of the rows as they were drawn. Its number alone is another file once the rows have changed, so whatever somebody
/// does with a row says which rows it was one of, and the core refuses those it hasn't got any more. A click that comes late
/// then does nothing, and never opens, drags or deletes another file.
struct BrowseAt: Equatable {
    let row: Int
    let version: UInt64
}

/// The files that are viewed together, for a section of their own at the top of the sidebar (task #361).
struct BrowseViewing: Equatable {
    /// "6 Files".
    var name: String
    /// Browse is in it.
    var here: Bool
    /// From how many folders they are. With one, a column for that says nothing.
    var folders: Int
    /// "6 files from 2 folders", for the line at the bottom.
    var says: String
    /// The folder that Back and the x lead to, or "" when nobody came from one.
    var from: String
}

/// The checked files, for their entry in the sidebar (the owner, 2026-12-29). It's always there, so that nothing jumps when the first one is checked.
struct BrowseCheckedFiles: Equatable {
    var count = 0
    /// Browse lists them.
    var here = false
    /// From how many folders they are, while they're listed.
    var folders = 0
}

/// The bar for them at the foot of the list. The core has the words.
struct BrowseCheckedActions: Equatable {
    var says = ""
    /// There's a folder that's "here".
    var here = false
    /// Not all of them are in it already.
    var can = false
    var moves = ""
    var copies = ""
    var trash = ""
}

/// What the core said last. The rows themselves stay there.
struct BrowseState: Equatable {
    var visible = false
    var version: UInt64 = 0
    /// Another number when a picture, a size or a date has come.
    var tiles: UInt64 = 0
    var tree: UInt64 = 0
    var above = ""
    var filter = ""
    var sortBy = 0
    var reversed = false
    var grid = false
    /// How large the pictures are in this layout, in points: the height of a row's, or the longer side in the grid.
    var size: CGFloat = 30
    var rows = 0
    var of = 0
    /// Empty: everything the viewer has open is listed.
    var folder = ""
    /// What that's called: the folder, the archive, or the album.
    var title = ""
    /// How many rows are selected, and another number with every change of which (`BrowseModel.selectedRows`).
    var selected = 0
    var selection: UInt64 = 0
    /// What the button says that shows the selected folder or files, or the listed folder, and whether it can.
    /// What to say below the list instead of the numbers: the name that's being typed.
    var typed = ""
    var opens = ""
    var canView = false
    var reading = false
    var pending = false
    var trouble = ""
    /// It's the Mac that doesn't let Blaze look in there.
    var notAllowed = false
    /// The address that brings back the network drive that this folder is on.
    var connect = ""
    var canGoBack = false
    var canGoForward = false
    var canGoUp = false
    var focus: Int?
    var top: Int?
    /// The item in the viewer. Its row says so by itself, and this is how a list hears that it's another one.
    var onScreen: Int64 = -1
    var hasKeys = false
    var checked = 0
    /// The photo in the viewer isn't in this list.
    var away = false
    /// All files are listed, also those that Blaze can't show. `nil`: it's only what the viewer has, so there are no others.
    var allFiles: Bool?
    /// What's said in place of the rows when there are none, and whether a button there lists all files.
    var empty = ""
    var offersAllFiles = false
}

@MainActor @Observable
final class BrowseModel {
    /// Its icon, wherever there's a button for it.
    nonisolated static let symbol = "list.bullet.rectangle"
    /// `BLAZE_BROWSE=0` in the environment brings back a Blaze without Browse, to compare the two or to back out of it. It can go once a
    /// release or two have had Browse.
    nonisolated static let isOn = ProcessInfo.processInfo.environment["BLAZE_BROWSE"] != "0"
        || Bundle.main.object(forInfoDictionaryKey: "BlazeBrowse") as? Bool == true

    private(set) var state = BrowseState()
    /// The pane is there. By itself, for those who only have to know that.
    private(set) var isShown = false
    private(set) var kinds: [BrowseKind] = []
    /// While the menu of kinds is open, the keys are its own.
    @ObservationIgnored var menuKeys: ((NSEvent, String) -> Bool)?
    /// Only this kind is listed for now.
    private(set) var onlyKind: BrowseKind?
    /// Files that are usually there aren't, because somebody has unchecked their kind.
    private(set) var hidesSome = false
    /// The folders pinned in Blaze.
    private(set) var pins: [String] = []
    /// Those on a network drive that isn't connected.
    private(set) var pinsAway: Set<String> = []
    /// What other programs do in the folders that are listed (task #362).
    @ObservationIgnored private(set) lazy var watch = BrowseWatch { [weak self] path in
        guard let self else { return }
        self.do { self.core.browse_folder_changed(path) }
    }
    @ObservationIgnored private var watched: (version: UInt64, visible: Bool) = (0, false)
    /// `nil`: the viewer has a folder open, or an archive, or an album.
    private(set) var viewing: BrowseViewing?
    private(set) var checkedFiles = BrowseCheckedFiles()
    /// `nil`: nothing is checked, so there's no bar.
    private(set) var checkedActions: BrowseCheckedActions?
    /// The folders of the path that's listed, the drive first. Empty for what has none.
    private(set) var steps: [BrowseStep] = []
    @ObservationIgnored private var stepsOf: (version: UInt64, folder: String, title: String)?
    private(set) var address = BrowseAddressState()
    /// The sheet for a folder on another computer, with this address in it or empty.
    @ObservationIgnored var connectToServer: (String) -> Void = { _ in }
    /// The tooltip of Go to Viewed, the button beside View Folder that leads to what's in the viewer (`showCurrent`). "": Browse is there, and there's no button.
    private(set) var viewedTip = ""
    /// And of View Folder.
    private(set) var opensTip = ""
    /// The folder in the tree that has the eye, as the photo in the viewer has it in the list. "": none.
    private(set) var eyeInTree = ""
    /// What the Mac adds to the sidebar. `nil` in a test: nobody's own folders belong in there.
    let places: BrowsePlaces?
    /// Goes up when somebody asks for the filter with ⌘F.
    private(set) var filterAsked = 0
    /// The last of those that the field has answered. It may not have been there yet when it was asked for.
    @ObservationIgnored var filterAnswered = 0

    /// How wide the sidebar and the list are. They're how somebody has set the pane up, so they're kept for the next
    /// start, as the columns are (`kept`). Where Browse was isn't.
    var treeWidth: CGFloat = 160 { didSet { keep(treeWidth, Self.treeKey, was: oldValue) } }
    var listWidth: CGFloat = 340 {
        didSet {
            listIsChosen = true
            keep(listWidth, Self.listKey, was: oldValue)
            if (listWidth < BrowsePane.leastList) != (oldValue < BrowsePane.leastList) { followSidebar() }
        }
    }
    /// Somebody has dragged the edge, now or some other day. Until then the list may be narrower than usual (`BrowsePane.widths`).
    private(set) var listIsChosen = false
    /// The edge was let go to the right of the gap in the toolbar, among its buttons, on purpose. Then it stays there, whatever the window's width. From the gap, or from the
    /// left of it, it gives way when the window gets narrower, and comes back as it gets wider: otherwise the buttons went across it (the owner, 2026-12-31).
    private(set) var listIsPast = false
    static let pastKey = "BrowseListPastGap"

    /// Somebody drags the edge. `past`: to the right of that gap.
    func chooseList(_ width: CGFloat, past: Bool) {
        listWidth = width
        guard past != listIsPast else { return }
        listIsPast = past
        kept?.set(past, forKey: Self.pastKey)
    }
    /// How far from the window's right edge the gap after Browse's button in the toolbar is, once the toolbar has been laid out.
    var toolbarGap: CGFloat?
    static let (treeKey, listKey) = ("BrowseSidebarWidth", "BrowseListWidth")
    /// Where they're kept. `nil` in a test, which writes nothing anywhere unless it's about this.
    @ObservationIgnored private let kept: UserDefaults?

    private func keep(_ width: CGFloat, _ key: String, was: CGFloat) {
        // Not what was just read from there, and not the same again with every point of a drag that changes nothing.
        guard let kept, width != was, width.isFinite, kept.object(forKey: key) as? Double != Double(width) else { return }
        kept.set(Double(width), forKey: key)
    }

    /// A width that was kept, if it's one a pane can have. What it's held to on the screen is the pane's business. The list's may be less than nothing: with the sidebar put away,
    /// the pane is as wide as both together (`BrowsePane.widths`), and a narrow strip is narrower than the sidebar was.
    private static func width(_ key: String, in kept: UserDefaults?) -> CGFloat? {
        let least: Double = key == listKey ? -4000 : 60
        guard let width = kept?.object(forKey: key) as? Double, width.isFinite, (least...4000).contains(width) else { return nil }
        return CGFloat(width)
    }

    @ObservationIgnored private let core: AppCoreHandle
    /// The pointer is at the edge of a panel, where a press changes its width.
    @ObservationIgnored var pointerIsAtAnEdge = false
    /// The folders offered below the address field.
    @ObservationIgnored weak var offersPlace: NSView?
    /// Have the core go on, and take in what it says.
    @ObservationIgnored private let pump: () -> Void
    @ObservationIgnored private var columns = 1
    @ObservationIgnored private var pictures: [Int: (key: UInt64, image: NSImage)] = [:]
    @ObservationIgnored private var picturesOf: UInt64 = 0

    /// Before the pane comes or goes: whether it will be there.
    @ObservationIgnored var willShow: ((Bool) -> Void)?

    @ObservationIgnored let on: Bool
    /// Its line in the View menu, which has a check while Browse is open.
    @ObservationIgnored weak var menuItem: NSMenuItem? { didSet { tellMenu() } }
    /// View > as Grid and as List.
    @ObservationIgnored weak var gridItem: NSMenuItem? { didSet { tellMenu() } }
    @ObservationIgnored weak var listItem: NSMenuItem? { didSet { tellMenu() } }
    /// Browse's column with Favorites, pins, drives and folders. View > Hide Sidebar takes it away, and the core remembers. Dragging the pane narrow takes it away too, and that's
    /// in the width alone: this stays on, and the sidebar is back with room for it (the owner, 2026-12-31).
    private(set) var sidebar = true
    /// On, and not gone by the pane's edge (`BrowsePane.pulled`).
    private var wantsSidebar: Bool { sidebar && listWidth >= BrowsePane.leastList }
    /// The window has room for it. The pane says so.
    @ObservationIgnored var sidebarFits = true { didSet { followSidebar() } }
    @ObservationIgnored weak var sidebarItem: NSMenuItem? { didSet { tellMenu() } }
    /// It's Show where none is to be seen, whoever took it away. In a window too narrow for one, neither would do anything.
    func toggleSidebar() {
        let show = !(wantsSidebar && sidebarFits)
        if show, listWidth < BrowsePane.leastList { listWidth = BrowsePane.leastList }
        self.do { core.browse_set_sidebar(show) }
    }

    @ObservationIgnored private var placesAreSeen = false
    /// The sidebar has come or gone, or the room for it.
    private func followSidebar() {
        // The Mac's favorites and drives are only asked for while the sidebar that lists them is there.
        let seen = state.visible && wantsSidebar
        if seen != placesAreSeen {
            placesAreSeen = seen
            if seen { places?.read() } else { places?.rest() }
        }
        tellMenu()
    }

    /// Browse's items in the View menu. The menu may be made after Browse was there.
    private func tellMenu() {
        menuItem?.state = state.visible ? .on : .off
        gridItem?.state = state.visible && state.grid ? .on : .off
        listItem?.state = state.visible && !state.grid ? .on : .off
        sidebarItem?.title = wantsSidebar && sidebarFits ? "Hide Sidebar" : "Show Sidebar"
        sidebarItem?.isEnabled = state.visible && sidebarFits
    }

    /// `on`: for tests, which don't need the switch.
    init(
        core: AppCoreHandle, on: Bool = BrowseModel.isOn, places: BrowsePlaces? = nil, kept: UserDefaults? = nil,
        pump: @escaping () -> Void
    ) {
        self.core = core
        self.places = places
        self.on = on
        self.kept = kept
        self.pump = pump
        if let width = Self.width(Self.treeKey, in: kept) { treeWidth = width }
        if let width = Self.width(Self.listKey, in: kept) { (listWidth, listIsChosen) = (width, true) }
        listIsPast = kept?.bool(forKey: Self.pastKey) ?? false
        places?.sharesAre = { [weak self] shares in
            self?.do {
                let all = RustVec<RustString>()
                shares.forEach { all.push(value: RustString($0)) }
                core.browse_shares_are(all)
            }
        }
    }

    /// Something about a panel has changed.
    func refresh() {
        guard on else { return }
        let v = core.browse_view()
        let new = BrowseState(
            visible: v.visible, version: v.version, tiles: v.tiles, tree: v.tree, above: v.above.toString(),
            filter: v.filter.toString(), sortBy: Int(v.sort_by), reversed: v.reversed, grid: v.grid,
            size: CGFloat(v.size), rows: Int(v.rows), of: Int(v.of),
            folder: v.folder.toString(), title: v.title.toString(),
            selected: Int(v.selected), selection: v.selection, typed: v.typed.toString(), opens: v.opens.toString(), canView: v.can_view, reading: v.reading, pending: v.pending, trouble: v.trouble.toString(),
            notAllowed: v.not_allowed, connect: v.connect.toString(),
            canGoBack: v.can_go_back, canGoForward: v.can_go_forward, canGoUp: v.can_go_up,
            focus: v.focus < 0 ? nil : Int(v.focus), top: v.top < 0 ? nil : Int(v.top), onScreen: v.on_screen, hasKeys: v.has_keys,
            checked: Int(v.checked), away: v.away, allFiles: v.lists == 0 ? nil : v.lists == 2,
            empty: v.empty.toString(), offersAllFiles: v.offers_all_files)
        if new.visible != state.visible { willShow?(new.visible) }
        if !new.visible { pictures.removeAll() }
        let side = core.browse_sidebar()
        if sidebar != side { sidebar = side }
        // What's set to what it was would still be drawn anew.
        if new != state { state = new }
        followSidebar()
        if isShown != new.visible { isShown = new.visible }
        let kinds = !new.visible ? [] : (0..<core.browse_kind_count()).map { BrowseKind(core.browse_kind($0)) }
        if kinds != self.kinds { self.kinds = kinds }
        let only = Int(core.browse_only())
        let one = only < 0 || !new.visible
            ? nil : BrowseKind(id: only, name: media_name(UInt8(only)).toString(), count: 0, listed: true, viewed: nil)
        if one != onlyKind { onlyKind = one }
        let hides = new.visible && core.browse_hides_some()
        if hides != hidesSome { hidesSome = hides }
        let pins = (0..<Int(core.browse_pin_count())).map { core.browse_pin_at(UInt($0)).toString() }
        if pins != self.pins { self.pins = pins }
        let away = Set(pins.indices.filter { core.browse_pin_is_away(UInt($0)) }.map { pins[$0] })
        if away != pinsAway { pinsAway = away }
        let w = core.browse_viewing()
        let together = w.name.toString().isEmpty || !new.visible
            ? nil
            : BrowseViewing(
                name: w.name.toString(), here: w.here, folders: Int(w.folders), says: w.says.toString(), from: w.from.toString())
        if together != viewing { viewing = together }
        let c = core.browse_checked_files()
        let checked = new.visible ? BrowseCheckedFiles(count: Int(c.count), here: c.here, folders: Int(c.folders)) : BrowseCheckedFiles()
        if checked != checkedFiles { checkedFiles = checked }
        let bar = core.browse_checked_bar()
        let says = bar.says.toString()
        let actions = says.isEmpty || !new.visible
            ? nil
            : BrowseCheckedActions(
                says: says, here: bar.here, can: bar.can, moves: bar.moves.toString(), copies: bar.copies.toString(),
                trash: bar.trash.toString())
        if actions != checkedActions { checkedActions = actions }
        if new.visible { readSteps(new) }
        let tip = new.visible ? core.browse_viewed_tip().toString() : ""
        if tip != viewedTip { viewedTip = tip }
        let opens = new.visible ? core.browse_opens_tip().toString() : ""
        if opens != opensTip { opensTip = opens }
        let eye = new.visible ? core.browse_eye_in_tree().toString() : ""
        if eye != eyeInTree { eyeInTree = eye }
        if watched.version != new.version || watched.visible != new.visible {
            watched = (new.version, new.visible)
            watch.watch(Set((0..<Int(core.browse_watched_count())).map { core.browse_watched_at(UInt($0)).toString() }))
        }
        if let at = nameNow() { naming = path(at) }
        if waitsForAName { beginWanted() }
    }

    // MARK: - Rows

    func row(_ i: Int) -> BrowseRow {
        let r = core.browse_row(UInt(i))
        return BrowseRow(
            name: r.name.toString(), isFolder: r.is_folder, folder: r.folder.toString(), checked: r.checked, here: r.here,
            size: r.size < 0 ? nil : r.size, more: r.more, modified: r.modified > 0 ? Date(timeIntervalSince1970: r.modified) : nil,
            depth: Int(r.depth), isOpen: r.is_open, isArchive: r.is_archive, selected: r.selected,
            count: r.count < 0 ? nil : Int(r.count))
    }

    /// The file or folder on disk, or `nil` for one in an archive or a library, and for a row of rows that are gone. Nobody
    /// asks the disk about it: a share that doesn't answer would stop the whole app.
    func url(_ at: BrowseAt, isFolder: Bool) -> URL? {
        guard has(at) else { return nil }
        let path = core.browse_path(UInt(at.row)).toString()
        return path.isEmpty ? nil : URL(fileURLWithPath: path, isDirectory: isFolder)
    }

    /// The small picture, if it has come. It's made into an image once.
    func picture(_ i: Int) -> NSImage? {
        if picturesOf != state.version {
            pictures.removeAll()
            picturesOf = state.version
        }
        let key = core.browse_tile_key(UInt(i))
        guard key != 0 else { return nil }
        if let had = pictures[i], had.key == key { return had.image }
        let (w, h) = (Int(core.browse_tile_width(UInt(i))), Int(core.browse_tile_height(UInt(i))))
        let rgba = core.browse_tile_rgba(UInt(i))
        guard w > 0, h > 0, rgba.len() == w * h * 4 else { return nil }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let provider = CGDataProvider(data: data as CFData), let space = CGColorSpace(name: CGColorSpace.sRGB),
            let made = CGImage(
                width: w, height: h, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: w * 4, space: space,
                bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue), provider: provider, decode: nil,
                shouldInterpolate: true, intent: .defaultIntent)
        else { return nil }
        let image = NSImage(cgImage: made, size: NSSize(width: w, height: h))
        if pictures.count > 400 { pictures.removeAll() }
        pictures[i] = (key, image)
        return image
    }

    /// The rows in sight, with how many pixels their pictures have on the longer side. `sizes`: there's a Size column. Folders are only added up for one.
    func inView(_ first: Int, _ last: Int, pixels: Int, sizes: Bool) {
        core.browse_sizes_in_sight(sizes)
        core.browse_in_view(state.version, UInt(first), UInt(last), UInt32(pixels))
        core.browse_scrolled(state.version, UInt(first))
        pump()
    }

    /// The tree as it's drawn, the way up first.
    var treeCount: Int { state.tree == 0 ? 0 : Int(core.browse_tree_count()) + (state.above.isEmpty ? 0 : 1) }

    func treeRow(_ i: Int) -> BrowseTreeRow {
        let up = state.above.isEmpty ? 0 : 1
        if i < up {
            return BrowseTreeRow(
                name: state.above, path: "", depth: 0, expanded: false, loading: false, hasChildren: false, here: false,
                isUp: true)
        }
        let r = core.browse_tree_row(UInt(i - up))
        return BrowseTreeRow(
            name: r.name.toString(), path: r.path.toString(), depth: Int(r.depth) + up, expanded: r.expanded,
            loading: r.loading, hasChildren: r.has_children, here: r.here, isArchive: r.is_archive)
    }

    // MARK: - What somebody does

    private func `do`(_ what: () -> Void) {
        what()
        pump()
        refresh()
    }

    /// The same with a click on something of Browse's own. Somebody who does that is at work here, so the keys are Browse's
    /// from then on, and Command-Delete isn't about the photo.
    private func atWork(_ what: () -> Void) {
        self.do {
            core.browse_take_keys(true)
            what()
        }
    }

    func toggle() { self.do { core.browse_toggle() } }

    /// Somebody clicked the photo or a button for it, so the keys are the viewer's again.
    func leave() {
        guard on, state.hasKeys else { return }
        self.do { core.browse_take_keys(false) }
    }

    /// The core's words, the same on every system.
    @ObservationIgnored lazy var goToViewed = core.browse_go_to_viewed().toString()

    func takeKeys() { self.do { core.browse_take_keys(true) } }
    func click(_ row: Int) { self.do { _ = core.browse_click(state.version, UInt(row)) } }
    func open(_ row: Int) { self.do { _ = core.browse_open(state.version, UInt(row)) } }

    // What somebody does with a row that's drawn. The two above are for the model's own steps, about the rows it has now.

    func click(_ at: BrowseAt) { self.do { _ = core.browse_click(at.version, UInt(at.row)) } }
    func open(_ at: BrowseAt) { self.do { _ = core.browse_open(at.version, UInt(at.row)) } }
    /// Show what's in a folder below its row, or hide it.
    func setOpen(_ at: BrowseAt, _ open: Bool) { self.do { _ = core.browse_set_open(at.version, UInt(at.row), open) } }
    /// Whether the core's rows are still the ones this was drawn from.
    func has(_ at: BrowseAt) -> Bool { core.browse_has(at.version) }
    /// The row as it was drawn, or `nil` when the rows are others by now.
    func row(_ at: BrowseAt) -> BrowseRow? { has(at) ? row(at.row) : nil }
    /// All files, or only those that Blaze can show.
    func setAllFiles(_ all: Bool) { atWork { core.browse_set_all_files(all) } }
    /// All Files in the menu of kinds.
    func listAll(_ all: Bool) { atWork { core.browse_list_all(all) } }
    func list(_ kind: BrowseKind, _ on: Bool) { atWork { core.browse_list_kind(UInt8(kind.id), on) } }
    /// Only this kind for now, or what was listed before.
    func listOnly(_ kind: BrowseKind) { atWork { core.browse_list_only(UInt8(kind.id)) } }
    /// Let the viewer stop on this kind, or pass over it.
    func view(_ kind: BrowseKind, _ on: Bool) { atWork { core.view_kind(UInt8(kind.id), on) } }
    func setFilter(_ text: String) { self.do { core.browse_set_filter(text) } }
    func setSort(_ by: Int, reversed: Bool) { atWork { core.browse_set_sort(UInt8(by), reversed) } }

    /// The list or the pictures, with how many of those go side by side.
    func setGrid(_ on: Bool, columns: Int? = nil) {
        // Somebody has clicked it, and Browse has the keys then, even if it's the layout there was (Giz, 2026-12-29).
        let clicked = columns == nil
        if let columns { self.columns = columns } else { core.browse_take_keys(true) }
        core.browse_set_grid(on, UInt(self.columns))
        if state.grid != on || clicked && !state.hasKeys { self.do {} }
    }

    /// Every step of the slider. The core rounds it and writes it down once somebody has stopped.
    func setSize(_ size: CGFloat) { atWork { core.browse_set_size(Float(size)) } }

    var sizes: ClosedRange<CGFloat> {
        CGFloat(core.browse_least_size(state.grid))...CGFloat(core.browse_most_size(state.grid))
    }

    func back() { atWork { _ = core.browse_back() } }
    func forward() { atWork { _ = core.browse_forward() } }
    func up() { atWork { _ = core.browse_up() } }
    /// To the photo in the viewer: its folder, and its row.
    func showCurrent() { self.do { core.browse_show_current() } }
    func askForFilter() {
        if !state.visible { toggle() }
        filterAsked += 1
    }

    /// From the filter into the list, where the arrows go on.
    func enterList() { self.do { core.browse_enter_rows() } }

    /// Return in the filter: what it has found, which is the row that's selected. Whoever types fast is done before that's
    /// there, and the core waits for it.
    func openFound() { self.do { core.browse_open_found() } }

    // MARK: Several selected rows (task #361)

    // None of these changes what the viewer shows. The core knows what's selected: the rows change under it.

    /// Command-click: this one, too, or not any more.
    func toggle(_ at: BrowseAt) { self.do { _ = core.browse_pick_toggle(at.version, UInt(at.row)) } }
    /// Shift-click: from the last one that was clicked to this one.
    func pickThrough(_ at: BrowseAt) { self.do { _ = core.browse_through(at.version, UInt(at.row)) } }
    func pickNone() { self.do { core.browse_pick_none() } }
    /// Somebody begins to draw a box. With `keep`, what's selected now stays selected with it.
    func beginBox() { core.browse_begin_box() }
    /// The rows in the box, whenever they're others.
    func pickRows(_ version: UInt64, _ rows: IndexSet, keep: Bool) {
        let runs = RustVec<UInt>()
        for run in rows.rangeView {
            runs.push(value: UInt(run.lowerBound))
            runs.push(value: UInt(run.count))
        }
        self.do { _ = core.browse_pick_rows(version, runs, keep) }
    }
    var selectedRows: IndexSet {
        let runs = core.browse_selected_rows().map { Int($0) }
        var rows = IndexSet()
        for i in stride(from: 0, to: runs.count - 1, by: 2) { rows.insert(integersIn: runs[i]..<runs[i] + runs[i + 1]) }
        return rows
    }
    /// What's selected, in the order it's listed. Empty for what has no path, such as photos in an archive.
    var picked: [URL] {
        let paths = core.browse_picked().toString().split(separator: "\0")
        return paths.map { URL(fileURLWithPath: String($0), isDirectory: false) }
    }
    /// The checked files that are listed here become the selected ones.
    func pickChecked() { atWork { core.browse_pick_checked() } }
    /// Show the selected folder or files in the viewer, or the folder that's listed.
    func viewPicked() { self.do { _ = core.browse_view_picked() } }

    // MARK: Bringing the checked files together (task #396)

    /// What Move and Copy are called for them: into this folder, or where they go by themselves, which is the selected folder or the one that's listed. `nil`:
    /// there's nothing to do.
    func putCheckedTitles(into folder: String = "") -> (move: String, copy: String)? {
        let titles = core.browse_put_checked_titles(folder).map { $0.as_str().toString() }
        return titles.count == 2 ? (titles[0], titles[1]) : nil
    }

    /// Where they go without a folder. A menu keeps it with its words, and the click gives it back: the list can change while the menu is open.
    var putCheckedTo: String { core.browse_put_checked_to().toString() }
    func putChecked(into folder: String, moving: Bool) { self.do { _ = core.browse_put_checked(folder, moving) } }
    /// The bar's buttons: into the folder that's listed, whatever is selected in it.
    func putCheckedHere(moving: Bool) { self.do { _ = core.browse_put_checked_here(moving) } }
    func trashChecked() { self.do { core.browse_trash_checked() } }

    // MARK: Rename and New Folder (task #360)

    /// The field for a name opens on this row. Another program can put another file in its place while somebody types, and that one keeps its name.
    func nameBegins(_ at: BrowseAt) { core.browse_name_begins(at.version, UInt(at.row)) }

    /// Why the file or folder can't have that name, in words for the person, to say beside the field. `nil`: it's being renamed,
    /// and stays selected. If the name turns out to be taken, a message says so and nothing has happened.
    func rename(_ at: BrowseAt, to name: String) -> String? {
        var trouble = ""
        self.do { trouble = core.browse_rename(at.version, UInt(at.row), name).toString() }
        return trouble.isEmpty ? nil : trouble
    }
    /// The same while somebody is still typing.
    func trouble(with name: String) -> String? {
        let trouble = core.browse_name_trouble(name).toString()
        return trouble.isEmpty ? nil : trouble
    }
    /// Rename in a row's right-click menu. That row becomes the selection, as it does in Finder, and the rest is as after
    /// F2: the core says whose name is to be typed. A menu may be open for seconds while the rows are read again under
    /// it. The row it was opened on is nobody's then, and Rename did nothing (seen once, 2026-12-29). So the file is
    /// looked for by its path, as the field itself looks for it.
    func name(path: String, near row: Int) {
        guard let at = at(path: path, near: row) else { return }
        pickRows(at.version, [at.row], keep: false)
        namePicked()
    }

    /// Move to Trash in a row's right-click menu, as in Finder: on one of several selected rows it's all of them, and
    /// the core asks first and says how many, as after Command-Delete. On any other row it's that row alone, without a
    /// question, and the selection stays as it is. The core notes the files when the menu opens. It can be open for a
    /// long time, and whatever is listed or selected by then, only those go.
    func aim(_ at: BrowseAt) -> (menu: UInt64, count: Int) {
        let menu = core.browse_aim(at.version, UInt(at.row))
        return (menu, Int(core.browse_aimed_count()))
    }
    func trashAimed(_ menu: UInt64) { self.do { core.browse_trash_aimed(menu) } }

    /// Rename for several, and Advanced Rename: the dialog for what's selected, or for that row alone if it isn't (task #369).
    func renameMany(path: String, near row: Int) {
        guard let at = at(path: path, near: row) else { return }
        if self.row(at)?.selected != true { pickRows(at.version, [at.row], keep: false) }
        self.do { core.browse_rename_picked() }
    }

    /// Calculate Size, for the row or for all that's selected with it (task #365).
    func calculateSize(path: String, near row: Int) {
        guard let at = at(path: path, near: row) else { return }
        if self.row(at)?.selected != true { pickRows(at.version, [at.row], keep: false) }
        self.do { core.browse_calculate_sizes() }
    }

    /// How many files and folders the selection's commands are about, as the core counts them: a folder and what's selected inside it are one.
    var pickedCount: Int { Int(core.browse_trash_count()) }
    var onlyFilesPicked: Bool { !core.browse_picks_folders() }

    /// The row a file or folder has by now, for a menu that was opened on it a while ago. `nil`: it isn't listed any more.
    func at(path: String, near row: Int) -> BrowseAt? {
        refresh()
        return self.row(ofPath: path, near: row).map { BrowseAt(row: $0, version: state.version) }
    }

    /// Somebody chose Rename for what's selected. The answer is in `nameNow`, like after F2 and after New Folder.
    func namePicked() { self.do { core.browse_name_picked() } }
    /// The row whose name somebody wants to type, once. For a new folder that's as soon as its row is there. Ask after each refresh.
    func nameNow() -> BrowseAt? {
        let at = core.browse_name_now()
        return at.row < 0 ? nil : BrowseAt(row: Int(at.row), version: at.version)
    }

    /// Where the photo on screen is, and the selected row. The core has it ready, so a table may ask with every frame, and while a key is
    /// held nothing else tells it. A table that shows another version leaves it.
    struct Follow: Equatable {
        var version: UInt64 = 0
        var here: Int?
        var focus: Int?
    }
    var follow: Follow {
        let f = core.browse_follow()
        let row = { (r: Int64) -> Int? in r < 0 ? nil : Int(r) }
        return Follow(version: f.version, here: row(f.here), focus: row(f.focus))
    }

    /// Esc in the filter's field ends the typing. The filter is cleared, and the list has the keys.
    func escape() { self.do { core.browse_escape() } }

    /// Where the sidebar was scrolled to when it went away, and for which folder. View > Show Sidebar brings it back
    /// like that, and not scrolled to the folder as a new one is.
    @ObservationIgnored var sidebarLeft: (folder: String, y: CGFloat)?

    /// With every frame while Browse is on screen, from the app's pump. While a key is held the photo changes and no
    /// refresh comes until the key is let go, so nothing else says where it is. The list or the grid hears of it only
    /// when a number is another.
    func followTick() {
        guard state.visible, let follower else { return }
        let now = follow
        guard now != followed else { return }
        followed = now
        follower(now)
    }
    @ObservationIgnored private var followed = Follow()
    /// The list or the grid, whichever is showing the rows.
    @ObservationIgnored var follower: ((Follow) -> Void)?

    /// Edit > Paste while Browse has the keys: what Command-V means there. The core asks for the clipboard's files
    /// then, and nobody reads the clipboard before that.
    func pasteByKey() {
        self.do {
            core.key_down("V", false, false, false, true, false)
            core.key_up("V")
        }
    }

    // MARK: Files viewed together (task #361)

    /// A click on its row: list just those.
    func showViewing() { self.do { core.browse_all_open() } }
    /// The x of its row: back to the folder somebody was in before, for Browse and the viewer.
    func closeViewing() { self.do { core.browse_close_viewing() } }

    // MARK: The address bar (task #380)

    private func readSteps(_ new: BrowseState) {
        if stepsOf.map({ $0.version == new.version && $0.folder == new.folder && $0.title == new.title }) != true {
            stepsOf = (new.version, new.folder, new.title)
            var all = (0..<Int(core.browse_step_count())).map { i in
                let s = core.browse_step(UInt(i))
                return BrowseStep(name: s.name.toString(), path: s.path.toString(), opens: s.opens, isArchive: s.archive)
            }
            // The bar shows the path as it's typed, but the drive's own name is what its button and the menu say.
            if let top = all.first, let drive = places?.drives.first(where: { $0.path == top.path }) {
                all[0] = BrowseStep(name: drive.name, path: top.path, opens: top.opens, isArchive: false)
            }
            if all != steps { steps = all }
        }
        let a = core.browse_address()
        guard a.version != address.version || a.open != address.open else { return }
        address = BrowseAddressState(
            open: a.open, openings: a.openings, version: a.version, text: a.text.toString(),
            offers: (0..<Int(a.offers)).map { core.browse_address_offer(UInt($0)).toString() },
            chosen: a.chosen < 0 ? nil : Int(a.chosen), trouble: a.trouble.toString(), looking: a.looking.toString())
    }

    /// To a folder of the path, by a click on its name.
    func goAbove(_ path: String) {
        self.do {
            core.browse_take_keys(true)
            core.browse_to_above(path)
        }
    }
    func openAddress() { self.do { core.browse_open_address() } }
    func closeAddress() { self.do { core.browse_close_address() } }
    func addressTyped(_ text: String) { self.do { core.browse_address_typed(text) } }
    func addressMove(back: Bool) { self.do { core.browse_address_move(back) } }
    /// Tab: the text with the chosen folder in it. `nil`: there's none to choose.
    func addressComplete() -> String? {
        var text = ""
        self.do { text = core.browse_address_complete().toString() }
        return text.isEmpty ? nil : text
    }
    func addressGo() {
        // A server's address isn't a path: the sheet connects to it, and Browse goes there afterwards.
        if is_server_address(address.text) {
            let text = address.text
            closeAddress()
            return connectToServer(text)
        }
        self.do { core.browse_address_go() }
    }
    func addressPick(_ i: Int) { self.do { core.browse_address_pick(UInt(i)) } }

    // MARK: The checked files

    func showChecked() { self.do { core.browse_to_checked() } }
    /// The entry's x. Undo brings the checks back.
    func uncheckAll() { self.do { core.uncheck_all_files() } }

    /// How many of the selected rows are files, and whether all of those are checked.
    var toCheck: (files: Int, checked: Bool) {
        let c = core.browse_checked_files()
        return (Int(c.picked), c.picked_checked)
    }

    /// Check the selected files from the menu of one of them, or that file alone when it isn't selected.
    func check(path: String, near row: Int) {
        guard let at = at(path: path, near: row) else { return }
        if self.row(at)?.selected != true { pickRows(at.version, [at.row], keep: false) }
        self.do { core.browse_check_picked() }
    }

    // MARK: Files put into a folder (task #360)

    /// How somebody wants it: as usual, which moves on the same drive and copies from another, or with a key held.
    enum Put: UInt8 { case usual, move, copy }

    private func list(_ files: [String]) -> RustVec<RustString> {
        let all = RustVec<RustString>()
        for file in files { all.push(value: file.intoRustString()) }
        return all
    }
    /// What dropping these on that folder would do, for the sign at the pointer. No drive is asked, so with every move of the mouse is fine.
    func putDoes(_ files: [String], into folder: String, _ how: Put = .usual) -> NSDragOperation {
        switch core.browse_put_does(list(files), folder, how.rawValue) {
        case 1: .move
        case 2: .copy
        default: []
        }
    }
    /// Move or copy them there. Whether it has begun. What can't be done is said in a message. `ours`: somebody has dragged them from Blaze. From another program
    /// it's exactly those files, and nothing that belongs to them.
    @discardableResult func put(_ files: [String], into folder: String, _ how: Put = .usual, ours: Bool = true) -> Bool {
        var begun = false
        self.do { begun = core.browse_put(list(files), folder, how.rawValue, ours) }
        return begun
    }

    /// The clipboard's files into the listed folder. Whether that has begun. What can't be done is said in a message.
    /// `ours`: Blaze itself has put them there. From another program it's exactly those files.
    @discardableResult func paste(_ files: [String], moving: Bool, ours: Bool = true) -> Bool {
        var begun = false
        self.do { begun = core.browse_paste(list(files), moving, ours) }
        return begun
    }

    /// A new folder in the one that's listed. It's selected as soon as it's there. `nil`: it's on its way.
    func newFolder() -> String? {
        var trouble = ""
        self.do { trouble = core.browse_new_folder().toString() }
        return trouble.isEmpty ? nil : trouble
    }

    /// Which file or folder a row is, to find it again when the rows are others: its path. `nil` for what has none, such as
    /// a photo in an archive.
    func path(_ at: BrowseAt) -> String? {
        guard has(at) else { return nil }
        let path = core.browse_path(UInt(at.row)).toString()
        return path.isEmpty ? nil : path
    }
    /// The row that file or folder has now. It's looked for where it was, first.
    func row(ofPath path: String, near: Int) -> Int? {
        let isIt = { (row: Int) in row >= 0 && row < self.state.rows && self.core.browse_path(UInt(row)).toString() == path }
        return isIt(near) ? near : (0..<state.rows).first(where: isIt)
    }
    /// A message for the person, as the core's own are.
    func say(_ words: String) { self.do { core.toast(words) } }

    /// Whether a folder is listed that a new one could be made in. Not when it's everything the viewer has open.
    var canMakeFolder: Bool { !state.folder.isEmpty && state.trouble.isEmpty }

    /// File > New Folder. The core says when its row is there, and the field for its name opens on it then.
    func makeFolder() {
        if let trouble = newFolder() { say(trouble) }
    }

    /// Open the field for a new name on this row: the one way in, from the right-click menu and from the core, which says
    /// so after a key for it and when a new folder's row has come. Whoever shows the rows has the field.
    func beginName(_ at: BrowseAt) {
        if has(at) { _ = namer?(at) }
    }
    /// The list or the grid, whichever is showing the rows. Whether it shows the ones that this row is from.
    @ObservationIgnored var namer: ((BrowseAt) -> Bool)?
    /// What the core has said is to be named, until its row is drawn.
    @ObservationIgnored private var naming: String?
    var waitsForAName: Bool { naming != nil }

    /// Open the field that the core has asked for, if its row is drawn by now. It's the selected one, or somebody has gone on.
    func beginWanted() {
        guard let path = naming, let row = state.focus else { return naming = nil }
        let at = BrowseAt(row: row, version: state.version)
        guard has(at) else { return } // newer rows are on their way
        naming = nil
        guard self.path(at) == path, namer?(at) != true else { return }
        naming = path
    }

    /// Everything in the folder that's listed, with what's below it if that's how folders are opened.
    func viewThisFolder() { self.do { _ = core.browse_view_folder(state.version, -1) } }
    func viewFolder(_ at: BrowseAt) { self.do { _ = core.browse_view_folder(at.version, Int64(at.row)) } }

    /// Look again: Blaze comes to the front, and somebody may have changed the folder, or what Blaze may look into.
    func readAgain() { self.do { core.browse_refresh() } }

    func clickTree(_ row: BrowseTreeRow) {
        self.do {
            core.browse_take_keys(true)
            if row.isUp { core.browse_tree_up() } else if !row.here { core.browse_to(row.path) }
        }
    }

    /// A folder of the sidebar that isn't in the tree. What's listed already stays as it is.
    func goTo(_ path: String) {
        self.do {
            core.browse_take_keys(true)
            if path != state.folder { core.browse_to(path) }
        }
    }

    /// The same, and load it into the viewer. The first click of a double-click has listed it.
    func openPlace(_ path: String) {
        self.do {
            if path != state.folder { core.browse_to(path) }
            _ = core.browse_view_folder(state.version, -1)
        }
    }

    /// `at`: before that one, or after all of them.
    func pin(_ path: String, at: Int? = nil) { self.do { _ = core.browse_pin(path, Int64(at ?? -1)) } }
    func unpin(_ path: String) { self.do { _ = core.browse_unpin(path) } }

    func toggleTree(_ row: BrowseTreeRow) { self.do { core.browse_tree_toggle(row.path) } }

    /// A double-click in the tree. Its first click has listed the folder.
    func openTree(_ row: BrowseTreeRow) {
        guard !row.isUp else { return }
        self.do {
            if !row.here { core.browse_to(row.path) }
            _ = core.browse_view_folder(state.version, -1)
        }
    }
}
