// The archive door card (task #105) — the SwiftUI half of what the egui shell draws in
// `panels_ui::door_card`.
//
// An archive sitting in a folder is a typed deck item ("a door"), and its frame is a 1×1
// transparent sentinel: it draws *nothing*, deliberately. Browsing past a door must never
// decompress it, so there is no picture of one to show. This card is therefore an
// archive's entire on-screen presence — its artwork, its name, and the key that opens it —
// and it is chrome, not content: pushing the artwork through the photo pipeline instead is
// what produced a 12× upscaled glyph, a photo-sized ring slot for an icon, an invented grey
// backdrop, and a 2.1× magnification, in that order.
//
// The core owns every fact here (`door_card`: name, format, the live Open shortcut) and the
// artwork (`doorArtwork()`, one decode + one NSImage per process, blue on macOS to sit with
// Finder). This view only lays them out — in the shared panel language, so it reads as a
// sibling of Help and the Inspector rather than a lookalike that drifts.

import AppKit
import BlazeMacFfi
import SwiftUI

/// What's in the archive on screen, as far as the core knows (task #419).
struct DoorContents: Equatable {
    /// With `nothing` it's known as well, and there's nothing in it to open. `note` has a sentence in place of the names.
    enum State: String { case coming, known, nothing, note }
    /// The names are the core's, `archive_card::Sign`.
    enum Sign: String {
        case folder = "Folder"
        case photo = "Photo"
        case video = "Video"
        case audio = "Audio"
        case document = "Document"
        case otherFolder = "OtherFolder"
        case other = "Other"

        var symbol: String {
            switch self {
            case .folder, .otherFolder: "folder.fill"
            case .photo: "photo"
            case .video: "film"
            case .audio: "waveform"
            case .document, .other: "doc"
            }
        }

        /// Whether opening the archive shows it.
        var isShown: Bool { self != .otherFolder && self != .other }
    }
    struct Row: Equatable {
        let sign: Sign
        let name: String
        let detail: String
    }

    let state: State
    let size: String
    let what: String
    /// How many names there are at the top of it. `rows` has the first ones.
    let count: Int
    let rows: [Row]
    let note: String?
    /// The names or some of the files are encrypted.
    let locked: Bool

    /// From the core's `door_contents`: four words, and then three for each row.
    init?(_ words: [String], locked: Bool = false) {
        guard words.count >= 4, let state = State(rawValue: words[0]), let count = Int(words[3])
        else { return nil }
        (self.state, size, what, self.count, self.locked) = (state, words[1], words[2], count, locked)
        note = state == .note && words.count > 4 ? words[4] : nil
        rows = state == .note ? [] : stride(from: 4, to: words.count - 2, by: 3).map { at in
            Row(sign: Sign(rawValue: words[at]) ?? .other, name: words[at + 1], detail: words[at + 2])
        }
    }

    /// What there's room for in so many lines, as `Inside::fit` in the core has it: the names, and "and 23 more" if that isn't all.
    func fit(lines: Int) -> (rows: ArraySlice<Row>, more: String) {
        guard count > min(lines, rows.count) else { return (rows[...], "") }
        let shown = min(max(lines, 1), rows.count) - 1
        let left = (count - shown).formatted(.number.locale(Locale(identifier: "en_US")))
        return (rows.prefix(shown), shown == 0 ? "\(left) items" : "and \(left) more")
    }
}

/// A ZIP's `FILE_ID.DIZ` as its card shows it (task #173): the few lines that say what the archive is, as a bulletin board showed them. The core
/// draws it in the DOS font, one pixel for each of the font's, and it's shown at one point a pixel and never scaled: its letters are the font's own.
struct DoorDiz: Equatable {
    let image: NSImage
    /// Its words, a line for each row, for whoever has the card read aloud.
    let text: String

    /// A row of the DOS font, in points.
    static let row: CGFloat = 16

    var size: CGSize { image.size }
    var rows: Int { Int(image.size.height / Self.row) }

