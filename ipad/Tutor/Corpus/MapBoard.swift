import SwiftUI

struct MapInk: @unchecked Sendable {
    let areas: [MapArea]
    let dots: [MapDot]
    let minX: CGFloat
    let minY: CGFloat
    let size: CGSize
    let colors: [Shade: CGColor]
    let depths: [Int]
    let typical: [CGFloat]

    init(_ map: CorpusMap) {
        let margin: CGFloat = 30
        let boxes = map.areas.map { CGRect(x: $0.x - $0.r, y: $0.y - $0.r, width: 2 * $0.r, height: 2 * $0.r) } + map.dots.map { CGRect(x: $0.x - 8, y: $0.y - 8, width: 16, height: 16) }
        let all = boxes.dropFirst().reduce(boxes.first ?? CGRect(x: 0, y: 0, width: 100, height: 100)) { $0.union($1) }.insetBy(dx: -margin, dy: -margin)
        areas = map.areas.sorted { $0.level < $1.level }
        dots = map.dots
        minX = all.minX
        minY = all.minY
        size = all.size
        var colors: [Shade: CGColor] = [:]
        for shade in [Shade.remembered, .fading, .slipping, .next, .later] { colors[shade] = UIColor(shade.color).cgColor }
        self.colors = colors
        let areas = self.areas
        let groups = areas.filter { $0.level == 0 }
        var depthOf: [String: Int] = [:]
        for area in areas where area.level == 1 {
            depthOf[area.key] = groups.contains { hypot($0.x - area.x, $0.y - area.y) + area.r <= $0.r + 1 } ? 1 : 0
        }
        let depths = areas.map { area -> Int in
            switch area.level {
            case 0: return 0
            case 1: return depthOf[area.key] ?? 0
            default: return (depthOf["c:\(area.folder ?? "")"] ?? 0) + 1
            }
        }
        self.depths = depths
        typical = (0...(depths.max() ?? 0)).map { depth in
            let radii = zip(areas, depths).filter { $0.1 == depth }.map { $0.0.r }.sorted()
            return radii.isEmpty ? 0 : radii[radii.count / 2]
        }
    }

    func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x - minX, y: y - minY) }
}

final class MapTiles: UIView {
    override class var layerClass: AnyClass { FastTiledLayer.self }
    var ink: MapInk?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        let tiled = layer as! CATiledLayer
        tiled.levelsOfDetail = 9
        tiled.levelsOfDetailBias = 6
        tiled.tileSize = CGSize(width: 512, height: 512)
    }

    required init?(coder: NSCoder) { fatalError() }

    override func draw(_ rect: CGRect) {
        guard let ink, let context = UIGraphicsGetCurrentContext() else { return }
        let k = max(context.ctm.a / max(contentScaleFactor, 1), 0.01)
        let pixel = 1 / k
        for area in ink.areas {
            let c = ink.point(area.x, area.y)
            let box = CGRect(x: c.x - area.r, y: c.y - area.r, width: 2 * area.r, height: 2 * area.r)
            guard box.insetBy(dx: -2, dy: -2).intersects(rect) else { continue }
            if area.level == 0 {
                context.setFillColor(UIColor.black.withAlphaComponent(0.025).cgColor)
                context.fillEllipse(in: box)
            }
            context.setStrokeColor(UIColor.black.withAlphaComponent(area.level == 2 ? 0.13 : 0.22).cgColor)
            context.setLineWidth((area.level == 2 ? 0.8 : 1.2) * pixel)
            context.strokeEllipse(in: box)
        }
        for dot in ink.dots {
            let c = ink.point(dot.x, dot.y)
            let r = max(dot.r, 2 * pixel)
            let box = CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r)
            guard box.insetBy(dx: -2, dy: -2).intersects(rect), let color = ink.colors[dot.shade] else { continue }
            if dot.shade.hollow {
                let width = max(pixel, r * 0.3)
                context.setStrokeColor(color)
                context.setLineWidth(width)
                context.strokeEllipse(in: box.insetBy(dx: width / 2, dy: width / 2))
            } else {
                context.setFillColor(color)
                context.fillEllipse(in: box)
            }
        }
    }
}

final class FastTiledLayer: CATiledLayer {
    override class func fadeDuration() -> CFTimeInterval { 0.08 }
}

