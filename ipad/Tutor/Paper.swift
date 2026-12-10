import PencilKit
import SwiftUI
import UIKit

enum Paper {
    static let spacing: CGFloat = 48
    static let top: CGFloat = 16
    static let margin: CGFloat = 52
    static let linesPerPicture = 20
    static let color = UIColor(red: 0.984, green: 0.980, blue: 0.965, alpha: 1)
    static let rule = UIColor(red: 0.62, green: 0.74, blue: 0.86, alpha: 0.55)
    static let marginRule = UIColor(red: 0.85, green: 0.45, blue: 0.45, alpha: 0.45)
    static let number = UIColor(white: 0.55, alpha: 1)
    static let red = Color(red: 0.80, green: 0.10, blue: 0.10)
    static let ink = Color(red: 0.11, green: 0.11, blue: 0.12)
    static let paper = Color(uiColor: color)

    static func band(_ line: Int) -> CGRect {
        CGRect(x: 0, y: top + CGFloat(line - 1) * spacing, width: 0, height: spacing)
    }

    static func drawRules(in context: CGContext, width: CGFloat, from: Int, to: Int, origin: CGFloat) {
        context.setLineWidth(1)
        for line in from...to {
            let y = top + CGFloat(line) * spacing - origin
            context.setStrokeColor(rule.cgColor)
            context.move(to: CGPoint(x: 0, y: y))
            context.addLine(to: CGPoint(x: width, y: y))
            context.strokePath()
            let label = "\(line)" as NSString
            let attributes: [NSAttributedString.Key: Any] = [.font: UIFont.monospacedDigitSystemFont(ofSize: 13, weight: .regular), .foregroundColor: number]
            let size = label.size(withAttributes: attributes)
            label.draw(at: CGPoint(x: margin - 12 - size.width, y: y - spacing / 2 - size.height / 2), withAttributes: attributes)
        }
        context.setStrokeColor(marginRule.cgColor)
        context.move(to: CGPoint(x: margin, y: 0))
        context.addLine(to: CGPoint(x: margin, y: top + CGFloat(to) * spacing - origin + spacing))
        context.strokePath()
    }
}

final class RulingView: UIView {
    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = true
        backgroundColor = Paper.color
        isUserInteractionEnabled = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) { fatalError() }

    override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext() else { return }
        let lines = Int((bounds.height - Paper.top) / Paper.spacing)
        if lines >= 1 { Paper.drawRules(in: context, width: bounds.width, from: 1, to: lines, origin: 0) }
    }
}

final class PaperView: PKCanvasView {
    let ruling = RulingView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        overrideUserInterfaceStyle = .light
        alwaysBounceVertical = true
        showsVerticalScrollIndicator = true
        insertSubview(ruling, at: 0)
    }

    required init?(coder: NSCoder) { fatalError() }

    var reshown: (() -> Void)?

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { reshown?() }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let used = drawing.strokes.isEmpty ? 0 : drawing.bounds.maxY
        let height = max(bounds.height * 1.4, used + Paper.spacing * 8)
        let lines = ceil((height - Paper.top) / Paper.spacing)
        let size = CGSize(width: bounds.width, height: Paper.top + lines * Paper.spacing + 1)
        if contentSize != size { contentSize = size }
        if ruling.frame.size != size {
            ruling.frame = CGRect(origin: .zero, size: size)
            ruling.setNeedsDisplay()
        }
        sendSubviewToBack(ruling)
    }
}

struct Picture: Codable, Equatable {
    var file: String
    var lines: Int
    var first: Int
    var width: Double
}

@MainActor
final class CanvasModel: NSObject, ObservableObject, PKCanvasViewDelegate, UIPencilInteractionDelegate {
    let canvas = PaperView()
    @Published var empty = true
    @Published var erasing = false
    @Published var fingers = UserDefaults.standard.bool(forKey: "fingers")
    var changed: (() -> Void)?
    private var loading = false

    override init() {
        super.init()
        canvas.delegate = self
        canvas.drawingPolicy = fingers ? .anyInput : .pencilOnly
        let pencil = UIPencilInteraction()
        pencil.delegate = self
        canvas.addInteraction(pencil)
        canvas.reshown = { [weak self] in self?.redraw() }
        pen()
    }

    private func redraw() {
        loading = true
        let drawing = canvas.drawing
        canvas.drawing = PKDrawing()
        canvas.drawing = drawing
        canvas.setNeedsLayout()
        loading = false
    }

    func pen() {
        erasing = false
        canvas.tool = PKInkingTool(.pen, color: UIColor(red: 0.08, green: 0.08, blue: 0.10, alpha: 1), width: 2.6)
    }

    func eraser() {
        erasing = true
        canvas.tool = PKEraserTool(.vector)
    }

    func setFingers(_ on: Bool) {
        fingers = on
        UserDefaults.standard.set(on, forKey: "fingers")
        canvas.drawingPolicy = on ? .anyInput : .pencilOnly
    }

    func pencilInteractionDidTap(_ interaction: UIPencilInteraction) {
        erasing ? pen() : eraser()
    }

