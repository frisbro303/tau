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

func line(_ s: String, _ font: CTFont, _ color: CGColor, kern: CGFloat = 0, stroke: CGFloat = 0) -> CTLine {
    CTLineCreateWithAttributedString(NSAttributedString(string: s, attributes: [
        NSAttributedString.Key(kCTFontAttributeName as String): font,
        NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
        NSAttributedString.Key(kCTStrokeColorAttributeName as String): color,
        NSAttributedString.Key(kCTStrokeWidthAttributeName as String): stroke,
        NSAttributedString.Key(kCTKernAttributeName as String): kern,
    ]))
}

func advance(_ line: CTLine) -> CGFloat {
    CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
}

ctx.drawLinearGradient(
    CGGradient(colorsSpace: space, colors: [rgb(0x262a33), rgb(0x1b1e24)] as CFArray, locations: [0, 1])!,
    start: CGPoint(x: 0, y: height), end: CGPoint(x: width, y: 0), options: [])

let violet = rgb(0xa798d7)
let sans = NSFont.systemFont(ofSize: 280, weight: .semibold) as CTFont
let xHeight = CTFontGetXHeight(sans)
let math = { (size: CGFloat) in line("\u{1D70F}", CTFontCreateWithName("STIX Two Math" as CFString, size, nil), violet, stroke: -4) }
let probe = CTLineGetImageBounds(math(100), ctx)
let tau = math(100 * xHeight * 1.12 / probe.height)
let ink = CTLineGetImageBounds(tau, ctx)
let rest = line("au", sans, rgb(0xeceef2), kern: -4)
let restInk = CTLineGetImageBounds(rest, ctx)
let gap: CGFloat = -10
let wordWidth = ink.width + gap + restInk.maxX

let tagline = line("A small coding agent, in a window.", NSFont.systemFont(ofSize: 64, weight: .regular) as CTFont, rgb(0x9aa1ad))
let tagInk = CTLineGetImageBounds(tagline, ctx)
let spacing: CGFloat = 90
let blockHeight = xHeight + spacing + tagInk.height
let baseline = (height + blockHeight) / 2 - xHeight
let left = (width - wordWidth) / 2

let backdrop = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "turn"
let centre = CGPoint(x: width / 2, y: height / 2)
switch backdrop {
case "glow":
    let glow = CGGradient(colorsSpace: space, colors: [rgb(0xa798d7, 0.16), rgb(0xa798d7, 0)] as CFArray, locations: [0, 1])!
    ctx.drawRadialGradient(glow, startCenter: centre, startRadius: 0, endCenter: centre, endRadius: 700, options: [])
case "turn":
    ctx.setStrokeColor(rgb(0xa798d7, 0.14))
    ctx.setLineWidth(4)
    ctx.addEllipse(in: CGRect(x: centre.x - 540, y: centre.y - 540, width: 1080, height: 1080))
    ctx.strokePath()
case "dots":
    ctx.setFillColor(rgb(0xa798d7, 0.10))
    for x in stride(from: CGFloat(40), to: width, by: 64) {
        for y in stride(from: CGFloat(32), to: height, by: 64) {
            let d = hypot(x - centre.x, (y - centre.y) * 2.5)
            if d > 820 { ctx.fillEllipse(in: CGRect(x: x - 4, y: y - 4, width: 8, height: 8)) }
        }
    }
default:
    break
}

ctx.textPosition = CGPoint(x: left - ink.minX, y: baseline - ink.minY)
CTLineDraw(tau, ctx)
ctx.textPosition = CGPoint(x: left + ink.width + gap, y: baseline)
CTLineDraw(rest, ctx)
ctx.textPosition = CGPoint(x: (width - tagInk.width) / 2 - tagInk.minX, y: baseline - spacing - tagInk.maxY)
CTLineDraw(tagline, ctx)

let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
