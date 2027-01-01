import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// The pictures on the cards that are made of the Mac's own icon or have the padlock (the owner, 2026-12-31): colorful like the archive's folder and the burning photo.
@MainActor
enum CardArt {
    /// As wide as the archive's folder (`DoorCardView`).
    static let size: CGFloat = 162

    /// The Mac's icon is asked for when it's drawn, and isn't in the app: the library of the Photos app. An icon says it's 32 points wide, and drawn larger it would be
    /// that one, blown up.
    private static func icon(_ type: UTType) -> NSImage {
        let icon = NSWorkspace.shared.icon(for: type).copy() as! NSImage
        icon.size = NSSize(width: size, height: size)
        return icon
    }

    /// `nil` on a Mac that doesn't know of it.
    static let photosLibrary = UTType("com.apple.photos.library").flatMap { $0.isDeclared ? icon($0) : nil }
}

/// The padlock in the lower right corner of something that's `side` wide.
struct PadlockOver: View {
    let padlock: NSImage
    let side: CGFloat
    /// Its width, and how far it stays from the right and the lower edge, as parts of `side`.
    let width, right, bottom: CGFloat

    var body: some View {
        Image(nsImage: padlock)
            .resizable()
            .interpolation(.high)
            .scaledToFit()
            .frame(width: side * width)
            .shadow(color: .black.opacity(0.42), radius: max(side * 0.01, 1), y: max(side * 0.009, 0.5))
            .padding(.trailing, side * right)
            .padding(.bottom, side * bottom)
            .accessibilityElement()
            .accessibilityLabel("Encrypted")
    }
}

/// A PDF that asks for its password: our own page with the padlock over its lower right corner, the same on every system (the owner, 2027-01-01). `failure_card` in `panels_ui.rs` has the same sizes.
struct LockedPage: View {
    let page, padlock: NSImage

    /// The picture's height. It has its shadow in it.
    static let height: CGFloat = 156

    var body: some View {
        Image(nsImage: page)
            .resizable()
            .interpolation(.high)
            .scaledToFit()
            .frame(height: Self.height)
            .overlay(alignment: .bottomTrailing) {
                PadlockOver(padlock: padlock, side: Self.height, width: 0.33, right: -0.045, bottom: 0)
            }
            .offset(x: -Self.height * 0.045 / 2) // the two are centred together
            .accessibilityHidden(true) // the card's title says it
    }
}
