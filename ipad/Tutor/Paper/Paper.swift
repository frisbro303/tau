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
    let printed = UIImageView()

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        overrideUserInterfaceStyle = .light
        alwaysBounceVertical = true
        showsVerticalScrollIndicator = true
        insertSubview(ruling, at: 0)
        printed.isUserInteractionEnabled = false
        insertSubview(printed, aboveSubview: ruling)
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
        insertSubview(printed, aboveSubview: ruling)
    }
}

struct PaperCanvas: UIViewRepresentable {
    let model: CanvasModel

    func makeUIView(context: Context) -> PaperView { model.canvas }
    func updateUIView(_ view: PaperView, context: Context) {}
}