    init(image: NSImage, text: String) {
        (self.image, self.text) = (image, text)
    }

    /// From the core's pixels, RGBA and opaque. `nil` when they aren't a picture of that size.
    init?(width: Int, height: Int, rgba: RustVec<UInt8>, text: String) {
        guard width > 0, height > 0, rgba.len() == width * height * 4 else { return nil }
        let data = Data(bytes: UnsafeRawPointer(rgba.as_ptr()), count: rgba.len())
        guard let provider = CGDataProvider(data: data as CFData),
              let cg = CGImage(
                  width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                  space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        self.init(image: NSImage(cgImage: cg, size: NSSize(width: width, height: height)), text: text)
    }

    /// A made-up one for `--pb-door-shot`, drawn by the core like a real one.
    static func sample(tall: Bool) -> DoorDiz? {
        DoorDiz(
            width: Int(diz_sample_width(tall)), height: Int(diz_sample_height(tall)), rgba: diz_sample_rgba(tall),
            text: diz_sample_text(tall).toString())
    }
}

struct DoorCardView: View {
    /// The archive's full file name, e.g. `wedding-photos.zip` — elided to fit below.
    let name: String
    /// The heading, e.g. `ZIP Archive`.
    let format: String
    /// The Open key, from the live keymap.
    let shortcut: String
    /// The folder artwork, or `nil` if it couldn't be decoded — the card then degrades to
    /// text and a button rather than the door vanishing.
    let artwork: NSImage?
    /// Lies on the folder of an archive with something encrypted.
    let padlock: NSImage?
    let opacity: Double
    /// The unobstructed content area the overlay grants — the window minus the edge insets
    /// and any open side pane. The card centres in *this*, so an open panel shifts it
    /// rather than sitting on top of it, and shrinks it rather than clipping it.
    let available: CGSize
    let onOpen: () -> Void
    /// `nil`: nothing can be said about what's in it, and the card is the picture with the name below.
    let contents: DoorContents?
    /// The ZIP's `FILE_ID.DIZ`, if it has one. It comes with the contents, in the same step.
    let diz: DoorDiz?

    /// Plain values rather than the `CoreModel` (the `HelpPanelView` idiom): the view then
    /// renders with no core behind it, which is what lets `--pb-door-shot` shoot it
    /// offscreen — the only way to *see* this card in an environment where screen capture
    /// and Accessibility are unavailable.
    init(
        name: String, format: String, shortcut: String, artwork: NSImage?, padlock: NSImage? = nil,
        opacity: Double = 1, available: CGSize, contents: DoorContents? = nil, diz: DoorDiz? = nil,
        onOpen: @escaping () -> Void
    ) {
        self.contents = contents
        self.diz = diz
        self.name = name
        self.format = format
        self.shortcut = shortcut
        self.artwork = artwork
        self.padlock = padlock
        self.opacity = opacity
        self.available = available
        self.onOpen = onOpen
    }

    /// The card for the door the core currently presents.
    init(model: CoreModel, available: CGSize) {
        self.init(
            name: model.doorName, format: model.doorFormat, shortcut: model.doorShortcut,
            artwork: model.doorArtwork(), padlock: model.doorContents?.locked == true ? model.padlockArtwork() : nil,
            opacity: model.panelOpacity, available: available,
            contents: model.doorContents, diz: model.doorDiz,
            // The same command `P` runs, and the same one the egui card's button pushes:
            // entering a door IS play/pause on an archive item.
            onOpen: { model.triggerPlay() })
    }

    /// The window's backing scale: the artwork is capped at its own native size for this
    /// display, so it is never magnified. Dragging between a 1× and a 2× display changes
    /// that cap, so the view has to observe it.
    @Environment(\.displayScale) private var displayScale

