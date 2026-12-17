// swift scripts/pdf-test-corpus.swift target/pdf-corpus
// Reproducible synthetic content for the ignored pdf_corpus test. These pages
// exercise text, 300 dpi scan-like images and dense path drawing separately.

import CoreGraphics
import CoreText
import Foundation

guard CommandLine.arguments.count == 2 else { fatalError("Supply a new output directory") }
let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: output, withIntermediateDirectories: false)

let w = 2550
let h = 3300
let raster = CGContext(
  data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
raster.setFillColor(gray: 1, alpha: 1)
raster.fill(CGRect(x: 0, y: 0, width: w, height: h))
raster.scaleBy(x: 2550.0 / 612, y: 3300.0 / 792)
let font = CTFontCreateWithName("Helvetica" as CFString, 11, nil)
let line = CTLineCreateWithAttributedString(
  NSAttributedString(
    string: "Test document   0123456789    Mountain passes and streams   Sample technical report",
    attributes: [NSAttributedString.Key(kCTFontAttributeName as String): font]))
func drawText(_ context: CGContext) {
  for j in 0..<45 {
    context.textPosition = CGPoint(x: 42, y: 50 + j * 15)
    CTLineDraw(line, context)
  }
}
drawText(raster)
let scan = raster.makeImage()!
for name in ["Text", "Scan", "Vectors"] {
  var box = CGRect(x: 0, y: 0, width: 612, height: 792)
  let url = output.appendingPathComponent(name + ".pdf")
  let ctx = CGContext(
    url as CFURL, mediaBox: &box,
    [kCGPDFContextTitle: name, kCGPDFContextAuthor: "Blaze Viewer tests"] as CFDictionary)!
  for i in 0..<20 {
    ctx.beginPDFPage(nil)
    ctx.translateBy(x: CGFloat(i % 6), y: CGFloat(i % 3))
    if name == "Text" {
      drawText(ctx)
    } else if name == "Scan" {
      ctx.draw(scan, in: box)
    } else {
      for j in 0..<10000 {
        let x = (j * 53 + i) % 610
        let y = (j * 79) % 788
        ctx.setStrokeColor(red: CGFloat(j % 10) / 10, green: 0.25, blue: 0.4, alpha: 0.7)
        ctx.setLineWidth(0.4)
        ctx.strokeEllipse(in: CGRect(x: x, y: y, width: 8, height: 10))
      }
    }
    ctx.endPDFPage()
  }
  ctx.closePDF()
}