final class MapLabels: UIView {
    weak var board: MapBoard?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        isUserInteractionEnabled = false
        contentMode = .redraw
    }

    required init?(coder: NSCoder) { fatalError() }

    override func draw(_ rect: CGRect) {
        guard let board, let ink = board.ink, let context = UIGraphicsGetCurrentContext() else { return }
        let k = board.scroll.zoomScale
        let paper = UIColor(Paper.paper).withAlphaComponent(0.94)
        let ink_ = UIColor(Paper.ink)
        if let key = board.pick.area, let area = ink.areas.first(where: { $0.key == key }) {
            let c = board.screen(area.x, area.y)
            let r = area.r * k
            context.setStrokeColor(UIColor(Shade.next.color).cgColor)
            context.setLineWidth(2)
            context.strokeEllipse(in: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r))
        }
        if let dot = board.pick.dot {
            let c = board.screen(dot.x, dot.y)
            let r = max(dot.r * k, 2) + 4
            context.setStrokeColor(ink_.cgColor)
            context.setLineWidth(1.5)
            context.strokeEllipse(in: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r))
        }
        if k > 3.2 {
            let style = NSMutableParagraphStyle()
            style.alignment = .center
            let attributes: [NSAttributedString.Key: Any] = [.font: UIFont.systemFont(ofSize: 10), .foregroundColor: UIColor.secondaryLabel, .paragraphStyle: style]
            for dot in ink.dots {
                let c = board.screen(dot.x, dot.y)
                guard bounds.insetBy(dx: -60, dy: -20).contains(c) else { continue }
                let r = max(dot.r * k, 2)
                (dot.name as NSString).draw(in: CGRect(x: c.x - 60, y: c.y + r + 3, width: 120, height: 28), withAttributes: attributes)
            }
        }
        let shown = ink.typical.lastIndex { $0 * k >= MapLabels.room } ?? 0
        for (area, depth) in zip(ink.areas, ink.depths) where depth <= shown {
            let c = board.screen(area.x, area.y)
            let r = area.r * k
            guard c.x + r > -100, c.x - r < bounds.width + 100, c.y + r > -40, c.y - r < bounds.height + 40 else { continue }
            let font: UIFont
            switch depth {
            case 0: font = UIFont(descriptor: UIFont.systemFont(ofSize: 15, weight: .semibold).fontDescriptor.withDesign(.serif) ?? UIFont.systemFont(ofSize: 15).fontDescriptor, size: 15)
            case 1: font = UIFont(descriptor: UIFont.systemFont(ofSize: 13, weight: .semibold).fontDescriptor.withDesign(.serif) ?? UIFont.systemFont(ofSize: 13).fontDescriptor, size: 13)
            default: font = UIFont.systemFont(ofSize: 11.5)
            }
            let style = NSMutableParagraphStyle()
            style.alignment = .center
            style.lineBreakMode = .byWordWrapping
            let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: area.level == 2 ? UIColor.secondaryLabel : ink_, .paragraphStyle: style]
            let width = min(max(r * 1.9, 120), 240)
            let text = area.name as NSString
            let measured = text.boundingRect(with: CGSize(width: width, height: 54), options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine], attributes: attributes, context: nil).integral
            var box = CGRect(x: c.x - measured.width / 2, y: c.y - r - measured.height + 4, width: measured.width, height: min(measured.height, 54))
            box.origin.x = min(max(box.origin.x, 6), bounds.width - box.width - 6)
            box.origin.y = max(box.origin.y, 4)
            context.setFillColor(paper.cgColor)
            context.addPath(UIBezierPath(roundedRect: box.insetBy(dx: -6, dy: -2), cornerRadius: 6).cgPath)
            context.fillPath()
            text.draw(with: box, options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine], attributes: attributes, context: nil)
        }
    }

    static let room: CGFloat = 46
}

final class MapBoard: NSObject, UIScrollViewDelegate {
    let root = UIView()
    let scroll = UIScrollView()
    let tiles = MapTiles()
    let labels = MapLabels()
    var ink: MapInk?
    var pick = MapPick()
    var changed: ((MapPick) -> Void)?
    var held: ((String, CGPoint) -> Void)?
    var lesson: ((String, String) -> String?)?
    private var signature = ""
    private var fitted = CGSize.zero
    private var link: CADisplayLink?
    private var flight: (from: (CGFloat, CGPoint), to: (CGFloat, CGPoint), start: CFTimeInterval)?
    static let flightTime: CFTimeInterval = 0.4
    static let deepest: CGFloat = 40

