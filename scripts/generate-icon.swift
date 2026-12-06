#!/usr/bin/env swift

import AppKit
import CoreGraphics
import Foundation

// MARK: - Paths

let fileManager = FileManager.default
let cwd = URL(fileURLWithPath: fileManager.currentDirectoryPath)
let resourcesDir = cwd.appendingPathComponent("apps/apple/Resources", isDirectory: true)
let icnsOut = resourcesDir.appendingPathComponent("AppIcon.icns")
let previewOut = resourcesDir.appendingPathComponent("AppIcon-preview.png")
let iosOut = resourcesDir.appendingPathComponent("AppIcon-ios.png")

try fileManager.createDirectory(at: resourcesDir, withIntermediateDirectories: true)

let tempRoot = fileManager.temporaryDirectory
    .appendingPathComponent("alting-icon-\(UUID().uuidString)", isDirectory: true)
let iconsetDir = tempRoot.appendingPathComponent("AppIcon.iconset", isDirectory: true)
try fileManager.createDirectory(at: iconsetDir, withIntermediateDirectories: true)
defer {
    try? fileManager.removeItem(at: tempRoot)
}

// MARK: - Helpers

func color(_ hex: UInt32, alpha: CGFloat = 1.0) -> CGColor {
    let r = CGFloat((hex >> 16) & 0xFF) / 255.0
    let g = CGFloat((hex >> 8) & 0xFF) / 255.0
    let b = CGFloat(hex & 0xFF) / 255.0
    return CGColor(srgbRed: r, green: g, blue: b, alpha: alpha)
}

func makeContinuousRoundedRectPath(_ rect: CGRect, radius: CGFloat) -> CGPath {
    let minX = rect.minX
    let minY = rect.minY
    let maxX = rect.maxX
    let maxY = rect.maxY
    let r = min(radius, min(rect.width, rect.height) * 0.5)
    let k: CGFloat = 1.28 * r
    let c: CGFloat = r * 0.44

    let path = CGMutablePath()
    path.move(to: CGPoint(x: minX + k, y: maxY))
    path.addLine(to: CGPoint(x: maxX - k, y: maxY))
    path.addCurve(
        to: CGPoint(x: maxX, y: maxY - k),
        control1: CGPoint(x: maxX - c, y: maxY),
        control2: CGPoint(x: maxX, y: maxY - c)
    )
    path.addLine(to: CGPoint(x: maxX, y: minY + k))
    path.addCurve(
        to: CGPoint(x: maxX - k, y: minY),
        control1: CGPoint(x: maxX, y: minY + c),
        control2: CGPoint(x: maxX - c, y: minY)
    )
    path.addLine(to: CGPoint(x: minX + k, y: minY))
    path.addCurve(
        to: CGPoint(x: minX, y: minY + k),
        control1: CGPoint(x: minX + c, y: minY),
        control2: CGPoint(x: minX, y: minY + c)
    )
    path.addLine(to: CGPoint(x: minX, y: maxY - k))
    path.addCurve(
        to: CGPoint(x: minX + k, y: maxY),
        control1: CGPoint(x: minX, y: maxY - c),
        control2: CGPoint(x: minX + c, y: maxY)
    )
    path.closeSubpath()
    return path
}

