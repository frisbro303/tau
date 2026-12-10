import Foundation

let DAY: Int64 = 86_400_000
let ROLLOVER_HOURS: Int64 = 4
let FIRST = "first"
let IMPLIED = 0.5

struct Outline: Codable, Equatable {
    var title: String
    var about: String = ""
    var slides: [String] = []
    var group: String = ""
    var removed: Bool = false

    init(title: String) { self.title = title }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        about = try c.decodeIfPresent(String.self, forKey: .about) ?? ""
        slides = try c.decode([String].self, forKey: .slides)
        group = try c.decodeIfPresent(String.self, forKey: .group) ?? ""
        removed = try c.decodeIfPresent(Bool.self, forKey: .removed) ?? false
    }
}

struct Source: Codable, Equatable {
    var title: String
    var authors: [String] = []
    var year: Int?
    var kind: String = ""
    var url: String?
    var file: String?

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decodeIfPresent(String.self, forKey: .title) ?? ""
        authors = try c.decodeIfPresent([String].self, forKey: .authors) ?? []
        year = try? c.decodeIfPresent(Int.self, forKey: .year)
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        url = try? c.decodeIfPresent(String.self, forKey: .url)
        file = try? c.decodeIfPresent(String.self, forKey: .file)
    }
}

struct Cite: Codable, Equatable {
    var source: String
    var at: String
    var quote: String = ""

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        source = try c.decodeIfPresent(String.self, forKey: .source) ?? ""
        at = try c.decodeIfPresent(String.self, forKey: .at) ?? ""
        quote = try c.decodeIfPresent(String.self, forKey: .quote) ?? ""
    }
}

enum Kind: String, Codable {
    case recall, problem, write
}

struct Card: Codable, Equatable {
    var id: String
    var kind: Kind = .recall
    var q: String
    var steps: [String] = []
    var a: String
    var points: [String] = []
    var cite: Cite?

    init(id: String, kind: Kind, q: String, steps: [String], a: String, points: [String], cite: Cite?) {
        (self.id, self.kind, self.q, self.steps, self.a, self.points, self.cite) = (id, kind, q, steps, a, points, cite)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decodeIfPresent(Kind.self, forKey: .kind) ?? .recall
        q = try c.decode(String.self, forKey: .q)
        steps = try c.decodeIfPresent([String].self, forKey: .steps) ?? []
        a = try c.decode(String.self, forKey: .a)
        points = try c.decodeIfPresent([String].self, forKey: .points) ?? []
        cite = try? c.decodeIfPresent(Cite.self, forKey: .cite)
    }
}

struct Entry: Decodable {
    var id: String
    var title: String
    var kind: Kind
    var q: String
    var steps: [String]
    var a: String
    var points: [String]
    var cite: Cite?
    var needs: [String]

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        kind = try c.decodeIfPresent(Kind.self, forKey: .kind) ?? .recall
        q = try c.decode(String.self, forKey: .q)
        steps = try c.decodeIfPresent([String].self, forKey: .steps) ?? []
        a = try c.decode(String.self, forKey: .a)
        points = try c.decodeIfPresent([String].self, forKey: .points) ?? []
        cite = try? c.decodeIfPresent(Cite.self, forKey: .cite)
        needs = try c.decodeIfPresent([String].self, forKey: .needs) ?? []
    }

    enum CodingKeys: String, CodingKey { case id, title, kind, q, steps, a, points, cite, needs }
}

struct Lesson: Decodable {
    var title: String
    var cites: [Cite]
    var concepts: [Entry]

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decode(String.self, forKey: .title)
        cites = (try? c.decodeIfPresent([Cite].self, forKey: .cites)) ?? []
        concepts = try c.decode([Entry].self, forKey: .concepts)
    }

    enum CodingKeys: String, CodingKey { case title, cites, concepts }
}

struct Concept {
    var id: String
    var title: String
    var cards: [Card]
    var lesson: String
    var heading: String
    var cites: [Cite]
    var slide: String
    var needs: [String]

