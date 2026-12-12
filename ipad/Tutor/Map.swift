import SwiftUI

enum Shade {
    case remembered, fading, slipping, next, later

    var color: Color {
        switch self {
        case .remembered: return Color(red: 0.18, green: 0.56, blue: 0.33)
        case .fading: return Color(red: 0.85, green: 0.55, blue: 0.12)
        case .slipping: return Color(red: 0.80, green: 0.18, blue: 0.16)
        case .next: return Color(red: 0.16, green: 0.36, blue: 0.69)
        case .later: return Color(white: 0.62)
        }
    }

    var hollow: Bool { self == .next || self == .later }
}

struct MapArea {
    let x: CGFloat
    let y: CGFloat
    let r: CGFloat
    let name: String
    let level: Int
    let key: String
    let folder: String?
    let lesson: String?
}

struct MapDot {
    let x: CGFloat
    let y: CGFloat
    let r: CGFloat
    let shade: Shade
    let name: String
    let folder: String
    let concept: String
}

struct CorpusMap {
    var areas: [MapArea] = []
    var dots: [MapDot] = []

    var tally: [Shade: Int] {
        var out: [Shade: Int] = [:]
        for dot in dots { out[dot.shade, default: 0] += 1 }
        return out
    }

    static let spacing: CGFloat = 15
    static let gap: CGFloat = 14

    static func pack(_ radii: [CGFloat], _ links: [(Int, Int, CGFloat)]) -> [(CGFloat, CGFloat)] {
        let n = radii.count
        if n < 2 { return Array(repeating: (0, 0), count: n) }
        let mean = radii.reduce(0, +) / CGFloat(n)
        let golden = CGFloat.pi * (3 - sqrt(5))
        var at: [(CGFloat, CGFloat)] = (0..<n).map { i in
            let r = 2.2 * mean * sqrt(CGFloat(i) + 0.5)
            return (r * cos(CGFloat(i) * golden), r * sin(CGFloat(i) * golden))
        }
        let rounds = 400
        for round in 0..<rounds {
            let heat = 1 - CGFloat(round) / CGFloat(rounds)
            var push = Array(repeating: (CGFloat(0), CGFloat(0)), count: n)
            for (a, b, weight) in links where a != b && a < n && b < n {
                let (dx, dy) = (at[b].0 - at[a].0, at[b].1 - at[a].1)
                let d = max(sqrt(dx * dx + dy * dy), 1e-3)
                let f = 0.08 * weight * (d - (radii[a] + radii[b] + gap)) / d
                push[a].0 += f * dx; push[a].1 += f * dy
                push[b].0 -= f * dx; push[b].1 -= f * dy
            }
            let cx = at.map(\.0).reduce(0, +) / CGFloat(n)
            let cy = at.map(\.1).reduce(0, +) / CGFloat(n)
            for i in 0..<n {
                push[i].0 += 0.01 * (cx - at[i].0)
                push[i].1 += 0.01 * (cy - at[i].1)
                for j in 0..<n where i != j {
                    let (dx, dy) = (at[i].0 - at[j].0, at[i].1 - at[j].1)
                    let d = max(sqrt(dx * dx + dy * dy), 1e-3)
                    let room = radii[i] + radii[j] + gap
                    let f = d < room ? 0.5 * (room - d) / d : 0.6 * mean * mean / (d * d * d)
                    push[i].0 += f * dx; push[i].1 += f * dy
                }
            }
            let cap = mean * (0.05 + heat)
            for i in 0..<n {
                let len = sqrt(push[i].0 * push[i].0 + push[i].1 * push[i].1)
                let scale = len > cap ? cap / len : 1
                at[i].0 += push[i].0 * scale; at[i].1 += push[i].1 * scale
            }
        }
        for _ in 0..<200 {
            var moved = false
            for i in 0..<n {
                for j in (i + 1)..<n {
                    let (dx, dy) = (at[j].0 - at[i].0, at[j].1 - at[i].1)
                    let d = max(sqrt(dx * dx + dy * dy), 1e-3)
                    let room = radii[i] + radii[j] + gap * 0.5
                    if d < room {
                        let f = 0.5 * (room - d) / d
                        at[i].0 -= f * dx; at[i].1 -= f * dy
                        at[j].0 += f * dx; at[j].1 += f * dy
                        moved = true
                    }
                }
            }
            if !moved { break }
        }
        return at
    }

