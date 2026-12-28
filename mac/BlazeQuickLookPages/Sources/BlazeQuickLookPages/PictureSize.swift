import CoreGraphics

/// How large Quick Look shows a picture that the core has drawn.
public enum PictureSize {
    /// Fit within 1280 x 800 points without enlarging: a full-size render is shown at 2x (sharp on Retina), a small raster at
    /// one pixel per point, as Quick Look shows a small PNG. A label has two pixels per point: it's drawn at most four times
    /// as large as on tape, and a tiny one shouldn't fill the window.
    public static func points(width: Int, height: Int, perPoint: Int = 1) -> CGSize {
        let w = CGFloat(max(width, 1)), h = CGFloat(max(height, 1))
        let s = min(1 / CGFloat(max(perPoint, 1)), 1280 / w, 800 / h)
        return CGSize(width: (w * s).rounded(), height: (h * s).rounded())
    }
}
