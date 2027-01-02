// The switch between a file's picture or page and the source it's made from (task #173): an .svg, a .scad, Markdown, JSON and the .nfo of a
// group. A file that a program has squeezed into a few endless lines has a formatted side as well. Over a text it has its own room above the lines. A picture would be covered by it, so there it comes only while the pointer is near
// the top, and goes when the pointer rests (the owner, 2027-01-01).

import AppKit
import SwiftUI

/// The sides that a file has, and which one it shows.
struct FileSides: Equatable {
    enum Side: UInt8 {
        /// The picture it draws, or Markdown's page.
        case preview = 1
        /// Its text with a line for each value, tag or rule.
        case formatted
        case source
    }

    let all: [Side]
    let now: Side
    /// The preview is a picture, and not a page.
    let picture: Bool
    /// A RAW photo: the camera's picture, and the one that Blaze develops (task #459).
    let raw: Bool

    /// The core's number for them. 0: the file has only one side, which is no reason for a switch.
    init?(_ number: UInt8) {
        guard let now = Side(rawValue: number >> 4) else { return nil }
        self.now = now
        picture = number & 4 != 0
        raw = number & 8 != 0
        all = [number & 1 != 0 ? .preview : nil, number & 2 != 0 ? .formatted : nil, .source].compactMap { $0 }
    }

    func name(of side: Side) -> String {
        switch side {
        case .preview: "Preview"
        case .formatted: "Formatted"
        case .source: raw ? "RAW" : "Source"
        }
    }

    func symbol(of side: Side) -> String {
        switch side {
        case .preview: picture ? "photo" : "doc.richtext"
        case .formatted: "list.bullet.indent"
        case .source: raw ? "camera.aperture" : "chevron.left.forwardslash.chevron.right"
        }
    }
}

struct SourceSwitch: View {
    static let height: CGFloat = 30
    let sides: FileSides
    let turn: (FileSides.Side) -> Void

    var body: some View {
        HStack(spacing: 2) { ForEach(sides.all, id: \.self, content: part) }
            .padding(3)
            .frame(height: Self.height)
            .background(.regularMaterial, in: Capsule())
            .overlay { Capsule().strokeBorder(.separator, lineWidth: 0.5) }
            .shadow(color: .black.opacity(0.18), radius: 8, y: 2)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("File View")
    }

    /// The key goes between the two that a file has. With three it leads from the formatted text to the source, and from there to the picture. From the picture
    /// it goes to the one that was looked at last.
    private func help(_ side: FileSides.Side) -> String {
        let next: FileSides.Side? = sides.now == .formatted ? .source : sides.now == .source ? .preview : nil
        return "Show \(sides.name(of: side))" + (sides.all.count == 2 || side == next ? " (⌥⌘U)" : "")
    }

    private func part(_ side: FileSides.Side) -> some View {
        let (on, name) = (side == sides.now, sides.name(of: side))
        return Button { if !on { turn(side) } } label: {
            HStack(spacing: 5) {
                Image(systemName: sides.symbol(of: side)).font(.system(size: 11, weight: .medium))
                // As wide as the bold word in both, so that nothing moves when it's turned.
                Text(name).fontWeight(.semibold).hidden().overlay { Text(name).fontWeight(on ? .semibold : .regular).fixedSize() }
            }
            .fixedSize(horizontal: true, vertical: false)
            .padding(.horizontal, 11)
            .frame(maxHeight: .infinity)
            .background(.primary.opacity(on ? 0.15 : 0), in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .foregroundStyle(.primary.opacity(on ? 1 : 0.82))
        .help(help(side))
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// The switch where it belongs, if the file on the screen has more than one side.
struct SourceSwitchLayer: View {
    let model: CoreModel
    /// From the toolbar to the field that looks for words, which has the same middle.
    let edge: CGFloat
    /// That field is there, and the window has no room for both in the usual places.
    let aside: Bool
    @State private var near = false
    /// The pointer is on it. Then it stays, however long somebody thinks.
    @State private var over = false
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        if let sides = model.fileSides {
            let shown = near || over || Self.stays(sides, text: model.textVisible)
            ZStack(alignment: .top) {
                PointerNear { near = $0 }
                    .frame(width: 560, height: model.glassTopInsetPoints + 120)
                    .allowsHitTesting(false)
                SourceSwitch(sides: sides) { model.show($0) }
                    .onHover { over = $0 }
                    .padding(.top, model.glassTopInsetPoints + edge + 3)
                    .opacity(shown ? 1 : 0)
                    .allowsHitTesting(shown)
                    .accessibilityHidden(!shown)
                    .animation(still ? nil : .easeOut(duration: 0.15), value: shown)
            }
            .frame(maxWidth: .infinity, alignment: aside ? .topLeading : .top)
            .padding(.leading, aside ? edge : 0)
        }
    }

    /// Whether it's there without the pointer: it has room of its own. Also while the text is still on its way. Both sides of a RAW photo are pictures.
    static func stays(_ sides: FileSides, text: Bool) -> Bool { !sides.raw && (sides.now != .preview || text) }

    /// How wide the window has to be for the switch in the middle and Find in the corner.
    static func besideFind(_ sides: FileSides?) -> CGFloat { sides?.all.count == 3 ? 1340 : 1100 }
}

/// Says when the pointer comes near, and when it has gone or rests. Clicks go through to what's below.
struct PointerNear: NSViewRepresentable {
    let change: (Bool) -> Void

    func makeNSView(context: Context) -> PointerNearView { PointerNearView() }
    func updateNSView(_ view: PointerNearView, context: Context) { view.change = change }
}

final class PointerNearView: NSView {
    static let rest: TimeInterval = 2.5
    var change: (Bool) -> Void = { _ in }
    private(set) var near = false
    private var area: NSTrackingArea?

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        guard area == nil else { return }
        let new = NSTrackingArea(
            rect: .zero, options: [.mouseEnteredAndExited, .mouseMoved, .activeInActiveApp, .inVisibleRect], owner: self)
        addTrackingArea(new)
        area = new
    }

    override func mouseEntered(with event: NSEvent) { moved() }
    override func mouseMoved(with event: NSEvent) { moved() }
    override func mouseExited(with event: NSEvent) { tell(false) }

    override func viewWillMove(toWindow window: NSWindow?) {
        super.viewWillMove(toWindow: window)
        if window == nil { NSObject.cancelPreviousPerformRequests(withTarget: self) }
    }

    /// It rests somewhere on the picture, and somebody looks at what's there.
    @objc private func rested() { tell(false) }

    private func moved() {
        NSObject.cancelPreviousPerformRequests(withTarget: self)
        perform(#selector(rested), with: nil, afterDelay: Self.rest, inModes: [.common])
        tell(true)
    }

    private func tell(_ now: Bool) {
        if !now { NSObject.cancelPreviousPerformRequests(withTarget: self) }
        guard now != near else { return }
        near = now
        change(now)
    }
}