    /// The design cap for the artwork's width, in points.
    ///
    /// It sizes the *frame*; what the eye measures is the folder inside it, which is 91% of
    /// that (`engine::door_artwork` crops to the shadow — the shadow is what's left, and it
    /// is mirrored so the folder stays centred). Own the two together: 162 pt of frame ≈
    /// 148 pt of folder, 25% more than this drew before the crop was fixed, which is the
    /// size the owner asked for (2026-07-17). Keep it in step with the egui card's
    /// `DOOR_ART_PT`.
    private static let artCap: CGFloat = 162
    /// The card **adapts** to its filename between these bounds. Most archive names are
    /// short and a card sized for the worst case is a slab of empty space; an unbounded one
    /// becomes a banner that collides with the panels. Past the max — or past whatever the
    /// window allows — the name middle-elides instead of widening it further.
    private static let widthMin: CGFloat = 216
    private static let widthMax: CGFloat = 340
    /// The inset around the body, the **same** on every side, so the card's padding reads as
    /// one value rather than four guesses; and the one gap between the body's rows, so
    /// art→name and name→button match.
    private static let bodyPad: CGFloat = 16
    private static let gap: CGFloat = 12
    /// The Open button's height, held as a constant only so the artwork's vertical budget
    /// can be computed before layout. Deliberately a slight over-estimate of what
    /// `.bordered`/`.large` renders: over-estimating shrinks the art a touch early on a
    /// cramped window, while under-estimating would push the card past the window's edge.
    private static let buttonHeight: CGFloat = 34
    /// Below this the artwork is more speck than picture — drop it and keep the name and
    /// the Open control at readable sizes, which is what a 520×360 window needs.
    private static let artFloor: CGFloat = 32

    var body: some View {
        if let contents {
            withContents(contents)
        } else {
            plain
        }
    }

    /// The measurements of the egui card, `door_card_with_contents`.
    private static let contentsWidth: CGFloat = 320
    private static let line: CGFloat = 24
    private static let head: CGFloat = 80

    /// Around the names, above and below.
    private static let around: CGFloat = 7
    /// A DIZ: the room at its sides, above and below it, and how far its black ground reaches beyond its letters.
    private static let dizSide: CGFloat = 15
    private static let dizPad: CGFloat = 12
    private static let dizGround: CGFloat = 4
    /// With fewer rows than this left of a longer one, it's left out: a sliver of a logo says nothing.
    static let dizFewest = 4

    /// How the card's room is shared out.
    struct Rooms: Equatable {
        /// Lines for the names, as `DoorContents.fit` takes them.
        var lines: Int
        /// Rows of the DIZ that are shown, from its top. 0: it's left out.
        var dizRows: Int
        var width: CGFloat
        /// How tall the card comes out, but for a note's words.
        var height: CGFloat
    }

    /// The names and Open come first, and have what they have without a DIZ: so a DIZ never pushes them off a small window, and they sit where they
    /// always sat. The DIZ has the rows that are left, from its top. It's left out when fewer than `dizFewest` of a longer one would stay, and when
    /// the window is narrower than it is: it's never made smaller.
    static func rooms(available: CGSize, contents: DoorContents, diz: DoorDiz?) -> Rooms {
        let button = contents.state == .nothing ? 0 : buttonHeight + 24
        let fixed = PanelMetrics.headerHeight + 1 + head + button
        let lines = Int(max(0, (available.height - fixed - 1 - 2 * around) / line))
        let (rows, more) = lines > 0 ? contents.fit(lines: lines) : ([], "")
        let named = rows.count + (more.isEmpty ? 0 : 1)
        let names = named == 0 ? 0 : 1 + CGFloat(named) * line + 2 * around
        let widest = max(200, available.width)
        var shown = 0
        if let diz, diz.rows > 0, diz.size.width + 2 * dizSide <= widest {
            let room = Int(max(0, (available.height - fixed - names - 1 - 2 * dizPad) / DoorDiz.row))
            let rows = min(diz.rows, room)
            shown = rows >= min(diz.rows, dizFewest) ? rows : 0
        }
        let block = shown == 0 ? 0 : 1 + CGFloat(shown) * DoorDiz.row + 2 * dizPad
        let wanted = shown == 0 ? contentsWidth : max(contentsWidth, (diz?.size.width ?? 0) + 2 * dizSide)
        return Rooms(lines: lines, dizRows: shown, width: min(wanted, widest), height: fixed + names + block)
    }