    static func taught(_ lessonId: String, _ lesson: Lesson, _ slide: String) -> [Concept] {
        lesson.concepts.map { e in
            Concept(id: e.id, title: e.title,
                    cards: [Card(id: FIRST, kind: e.kind, q: e.q, steps: e.steps, a: e.a, points: e.points, cite: e.cite)],
                    lesson: lessonId, heading: lesson.title, cites: lesson.cites, slide: slide, needs: e.needs)
        }
    }
}

struct Review: Codable, Equatable {
    var card: String
    var at: Int64
    var grade: Int
    var score: Double?
    var via: String?

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(card, forKey: .card)
        try c.encode(at, forKey: .at)
        try c.encode(grade, forKey: .grade)
        try c.encodeIfPresent(score, forKey: .score)
        try c.encodeIfPresent(via, forKey: .via)
    }

    var rating: Double? {
        if let score { return Fsrs.rating(score) }
        return (1...4).contains(grade) ? Double(grade) : nil
    }

    var scoreOrGrade: Double {
        if let score { return score }
        switch grade {
        case 1: return 25
        case 2: return 55
        case 3: return 80
        default: return 95
        }
    }

    var concept: String {
        card.split(separator: "/", maxSplits: 1).first.map(String.init) ?? card
    }
}

func gradeOf(_ score: Double) -> Int {
    let r = Fsrs.rating(score)
    if r < 1.5 { return 1 }
    if r < 2.5 { return 2 }
    if r < 3.5 { return 3 }
    return 4
}

struct Attempt: Codable, Equatable {
    var card: String
    var at: Int64
    var q: String?
    var a: String?
    var answer: String
    var feedback: String
    var grade: Int?
    var score: Double?

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(card, forKey: .card)
        try c.encode(at, forKey: .at)
        try c.encodeIfPresent(q, forKey: .q)
        try c.encodeIfPresent(a, forKey: .a)
        try c.encode(answer, forKey: .answer)
        try c.encode(feedback, forKey: .feedback)
        try c.encode(grade, forKey: .grade)
        try c.encodeIfPresent(score, forKey: .score)
    }
}

struct Memory: Equatable {
    var stability: Double
    var difficulty: Double
}

struct ConceptState: Equatable {
    var memory: Memory
    var firstDay: Int64
    var lastDay: Int64
    var dueDay: Int64
}

func day(_ at: Int64, _ offsetMinutes: Int) -> Int64 {
    let shifted = at + Int64(offsetMinutes) * 60_000 - ROLLOVER_HOURS * 3_600_000
    return shifted >= 0 ? shifted / DAY : (shifted - DAY + 1) / DAY
}

func cardKey(_ concept: String, _ card: String) -> String { "\(concept)/\(card)" }

func conceptOf(_ key: String) -> String {
    key.split(separator: "/", maxSplits: 1).first.map(String.init) ?? key
}

func jsonLine<T: Encodable>(_ value: T) -> String? {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.withoutEscapingSlashes]
    guard let data = try? encoder.encode(value) else { return nil }
    return String(data: data, encoding: .utf8)
}

func parseLines<T: Decodable & Equatable>(_ text: String, at: (T) -> Int64) -> [T] {
    let decoder = JSONDecoder()
    var out: [T] = []
    for line in text.split(whereSeparator: \.isNewline) {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, let value = try? decoder.decode(T.self, from: Data(trimmed.utf8)) else { continue }
        out.append(value)
    }
    out = out.enumerated().sorted { at($0.element) == at($1.element) ? $0.offset < $1.offset : at($0.element) < at($1.element) }.map(\.element)
    var deduped: [T] = []
    for value in out where deduped.last != value { deduped.append(value) }
    return deduped
}

struct Fsrs {
    static let weights: [Double] = [0.212, 1.2931, 2.3065, 8.2956, 6.4133, 0.8334, 3.0194, 0.001, 1.8722, 0.1666, 0.796, 1.4835, 0.0614, 0.2629, 1.6483, 0.6014, 1.8729, 0.5425, 0.0912, 0.0658, 0.1542]
    static let retention = 0.9
    static let maxInterval = 36500

    let w = Fsrs.weights

    static func rating(_ score: Double) -> Double {
        score < 50 ? 1 : min(max(2 + 2 * (score - 50) / 50, 2), 4)
    }

    private func lapsed(_ rating: Double) -> Bool { rating < 1.5 }
    private var decay: Double { -w[20] }
    private var factor: Double { pow(Fsrs.retention, 1 / decay) - 1 }

