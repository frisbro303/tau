// Draws tau's icon: the mathematical tau, 𝜏, in pi's violet on a dark rounded square,
// as a 1024px PNG at the path given.
//   swift script/icon.swift icon.png
import AppKit
import CoreText

let size: CGFloat = 1024
let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "icon.png"
let space = CGColorSpace(name: CGColorSpace.sRGB)!
let ctx = CGContext(data: nil, width: Int(size), height: Int(size), bitsPerComponent: 8, bytesPerRow: 0, space: space,
                    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!

func rgb(_ hex: UInt32, _ a: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255, blue: CGFloat(hex & 0xff) / 255, alpha: a)
}

// The square, as macOS icons have it: inset, with rounded corners, a little lighter at the top.
let inset: CGFloat = 100
let rect = CGRect(x: inset, y: inset, width: size - 2 * inset, height: size - 2 * inset)
let square = CGPath(roundedRect: rect, cornerWidth: 185, cornerHeight: 185, transform: nil)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -12), blur: 28, color: rgb(0x000000, 0.45))
ctx.addPath(square)
ctx.setFillColor(rgb(0x21252c))
ctx.fillPath()
ctx.restoreGState()
ctx.saveGState()
ctx.addPath(square)
ctx.clip()
let gradient = CGGradient(colorsSpace: space, colors: [rgb(0x2c313a), rgb(0x1b1e24)] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: rect.maxY), end: CGPoint(x: 0, y: rect.minY), options: [])
ctx.restoreGState()

// 𝜏, from a math font, centred by its ink.
let font = CTFontCreateWithName(("STIX Two Math" as CFString), 640, nil)
let text = NSAttributedString(string: "\u{1D70F}", attributes: [
    NSAttributedString.Key(kCTFontAttributeName as String): font,
    NSAttributedString.Key(kCTForegroundColorAttributeName as String): rgb(0xa798d7),
])
let line = CTLineCreateWithAttributedString(text)
let ink = CTLineGetImageBounds(line, ctx)
ctx.textPosition = CGPoint(x: (size - ink.width) / 2 - ink.minX, y: (size - ink.height) / 2 - ink.minY)
CTLineDraw(line, ctx)

let image = ctx.makeImage()!
let rep = NSBitmapImageRep(cgImage: image)
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: out))
print("drew \(out)")