    private func withContents(_ contents: DoorContents) -> some View {
        let around = Self.around
        let button = contents.state == .nothing ? 0 : Self.buttonHeight + 24
        let rooms = Self.rooms(available: available, contents: contents, diz: diz)
        let lines = rooms.lines
        let (rows, more) = lines > 0 ? contents.fit(lines: lines) : ([], "")
        return VStack(spacing: 0) {
            Text(format)
                .font(.headline)
                .frame(height: PanelMetrics.headerHeight)
            PanelDivider()
            HStack(spacing: 12) {
                if let artwork {
                    Image(nsImage: artwork)
                        .resizable()
                        .interpolation(.high)
                        .scaledToFit()
                        .frame(width: 58)
                        .accessibilityHidden(true)
                        .overlay(alignment: .bottomTrailing) {
                            if contents.locked, let padlock {
                                PadlockOver(padlock: padlock, side: 58, width: 0.42, right: -0.05, bottom: -0.05)
                            }
                        }
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(name).font(.title3).lineLimit(1).truncationMode(.middle)
                    Text([contents.what, contents.size].filter { !$0.isEmpty }.joined(separator: " · "))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .frame(height: Self.head)
            if let diz, rooms.dizRows > 0 {
                PanelDivider()
                dizBlock(diz, rows: rooms.dizRows)
            }
            if !rows.isEmpty || !more.isEmpty {
                PanelDivider()
                VStack(spacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        line(row)
                    }
                    if !more.isEmpty {
                        Text(more)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.leading, 26)
                            .frame(height: Self.line)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, around)
            }
            if let note = contents.note, lines > 1 {
                PanelDivider()
                Text(note)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 11)
            }
            if button > 0 {
                openButton.frame(height: button)
            }
        }
        .frame(width: rooms.width)
        .panelBackground(opacity: opacity)
        .help(name)
        .arrowCursorOnHover()
    }

    /// The DIZ on black, as on a DOS screen, in both appearances: its first `rows` rows, at one point for each of the font's pixels and unsmoothed.
    private func dizBlock(_ diz: DoorDiz, rows: Int) -> some View {
        Image(nsImage: diz.image)
            .interpolation(.none)
            .resizable()
            .frame(width: diz.size.width, height: diz.size.height)
            .frame(height: CGFloat(rows) * DoorDiz.row, alignment: .top)
            .clipped()
            .padding(Self.dizGround)
            .background(Color.black, in: RoundedRectangle(cornerRadius: 5))
            .padding(.vertical, Self.dizPad - Self.dizGround)
            .accessibilityElement()
            .accessibilityLabel(diz.text)
    }