    func retrievability(_ days: Double, _ stability: Double) -> Double {
        pow(1 + factor * max(days, 0) / stability, decay)
    }

    func interval(_ stability: Double) -> Int {
        let days = stability / factor * (pow(Fsrs.retention, 1 / decay) - 1)
        return min(max(Int(days.rounded()), 1), Fsrs.maxInterval)
    }

    private func initialStability(_ rating: Double) -> Double {
        if lapsed(rating) { return max(w[0], 0.001) }
        let r = min(max(rating, 2), 4)
        let (low, high) = (r.rounded(.down), r.rounded(.up))
        let (a, b) = (max(w[Int(low) - 1], 0.001), max(w[Int(high) - 1], 0.001))
        return exp(log(a) + (log(b) - log(a)) * (r - low))
    }

    private func initialDifficulty(_ rating: Double) -> Double {
        w[4] - exp(w[5] * (rating - 1)) + 1
    }

    private func nextDifficulty(_ difficulty: Double, _ rating: Double) -> Double {
        let delta = -w[6] * (rating - 3)
        let damped = difficulty + delta * (10 - difficulty) / 9
        let reverted = w[7] * initialDifficulty(4) + (1 - w[7]) * damped
        return min(max(reverted, 1), 10)
    }

    private func recalled(_ m: Memory, _ r: Double, _ rating: Double) -> Double {
        let hard = rating < 3 ? pow(w[15], 3 - max(rating, 2)) : 1
        let easy = rating > 3 ? pow(w[16], min(rating, 4) - 3) : 1
        let grows = exp(w[8]) * (11 - m.difficulty) * pow(m.stability, -w[9]) * (exp(w[10] * (1 - r)) - 1)
        return m.stability * (1 + grows * hard * easy)
    }

    private func forgot(_ m: Memory, _ r: Double) -> Double {
        let long = w[11] * pow(m.difficulty, -w[12]) * (pow(m.stability + 1, w[13]) - 1) * exp(w[14] * (1 - r))
        let short = m.stability / exp(w[17] * w[18])
        return min(long, short)
    }

    private func sameDay(_ m: Memory, _ rating: Double) -> Double {
        var grows = exp(w[17] * (rating - 3 + w[18])) * pow(m.stability, -w[19])
        if rating >= 3 { grows = max(grows, 1) }
        return m.stability * grows
    }

    func first(_ rating: Double) -> Memory {
        Memory(stability: initialStability(rating), difficulty: min(max(initialDifficulty(rating), 1), 10))
    }

    func next(_ m: Memory, _ days: Int, _ rating: Double) -> Memory {
        let difficulty = nextDifficulty(m.difficulty, rating)
        let stability: Double
        if days == 0 {
            stability = sameDay(m, rating)
        } else {
            let r = retrievability(Double(days), m.stability)
            stability = lapsed(rating) ? forgot(m, r) : recalled(m, r, rating)
        }
        return Memory(stability: min(max(stability, 0.001), 36500), difficulty: difficulty)
    }
}

final class Course {
    let folder: String
    var outline: Outline
    var sources: [String: Source] = [:]
    var concepts: [Concept] = []
    var reviews: [Review] = []
    var attempts: [Attempt] = []
    var states: [String: ConceptState] = [:]

    init(folder: String, outline: Outline) {
        self.folder = folder
        self.outline = outline
    }

    var name: String { folder }

    func replay(_ offset: Int) {
        let fsrs = Fsrs()
        states = [:]
        for review in reviews {
            guard let rating = review.rating else { continue }
            let concept = review.concept
            let today = day(review.at, offset)
            let had = states[concept]
            if review.via != nil {
                guard let state = had else { continue }
                let full = fsrs.next(state.memory, Int(max(today - state.lastDay, 0)), rating)
                func part(_ was: Double, _ would: Double) -> Double { was + IMPLIED * (would - was) }
                let memory = Memory(stability: max(part(state.memory.stability, full.stability), 0.001), difficulty: part(state.memory.difficulty, full.difficulty))
                let due = today + Int64(fsrs.interval(memory.stability))
                states[concept] = ConceptState(memory: memory, firstDay: state.firstDay, lastDay: today, dueDay: due)
                continue
            }
            let memory = had.map { fsrs.next($0.memory, Int(max(today - $0.lastDay, 0)), rating) } ?? fsrs.first(rating)
            let firstDay = had?.firstDay ?? today
            let due = rating < 1.5 ? today : today + Int64(fsrs.interval(memory.stability))
            states[concept] = ConceptState(memory: memory, firstDay: firstDay, lastDay: today, dueDay: due)
        }
    }