    override init() {
        super.init()
        root.backgroundColor = .clear
        scroll.delegate = self
        scroll.showsVerticalScrollIndicator = false
        scroll.showsHorizontalScrollIndicator = false
        scroll.decelerationRate = .normal
        scroll.contentInsetAdjustmentBehavior = .never
        scroll.bouncesZoom = true
        scroll.backgroundColor = .clear
        scroll.addSubview(tiles)
        root.addSubview(scroll)
        root.addSubview(labels)
        labels.board = self
        scroll.translatesAutoresizingMaskIntoConstraints = false
        labels.translatesAutoresizingMaskIntoConstraints = false
        for view in [scroll, labels] {
            NSLayoutConstraint.activate([
                view.leadingAnchor.constraint(equalTo: root.leadingAnchor), view.trailingAnchor.constraint(equalTo: root.trailingAnchor),
                view.topAnchor.constraint(equalTo: root.topAnchor), view.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            ])
        }
        let double = UITapGestureRecognizer(target: self, action: #selector(doubleTapped))
        double.numberOfTapsRequired = 2
        let single = UITapGestureRecognizer(target: self, action: #selector(tapped(_:)))
        scroll.addGestureRecognizer(double)
        scroll.addGestureRecognizer(single)
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(pressed(_:)))
        scroll.addGestureRecognizer(hold)
        let watcher = LayoutWatcher()
        watcher.laidOut = { [weak self] in self?.layout() }
        watcher.isUserInteractionEnabled = false
        watcher.frame = root.bounds
        watcher.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        root.insertSubview(watcher, at: 0)
        #if DEBUG
        NotificationCenter.default.addObserver(forName: .init("mapTap"), object: nil, queue: .main) { [weak self] note in
            guard let self, let at = note.object as? CGPoint else { return }
            MainActor.assumeIsolated { self.tap(CGPoint(x: at.x * self.root.bounds.width, y: at.y * self.root.bounds.height)) }
        }
        #endif
    }

    func set(_ map: CorpusMap) {
        let signature = "\(map.areas.count)|" + map.dots.map { "\($0.x),\($0.y),\($0.r),\($0.shade)" }.joined(separator: ";")
        guard signature != self.signature else { return }
        let first = self.signature.isEmpty
        self.signature = signature
        let ink = MapInk(map)
        let sameSize = self.ink?.size == ink.size
        self.ink = ink
        tiles.ink = ink
        if !sameSize || first {
            let scale = scroll.zoomScale
            scroll.zoomScale = 1
            tiles.frame = CGRect(origin: .zero, size: ink.size)
            scroll.contentSize = ink.size
            scroll.zoomScale = scale
            fitted = .zero
            layout()
        }
        tiles.layer.contents = nil
        tiles.setNeedsDisplay()
        if let key = pick.area, !ink.areas.contains(where: { $0.key == key }) { select(MapPick()) }
        labels.setNeedsDisplay()
    }

    var fit: CGFloat {
        guard let ink, scroll.bounds.width > 10 else { return 1 }
        return min((scroll.bounds.width - 40) / ink.size.width, (scroll.bounds.height - 90) / ink.size.height)
    }

    func layout() {
        guard ink != nil, scroll.bounds.width > 10 else { return }
        let size = scroll.bounds.size
        scroll.minimumZoomScale = fit * 0.9
        scroll.maximumZoomScale = MapBoard.deepest
        if fitted != size {
            let wasFitted = fitted == .zero || abs(scroll.zoomScale - fit) < 0.01
            fitted = size
            if wasFitted { scroll.zoomScale = fit }
        }
        center()
        labels.setNeedsDisplay()
    }

    func center() {
        let content = CGSize(width: (ink?.size.width ?? 0) * scroll.zoomScale, height: (ink?.size.height ?? 0) * scroll.zoomScale)
        let x = max((scroll.bounds.width - content.width) / 2, 0)
        let y = max((scroll.bounds.height - content.height) / 2, 0)
        let bottom: CGFloat = 70
        scroll.contentInset = UIEdgeInsets(top: y, left: x, bottom: y + bottom, right: x)
    }

    func screen(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
        guard let ink else { return .zero }
        let p = ink.point(x, y)
        return CGPoint(x: p.x * scroll.zoomScale - scroll.contentOffset.x, y: p.y * scroll.zoomScale - scroll.contentOffset.y)
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { tiles }

    func scrollViewDidZoom(_ scrollView: UIScrollView) {
        center()
        labels.setNeedsDisplay()
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        labels.setNeedsDisplay()
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        land()
    }

    func scrollViewWillBeginZooming(_ scrollView: UIScrollView, with view: UIView?) {
        land()
    }

    private func select(_ new: MapPick) {
        pick = new
        changed?(new)
        labels.setNeedsDisplay()
    }

    @objc func doubleTapped() {
        select(MapPick())
        guard let ink else { return }
        fly(to: fit, center: CGPoint(x: ink.size.width / 2, y: ink.size.height / 2))
    }

    @objc func pressed(_ recognizer: UILongPressGestureRecognizer) {
        guard recognizer.state == .began, let ink else { return }
        let point = recognizer.location(in: root)
        let at = root.convert(point, to: tiles)
        let x = at.x + ink.minX
        let y = at.y + ink.minY
        guard let course = ink.areas.first(where: { $0.level == 1 && hypot($0.x - x, $0.y - y) <= $0.r }), let folder = course.folder else { return }
        held?(folder, point)
    }

    @objc func tapped(_ recognizer: UITapGestureRecognizer) {
        tap(recognizer.location(in: root))
    }

    func tap(_ point: CGPoint) {
        guard let ink else { return }
        let at = root.convert(point, to: tiles)
        let x = at.x + ink.minX
        let y = at.y + ink.minY
        let k = scroll.zoomScale
        if k * CorpusMap.spacing > 22, let hit = ink.dots.min(by: { hypot($0.x - x, $0.y - y) < hypot($1.x - x, $1.y - y) }), hypot(hit.x - x, hit.y - y) * k < max(hit.r * k, 2) + min(12, k * CorpusMap.spacing / 2) {
            let lesson = lesson?(hit.folder, hit.concept) ?? ""
            select(MapPick(area: "s:\(hit.folder)|\(lesson)", dot: hit))
            return
        }
        let containing = ink.areas.filter { hypot($0.x - x, $0.y - y) <= $0.r }.sorted { $0.level > $1.level }
        let current = ink.areas.first { $0.key == pick.area }
        let chosen: MapArea?
        if let current, containing.contains(where: { $0.key == current.key }) {
            chosen = containing.first { $0.level == current.level + 1 } ?? containing.first
        } else {
            chosen = containing.last
        }
        guard let chosen else {
            doubleTapped()
            return
        }
        select(MapPick(area: chosen.key))
        let box = CGSize(width: 2 * chosen.r, height: 2 * chosen.r)
        let room = CGSize(width: scroll.bounds.width, height: scroll.bounds.height - 70)
        let scale = min(min(room.width / box.width, room.height / box.height) * 0.92, max(fit, 5))
        let c = ink.point(chosen.x, chosen.y)
        fly(to: scale, center: CGPoint(x: c.x, y: c.y + 35 / scale))
    }

    private var visibleCenter: CGPoint {
        let k = scroll.zoomScale
        return CGPoint(x: (scroll.contentOffset.x + scroll.bounds.width / 2) / k, y: (scroll.contentOffset.y + scroll.bounds.height / 2) / k)
    }

    private func place(_ scale: CGFloat, _ c: CGPoint) {
        scroll.zoomScale = scale
        center()
        let inset = scroll.contentInset
        var offset = CGPoint(x: c.x * scale - scroll.bounds.width / 2, y: c.y * scale - scroll.bounds.height / 2)
        let content = scroll.contentSize
        offset.x = min(max(offset.x, -inset.left), max(content.width - scroll.bounds.width + inset.right, -inset.left))
        offset.y = min(max(offset.y, -inset.top), max(content.height - scroll.bounds.height + inset.bottom, -inset.top))
        scroll.contentOffset = offset
        labels.setNeedsDisplay()
    }

    func fly(to scale: CGFloat, center c: CGPoint) {
        flight = ((scroll.zoomScale, visibleCenter), (scale, c), CACurrentMediaTime())
        if link == nil {
            let link = CADisplayLink(target: self, selector: #selector(frame))
            link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
            link.add(to: .main, forMode: .common)
            self.link = link
        }
    }

    private func land() {
        flight = nil
        link?.invalidate()
        link = nil
    }

    @objc private func frame() {
        guard let flight else { return land() }
        let t = min((CACurrentMediaTime() - flight.start) / MapBoard.flightTime, 1)
        let e = CGFloat(t < 0.5 ? 4 * t * t * t : 1 - pow(-2 * t + 2, 3) / 2)
        let scale = exp(log(flight.from.0) + (log(flight.to.0) - log(flight.from.0)) * e)
        let c = CGPoint(x: flight.from.1.x + (flight.to.1.x - flight.from.1.x) * e, y: flight.from.1.y + (flight.to.1.y - flight.from.1.y) * e)
        place(scale, c)
        if t >= 1 { land() }
    }
}

final class LayoutWatcher: UIView {
    var laidOut: (() -> Void)?

    override func layoutSubviews() {
        super.layoutSubviews()
        DispatchQueue.main.async { [weak self] in self?.laidOut?() }
    }
}
