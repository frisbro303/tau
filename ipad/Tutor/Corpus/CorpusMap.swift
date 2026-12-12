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
