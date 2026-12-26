// The shape of a waveform (task #179).

import SwiftUI

/// All around it, in a `size` whose left edge is at `origin` and its middle in the middle.
public func waveformOutline(_ heights: [Float], at origin: CGPoint, _ size: CGSize) -> Path {
    let step = size.width / CGFloat(max(heights.count, 1))
    // Half a pixel up and down at least, so silence is a line.
    let half = heights.map { max(CGFloat($0) * size.height / 2, 0.5) }
    return Path { path in
        path.move(to: origin)
        for (i, h) in half.enumerated() {
            path.addLine(to: CGPoint(x: origin.x + CGFloat(i) * step, y: origin.y - h))
            path.addLine(to: CGPoint(x: origin.x + CGFloat(i + 1) * step, y: origin.y - h))
        }
        for (i, h) in half.enumerated().reversed() {
            path.addLine(to: CGPoint(x: origin.x + CGFloat(i + 1) * step, y: origin.y + h))
            path.addLine(to: CGPoint(x: origin.x + CGFloat(i) * step, y: origin.y + h))
        }
        path.closeSubpath()
    }
}
