// Draw the SDK's original speech-bubble mark at the requested pixel size.
import AppKit

func icon(_ pixels: Int) throws -> Data {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
                                  bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                  colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)!
    defer { NSGraphicsContext.restoreGraphicsState() }
    let scale = CGFloat(pixels) / 1024
    NSGraphicsContext.current!.cgContext.scaleBy(x: scale, y: scale)

    let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824),
                            xRadius: 191, yRadius: 191)
    let sky = NSColor(srgbRed: 0.19, green: 0.61, blue: 1, alpha: 1)
    let blue = NSColor(srgbRed: 0.10, green: 0.23, blue: 0.86, alpha: 1)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowBlurRadius = 24 * scale
    shadow.shadowOffset = NSSize(width: 0, height: -12 * scale)
    shadow.shadowColor = NSColor.black.withAlphaComponent(0.25)
    shadow.set()
    blue.setFill()
    tile.fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGradient(starting: sky, ending: blue)!.draw(in: tile, angle: -67)
    NSColor.white.withAlphaComponent(0.21).setStroke()
    tile.lineWidth = 4
    tile.stroke()

    let rear = NSBezierPath(roundedRect: NSRect(x: 363, y: 302, width: 444, height: 334),
                            xRadius: 142, yRadius: 142)
    rear.move(to: NSPoint(x: 600, y: 351))
    rear.curve(to: NSPoint(x: 739, y: 250), controlPoint1: NSPoint(x: 633, y: 294),
               controlPoint2: NSPoint(x: 681, y: 268))
    rear.line(to: NSPoint(x: 721, y: 382))
    rear.close()
    NSColor.white.withAlphaComponent(0.42).setFill()
    rear.fill()

    let bubble = NSBezierPath(roundedRect: NSRect(x: 212, y: 389, width: 529, height: 386),
                              xRadius: 178, yRadius: 178)
    bubble.move(to: NSPoint(x: 310, y: 453))
    bubble.curve(to: NSPoint(x: 279, y: 327), controlPoint1: NSPoint(x: 321, y: 389),
                 controlPoint2: NSPoint(x: 299, y: 355))
    bubble.curve(to: NSPoint(x: 446, y: 406), controlPoint1: NSPoint(x: 338, y: 326),
                 controlPoint2: NSPoint(x: 412, y: 363))
    bubble.close()
    NSColor.white.setFill()
    bubble.fill()
    NSColor(srgbRed: 0.16, green: 0.42, blue: 0.96, alpha: 1).setFill()
    for x in [365, 476, 587] {
        NSBezierPath(ovalIn: NSRect(x: x - 32, y: 550, width: 64, height: 64)).fill()
    }
    return bitmap.representation(using: .png, properties: [:])!
}

let folder = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
for size in [16, 32, 128, 256, 512] {
    for scale in 1...2 {
        let suffix = scale == 1 ? "" : "@2x"
        let file = "icon_\(size)x\(size)\(suffix).png"
        try icon(size * scale).write(to: folder.appendingPathComponent(file))
    }
}