    private func line(_ row: DoorContents.Row) -> some View {
        HStack(spacing: 8) {
            Image(systemName: row.sign.symbol)
                .foregroundStyle(
                    row.sign == .folder ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.secondary)
                )
                .frame(width: 18)
            Text(row.name)
                .foregroundStyle(row.sign.isShown ? .primary : .secondary)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 2)
            Text(row.detail)
                .font(.callout)
                .monospacedDigit()
                .foregroundStyle(.secondary)
                .fixedSize()
        }
        .opacity(row.sign.isShown ? 1 : 0.75)
        .frame(height: Self.line)
        .accessibilityElement(children: .combine)
    }

    private var openButton: some View {
        Button(action: onOpen) {
            HStack(spacing: 6) {
                Image(systemName: "doc.zipper")
                Text("Open")
                if !shortcut.isEmpty {
                    ShortcutView(shortcut: shortcut)
                }
            }
        }
        .buttonStyle(.bordered)
        .controlSize(.large)
        // The core owns the keyboard; a focus ring on the only button here reads as
        // an errant default (the welcome surface makes the same call).
        .focusEffectDisabled()
    }

    private var plain: some View {
        let width = cardWidth
        let art = artSize(in: width)
        return VStack(spacing: 0) {
            // The card's own header, centred: it takes no ✕ — a door isn't dismissible,
            // you navigate off it — so there's nothing to balance a leading title against.
            // Same height and groove as every other panel (`PanelMetrics`), so it sits in
            // the family.
            Text(format)
                .font(.headline)
                .frame(height: PanelMetrics.headerHeight)
            PanelDivider()

            VStack(spacing: Self.gap) {
                if let art, let image = artwork {
                    Image(nsImage: image)
                        .resizable()
                        .interpolation(.high)
                        .frame(width: art.width, height: art.height)
                }
                // Middle elision keeps the extension — the rule the strip's cells use, and
                // the extension is the one part of an archive's name you can't infer from
                // the card around it.
                Text(name)
                    .font(.body)
                    .lineLimit(1)
                    .truncationMode(.middle)
                openButton
            }
            .padding(Self.bodyPad)
        }
        .frame(width: width)
        .panelBackground(opacity: opacity)
        // The full name, for when it's elided — and for VoiceOver.
        .help(name)
        .arrowCursorOnHover()
    }

    /// The card's width: as wide as its name wants, clamped to the bounds above and to the
    /// room it has. Measured off the text rather than let to size naturally, because the
    /// name has to elide at the cap — and a `Text` that elides reports no natural width to
    /// clamp.
    private var cardWidth: CGFloat {
        let nameW = textWidth(name, .preferredFont(forTextStyle: .body))
        let formatW = textWidth(format, .preferredFont(forTextStyle: .headline))
        let wanted = max(
            nameW + 2 * Self.bodyPad,
            formatW + 2 * PanelMetrics.headerLeadingInset)
        return min(
            wanted.clamped(to: Self.widthMin...Self.widthMax),
            max(Self.widthMin, available.width))
    }

    /// The artwork's drawn size, or `nil` when there's no room worth giving it.
    ///
    /// Capped at the design size **and** at the asset's native size for this display, then
    /// fitted to the window — and on a cramped window the **art gives way first**, so the
    /// name and the Open button keep their readable sizes rather than everything scaling
    /// down together into an unreadable card.
    private func artSize(in width: CGFloat) -> (width: CGFloat, height: CGFloat)? {
        // The asset's size is in **pixels** (`CoreModel.doorArtwork` builds it that way), so
        // it is both the aspect and the never-magnify cap in one.
        guard let px = artwork?.size, px.width > 0, px.height > 0 else { return nil }
        let aspect = px.width / px.height
        let native = px.width / max(displayScale, 1)
        // Everything the card needs *besides* the art and its gap.
        let chrome =
            PanelMetrics.headerHeight + 1 + 2 * Self.bodyPad
            + lineHeight(.preferredFont(forTextStyle: .body)) + Self.gap + Self.buttonHeight
        let vertical = (available.height - chrome - Self.gap) * aspect
        let w = min(Self.artCap, native, width - 2 * Self.bodyPad, vertical)
        guard w >= Self.artFloor else { return nil }
        return (width: w, height: w / aspect)
    }

    private func textWidth(_ s: String, _ font: NSFont) -> CGFloat {
        (s as NSString).size(withAttributes: [.font: font]).width
    }

    private func lineHeight(_ font: NSFont) -> CGFloat {
        font.ascender - font.descender + font.leading
    }
}