    func review(_ review: Review, _ offset: Int) {
        reviews.append(review)
        reviews = reviews.enumerated().sorted { $0.element.at == $1.element.at ? $0.offset < $1.offset : $0.element.at < $1.element.at }.map(\.element)
        replay(offset)
    }

    func seen(_ concept: Concept) -> Bool { states[concept.id] != nil }

    var conceptsSeen: Int { concepts.filter(seen).count }

    func due(_ today: Int64) -> [(Double, String)] {
        let fsrs = Fsrs()
        var out: [(Double, String)] = []
        for concept in concepts {
            guard let state = states[concept.id], state.dueDay <= today, state.firstDay < today, let key = pick(concept) else { continue }
            out.append((fsrs.retrievability(Double(today - state.lastDay), state.memory.stability), key))
        }
        return out.enumerated().sorted { $0.element.0 == $1.element.0 ? $0.offset < $1.offset : $0.element.0 < $1.element.0 }.map(\.element)
    }

    func learning(_ today: Int64) -> [String] {
        concepts.filter { c in states[c.id].map { $0.firstDay == today && $0.dueDay <= today } ?? false }.compactMap(pick)
    }

    func pick(_ concept: Concept) -> String? {
        let keys = concept.cards.map { cardKey(concept.id, $0.id) }
        let last = reviews.last { $0.concept == concept.id && $0.via == nil }
        let level = last.map { min(max(($0.scoreOrGrade - 40) / 55, 0), 1) } ?? 0.5
        let target = level * Double(max(keys.count - 1, 0))
        func asked(_ key: String) -> Int64 { reviews.last { $0.card == key && $0.via == nil }?.at ?? Int64.min }
        let candidates = keys.enumerated().filter { keys.count == 1 || last == nil || last!.card != $0.element }
        return candidates.min { a, b in
            let (da, db) = (abs(Double(a.offset) - target), abs(Double(b.offset) - target))
            return da != db ? da < db : asked(a.element) < asked(b.element)
        }?.element
    }

    func card(_ key: String) -> (Concept, Card)? {
        let parts = key.split(separator: "/", maxSplits: 1).map(String.init)
        guard parts.count == 2, let concept = concepts.first(where: { $0.id == parts[0] }) else { return nil }
        guard let card = concept.cards.first(where: { $0.id == parts[1] }) ?? concept.cards.first else { return nil }
        return (concept, card)
    }

    func lessonConcepts(_ lesson: String) -> [Concept] { concepts.filter { $0.lesson == lesson } }

    func concept(_ id: String) -> (Int, Concept)? {
        guard let at = concepts.firstIndex(where: { $0.id == id }) else { return nil }
        return (at, concepts[at])
    }

    func reference(_ cite: Cite) -> String {
        guard let source = sources[cite.source] else { return "\(cite.source), \(cite.at)" }
        var said = source.authors.isEmpty ? "" : source.authors.joined(separator: ", ") + ", "
        said += source.title
        if let year = source.year { said += " (\(year))" }
        if !cite.at.isEmpty { said += ", \(cite.at)" }
        return said
    }

    var map: String { outline.group.isEmpty ? folder : outline.group }
}

struct Pace {
    static let breakGap: Int64 = 10 * 60_000
    static let slide = 120.0
    static let ahead: Int64 = 7
    static let share = 0.8
    static let trust = 5.0
    static let defaults: [Kind: Double] = [.recall: 20, .problem: 240, .write: 180]

    var seconds: [Kind: Double] = Pace.defaults

    func of(_ kind: Kind) -> Double { seconds[kind] ?? 20 }

