// Draws the background of the GSpot dmg window: an arrow from the GSpot icon to the Applications
// folder and the line "Drag GSpot to Applications". 600 x 400 points; scale 2 gives the Retina copy.
// Run on a CI runner only (scripts/dmg-layout/make.sh): it opens no window.
//   swift scripts/dmg-layout/background.swift <out.png> <scale>
// The icon places are in scripts/dmg-layout/settings.py: GSpot.app at (150, 190), Applications at
// (450, 190), icon size 128 (Finder points, y from the top).
import AppKit

let args = CommandLine.arguments
guard args.count == 3, let scale = Double(args[2]), scale >= 1 else {
  fputs("usage: background.swift <out.png> <scale>\n", stderr)
  exit(2)
}
let width = 600.0
let height = 400.0
guard let rep = NSBitmapImageRep(
  bitmapDataPlanes: nil, pixelsWide: Int(width * scale), pixelsHigh: Int(height * scale),
  bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
  colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
else { exit(1) }
// Size in points: the drawing below is in points, and the PNG gets 72 x scale dpi.
rep.size = NSSize(width: width, height: height)

NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)

NSColor(srgbRed: 0.965, green: 0.965, blue: 0.975, alpha: 1).setFill()
NSRect(x: 0, y: 0, width: width, height: height).fill()

// AppKit counts y from the bottom; Finder counts it from the top.
let arrowY = height - 190
let gray = NSColor(srgbRed: 0.53, green: 0.53, blue: 0.56, alpha: 1)
gray.setStroke()
gray.setFill()
let shaft = NSBezierPath()
shaft.move(to: NSPoint(x: 238, y: arrowY))
shaft.line(to: NSPoint(x: 344, y: arrowY))
shaft.lineWidth = 5
shaft.lineCapStyle = .round
shaft.stroke()
let head = NSBezierPath()
head.move(to: NSPoint(x: 364, y: arrowY))
head.line(to: NSPoint(x: 340, y: arrowY + 14))
head.line(to: NSPoint(x: 340, y: arrowY - 14))
head.close()
head.fill()

let paragraph = NSMutableParagraphStyle()
paragraph.alignment = .center
let attributes: [NSAttributedString.Key: Any] = [
  .font: NSFont.systemFont(ofSize: 18, weight: .medium),
  .foregroundColor: NSColor(srgbRed: 0.2, green: 0.2, blue: 0.22, alpha: 1),
  .paragraphStyle: paragraph,
]
("Drag GSpot to Applications" as NSString).draw(
  in: NSRect(x: 0, y: height - 342, width: width, height: 30), withAttributes: attributes)

NSGraphicsContext.restoreGraphicsState()

guard let png = rep.representation(using: .png, properties: [:]) else { exit(1) }
do {
  try png.write(to: URL(fileURLWithPath: args[1]))
} catch {
  fputs("cannot write \(args[1]): \(error)\n", stderr)
  exit(1)
}
