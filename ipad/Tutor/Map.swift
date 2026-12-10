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

struct MapView: View {
    @EnvironmentObject var tutor: Tutor
    let map: CorpusMap
    @State private var scale: CGFloat = 0
    @State private var centre = CGPoint.zero
    @State private var pinch: CGFloat = 1
    @State private var drag = CGSize.zero
    @State private var selected: String?
    @State private var dot: MapDot?

    var body: some View {
        GeometryReader { geo in
            let size = geo.size
            let k = max(scale, 0.01) * pinch
            let c = CGPoint(x: centre.x - drag.width / k, y: centre.y - drag.height / k)
            ZStack(alignment: .bottom) {
                Canvas { context, _ in
                    draw(context, size: size, k: k, c: c)
                }
                .contentShape(Rectangle())
                .gesture(
                    SimultaneousGesture(
                        DragGesture(minimumDistance: 4).onChanged { drag = $0.translation }.onEnded { _ in
                            centre = c
                            drag = .zero
                        },
                        MagnificationGesture().onChanged { pinch = $0 }.onEnded { _ in
                            scale = min(max(scale * pinch, 0.05), 30)
                            pinch = 1
                        }
                    )
                )
                .simultaneousGesture(SpatialTapGesture(count: 2).onEnded { _ in fit(size) })
                .simultaneousGesture(SpatialTapGesture().onEnded { tap($0.location, size: size, k: k, c: c) })
                bar(size: size)
            }
            .onAppear { if scale == 0 { fit(size) } }
            #if DEBUG
            .onReceive(NotificationCenter.default.publisher(for: .init("mapTap"))) { note in
                if let at = note.object as? CGPoint { tap(CGPoint(x: at.x * size.width, y: at.y * size.height), size: size, k: k, c: c) }
            }
            #endif
            .onChange(of: size) { _, new in fit(new) }
        }
        .background(Color.white.opacity(0.45), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color.black.opacity(0.07)))
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    func screen(_ x: CGFloat, _ y: CGFloat, size: CGSize, k: CGFloat, c: CGPoint) -> CGPoint {
        CGPoint(x: (x - c.x) * k + size.width / 2, y: (y - c.y) * k + size.height / 2)
    }

    func draw(_ context: GraphicsContext, size: CGSize, k: CGFloat, c: CGPoint) {
        for area in map.areas.sorted(by: { $0.level < $1.level }) {
            let p = screen(area.x, area.y, size: size, k: k, c: c)
            let r = area.r * k
            if p.x + r < 0 || p.x - r > size.width || p.y + r < 0 || p.y - r > size.height { continue }
            let circle = Path(ellipseIn: CGRect(x: p.x - r, y: p.y - r, width: 2 * r, height: 2 * r))
            let chosen = area.key == selected
            if area.level == 0 { context.fill(circle, with: .color(Color.black.opacity(0.025))) }
            let ink = chosen ? Shade.next.color : Color.black.opacity(area.level == 2 ? 0.13 : 0.22)
            context.stroke(circle, with: .color(ink), lineWidth: chosen ? 2 : (area.level == 2 ? 0.8 : 1.2))
        }
        for d in map.dots {
            let p = screen(d.x, d.y, size: size, k: k, c: c)
            if p.x < -10 || p.x > size.width + 10 || p.y < -10 || p.y > size.height + 10 { continue }
            let r = max(d.r * k, 2)
            let circle = Path(ellipseIn: CGRect(x: p.x - r, y: p.y - r, width: 2 * r, height: 2 * r))
            if d.shade.hollow {
                context.stroke(circle, with: .color(d.shade.color), lineWidth: max(1, r * 0.3))
            } else {
                context.fill(circle, with: .color(d.shade.color))
            }
            if dot?.folder == d.folder && dot?.concept == d.concept {
                let ring = Path(ellipseIn: CGRect(x: p.x - r - 4, y: p.y - r - 4, width: 2 * r + 8, height: 2 * r + 8))
                context.stroke(ring, with: .color(Paper.ink), lineWidth: 1.5)
            }
            if k > 3.2 {
                let label = context.resolve(Text(d.name).font(.system(size: 10)).foregroundColor(.secondary))
                context.draw(label, at: CGPoint(x: p.x, y: p.y + r + 3), anchor: .top)
            }
        }
        for area in map.areas.sorted(by: { $0.level < $1.level }) {
            let p = screen(area.x, area.y, size: size, k: k, c: c)
            let r = area.r * k
            let room: CGFloat = area.level == 0 ? 50 : area.level == 1 ? 60 : 44
            guard r > room, p.x + r > 0, p.x - r < size.width, p.y + r > 0, p.y - r < size.height else { continue }
            let font: Font = area.level == 0 ? .system(size: 15, weight: .semibold, design: .serif) : area.level == 1 ? .system(size: 13, weight: .semibold, design: .serif) : .system(size: 11)
            let label = context.resolve(Text(area.name).font(font).foregroundColor(area.level == 2 ? .secondary : Paper.ink))
            let width = min(max(r * 1.6, 110), 2 * r)
            let measured = label.measure(in: CGSize(width: width, height: 60))
            let box = CGRect(x: p.x - measured.width / 2, y: p.y - r - measured.height / 2, width: measured.width, height: measured.height)
            context.fill(Path(roundedRect: box.insetBy(dx: -6, dy: -2), cornerRadius: 6), with: .color(Paper.paper.opacity(0.94)))
            context.draw(label, in: box)
        }
    }