/// Generates a seamless dark Nordic volcanic basalt stone surface (no tiling, premultiplied dark sRGB).
let basaltSurfaceImage: CGImage? = {
    let size = 512
    var pixels = [UInt8](repeating: 0, count: size * size * 4)
    var seed: UInt64 = 0x5EED_91A7_4C2B_10F3

    func hash2D(_ x: Int, _ y: Int) -> Double {
        var h = UInt64(x &* 374761393) ^ UInt64(y &* 668265263) ^ 0x9E37_79B9_7F4A_7C15
        h = (h ^ (h >> 13)) &* 1274126177
        h = h ^ (h >> 16)
        return Double(h & 0xFFFF) / 65535.0
    }

    func valueNoise(_ x: Double, _ y: Double) -> Double {
        let xi = Int(floor(x))
        let yi = Int(floor(y))
        let xf = x - Double(xi)
        let yf = y - Double(yi)
        let u = xf * xf * (3.0 - 2.0 * xf)
        let v = yf * yf * (3.0 - 2.0 * yf)
        let a = hash2D(xi, yi)
        let b = hash2D(xi + 1, yi)
        let c = hash2D(xi, yi + 1)
        let d = hash2D(xi + 1, yi + 1)
        return (a * (1 - u) + b * u) * (1 - v) + (c * (1 - u) + d * u) * v
    }

    for y in 0..<size {
        for x in 0..<size {
            let nx = Double(x) / Double(size)
            let ny = Double(y) / Double(size)

            // Multi-octave organic stone relief (smooth rock planes + fine mineral grit)
            let f1 = valueNoise(nx * 5.0, ny * 5.0)
            let f2 = valueNoise(nx * 14.0 + 3.1, ny * 14.0 + 1.7)
            let f3 = valueNoise(nx * 36.0 + 8.4, ny * 36.0 + 5.2)
            let strata = abs(sin((nx * 3.2 + ny * 1.9 + f1 * 0.9) * .pi))

            seed = seed &* 6364136223846793005 &+ 1442695040888963407
            let micro = Double((seed >> 58) & 0x3F) / 63.0

            let stone = (f1 * 0.44 + f2 * 0.28 + f3 * 0.16 + strata * 0.08 + micro * 0.04)

            // Radial falloff + warm bronze torchlight from top-center (matching dark Nordic stone)
            let dx = nx - 0.5
            let dyTop = ny - 0.18
            let topGlow = max(0.0, 1.0 - hypot(dx * 1.15, dyTop * 1.25) * 1.35)
            let centerLift = max(0.0, 1.0 - hypot(dx, ny - 0.48) * 1.3)

            let baseLuma = 16.0 + stone * 24.0 + centerLift * 14.0
            let r = UInt8(clamping: Int(baseLuma * 0.96 + topGlow * 34.0))
            let g = UInt8(clamping: Int(baseLuma * 1.00 + topGlow * 22.0))
            let b = UInt8(clamping: Int(baseLuma * 1.14 + topGlow * 8.0))

            let idx = (y * size + x) * 4
            pixels[idx] = r
            pixels[idx + 1] = g
            pixels[idx + 2] = b
            pixels[idx + 3] = 255
        }
    }

    let cs = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let provider = CGDataProvider(data: Data(pixels) as CFData) else { return nil }
    return CGImage(
        width: size,
        height: size,
        bitsPerComponent: 8,
        bitsPerPixel: 32,
        bytesPerRow: size * 4,
        space: cs,
        bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
        provider: provider,
        decode: nil,
        shouldInterpolate: true,
        intent: .defaultIntent
    )
}()

/// Elder Futhark ANSUZ (ᚨ) rune geometry with clean flush junctions and chiseled bevels.
func makeAnsuzPolygons(inset: CGFloat = 0) -> [CGPath] {
    let halfW = max(5.0, 28.0 - inset)
    let armHalf = max(4.5, 25.0 - inset)
    let cx: CGFloat = 430.0
    let topY: CGFloat = 746.0 - inset * 0.9
    let botY: CGFloat = 276.0 + inset * 0.9

    // Vertical stave with clean chiseled wedge ends
    let stave = CGMutablePath()
    stave.move(to: CGPoint(x: cx - halfW, y: topY - 16))
    stave.addLine(to: CGPoint(x: cx, y: topY + 6))
    stave.addLine(to: CGPoint(x: cx + halfW, y: topY - 16))
    stave.addLine(to: CGPoint(x: cx + halfW, y: botY + 16))
    stave.addLine(to: CGPoint(x: cx, y: botY - 8))
    stave.addLine(to: CGPoint(x: cx - halfW, y: botY + 16))
    stave.closeSubpath()

    func makeArm(startY: CGFloat, endX: CGFloat, endY: CGFloat) -> CGPath {
        let dx = endX - cx
        let dy = endY - startY
        let len = hypot(dx, dy)
        let ux = dx / len
        let uy = dy / len
        let nx = -uy
        let ny = ux

        let p0 = CGPoint(x: cx - 2.0, y: startY)
        let p1 = CGPoint(x: endX - inset * ux, y: endY - inset * uy)

        let arm = CGMutablePath()
        arm.move(to: CGPoint(x: p0.x + nx * armHalf, y: p0.y + ny * armHalf))
        arm.addLine(to: CGPoint(x: p1.x + nx * armHalf + ux * 5, y: p1.y + ny * armHalf + uy * 5))
        arm.addLine(to: CGPoint(x: p1.x - nx * armHalf - ux * 13, y: p1.y - ny * armHalf - uy * 13))
        arm.addLine(to: CGPoint(x: p0.x - nx * armHalf, y: p0.y - ny * armHalf))
        arm.closeSubpath()
        return arm
    }

    // Upper arm meets inside upper stave cleanly without protruding above stave tip
    let upperArm = makeArm(startY: 708.0, endX: 640.0, endY: 540.0)
    let lowerArm = makeArm(startY: 548.0, endX: 640.0, endY: 380.0)

    return [stave, upperArm, lowerArm]
}

