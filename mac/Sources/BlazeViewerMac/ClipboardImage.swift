import AppKit
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum ClipboardImage {
    /// The picture, and with it whatever says more. **The animation has to come first**: a web page gets
    /// a file made of the first kind there is, and so a still when that's the picture. Text fields, as in
    /// Mail and Notes, take the animation either way (measured on macOS 15.8).
    static func item(tiff: Data, animation: (type: String, file: Data)?, file: String) -> NSPasteboardItem {
        let item = NSPasteboardItem()
        if let animation {
            item.setData(animation.file, forType: .init(animation.type))
        }
        item.setData(tiff, forType: .tiff)
        if !file.isEmpty {
            item.setString(URL(fileURLWithPath: file).absoluteString, forType: .fileURL)
        }
        return item
    }

    /// Encode just the pixels and their sanitized colour space. Avoid a conversion
    /// through an NSImage drawing context or the current display's colour space.
    static func tiff(width: Int, height: Int, pixels: Data, profile: Data?) -> Data? {
        let space: CGColorSpace?
        if let profile {
            space = CGColorSpace(iccData: profile as CFData)
        } else {
            space = CGColorSpace(name: CGColorSpace.sRGB)
        }
        let data = NSMutableData()
        guard let space, space.model == .rgb,
              let provider = CGDataProvider(data: pixels as CFData),
              let image = CGImage(
                  width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                  bytesPerRow: width * 4, space: space,
                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue),
                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent
              ),
              let destination = CGImageDestinationCreateWithData(
                  data, UTType.tiff.identifier as CFString, 1, nil
              ) else { return nil }
        CGImageDestinationAddImage(destination, image, nil)
        return CGImageDestinationFinalize(destination) ? data as Data : nil
    }
}