/// `--pb-door-shot <dir>` (dev diagnostics): render the door card straight to PNGs and
/// quit — the macOS analog of the winit shell's `--egui-shot`, and the same trick
/// `--pb-f-smoke` uses to prove behaviour without Accessibility permission.
///
/// It exists because this card cannot otherwise be *seen*: an agent (or a CI box, or a Mac
/// at the login window) has no screen capture, and a card whose whole job is to look right
/// is not verified by a green test. `ImageRenderer` needs no window and no core, which is
/// exactly why the view takes plain values.
///
/// Shoots the cases that have historically been where this card went wrong: a short name, a
/// long one (does it middle-elide, or become a banner?), the artwork missing (does it
/// degrade, or vanish?), the 520×360 minimum window (does the art give way, or does the card
/// overflow?), and both appearances.
enum DoorShot {
    /// Made-up archives with something in them.
    @MainActor private static func inside(_ room: CGSize, _ art: NSImage?, _ count: Int) -> DoorCardView {
        let rows = [
            "Folder", "Day 1 - Reykjavik", "62 items", "Folder", "Day 2 - Golden Circle", "81 items",
            "Folder", "Day 3 - South Coast", "71 items", "Photo", "Cover.jpg", "4.1 MB",
            "Video", "Drone over the glacier in the early morning light.mp4", "310 MB",
            "Other", "Packing list.docx", "",
        ]
        let extra = (0..<3).flatMap { ["Audio", "Song \($0).flac", "31 MB"] }
        let all = count > 6 ? rows + extra : rows
        let words = ["known", "1.8 GB", "214 photos, 6 videos", "\(count)"] + all
        return DoorCardView(
            name: "Iceland 2024.zip", format: "ZIP Archive", shortcut: "P", artwork: art,
            available: room, contents: DoorContents(words), onOpen: {})
    }

    /// A made-up pack with a `FILE_ID.DIZ` (task #173), in a room of this size.
    @MainActor private static func pack(_ room: CGSize, _ art: NSImage?, tall: Bool, many: Bool = false) -> DoorCardView {
        let few = ["Photo", "Cover.jpg", "4.1 MB", "Other", "FILE_ID.DIZ", tall ? "3 KB" : "495 bytes", "Folder", "Day 1 - Reykjavik", "62 items"]
        let rows = many ? (0..<9).flatMap { ["Photo", "Glacier \($0 + 1).jpg", "4.1 MB"] } : few
        let words = ["known", "1.8 GB", "214 photos, 6 videos", many ? "220" : "3"] + rows
        return DoorCardView(
            name: "Iceland 2024.zip", format: "ZIP Archive", shortcut: "P", artwork: art,
            available: room, contents: DoorContents(words), diz: DoorDiz.sample(tall: tall), onOpen: {})
    }

    @MainActor private static func words(_ name: String, _ format: String, _ words: [String], _ art: NSImage?, _ padlock: NSImage? = nil) -> DoorCardView {
        DoorCardView(
            name: name, format: format, shortcut: "P", artwork: art, padlock: padlock, available: CGSize(width: 1200, height: 800),
            contents: DoorContents(words, locked: padlock != nil), onOpen: {})
    }

    @MainActor static func runIfRequested(artwork: NSImage?, padlock: NSImage?) {
        let args = ProcessInfo.processInfo.arguments
        guard let i = args.firstIndex(of: "--pb-door-shot"), i + 1 < args.count else { return }
        let dir = URL(fileURLWithPath: args[i + 1])
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)

