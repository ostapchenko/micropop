// Draws Micropop's icon, an "m" with a sparkle, into AppIcon.icns and menu-bar-icon.pdf
// beside this file. Run `swift packaging/icon.swift` after changing it and commit the results.
import AppKit

// The menu bar's image is 18 x 18 points.
let grid: CGFloat = 18

/// An "m" with a sparkle in a round cut at its upper right corner, with y up.
struct Mark {
    /// The middle of the first leg's stroke, and from there to the next leg.
    let left: CGFloat, width: CGFloat
    /// The middle of the stroke at its lowest and highest.
    let bottom: CGFloat, top: CGFloat
    let stroke: CGFloat
    let sparkle: CGPoint
    /// From the sparkle's centre to its tips, before they are rounded by `softness`.
    let reach: CGFloat, softness: CGFloat
    /// How far each side's control point lies from the centre, so that the side curves inward.
    let inward: CGFloat
    /// The radius of the cut around the sparkle.
    let cut: CGFloat

    /// The middle of the letter, without the sparkle.
    var centre: CGPoint { CGPoint(x: left + width, y: (bottom + top) / 2) }

    var path: CGPath { letter().union(star()) }

    private func letter() -> CGPath {
        let radius = width / 2
        let shoulder = top - radius
        let line = CGMutablePath()
        line.move(to: CGPoint(x: left, y: bottom))
        line.addLine(to: CGPoint(x: left, y: top))
        for leg in [left, left + width] {
            line.move(to: CGPoint(x: leg, y: shoulder))
            line.addArc(
                center: CGPoint(x: leg + radius, y: shoulder), radius: radius,
                startAngle: .pi, endAngle: 0, clockwise: true)
            line.addLine(to: CGPoint(x: leg + width, y: bottom))
        }
        let hole = CGPath(
            ellipseIn: CGRect(
                x: sparkle.x - cut, y: sparkle.y - cut, width: 2 * cut, height: 2 * cut),
            transform: nil)
        let letter = line.copy(
            strokingWithWidth: stroke, lineCap: .round, lineJoin: .round, miterLimit: 1
        ).normalized().subtracting(hole)
        // Shrinking and growing again rounds the two points that the cut leaves.
        let rounding = stroke / 9
        let shrunk = letter.subtracting(outline(letter, rounding))
        return shrunk.union(outline(shrunk, rounding))
    }

    private func star() -> CGPath {
        let tips: [(x: CGFloat, y: CGFloat)] = [(0, 1), (1, 0), (0, -1), (-1, 0)]
        func point(_ x: CGFloat, _ y: CGFloat, _ distance: CGFloat) -> CGPoint {
            CGPoint(x: sparkle.x + x * distance, y: sparkle.y + y * distance)
        }
        let star = CGMutablePath()
        star.move(to: point(tips[0].x, tips[0].y, reach))
        for (index, from) in tips.enumerated() {
            let to = tips[(index + 1) % tips.count]
            star.addQuadCurve(
                to: point(to.x, to.y, reach), control: point(from.x + to.x, from.y + to.y, inward))
        }
        star.closeSubpath()
        return star.union(outline(star, softness))
    }

    /// A band along the edge of `path` that reaches `distance` to either side.
    private func outline(_ path: CGPath, _ distance: CGFloat) -> CGPath {
        path.copy(
            strokingWithWidth: 2 * distance, lineCap: .round, lineJoin: .round, miterLimit: 1
        ).normalized()
    }
}

let large = Mark(
    left: 2.5, width: 6.5, bottom: 3.55, top: 14.45, stroke: 2.7,
    sparkle: CGPoint(x: 17.1, y: 16), reach: 2.35, softness: 0.45, inward: 0.42, cut: 3.5)
// For the menu bar and the smallest icons: a wider gap around the sparkle. The edges sit on
// whole points, so the image stays sharp at 1x and 2x.
let small = Mark(
    left: 2, width: 5, bottom: 3, top: 12, stroke: 2,
    sparkle: CGPoint(x: 14, y: 14), reach: 2.6, softness: 0.4, inward: 0.45, cut: 3.8)

func fill(_ mark: Mark, _ context: CGContext, _ color: CGColor) {
    context.setFillColor(color)
    context.addPath(mark.path)
    context.fillPath()
}

/// The app icon as a PNG of `pixels` x `pixels`.
func appIcon(_ pixels: Int) -> Data {
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!.cgContext
    let canvas = CGFloat(pixels)
    // The smallest sizes get a larger tile and shape, to stay readable.
    let isSmall = pixels <= 32
    let margin = isSmall ? canvas / 16 : canvas * 100 / 1024
    let tile = canvas - 2 * margin
    let corner = tile * 0.225

    context.addPath(
        CGPath(
            roundedRect: CGRect(x: margin, y: margin, width: tile, height: tile),
            cornerWidth: corner, cornerHeight: corner, transform: nil))
    context.clip()
    let graphite = [
        NSColor(red: 0.29, green: 0.29, blue: 0.29, alpha: 1).cgColor,
        NSColor(red: 0.11, green: 0.11, blue: 0.11, alpha: 1).cgColor,
    ]
    let gradient = CGGradient(
        colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: graphite as CFArray, locations: [0, 1])!
    context.drawLinearGradient(
        gradient, start: CGPoint(x: 0, y: canvas - margin), end: CGPoint(x: 0, y: margin), options: [])

    // The letter is centred, and the sparkle reaches out of it.
    let mark = isSmall ? small : large
    // At the smallest sizes the legs are a whole number of pixels apart. At 16 pixels they are
    // one pixel wide, and half a pixel to the left puts each on a pixel of its own.
    let scale = isSmall ? canvas * 0.6 / 16 : tile * 0.64 / grid
    context.translateBy(x: canvas / 2 - (pixels == 16 ? 0.5 : 0), y: canvas / 2)
    context.scaleBy(x: scale, y: scale)
    context.translateBy(x: -mark.centre.x, y: -mark.centre.y)
    fill(mark, context, NSColor.white.cgColor)
    return bitmap.representation(using: .png, properties: [:])!
}

let packaging = URL(fileURLWithPath: #filePath).deletingLastPathComponent()

var box = CGRect(x: 0, y: 0, width: grid, height: grid)
let pdfFile = packaging.appendingPathComponent("menu-bar-icon.pdf")
let pdf = CGContext(pdfFile as CFURL, mediaBox: &box, nil)!
pdf.beginPDFPage(nil)
fill(small, pdf, CGColor(gray: 0, alpha: 1))
pdf.endPDFPage()
pdf.closePDF()

let files = FileManager.default
let scratch = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
let iconset = scratch.appendingPathComponent("AppIcon.iconset")
try files.createDirectory(at: iconset, withIntermediateDirectories: true)
for points in [16, 32, 128, 256, 512] {
    try appIcon(points).write(to: iconset.appendingPathComponent("icon_\(points)x\(points).png"))
    try appIcon(2 * points)
        .write(to: iconset.appendingPathComponent("icon_\(points)x\(points)@2x.png"))
}
let iconutil = try Process.run(
    URL(fileURLWithPath: "/usr/bin/iconutil"),
    arguments: [
        "--convert", "icns", "--output", packaging.appendingPathComponent("AppIcon.icns").path,
        iconset.path,
    ])
iconutil.waitUntilExit()
try files.removeItem(at: scratch)
exit(iconutil.terminationStatus)
