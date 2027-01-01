// The switch between a file's picture or page and the source it's made from (task #173): an .svg, a .scad, Markdown, JSON and the .nfo of a
// group. Over a text it has its own room above the lines. A picture would be covered by it, so there it comes only while the pointer is near
// the top, and goes when the pointer rests (the owner, 2027-01-01).

import AppKit
import SwiftUI

/// Which of its two sides a file shows.
struct SourceSide: Equatable {
    var source: Bool
    /// The other side is a picture, and not a page.
    var picture: Bool

    /// 0: the file has only one side, which is no reason for a switch.
    init?(shown: UInt8, picture: Bool) {
        guard shown != 0 else { return nil }
        (source, self.picture) = (shown == 1, picture)
    }
}

struct SourceSwitch: View {
    static let height: CGFloat = 30
    let side: SourceSide
    let turn: () -> Void

    var body: some View {
        HStack(spacing: 2) {
            half("Preview", side.picture ? "photo" : "doc.richtext", on: !side.source)
            half("Source", "chevron.left.forwardslash.chevron.right", on: side.source)
        }
        .padding(3)
        .frame(height: Self.height)
        .background(.regularMaterial, in: Capsule())
        .overlay { Capsule().strokeBorder(.separator, lineWidth: 0.5) }
        .shadow(color: .black.opacity(0.18), radius: 8, y: 2)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("File View")
    }

    private func half(_ name: String, _ symbol: String, on: Bool) -> some View {
        Button { if !on { turn() } } label: {
            HStack(spacing: 5) {
                Image(systemName: symbol).font(.system(size: 11, weight: .medium))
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
        .help("Show \(name) (⌥⌘U)")
        .accessibilityLabel(name)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// The switch where it belongs, if the file on the screen has two sides.
struct SourceSwitchLayer: View {
    let model: CoreModel
    /// From the toolbar to the field that looks for words, which has the same middle.
    let edge: CGFloat
    /// That field is there, and the window has no room for both in the usual places.
    let aside: Bool
    @State private var near = false
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        if let side = model.sourceSide {
            let shown = near || Self.stays(side, text: model.textVisible)
            ZStack(alignment: .top) {
                PointerNear { near = $0 }
                    .frame(width: 560, height: model.glassTopInsetPoints + 120)
                    .allowsHitTesting(false)
                SourceSwitch(side: side) { model.turnToSource() }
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

    /// Whether it's there without the pointer: it has room of its own. Also while the text is still on its way.
    static func stays(_ side: SourceSide, text: Bool) -> Bool { side.source || text }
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