        let roomy = CGSize(width: 1200, height: 800)
        // The macOS minimum window (`.frame(minWidth: 520, minHeight: 360)`) less the edge
        // insets — the card must fit here whole. It does, with room to spare, so the art
        // never actually gives way at the minimum; `tiny` below is what proves the fallback
        // works at all, by asking for less room than any real window can offer.
        let minWindow = CGSize(width: 520 - 48, height: 360 - 48)
        let tiny = CGSize(width: 300, height: 200)
        let long = "a-really-quite-long-archive-name-that-should-middle-elide-nicely.zip"
        let cases: [(String, DoorCardView, Bool)] = [
            ("short-dark", card("wedding-photos.zip", "ZIP Archive", artwork, roomy), true),
            ("short-light", card("wedding-photos.zip", "ZIP Archive", artwork, roomy), false),
            ("long-dark", card(long, "7z Archive", artwork, roomy), true),
            ("no-art-dark", card("holiday.7z", "7z Archive", nil, roomy), true),
            ("min-window-dark", card("vacation.tar.gz", "TAR.GZ Archive", artwork, minWindow), true),
            ("tiny-dark", card("vacation.tar.gz", "TAR.GZ Archive", artwork, tiny), true),
            ("contents-dark", inside(roomy, artwork, 6), true),
            ("contents-light", inside(roomy, artwork, 6), false),
            ("contents-many-dark", inside(roomy, artwork, 31), true),
            ("contents-min-window-dark", inside(minWindow, artwork, 31), true),
            ("contents-encrypted-dark", words("Private.7z", "7z Archive", [
                "note", "2.4 GB", "", "0", "The names in here are encrypted. Opening it asks for the password.",
            ], artwork, padlock), true),
            ("contents-locked-light", words("Scans.zip", "ZIP Archive", [
                "known", "31 MB", "12 photos", "2", "Folder", "Passports", "4 items", "Photo", "Cover.jpg", "4.1 MB",
            ], artwork, padlock), false),
            ("contents-damaged-light", words("Backup.zip", "ZIP Archive", [
                "note", "310 MB", "", "0", "What's in here can't be read. It may be damaged, or still being copied.",
            ], artwork), false),
            ("contents-nothing-light", words("Fonts.zip", "ZIP Archive", [
                "nothing", "12 MB", "Nothing Blaze can show", "2", "OtherFolder", "Garamond", "", "Other", "License.txt", "4 KB",
            ], artwork), false),
        ]
        for (label, view, dark) in cases {
            // The letterbox behind it, so the material reads as it will in the app — a
            // translucent card shot over nothing tells you nothing about its contrast.
            let framed =
                ZStack {
                    Color(nsColor: NSColor(red: 10 / 255, green: 10 / 255, blue: 12 / 255, alpha: 1))
                    view
                }
                .frame(width: 640, height: 520)
                .environment(\.colorScheme, dark ? .dark : .light)
            shoot(framed, to: dir, "door-\(label)")
        }

        // A ZIP's FILE_ID.DIZ on its card (task #173), each in the room that's named: does it lose rows before the names and Open do, and is it
        // left out where it can't be itself?
        let small = CGSize(width: 550, height: 520)
        let packs: [(String, CGSize, DoorCardView, Bool)] = [
            ("short-dark", roomy, pack(roomy, artwork, tall: false), true),
            ("tall-dark", roomy, pack(roomy, artwork, tall: true), true),
            ("tall-light", roomy, pack(roomy, artwork, tall: true), false),
            ("tall-many-names-dark", roomy, pack(roomy, artwork, tall: true, many: true), true),
            ("tall-small-window-dark", small, pack(small, artwork, tall: true), true),
            ("tall-many-names-small-window-dark", small, pack(small, artwork, tall: true, many: true), true),
            ("tall-min-window-dark", minWindow, pack(minWindow, artwork, tall: true), true),
            ("tall-narrow-window-dark", CGSize(width: 360, height: 800), pack(CGSize(width: 360, height: 800), artwork, tall: true), true),
        ]
        for (label, room, view, dark) in packs {
            let framed =
                ZStack {
                    Color(nsColor: dark ? NSColor(red: 10 / 255, green: 10 / 255, blue: 12 / 255, alpha: 1) : NSColor(red: 240 / 255, green: 241 / 255, blue: 245 / 255, alpha: 1))
                    view
                }
                .frame(width: room.width, height: room.height)
                .environment(\.colorScheme, dark ? .dark : .light)
            shoot(framed, to: dir, "door-diz-\(label)")
        }

