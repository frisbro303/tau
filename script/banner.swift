import AppKit
import CoreText

let width: CGFloat = 2560
let height: CGFloat = 640
let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "banner.png"
let space = CGColorSpace(name: CGColorSpace.sRGB)!
let ctx = CGContext(data: nil, width: Int(width), height: Int(height), bitsPerComponent: 8, bytesPerRow: 0, space: space,
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255, blue: CGFloat(hex & 0xff) / 255, alpha: a)
}

func line(_ s: String, _ font: CTFont, _ color: CGColor, kern: CGFloat = 0) -> CTLine {
    CTLineCreateWithAttributedString(NSAttributedString(string: s, attributes: [
        NSAttributedString.Key(kCTFontAttributeName as String): font,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
        NSAttributedString.Key(kCTKernAttributeName as String): kern,
    ]))
}

let card = CGPath(roundedRect: CGRect(x: 0, y: 0, width: width, height: height), cornerWidth: 64, cornerHeight: 64, transform: nil)
ctx.addPath(card)
ctx.clip()
ctx.drawLinearGradient(
    CGGradient(colorsSpace: space, colors: [rgb(0x262a33), rgb(0x1b1e24)] as CFArray, locations: [0, 1])!,
    start: CGPoint(x: 0, y: height), end: CGPoint(x: width, y: 0), options: [])

ctx.setStrokeColor(rgb(0xa798d7, 0.07))
ctx.setLineWidth(6)
for r in stride(from: CGFloat(180), through: 900, by: 120) {
    ctx.addEllipse(in: CGRect(x: 2200 - r, y: 320 - r, width: 2 * r, height: 2 * r))
}
ctx.strokePath()

let tau = line("\u{1D70F}", CTFontCreateWithName("STIX Two Math" as CFString, 520, nil), rgb(0xa798d7))
let ink = CTLineGetImageBounds(tau, ctx)
ctx.textPosition = CGPoint(x: 330 - ink.width / 2 - ink.minX, y: (height - ink.height) / 2 - ink.minY)
CTLineDraw(tau, ctx)

let name = line("tau", NSFont.systemFont(ofSize: 230, weight: .semibold) as CTFont, rgb(0xeceef2), kern: -4)
ctx.textPosition = CGPoint(x: 600, y: 300)
CTLineDraw(name, ctx)

let tagline = line("A small coding agent, in a window.",
                   NSFont.systemFont(ofSize: 76, weight: .regular) as CTFont, rgb(0x9aa1ad))
ctx.textPosition = CGPoint(x: 612, y: 190)
CTLineDraw(tagline, ctx)

let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
