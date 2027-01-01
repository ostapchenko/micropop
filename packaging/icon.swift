// Draws Micropop's icon, an "m" with a sparkle, into AppIcon.icns and menu-bar-icon.pdf
// beside this file. Run `swift packaging/icon.swift` after changing it and commit the results.
import AppKit

// The shape, on an 18 x 18 point grid with y up. Edges sit on whole points, so the menu bar
// image stays sharp at 1x and 2x.
let grid: CGFloat = 18

func letter() -> CGPath {
    let left: CGFloat = 2, width: CGFloat = 5, bottom: CGFloat = 3, top: CGFloat = 10
    let radius = width / 2
    let shoulder = top - radius
    let path = CGMutablePath()
    path.move(to: CGPoint(x: left, y: bottom))
    path.addLine(to: CGPoint(x: left, y: top))
    for leg in [left, left + width] {
        path.move(to: CGPoint(x: leg, y: shoulder))
        path.addArc(
            center: CGPoint(x: leg + radius, y: shoulder), radius: radius,
            startAngle: .pi, endAngle: 0, clockwise: true)
        path.addLine(to: CGPoint(x: leg + width, y: bottom))
    }
    return path.copy(strokingWithWidth: 2, lineCap: .round, lineJoin: .round, miterLimit: 1)
}

func sparkle() -> CGPath {
    let centre = CGPoint(x: 14, y: 13.5)
    let radius: CGFloat = 3.4
    // How far each side's control point lies from the centre, so that the side curves inward.
    let inward: CGFloat = 0.16
    let tips: [(x: CGFloat, y: CGFloat)] = [(0, 1), (1, 0), (0, -1), (-1, 0)]
    func point(_ x: CGFloat, _ y: CGFloat, _ distance: CGFloat) -> CGPoint {
        CGPoint(x: centre.x + x * distance, y: centre.y + y * distance)
    }
    let path = CGMutablePath()
    path.move(to: point(tips[0].x, tips[0].y, radius))
    for (index, from) in tips.enumerated() {
        let to = tips[(index + 1) % tips.count]
        path.addQuadCurve(
            to: point(to.x, to.y, radius),
            control: point(from.x + to.x, from.y + to.y, radius * inward))
    }
    path.closeSubpath()
    return path
}

// Filled one by one, so that where they meet neither cuts a hole in the other.
func fillShape(_ context: CGContext, _ color: CGColor) {
    context.setFillColor(color)
    for path in [letter(), sparkle()] {
        context.addPath(path)
        context.fillPath()
    }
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
    let small = pixels <= 32
    let margin = small ? canvas / 16 : canvas * 100 / 1024
    let tile = canvas - 2 * margin
    let corner = tile * 0.225

    context.addPath(
        CGPath(
            roundedRect: CGRect(x: margin, y: margin, width: tile, height: tile),
            cornerWidth: corner, cornerHeight: corner, transform: nil))
    context.clip()
    let graphite = [
        NSColor(red: 0.44, green: 0.44, blue: 0.44, alpha: 1).cgColor,
        NSColor(red: 0.13, green: 0.13, blue: 0.13, alpha: 1).cgColor,
    ]
    let gradient = CGGradient(
        colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: graphite as CFArray, locations: [0, 1])!
    context.drawLinearGradient(
        gradient, start: CGPoint(x: 0, y: canvas), end: CGPoint(x: canvas, y: 0), options: [])

    let scale = tile * (small ? 0.80 : 0.66) / grid
    // 18.6 rather than the grid's 18 sets the shape a little low, where it looks centred.
    context.translateBy(x: (canvas - grid * scale) / 2, y: (canvas - 18.6 * scale) / 2)
    context.scaleBy(x: scale, y: scale)
    fillShape(context, NSColor.white.cgColor)
    return bitmap.representation(using: .png, properties: [:])!
}

let packaging = URL(fileURLWithPath: #filePath).deletingLastPathComponent()

var box = CGRect(x: 0, y: 0, width: grid, height: grid)
let pdfFile = packaging.appendingPathComponent("menu-bar-icon.pdf")
let pdf = CGContext(pdfFile as CFURL, mediaBox: &box, nil)!
pdf.beginPDFPage(nil)
fillShape(pdf, CGColor(gray: 0, alpha: 1))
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
