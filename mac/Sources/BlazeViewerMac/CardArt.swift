import AppKit
import SwiftUI
import UniformTypeIdentifiers

/// The pictures on the cards that are made of the Mac's own icons and the padlock (the owner, 2026-12-31): colorful like the archive's folder and the burning photo.
@MainActor
enum CardArt {
    /// As wide as the archive's folder (`DoorCardView`).
    static let size: CGFloat = 162

    /// The Mac's icons are asked for when they're drawn, and none is in the app: a PDF's page, and the library of the Photos app. An icon says it's 32 points wide, and drawn larger it would be
    /// that one, blown up.
    private static func icon(_ type: UTType) -> NSImage {
        let icon = NSWorkspace.shared.icon(for: type).copy() as! NSImage
        icon.size = NSSize(width: size, height: size)
        return icon
    }

    static let page = icon(.pdf)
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

/// A PDF that asks for its password.
struct LockedPage: View {
    let padlock: NSImage

    var body: some View {
        Image(nsImage: CardArt.page)
            .resizable()
            .interpolation(.high)
            .frame(width: CardArt.size, height: CardArt.size)
            .overlay(alignment: .bottomTrailing) {
                PadlockOver(padlock: padlock, side: CardArt.size, width: 0.344, right: 0.025, bottom: 0.02)
            }
            .accessibilityHidden(true) // the card's title says it
    }
}