    func fit(_ size: CGSize) {
        guard size.width > 10, !map.areas.isEmpty || !map.dots.isEmpty else { return }
        let boxes = map.areas.map { CGRect(x: $0.x - $0.r, y: $0.y - $0.r, width: 2 * $0.r, height: 2 * $0.r) } + map.dots.map { CGRect(x: $0.x - 8, y: $0.y - 8, width: 16, height: 16) }
        let all = boxes.dropFirst().reduce(boxes[0]) { $0.union($1) }
        show(all, size)
        selected = nil
        dot = nil
    }

    func show(_ box: CGRect, _ size: CGSize) {
        withAnimation(.easeInOut(duration: 0.35)) {
            scale = min(min(size.width / box.width, (size.height - 70) / box.height) * 0.94, 5)
            centre = CGPoint(x: box.midX, y: box.midY + 30 / max(scale, 0.01))
        }
    }

    func tap(_ at: CGPoint, size: CGSize, k: CGFloat, c: CGPoint) {
        let x = (at.x - size.width / 2) / k + c.x
        let y = (at.y - size.height / 2) / k + c.y
        if let hit = map.dots.min(by: { hypot($0.x - x, $0.y - y) < hypot($1.x - x, $1.y - y) }), k * CorpusMap.spacing > 22, hypot(hit.x - x, hit.y - y) * k < max(hit.r * k, 2) + min(12, k * CorpusMap.spacing / 2) {
            dot = hit
            selected = "s:\(hit.folder)|\(tutor.course(hit.folder)?.concept(hit.concept)?.1.lesson ?? "")"
            return
        }
        dot = nil
        let containing = map.areas.filter { hypot($0.x - x, $0.y - y) <= $0.r }.sorted { $0.level > $1.level }
        let current = map.areas.first { $0.key == selected }
        let pick: MapArea?
        if let current, containing.contains(where: { $0.key == current.key }) {
            pick = containing.first { $0.level == current.level + 1 } ?? containing.first
        } else {
            pick = containing.last
        }
        guard let pick else {
            fit(size)
            return
        }
        selected = pick.key
        show(CGRect(x: pick.x - pick.r, y: pick.y - pick.r, width: 2 * pick.r, height: 2 * pick.r), size)
    }

    @ViewBuilder
    func bar(size: CGSize) -> some View {
        let area = map.areas.first { $0.key == selected }
        if dot != nil || area != nil {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    if let dot {
                        Text(dot.name).font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(1)
                        Text(area?.name ?? "").font(.callout).foregroundStyle(.secondary).lineLimit(1)
                    } else if let area {
                        Text(area.name).font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(1)
                        Text(area.level == 0 ? "A group of courses" : area.level == 1 ? "A course" : "A slide").font(.callout).foregroundStyle(.secondary)
                    }
                }
                Spacer()
                actions(area)
            }
            .foregroundStyle(Paper.ink)
            .padding(.horizontal, 18)
            .padding(.vertical, 10)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12))
            .padding(12)
        }
    }

    @ViewBuilder
    func actions(_ area: MapArea?) -> some View {
        if let area, area.level == 2, let folder = area.folder, let lesson = area.lesson, let course = tutor.course(folder), let first = course.lessonConcepts(lesson).first {
            let fresh = course.lessonConcepts(lesson).contains { !course.seen($0) }
            Button("Read the slide") { tutor.browse(folder, first.id) }.buttonStyle(Pill())
            Button(fresh ? "Learn it" : "Practise it") { tutor.learnHere(folder, first.id) }.buttonStyle(Pill(primary: true))
        } else if let area, area.level == 1, let folder = area.folder, let course = tutor.course(folder), tutor.nextNew(course) != nil {
            let room = tutor.roomFor(course)
            Button(room ? "Learn" : "One more today") { tutor.study(prefer: folder, more: !room) }.buttonStyle(Pill(primary: true))
        }
    }
}