    static func sunflower(_ n: Int) -> ([(CGFloat, CGFloat)], CGFloat) {
        let golden = CGFloat.pi * (3 - sqrt(5))
        let spots: [(CGFloat, CGFloat)] = (0..<n).map { k in
            if n == 1 { return (0, 0) }
            let r = spacing * sqrt(CGFloat(k) + 0.6)
            let angle = CGFloat(k) * golden - .pi / 2
            return (r * cos(angle), r * sin(angle))
        }
        return (spots, n == 1 ? 10 : spacing * sqrt(CGFloat(n) - 0.4) + 10)
    }

    static func enclosing(_ spots: [(CGFloat, CGFloat, CGFloat)]) -> (CGFloat, CGFloat, CGFloat) {
        let n = CGFloat(max(spots.count, 1))
        let cx = spots.map(\.0).reduce(0, +) / n
        let cy = spots.map(\.1).reduce(0, +) / n
        let r = spots.map { sqrt(pow($0.0 - cx, 2) + pow($0.1 - cy, 2)) + $0.2 }.max() ?? 0
        return (cx, cy, r)
    }

    static func rows(_ radii: [CGFloat]) -> [(CGFloat, CGFloat)] {
        let across = max(Int(ceil(sqrt(CGFloat(radii.count)))), 1)
        var placed: [(CGFloat, CGFloat)] = []
        var top: CGFloat = 0
        for start in stride(from: 0, to: radii.count, by: across) {
            let row = Array(radii[start..<min(start + across, radii.count)])
            let width = row.map { 2 * $0 }.reduce(0, +) + gap * 2 * CGFloat(row.count - 1)
            let tall = row.max() ?? 0
            var x = -width / 2
            for r in row {
                placed.append((x + r, top + tall))
                x += 2 * r + gap * 2
            }
            top += 2 * tall + gap * 2
        }
        return placed
    }

    static func shade(_ course: Course, _ members: [Course], _ at: Int, _ index: Int, _ today: Int64) -> (CGFloat, Shade) {
        let concept = course.concepts[index]
        if let state = course.states[concept.id] {
            let recall = Fsrs().retrievability(Double(today - state.lastDay), state.memory.stability)
            let size = 4 + 3 * min(log(1 + max(state.memory.stability, 0)) / log(121), 1)
            let shade: Shade = recall >= 0.88 ? .remembered : recall >= 0.7 ? .fading : .slipping
            return (CGFloat(size), shade)
        }
        let before = index == 0 || course.seen(course.concepts[index - 1])
        let needs = concept.needs.compactMap { Corpus.resolve(members, at, $0) }.allSatisfy { members[$0.0].seen(members[$0.0].concepts[$0.1]) }
        return before && needs ? (4.5, .next) : (3.5, .later)
    }

