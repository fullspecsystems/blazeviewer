import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum ClipboardImage {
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
