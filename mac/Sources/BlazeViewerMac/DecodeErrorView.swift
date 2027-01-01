// The "can't display this image" placeholder (task #127) — shown centered over the
// canvas when the item on screen is a genuinely undecodable file (every rung of the
// decode recovery ladder failed). It stands in for the photo that can't be shown, the
// same way `DoorCardView` stands in for an archive door: content chrome, not a nag, so
// it has no fade timer and no hover-to-hold.
//
// Deliberately built in the SAME panel language as the door card (header + divider +
// a large glyph over `.panelBackground`), so a broken file and an archive read as
// siblings rather than two unrelated stand-ins. The core blanks the canvas behind it
// (`present_failed`) so nothing of the previous photo shows through. Only a locked PDF accepts
// a click, to request its password, and a photo library has a button.
//
// A file that is valid but has nothing to show (#171: an OpenSCAD file of values or modules
// for other designs) gets the same card as a note: "Nothing to Show" over an info glyph, no
// burning photo, since nothing is wrong with it. So does a photo library that's seen as a file in its
// folder (#256). Its card opens the library of the Photos app (the owner, 2026-12-29).

import AppKit
import SwiftUI

struct DecodeErrorView: View {
    /// The file name (e.g. "IMG_1340.JPG"), named like the door card names its archive.
    let name: String
    /// The cleaned decoder reason (e.g. "No more bytes"); empty renders just the glyph.
    let reason: String
    /// Not an error: a valid file with nothing to show. Titled and drawn as a note.
    let isInfo: Bool
    /// The note's title.
    let noteTitle: String
    /// The burning-Polaroid artwork (task #127); `nil` falls back to the SF-symbol glyph.
    let artwork: NSImage?
    /// For a locked PDF; `nil` falls back to a symbol, as above.
    let page, padlock: NSImage?
    let opacity: Double
    let unlock: (() -> Void)?
    /// It's a photo library: open the one that the Photos app uses.
    let openLibrary: (() -> Void)?

    /// The fire artwork's footprint. A little bigger than the door art / the fallback
    /// glyph because it's a detailed photo, not a flat icon — tune here if it reads big.
    private static let artSize: CGFloat = 176
    /// The SF-symbol fallback's footprint (matches the door card's folder-art size).
    private static let iconSize: CGFloat = 140
    private static let bodyPad: CGFloat = 16
    private static let gap: CGFloat = 12
    private static let width: CGFloat = 264

    /// The info glyph's footprint: a symbol, not a picture, so smaller than the artwork.
    private static let infoSize: CGFloat = 88

    init(
        name: String, reason: String, isInfo: Bool = false,
        noteTitle: String = "Nothing to Show", artwork: NSImage? = nil, page: NSImage? = nil, padlock: NSImage? = nil,
        opacity: Double = 1, unlock: (() -> Void)? = nil, openLibrary: (() -> Void)? = nil
    ) {
        self.name = name
        self.reason = reason
        self.isInfo = isInfo
        self.noteTitle = noteTitle
        self.artwork = artwork
        self.page = page
        self.padlock = padlock
        self.opacity = opacity
        self.unlock = unlock
        self.openLibrary = openLibrary
    }

    var body: some View {
        VStack(spacing: 0) {
            Text(unlock != nil ? "Locked PDF" : (isInfo ? noteTitle : "Error Displaying Image"))
                .font(.headline)
                .frame(height: PanelMetrics.headerHeight)
            PanelDivider()

            VStack(spacing: Self.gap) {
                // The burning-Polaroid artwork is the intended look (task #127). To revert
                // to the plain SF-symbol glyph, delete this `if let` branch — the `else`
                // below is the same glyph and also the graceful fallback if the WebP ever
                // fails to decode.
                if unlock != nil, let page, let padlock {
                    LockedPage(page: page, padlock: padlock)
                } else if openLibrary != nil, let library = CardArt.photosLibrary {
                    Image(nsImage: library)
                        .resizable()
                        .interpolation(.high)
                        .frame(width: CardArt.size, height: CardArt.size)
                        .accessibilityHidden(true)
                } else if isInfo {
                    Image(systemName: unlock != nil ? "lock.fill" : openLibrary != nil ? "photo.stack" : "info.circle")
                        .resizable()
                        .scaledToFit()
                        .symbolRenderingMode(.hierarchical)
                        .foregroundStyle(.secondary)
                        .frame(width: Self.infoSize, height: Self.infoSize)
                } else if let artwork {
                    Image(nsImage: artwork)
                        .resizable()
                        .interpolation(.high)
                        .scaledToFit()
                        .frame(maxWidth: Self.artSize, maxHeight: Self.artSize)
                } else {
                    Image(systemName: "photo.badge.exclamationmark")
                        .resizable()
                        .scaledToFit()
                        .symbolRenderingMode(.hierarchical)
                        .foregroundStyle(.secondary)
                        .frame(width: Self.iconSize, height: Self.iconSize)
                }
                // Name over reason — the door card's name-line role, and the one fact the
                // titlebar/details also carry, so a user reading the card knows *which* file.
                VStack(spacing: 4) {
                    if !name.isEmpty {
                        Text(name)
                            .font(.body)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    if !reason.isEmpty {
                        Text(reason)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .lineLimit(isInfo ? 3 : 2)
                            .multilineTextAlignment(.center)
                    }
                }
                if let openLibrary {
                    Button("Open Photos Library", systemImage: "photo.on.rectangle.angled", action: openLibrary)
                        .controlSize(.large)
                }
            }
            .padding(Self.bodyPad)
        }
        .frame(width: Self.width)
        .panelBackground(opacity: opacity)
        .help(name)
        .contentShape(Rectangle())
        .onTapGesture { unlock?() }
        .allowsHitTesting(unlock != nil || openLibrary != nil)
    }
}