func makeMergedAnsuzPath(expand: CGFloat = 0) -> CGPath {
    let combined = CGMutablePath()
    if expand < 0 {
        for p in makeAnsuzPolygons(inset: -expand) {
            combined.addPath(p)
        }
    } else if expand == 0 {
        for p in makeAnsuzPolygons(inset: 0) {
            combined.addPath(p)
        }
    } else {
        for p in makeAnsuzPolygons(inset: 0) {
            combined.addPath(p)
            let stroked = p.copy(strokingWithWidth: expand * 2.0, lineCap: .round, lineJoin: .round, miterLimit: 4)
            combined.addPath(stroked)
        }
    }
    return combined
}

/// `fullBleed`: iOS variant. The squircle's interior fills the square canvas with no transparency,
/// shadow, or rim, because iOS applies its own mask.
func renderIcon(pixelSize: Int, fullBleed: Bool = false) -> Data? {
    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let ctx = CGContext(
        data: nil,
        width: pixelSize,
        height: pixelSize,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: colorSpace,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        return nil
    }

    ctx.interpolationQuality = .high
    ctx.setAllowsAntialiasing(true)
    ctx.setShouldAntialias(true)

    // 1. Apple HIG 824x824 centered squircle inside 1024x1024 transparent canvas
    let squircleRect = CGRect(x: 100, y: 100, width: 824, height: 824)
    let squirclePath = fullBleed
        ? CGPath(rect: squircleRect, transform: nil)
        : makeContinuousRoundedRectPath(squircleRect, radius: 185)

    if fullBleed {
        let scale = CGFloat(pixelSize) / squircleRect.width
        ctx.scaleBy(x: scale, y: scale)
        ctx.translateBy(x: -squircleRect.minX, y: -squircleRect.minY)
    } else {
        let scale = CGFloat(pixelSize) / 1024.0
        ctx.scaleBy(x: scale, y: scale)
    }

    // Soft outer drop shadow
    ctx.saveGState()
    if !fullBleed {
    ctx.setShadow(
        offset: CGSize(width: 0, height: -14),
        blur: 32,
        color: CGColor(srgbRed: 0.01, green: 0.01, blue: 0.03, alpha: 0.54)
    )
    }
    ctx.addPath(squirclePath)
    ctx.setFillColor(color(0x11141C))
    ctx.fillPath()
    ctx.restoreGState()

    // 2. Clipped seamless carved dark Nordic volcanic basalt stone surface
    ctx.saveGState()
    ctx.addPath(squirclePath)
    ctx.clip()

    if let basalt = basaltSurfaceImage {
        ctx.draw(basalt, in: squircleRect)
    } else {
        ctx.setFillColor(color(0x161922))
        ctx.fill(squircleRect)
    }

    // Vignette around edges for sculpted stone depth
    let vignetteColors = [
        color(0x000000, alpha: 0.0),
        color(0x07090D, alpha: 0.45),
    ] as CFArray
    let vignette = CGGradient(colorsSpace: colorSpace, colors: vignetteColors, locations: [0.42, 1.0])!
    ctx.drawRadialGradient(
        vignette,
        startCenter: CGPoint(x: 512, y: 525),
        startRadius: 140,
        endCenter: CGPoint(x: 512, y: 512),
        endRadius: 560,
        options: [.drawsAfterEndLocation]
    )

    // Warm bronze radial aura subtly illuminating the basalt behind the Ansuz rune
    let auraColors = [
        color(0xFF9F38, alpha: 0.16),
        color(0xA46221, alpha: 0.05),
        color(0x000000, alpha: 0.0),
    ] as CFArray
    let auraGrad = CGGradient(colorsSpace: colorSpace, colors: auraColors, locations: [0.0, 0.52, 1.0])!
    ctx.drawRadialGradient(
        auraGrad,
        startCenter: CGPoint(x: 516, y: 520),
        startRadius: 0,
        endCenter: CGPoint(x: 516, y: 520),
        endRadius: 340,
        options: [.drawsBeforeStartLocation]
    )

    // 3. Minimalist Single Rune — Elder Futhark ANSUZ (ᚨ)
    // Recessed carved basalt trough
    let recessPath = makeMergedAnsuzPath(expand: 10)
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: -4),
        blur: 14,
        color: CGColor(srgbRed: 0.96, green: 0.62, blue: 0.24, alpha: 0.24)
    )
    ctx.addPath(recessPath)
    ctx.setFillColor(color(0x07080D))
    ctx.fillPath()
    ctx.restoreGState()

    // Warm ember glow inside the carved rune bed
    let runePath = makeMergedAnsuzPath(expand: 0)
    ctx.saveGState()
    ctx.setShadow(
        offset: CGSize(width: 0, height: 0),
        blur: 24,
        color: color(0xFF9E3A, alpha: 0.52)
    )
    ctx.addPath(runePath)
    ctx.setFillColor(color(0x9C6022))
    ctx.fillPath()
    ctx.restoreGState()

    // Burnished forged Viking bronze-gold primary body
    ctx.saveGState()
    ctx.addPath(runePath)
    ctx.clip()
    let bronzeColors = [
        color(0xFFE5A3),
        color(0xDD9A42),
        color(0x8E561F),
    ] as CFArray
    let bronzeGrad = CGGradient(colorsSpace: colorSpace, colors: bronzeColors, locations: [0.0, 0.46, 1.0])!
    ctx.drawLinearGradient(
        bronzeGrad,
        start: CGPoint(x: 410, y: 755),
        end: CGPoint(x: 620, y: 270),
        options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
    )
    ctx.restoreGState()

    // Faceted inner ember-gold ridge highlight
    let ridgePath = makeMergedAnsuzPath(expand: -13)
    ctx.saveGState()
    ctx.addPath(ridgePath)
    ctx.clip()
    let ridgeColors = [
        color(0xFFF6D8, alpha: 0.85),
        color(0xFFC864, alpha: 0.65),
        color(0xDB852E, alpha: 0.45),
    ] as CFArray
    let ridgeGrad = CGGradient(colorsSpace: colorSpace, colors: ridgeColors, locations: [0.0, 0.52, 1.0])!
    ctx.drawLinearGradient(
        ridgeGrad,
        start: CGPoint(x: 420, y: 740),
        end: CGPoint(x: 600, y: 285),
        options: [.drawsBeforeStartLocation, .drawsAfterEndLocation]
    )
    ctx.restoreGState()

    // Warm bronze specular rim bevel around the squircle
    if !fullBleed {
    ctx.saveGState()
    let rimPath = makeContinuousRoundedRectPath(squircleRect.insetBy(dx: 2.5, dy: 2.5), radius: 182)
    ctx.addPath(rimPath)
    ctx.setLineWidth(5.0)
    ctx.replacePathWithStrokedPath()
    ctx.clip()
    let rimColors = [
        color(0xF5C26B, alpha: 0.34),
        color(0x8E7349, alpha: 0.14),
        color(0x06070B, alpha: 0.55),
    ] as CFArray
    let rimGradient = CGGradient(colorsSpace: colorSpace, colors: rimColors, locations: [0.0, 0.45, 1.0])!
    ctx.drawLinearGradient(
        rimGradient,
        start: CGPoint(x: squircleRect.midX, y: squircleRect.maxY),
        end: CGPoint(x: squircleRect.midX, y: squircleRect.minY),
        options: []
    )
    ctx.restoreGState()
    }

    ctx.restoreGState() // End squircle clip

    guard let cgImage = ctx.makeImage() else { return nil }
    let rep = NSBitmapImageRep(cgImage: cgImage)
    rep.size = NSSize(width: pixelSize, height: pixelSize)
    return rep.representation(using: .png, properties: [:])
}

// MARK: - Export Iconset & Preview

let iconSpecs: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

for (filename, px) in iconSpecs {
    guard let data = renderIcon(pixelSize: px) else {
        fputs("Failed to render \(filename)\n", stderr)
        exit(1)
    }
    try data.write(to: iconsetDir.appendingPathComponent(filename))
}

guard let previewData = renderIcon(pixelSize: 512) else {
    fputs("Failed to render AppIcon-preview.png\n", stderr)
    exit(1)
}
try previewData.write(to: previewOut)

guard let iosData = renderIcon(pixelSize: 1024, fullBleed: true) else {
    fputs("Failed to render AppIcon-ios.png\n", stderr)
    exit(1)
}
try iosData.write(to: iosOut)

let process = Process()
process.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
process.arguments = ["-c", "icns", iconsetDir.path, "-o", icnsOut.path]
try process.run()
process.waitUntilExit()

if process.terminationStatus != 0 {
    fputs("iconutil failed with status \(process.terminationStatus)\n", stderr)
    exit(process.terminationStatus)
}

print("Generated \(icnsOut.path)")
print("Generated \(previewOut.path)")
print("Generated \(iosOut.path)")