    static func build(_ courses: [Course], today: Int64) -> CorpusMap {
        var map = CorpusMap()
        typealias Laid = (spots: [(CGFloat, CGFloat)], named: [(CGFloat, CGFloat, CGFloat, String, String)], r: CGFloat, owner: [Int], index: [Int: Int])
        var laid: [Laid] = []
        for course in courses {
            var slides: [(String, String, [Int])] = []
            for (i, concept) in course.concepts.enumerated() {
                if let last = slides.indices.last, slides[last].0 == concept.lesson { slides[last].2.append(i) } else { slides.append((concept.lesson, concept.heading, [i])) }
            }
            let shapes = slides.map { sunflower($0.2.count) }
            let radii = shapes.map(\.1)
            var slideOf: [Int: Int] = [:]
            for (s, slide) in slides.enumerated() { for i in slide.2 { slideOf[i] = s } }
            var links: [(Int, Int, CGFloat)] = slides.count > 1 ? (1..<slides.count).map { ($0 - 1, $0, 1) } : []
            let members = Corpus.members(courses, course.map)
            let me = members.firstIndex { $0.folder == course.folder } ?? 0
            for (i, concept) in course.concepts.enumerated() {
                for need in concept.needs {
                    if let (c, j) = Corpus.resolve(members, me, need), c == me, let a = slideOf[j], let b = slideOf[i], a != b { links.append((a, b, 0.6)) }
                }
            }
            let placed = pack(radii, links)
            var spots: [(CGFloat, CGFloat)] = []
            var named: [(CGFloat, CGFloat, CGFloat, String, String)] = []
            var owner = Array(repeating: 0, count: course.concepts.count)
            var index: [Int: Int] = [:]
            for (s, slide) in slides.enumerated() {
                let (cx, cy) = placed[s]
                for (k, i) in slide.2.enumerated() {
                    owner[i] = s
                    spots.append((cx + shapes[s].0[k].0, cy + shapes[s].0[k].1))
                    index[i] = spots.count - 1
                }
                named.append((cx, cy, radii[s], slide.1, slide.0))
            }
            let (_, _, r) = enclosing(zip(placed, radii).map { ($0.0, $0.1, $1) })
            laid.append((spots, named, r + 16, owner, index))
        }
        var units: [(String, [Int])] = []
        for (at, course) in courses.enumerated() {
            let group = course.outline.group
            if let last = units.indices.last, !group.isEmpty, units[last].0 == group { units[last].1.append(at) } else { units.append((group, [at])) }
        }
        var inner: [[(CGFloat, CGFloat)]] = []
        var sizes: [CGFloat] = []
        for (group, list) in units {
            if group.isEmpty {
                inner.append([(0, 0)])
                sizes.append(laid[list[0]].r)
                continue
            }
            let rs = list.map { laid[$0].r }
            let placed = rows(rs)
            let circles = zip(placed, rs).map { ($0.0, $0.1, $1) }
            let x0 = circles.map { $0.0 - $0.2 }.min() ?? 0, x1 = circles.map { $0.0 + $0.2 }.max() ?? 0
            let y0 = circles.map { $0.1 - $0.2 }.min() ?? 0, y1 = circles.map { $0.1 + $0.2 }.max() ?? 0
            let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2)
            let r = circles.map { sqrt(pow($0.0 - cx, 2) + pow($0.1 - cy, 2)) + $0.2 }.max() ?? 0
            inner.append(placed.map { ($0.0 - cx, $0.1 - cy) })
            sizes.append(r + 28)
        }
        let centres = rows(sizes)
        var placed = Array(repeating: (CGFloat(0), CGFloat(0)), count: courses.count)
        for (u, (group, list)) in units.enumerated() {
            if !group.isEmpty {
                map.areas.append(MapArea(x: centres[u].0, y: centres[u].1, r: sizes[u], name: group, level: 0, key: "g:\(group)", folder: nil, lesson: nil))
            }
            for (k, at) in list.enumerated() { placed[at] = (centres[u].0 + inner[u][k].0, centres[u].1 + inner[u][k].1) }
        }
        for (at, course) in courses.enumerated() {
            let l = laid[at]
            let (cx, cy, _) = enclosing(l.spots.map { ($0.0, $0.1, 0) })
            let (ox, oy) = (placed[at].0 - cx, placed[at].1 - cy)
            map.areas.append(MapArea(x: placed[at].0, y: placed[at].1, r: l.r, name: course.outline.title, level: 1, key: "c:\(course.folder)", folder: course.folder, lesson: nil))
            for (x, y, r, title, lesson) in l.named {
                map.areas.append(MapArea(x: x + ox, y: y + oy, r: r, name: title, level: 2, key: "s:\(course.folder)|\(lesson)", folder: course.folder, lesson: lesson))
            }
            let members = Corpus.members(courses, course.map)
            let me = members.firstIndex { $0.folder == course.folder } ?? 0
            for (i, concept) in course.concepts.enumerated() {
                guard let spot = l.index[i] else { continue }
                let (r, shade) = shade(course, members, me, i, today)
                map.dots.append(MapDot(x: l.spots[spot].0 + ox, y: l.spots[spot].1 + oy, r: r, shade: shade, name: concept.title, folder: course.folder, concept: concept.id))
            }
        }
        return map
    }
}

