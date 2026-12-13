import PencilKit
import SwiftUI
import UIKit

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
    @Published var printedLines = 0
    var changed: (() -> Void)?
    private var loading = false
    private var printing = ""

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

    func unprint() {
        printing = ""
        printedLines = 0
        canvas.printed.image = nil
        canvas.printed.frame = .zero
    }

    func print(_ source: String, root: String) async {
        printing = source
        let width = canvas.bounds.width > 200 ? canvas.bounds.width : UIScreen.main.bounds.width
        guard case .page(let page) = await Typeset.render(source, root: root, width: width - Paper.margin - 48, size: 18), printing == source else { return }
        let lines = max(1, Int(ceil((page.height + 16) / Paper.spacing)))
        let size = CGSize(width: width - Paper.margin - 1, height: CGFloat(lines) * Paper.spacing - 1)
        let format = UIGraphicsImageRendererFormat()
        format.opaque = true
        let block = UIGraphicsImageRenderer(size: size, format: format).image { context in
            Paper.color.setFill()
            context.fill(CGRect(origin: .zero, size: size))
            page.image.draw(in: CGRect(x: 16, y: 8, width: page.width, height: page.height))
        }
        canvas.printed.image = block
        canvas.printed.frame = CGRect(origin: CGPoint(x: Paper.margin + 1, y: Paper.top), size: size)
        printedLines = lines
        canvas.setNeedsLayout()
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
        let lines = max(1, printedLines, Int(ceil((drawing.bounds.maxY - Paper.top) / Paper.spacing)))
        let block = canvas.printed.image
        let blockFrame = canvas.printed.frame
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
                block?.draw(in: blockFrame.offsetBy(dx: 0, dy: -origin))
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