        // The cards of files that aren't shown, each with its picture.
        let others: [(String, DecodeErrorView)] = [
            ("locked-pdf", .init(name: "Contract.pdf", reason: "Press P to enter its password.", isInfo: true, title: "Locked PDF", page: CoreModel.loadPdfPageArtwork(), padlock: padlock, unlock: {})),
            ("photos-library", .init(name: "Photos Library.photoslibrary", reason: "", isInfo: true, title: "Apple Photo Library", openLibrary: {})),
            ("nothing", .init(name: "values.scad", reason: "It has only values for other designs.", isInfo: true, title: "Nothing to Show")),
            ("damaged", .init(name: "IMG_1340.JPG", reason: "No more bytes", title: "Error Displaying Image", artwork: CoreModel.loadFireArtwork())),
        ]
        for dark in [true, false] {
            let all = ZStack {
                Color(nsColor: NSColor(red: 10 / 255, green: 10 / 255, blue: 12 / 255, alpha: 1))
                HStack(alignment: .top, spacing: 24) {
                    words("Scans.zip", "ZIP Archive", ["known", "31 MB", "12 photos", "1", "Photo", "Cover.jpg", "4.1 MB"], artwork, padlock)
                    ForEach(others, id: \.0) { $0.1 }
                }
            }
            .frame(width: 1560, height: 420)
            .environment(\.colorScheme, dark ? .dark : .light)
            shoot(all, to: dir, "cards-\(dark ? "dark" : "light")")
        }

        // Isolation shots: just the artwork Image over solid backgrounds, at the card's
        // display size — the SAME SwiftUI Image path the card uses, with nothing else in
        // frame. A broad shadow HERE that the correct off-thread composite (door_alpha's
        // door_over_white.png) doesn't have means the SwiftUI draw is the culprit, and the
        // white/gray pair says whether it's a background-contrast effect.
        if let art = artwork {
            for (bg, label) in [(Color.white, "white"), (Color(white: 0.92), "gray")] {
                let raw = ZStack {
                    bg
                    Image(nsImage: art)
                        .resizable()
                        .interpolation(.high)
                        .frame(width: 162, height: 162 * art.size.height / art.size.width)
                }
                .frame(width: 400, height: 400)
                shoot(raw, to: dir, "art-only-\(label)")
            }
        }

        // The full card over a LIGHT background, light scheme — the closest the harness gets
        // to the owner's live light-mode view. The material flattens to opaque here (so this
        // isn't the *material's* look), but the card's own `.shadow(radius: 18)` renders, so
        // this shows whether THAT reads as the broad halo over light.
        let cardLight =
            ZStack {
                Color.white
                card("wedding-photos.zip", "ZIP Archive", artwork, roomy)
            }
            .frame(width: 640, height: 560)
            .environment(\.colorScheme, .light)
        shoot(cardLight, to: dir, "card-over-white-light")

        // A pair of welcome-style pills (the same `panelBackground`) over light — the exact
        // surface where the owner first flagged the oversized shadow. Verifies the shadow
        // token fix on a small control, not just the big card.
        let pills =
            ZStack {
                Color.white
                VStack(spacing: 24) {
                    ForEach(["Open File", "Open Folder"], id: \.self) { label in
                        Text(label)
                            .font(.callout)
                            .padding(.horizontal, 20)
                            .padding(.vertical, 12)
                            .panelBackground(opacity: 0.92)
                    }
                }
            }
            .frame(width: 420, height: 320)
            .environment(\.colorScheme, .light)
        shoot(pills, to: dir, "pills-over-white-light")
        exit(0)
    }

    @MainActor private static func shoot<V: View>(_ view: V, to dir: URL, _ name: String) {
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        guard let cg = renderer.cgImage else { return }
        let rep = NSBitmapImageRep(cgImage: cg)
        if let png = rep.representation(using: .png, properties: [:]) {
            try? png.write(to: dir.appendingPathComponent("\(name).png"))
            NSLog("[door-shot] wrote \(name).png")
        }
    }

    private static func card(
        _ name: String, _ format: String, _ art: NSImage?, _ available: CGSize
    ) -> DoorCardView {
        DoorCardView(
            name: name, format: format, shortcut: "P", artwork: art, opacity: 0.92,
            available: available, onOpen: {})
    }
}

extension Comparable {
    fileprivate func clamped(to r: ClosedRange<Self>) -> Self {
        min(max(self, r.lowerBound), r.upperBound)
    }
}