struct MapPick: Equatable {
    var area: String?
    var dot: MapDot?

    static func == (a: MapPick, b: MapPick) -> Bool {
        a.area == b.area && a.dot?.folder == b.dot?.folder && a.dot?.concept == b.dot?.concept
    }
}

struct MapView: View {
    @EnvironmentObject var tutor: Tutor
    let map: CorpusMap
    @State private var pick = MapPick()

    var body: some View {
        ZStack(alignment: .bottom) {
            MapScroll(map: map, pick: $pick, lesson: { folder, concept in tutor.course(folder)?.concept(concept)?.1.lesson })
            bar
        }
        .background(Color.white.opacity(0.45), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color.black.opacity(0.07)))
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    func scope(_ area: MapArea?) -> Scope {
        guard let area else { return .all }
        switch area.level {
        case 0: return .group(area.name)
        case 1: return area.folder.map { .course($0) } ?? .all
        default:
            if let folder = area.folder, let lesson = area.lesson { return .lesson(folder, lesson) }
            return .all
        }
    }

    var bar: some View {
        let area = map.areas.first { $0.key == pick.area }
        let scope = scope(area)
        let work = tutor.hasWork(scope)
        let kind = area.map { $0.level == 0 ? "A group of courses" : $0.level == 1 ? "A course" : "A slide" } ?? "All your courses"
        return HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                if let dot = pick.dot {
                    Text(dot.name).font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(1)
                    Text(area?.name ?? "").font(.callout).foregroundStyle(.secondary).lineLimit(1)
                } else {
                    Text(area?.name ?? "The corpus").font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(1)
                    Text(work || area?.level == 2 ? kind : "\(kind) · nothing to do now").font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer()
            actions(area, scope, work)
        }
        .foregroundStyle(Paper.ink)
        .padding(.horizontal, 18)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12))
        .padding(12)
    }

    @ViewBuilder
    func actions(_ area: MapArea?, _ scope: Scope, _ work: Bool) -> some View {
        if let area, area.level == 2, let folder = area.folder, let lesson = area.lesson, let course = tutor.course(folder), let first = course.lessonConcepts(lesson).first {
            let fresh = course.lessonConcepts(lesson).contains { !course.seen($0) }
            Button("Read the slide") { tutor.browse(folder, first.id) }.buttonStyle(Pill())
            Button(fresh ? "Learn it" : "Practise it") { tutor.learnHere(folder, first.id) }
                .buttonStyle(Pill(primary: true))
                .keyboardShortcut(.return, modifiers: [])
        } else {
            Button("Study") { tutor.study(scope) }
                .buttonStyle(Pill(primary: work))
                .disabled(!work)
                .keyboardShortcut(.return, modifiers: [])
        }
    }
}

struct MapScroll: UIViewRepresentable {
    let map: CorpusMap
    @Binding var pick: MapPick
    let lesson: (String, String) -> String?

    func makeCoordinator() -> MapBoard { MapBoard() }

    func makeUIView(context: Context) -> UIView {
        let board = context.coordinator
        board.changed = { new in
            withAnimation(.easeOut(duration: 0.2)) { pick = new }
        }
        board.lesson = lesson
        board.set(map)
        return board.root
    }

    func updateUIView(_ view: UIView, context: Context) {
        context.coordinator.lesson = lesson
        context.coordinator.set(map)
    }
}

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