    static func learned(_ courses: [Course]) -> Pace {
        var all: [(Int64, Kind)] = []
        for course in courses {
            for review in course.reviews where review.via == nil {
                if case let (_, card)? = course.card(review.card) { all.append((review.at, card.kind)) }
            }
        }
        all.sort { $0.0 < $1.0 }
        var timed: [Kind: (Double, Double)] = [:]
        if all.count > 1 {
            for i in 1..<all.count {
                let gap = all[i].0 - all[i - 1].0
                if gap >= 1000 && gap < breakGap {
                    let sum = timed[all[i].1] ?? (0, 0)
                    timed[all[i].1] = (sum.0 + Double(gap) / 1000, sum.1 + 1)
                }
            }
        }
        var pace = Pace()
        for kind in [Kind.recall, .problem, .write] {
            let (sum, count) = timed[kind] ?? (0, 0)
            pace.seconds[kind] = (sum + trust * defaults[kind]!) / (count + trust)
        }
        return pace
    }

    func lesson(_ course: Course, _ concepts: [Int], _ slide: Bool) -> Double {
        let cards = concepts.compactMap { course.concepts[$0].cards.first }.map { of($0.kind) }.reduce(0, +)
        return slide ? Pace.slide + cards : cards
    }

    func card(_ course: Course, _ key: String) -> Double {
        course.card(key).map { of($0.1.kind) } ?? of(.recall)
    }

    static func spent(_ courses: [Course], _ pace: Pace, _ today: Int64, _ offset: Int, _ slides: Int) -> Double {
        var done: [(Int64, Double)] = []
        for course in courses {
            for review in course.reviews where review.via == nil && day(review.at, offset) == today {
                done.append((review.at, pace.card(course, review.card)))
            }
        }
        done.sort { $0.0 < $1.0 }
        var seconds = Double(slides) * slide
        var before: Int64?
        for (at, guess) in done {
            if let was = before, at - was < breakGap { seconds += Double(at - was) / 1000 } else { seconds += guess }
            before = at
        }
        return seconds
    }

    static func due(_ courses: [Course], _ pace: Pace, _ today: Int64) -> [(folder: String, key: String, seconds: Double)] {
        var due: [(Double, String, String, Double)] = []
        for course in courses {
            for (odds, key) in course.due(today) { due.append((odds, course.folder, key, pace.card(course, key))) }
        }
        return due.enumerated().sorted { $0.element.0 == $1.element.0 ? $0.offset < $1.offset : $0.element.0 < $1.element.0 }.map { (folder: $0.element.1, key: $0.element.2, seconds: $0.element.3) }
    }

    static func fitting(_ due: [(folder: String, key: String, seconds: Double)], _ left: Double) -> Int {
        var used = 0.0
        var count = 0
        for item in due {
            used += item.seconds
            if used > left { break }
            count += 1
        }
        return count
    }

    static func ahead(_ courses: [Course], _ pace: Pace, _ today: Int64) -> Double {
        let fsrs = Fsrs()
        var seconds = 0.0
        for course in courses {
            for concept in course.concepts {
                guard let state = course.states[concept.id] else { continue }
                let each = concept.cards.map { pace.of($0.kind) }.reduce(0, +) / Double(max(concept.cards.count, 1))
                var due = max(state.dueDay, today + 1)
                var stability = state.memory.stability
                while due <= today + ahead {
                    seconds += each
                    stability *= 2.5
                    due += Int64(max(fsrs.interval(stability), 1))
                }
            }
        }
        return seconds / Double(ahead)
    }

    static func room(_ left: Double, _ seconds: Double, _ ahead: Double, _ budget: Double) -> Bool {
        seconds <= left && ahead <= share * budget
    }
}

enum Corpus {
    static func members(_ courses: [Course], _ map: String) -> [Course] {
        courses.filter { $0.outline.group == map || ($0.outline.group.isEmpty && $0.folder == map) }
    }

    static func resolve(_ members: [Course], _ from: Int, _ need: String) -> (Int, Int)? {
        let parts = need.split(separator: "/", maxSplits: 1).map(String.init)
        var course = from
        var id = need
        if parts.count == 2 {
            guard let at = members.firstIndex(where: { $0.name == parts[0] }) else { return nil }
            course = at
            id = parts[1]
        }
        guard let at = members[course].concepts.firstIndex(where: { $0.id == id }) else { return nil }
        return (course, at)
    }
}
