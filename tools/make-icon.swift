// Draws the Gitublo app icon.
//
//   swift tools/make-icon.swift assets
//
// Writes icon-macos.png (the tile inset on a transparent canvas, as macOS
// draws icons) and icon.png (the tile filling the canvas, for Linux and
// Windows). The mark is a porthole, a "hublot", around a Git branch.
// Everything is laid out on a 1024 grid, so it stays sharp at 16 px.

import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let grid: CGFloat = 1024
let centre = grid / 2

// The same dark tile and blue mark as the user's other Mac apps.
let groundTop = CGColor(red: 0.086, green: 0.098, blue: 0.133, alpha: 1)  // #161922
let groundBottom = CGColor(red: 0.059, green: 0.067, blue: 0.082, alpha: 1)  // #0F1115
let markTop = CGColor(red: 0.490, green: 0.812, blue: 1.000, alpha: 1)  // #7DCFFF
let markBottom = CGColor(red: 0.478, green: 0.635, blue: 0.969, alpha: 1)  // #7AA2F7

let outputDir = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "assets"

/// The porthole: a thick ring with bolts, and a branch seen through it.
enum Mark {
    static let ringRadius: CGFloat = 300
    static let ringWidth: CGFloat = 88
    static let boltRadius: CGFloat = 18
    static let boltOrbit: CGFloat = ringRadius

    // The branch: a trunk on the left, and a side branch ending in a node on
    // the right. It keeps a gap to the ring, or the two merge at 32 px.
    static let stroke: CGFloat = 44
    static let nodeRadius: CGFloat = 52
    static let trunkX: CGFloat = centre - 96
    static let trunkTop = CGPoint(x: centre - 96, y: centre + 136)
    static let trunkBottom = CGPoint(x: centre - 96, y: centre - 136)
    static let tip = CGPoint(x: centre + 104, y: centre + 72)

    static var branch: CGPath {
        let path = CGMutablePath()
        path.move(to: trunkTop)
        path.addLine(to: trunkBottom)
        path.move(to: CGPoint(x: trunkX, y: centre - 72))
        path.addCurve(
            to: tip,
            control1: CGPoint(x: trunkX, y: centre + 24),
            control2: CGPoint(x: tip.x, y: centre - 24)
        )
        return path.copy(
            strokingWithWidth: stroke, lineCap: .round, lineJoin: .round, miterLimit: 10
        )
    }

    static var nodes: [CGRect] {
        [trunkTop, trunkBottom, tip].map {
            CGRect(
                x: $0.x - nodeRadius, y: $0.y - nodeRadius,
                width: nodeRadius * 2, height: nodeRadius * 2
            )
        }
    }
}

func render(_ pixels: Int, inset: CGFloat, radius: CGFloat) -> CGImage {
    let context = CGContext(
        data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    )!
    context.interpolationQuality = .high
    context.scaleBy(x: CGFloat(pixels) / grid, y: CGFloat(pixels) / grid)

    let body = CGRect(x: inset, y: inset, width: grid - inset * 2, height: grid - inset * 2)
    let tile = CGPath(roundedRect: body, cornerWidth: radius, cornerHeight: radius, transform: nil)
    drawGround(context, tile: tile, body: body)
    drawMark(context)
    return context.makeImage()!
}

func gradient(_ colors: [CGColor]) -> CGGradient {
    CGGradient(
        colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors as CFArray, locations: nil
    )!
}

func drawGround(_ context: CGContext, tile: CGPath, body: CGRect) {
    context.saveGState()
    context.addPath(tile)
    context.clip()
    context.drawLinearGradient(
        gradient([groundTop, groundBottom]),
        start: CGPoint(x: 0, y: body.maxY), end: CGPoint(x: 0, y: body.minY), options: []
    )
    // The blue haze behind the glass. It only shows on the large sizes.
    context.drawRadialGradient(
        gradient([
            CGColor(red: 0.478, green: 0.635, blue: 0.969, alpha: 0.20),
            CGColor(red: 0.478, green: 0.635, blue: 0.969, alpha: 0),
        ]),
        startCenter: CGPoint(x: centre, y: centre), startRadius: 120,
        endCenter: CGPoint(x: centre, y: centre), endRadius: 520, options: [.drawsBeforeStartLocation]
    )
    context.restoreGState()

    context.saveGState()
    context.addPath(tile)
    context.setStrokeColor(CGColor(red: 1, green: 1, blue: 1, alpha: 0.09))
    context.setLineWidth(3)
    context.strokePath()
    context.restoreGState()
}

/// Fills a shape with the mark's top-to-bottom gradient.
func paint(_ context: CGContext, _ path: CGPath) {
    context.saveGState()
    context.addPath(path)
    context.clip()
    context.drawLinearGradient(
        gradient([markTop, markBottom]),
        start: CGPoint(x: 0, y: centre + Mark.ringRadius + Mark.ringWidth / 2),
        end: CGPoint(x: 0, y: centre - Mark.ringRadius - Mark.ringWidth / 2), options: []
    )
    context.restoreGState()
}

func drawMark(_ context: CGContext) {
    let ring = CGPath(
        ellipseIn: CGRect(
            x: centre - Mark.ringRadius, y: centre - Mark.ringRadius,
            width: Mark.ringRadius * 2, height: Mark.ringRadius * 2
        ),
        transform: nil
    ).copy(strokingWithWidth: Mark.ringWidth, lineCap: .butt, lineJoin: .miter, miterLimit: 10)
    paint(context, ring)

    // Eight bolts in the rim, as on a ship's porthole: holes of the ground colour.
    let bolts = CGMutablePath()
    for index in 0..<8 {
        let angle = CGFloat(index) * .pi / 4 + .pi / 8
        let x = centre + cos(angle) * Mark.boltOrbit
        let y = centre + sin(angle) * Mark.boltOrbit
        bolts.addEllipse(
            in: CGRect(
                x: x - Mark.boltRadius, y: y - Mark.boltRadius,
                width: Mark.boltRadius * 2, height: Mark.boltRadius * 2
            )
        )
    }
    context.saveGState()
    context.addPath(bolts)
    context.setFillColor(groundBottom)
    context.fillPath()
    context.restoreGState()

    paint(context, Mark.branch)
    let nodes = CGMutablePath()
    for rect in Mark.nodes {
        nodes.addEllipse(in: rect)
    }
    paint(context, nodes)
}

func write(_ image: CGImage, to url: URL) {
    guard
        let destination = CGImageDestinationCreateWithURL(
            url as CFURL, UTType.png.identifier as CFString, 1, nil
        )
    else { fatalError("cannot write \(url.path)") }
    CGImageDestinationAddImage(destination, image, nil)
    guard CGImageDestinationFinalize(destination) else { fatalError("cannot finalize \(url.path)") }
}

let output = URL(filePath: outputDir)
try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
// macOS: an 824 pt body on the 1024 grid. Elsewhere the tile fills the canvas.
write(render(1024, inset: 100, radius: 185), to: output.appending(path: "icon-macos.png"))
write(render(1024, inset: 0, radius: 225), to: output.appending(path: "icon.png"))
print("wrote \(output.path)")