    func load(_ drawing: PKDrawing) {
        loading = true
        canvas.drawing = PKDrawing()
        canvas.drawing = drawing
        canvas.undoManager?.removeAllActions()
        canvas.setContentOffset(.zero, animated: false)
        empty = drawing.strokes.isEmpty
        canvas.setNeedsLayout()
        loading = false
        pen()
    }

    func clear() {
        canvas.drawing = PKDrawing()
        empty = true
    }

    func undo() { canvas.undoManager?.undo() }
    func redo() { canvas.undoManager?.redo() }

    func canvasViewDrawingDidChange(_ canvasView: PKCanvasView) {
        empty = canvas.drawing.strokes.isEmpty
        canvas.setNeedsLayout()
        if !loading { changed?() }
    }

    func pictures(prefix: String) -> [Picture] {
        let drawing = canvas.drawing
        guard !drawing.strokes.isEmpty else { return [] }
        let width = max(canvas.bounds.width, 320)
        let lines = max(1, Int(ceil((drawing.bounds.maxY - Paper.top) / Paper.spacing)))
        let scale = min(1.6, 1400 / width)
        var out: [Picture] = []
        var start = 0
        var n = 0
        while start < lines {
            let count = min(Paper.linesPerPicture, lines - start)
            let origin = Paper.top + CGFloat(start) * Paper.spacing
            let rect = CGRect(x: 0, y: origin, width: width, height: CGFloat(count) * Paper.spacing + 4)
            var ink = UIImage()
            UITraitCollection(userInterfaceStyle: .light).performAsCurrent {
                ink = drawing.image(from: rect, scale: scale)
            }
            let format = UIGraphicsImageRendererFormat()
            format.scale = scale
            format.opaque = true
            let image = UIGraphicsImageRenderer(size: rect.size, format: format).image { context in
                UIColor.white.setFill()
                context.fill(CGRect(origin: .zero, size: rect.size))
                Paper.drawRules(in: context.cgContext, width: width, from: start + 1, to: start + count, origin: origin)
                ink.draw(in: CGRect(origin: .zero, size: rect.size))
            }
            let file = "\(prefix)-\(n).png"
            if let png = image.pngData() {
                try? png.write(to: Store.work.appendingPathComponent(file))
                out.append(Picture(file: file, lines: count, first: start + 1, width: width))
            }
            start += count
            n += 1
        }
        return out
    }
}

#if DEBUG
extension CanvasModel {
    func demo() {
        var strokes: [PKStroke] = []
        let ink = PKInk(.pen, color: .black)
        for line in 1...3 {
            let base = Paper.top + CGFloat(line) * Paper.spacing - 12
            var points: [PKStrokePoint] = []
            for i in 0..<120 {
                let x = Paper.margin + 20 + CGFloat(i) * 4
                let y = base - 14 - 10 * sin(CGFloat(i) / 3)
                points.append(PKStrokePoint(location: CGPoint(x: x, y: y), timeOffset: Double(i) / 100, size: CGSize(width: 2.6, height: 2.6), opacity: 1, force: 1, azimuth: 0, altitude: .pi / 2))
            }
            strokes.append(PKStroke(ink: ink, path: PKStrokePath(controlPoints: points, creationDate: Date())))
        }
        canvas.drawing = PKDrawing(strokes: strokes)
        empty = false
        _ = pictures(prefix: "demo")
    }
}
#endif

struct PaperCanvas: UIViewRepresentable {
    let model: CanvasModel

    func makeUIView(context: Context) -> PaperView { model.canvas }
    func updateUIView(_ view: PaperView, context: Context) {}
}

struct MarkedPicture: View {
    let picture: Picture
    let marks: [Mark]

    static func plain(_ typst: String) -> String {
        typst.replacingOccurrences(of: "\\/", with: "/").replacingOccurrences(of: "$", with: "").replacingOccurrences(of: "\\", with: "")
    }

    var body: some View {
        let image = UIImage(contentsOfFile: Store.work.appendingPathComponent(picture.file).path)
        GeometryReader { geo in
            let k = geo.size.width / picture.width
            ZStack(alignment: .topLeading) {
                if let image {
                    Image(uiImage: image).resizable().frame(width: geo.size.width, height: geo.size.height)
                }
                ForEach(Array(marks.enumerated()), id: \.offset) { _, mark in
                    if mark.line >= picture.first && mark.line < picture.first + picture.lines {
                        let y = (CGFloat(mark.line - picture.first) + 0.5) * Paper.spacing * k
                        Text(mark.ok ? "✓" : "✗")
                            .font(.system(size: 26 * k, weight: .bold))
                            .foregroundStyle(Paper.red)
                            .position(x: 15 * k, y: y)
                        if !mark.note.isEmpty {
                            Text(MarkedPicture.plain(mark.note))
                                .font(.custom("Bradley Hand", size: max(15, 17 * k)))
                                .foregroundStyle(Paper.red)
                                .padding(.horizontal, 6)
                                .background(Color.white.opacity(0.8))
                                .frame(maxWidth: geo.size.width * 0.38, alignment: .trailing)
                                .position(x: geo.size.width * 0.80, y: y)
                        }
                    }
                }
            }
        }
        .aspectRatio(picture.width / (Double(picture.lines) * Paper.spacing + 4), contentMode: .fit)
        .overlay(Rectangle().stroke(Color.black.opacity(0.08)))
    }
}
