// Run with "swift apple/scripts/render-icon.swift" from the repository root on macOS.
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

private let space = CGColorSpace(name: CGColorSpace.sRGB)!
private func color(_ hex: Int, alpha: CGFloat = 1) -> CGColor {
    func channel(_ shift: Int) -> CGFloat { CGFloat((hex >> shift) & 255) / 255 }
    return CGColor(colorSpace: space, components: [channel(16), channel(8), channel(0), alpha])!
}

private func ribbon(_ context: CGContext) {
    func panel(_ start: CGPoint, _ end: CGPoint, _ colors: [Int], path: (CGMutablePath) -> Void) {
        let shape = CGMutablePath()
        path(shape)
        shape.closeSubpath()
        context.saveGState()
        context.addPath(shape)
        context.clip()
        let shades = colors.map { color($0) }
        let blend = CGGradient(colorsSpace: space, colors: shades as CFArray, locations: nil)!
        context.drawLinearGradient(blend, start: start, end: end, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        context.restoreGState()
    }
    panel(.zero, CGPoint(x: 860, y: 1024), [0x8466FC, 0x5744DB, 0x3626B2]) {
        $0.addRect(CGRect(x: 0, y: 0, width: 1024, height: 1024))
    }
    context.translateBy(x: 0, y: 18)
    // The rear fold forms the upright of a P.
    panel(CGPoint(x: 365, y: 191), CGPoint(x: 255, y: 595), [0xF0F0FF, 0xA6A0F8, 0x7868DB]) { p in
        p.move(to: CGPoint(x: 250, y: 290))
        p.addLine(to: CGPoint(x: 423, y: 290))
        p.addLine(to: CGPoint(x: 423, y: 629))
        p.addLine(to: CGPoint(x: 250, y: 708))
    }
    // An arched shoulder turns in toward the counter.
    panel(CGPoint(x: 260, y: 261), CGPoint(x: 710, y: 455), [0xFBFCFF, 0xE4E6FF, 0x9A8CF9]) { p in
        p.move(to: CGPoint(x: 250, y: 461))
        p.addLine(to: CGPoint(x: 250, y: 292))
        p.addQuadCurve(to: CGPoint(x: 337, y: 204), control: CGPoint(x: 250, y: 204))
        p.addLine(to: CGPoint(x: 566, y: 204))
        p.addCurve(to: CGPoint(x: 751, y: 286), control1: CGPoint(x: 647, y: 204), control2: CGPoint(x: 699, y: 229))
        p.addLine(to: CGPoint(x: 772, y: 442))
        p.addLine(to: CGPoint(x: 607, y: 533))
        p.addQuadCurve(to: CGPoint(x: 639, y: 440), control: CGPoint(x: 639, y: 489))
        p.addQuadCurve(to: CGPoint(x: 553, y: 370), control: CGPoint(x: 638, y: 370))
        p.addLine(to: CGPoint(x: 361, y: 370))
        p.addQuadCurve(to: CGPoint(x: 250, y: 461), control: CGPoint(x: 267, y: 370))
    }
    // The front stroke curls around the bowl and tapers into the foot.
    panel(CGPoint(x: 273, y: 835), CGPoint(x: 618, y: 429), [0xCCCFFF, 0xFFFFFF, 0xFFFFFF]) { p in
        p.move(to: CGPoint(x: 250, y: 802))
        p.addLine(to: CGPoint(x: 250, y: 618))
        p.addQuadCurve(to: CGPoint(x: 350, y: 516), control: CGPoint(x: 250, y: 516))
        p.addLine(to: CGPoint(x: 550, y: 516))
        p.addCurve(to: CGPoint(x: 751, y: 286), control1: CGPoint(x: 677, y: 516), control2: CGPoint(x: 766, y: 431))
        p.addCurve(to: CGPoint(x: 566, y: 678), control1: CGPoint(x: 891, y: 429), control2: CGPoint(x: 794, y: 678))
        p.addLine(to: CGPoint(x: 465, y: 678))
        p.addQuadCurve(to: CGPoint(x: 402, y: 702), control: CGPoint(x: 431, y: 678))
        p.addLine(to: CGPoint(x: 273, y: 814))
        p.addQuadCurve(to: CGPoint(x: 250, y: 802), control: CGPoint(x: 250, y: 835))
    }
}

private func writeIcon(to file: URL, size: Int, mac: Bool) throws {
    let info = mac ? CGImageAlphaInfo.premultipliedLast : CGImageAlphaInfo.noneSkipLast
    let context = CGContext(data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
                            space: space, bitmapInfo: info.rawValue)!
    let scale = CGFloat(size) / 1024
    context.translateBy(x: 0, y: CGFloat(size))
    context.scaleBy(x: scale, y: -scale)
    if mac {
        let inset: CGFloat = size <= 32 ? 64 : 100
        let width = 1024 - 2 * inset
        let box = CGRect(x: inset, y: inset, width: width, height: width)
        let path = CGPath(roundedRect: box, cornerWidth: width * 0.225, cornerHeight: width * 0.225, transform: nil)
        context.saveGState()
        context.setShadow(offset: CGSize(width: 0, height: -12 * scale), blur: 18 * scale, color: color(0x100E31, alpha: 0.28))
        context.setFillColor(color(0x5744DB))
        context.addPath(path)
        context.fillPath()
        context.restoreGState()
        context.addPath(path)
        context.clip()
        context.translateBy(x: inset, y: inset)
        context.scaleBy(x: width / 1024, y: width / 1024)
    }
    ribbon(context)
    let output = CGImageDestinationCreateWithURL(file as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(output, context.makeImage()!, nil)
    guard CGImageDestinationFinalize(output) else { throw CocoaError(.fileWriteUnknown) }
}

// The system applies its own mask to the opaque iPhone and Home Screen icons.
private let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    .deletingLastPathComponent().deletingLastPathComponent()
private let assets = root.appendingPathComponent("apple/Assets")
private let files = FileManager.default
private let work = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
private let setURL = work.appendingPathComponent("Proactive.iconset")
try files.createDirectory(at: setURL, withIntermediateDirectories: true)
defer { try? files.removeItem(at: work) }

for points in [16, 32, 128, 256, 512] {
    for factor in [1, 2] {
        let suffix = factor == 1 ? "" : "@2x"
        let name = "icon_\(points)x\(points)\(suffix).png"
        try writeIcon(to: setURL.appendingPathComponent(name), size: points * factor, mac: true)
    }
}

private let icns = work.appendingPathComponent("AppIcon.icns")
private let converter = Process()
converter.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
converter.arguments = ["-c", "icns", "-o", icns.path, setURL.path]
try converter.run()
converter.waitUntilExit()
guard converter.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
try Data(contentsOf: icns).write(to: assets.appendingPathComponent("AppIcon.icns"), options: .atomic)
try writeIcon(to: assets.appendingPathComponent("iOS.xcassets/AppIcon.appiconset/AppIcon.png"),
              size: 1024, mac: false)
try writeIcon(to: root.appendingPathComponent("docs/proactive/apple-touch-icon.png"), size: 180, mac: false)
