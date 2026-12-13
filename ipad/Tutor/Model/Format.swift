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
    case recall, problem, write, choose
}

struct Card: Codable, Equatable {
    var id: String
    var kind: Kind = .recall
    var q: String
    var steps: [String] = []
    var a: String
    var points: [String] = []
    var cite: Cite?
    var sheet: String = ""
    var options: [String] = []
    var answer: Int?

    init(id: String, kind: Kind, q: String, steps: [String], a: String, points: [String], cite: Cite?, sheet: String = "", options: [String] = [], answer: Int? = nil) {
        (self.id, self.kind, self.q, self.steps, self.a, self.points, self.cite) = (id, kind, q, steps, a, points, cite)
        (self.sheet, self.options, self.answer) = (sheet, options, answer)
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
        sheet = try c.decodeIfPresent(String.self, forKey: .sheet) ?? ""
        options = try c.decodeIfPresent([String].self, forKey: .options) ?? []
        answer = try? c.decodeIfPresent(Int.self, forKey: .answer)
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
    var teach: String
    var sheet: String
    var options: [String]
    var answer: Int?

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        teach = try c.decodeIfPresent(String.self, forKey: .teach) ?? ""
        sheet = try c.decodeIfPresent(String.self, forKey: .sheet) ?? ""
        options = try c.decodeIfPresent([String].self, forKey: .options) ?? []
        answer = try? c.decodeIfPresent(Int.self, forKey: .answer)
        kind = try c.decodeIfPresent(Kind.self, forKey: .kind) ?? .recall
        q = try c.decode(String.self, forKey: .q)
        steps = try c.decodeIfPresent([String].self, forKey: .steps) ?? []
        a = try c.decode(String.self, forKey: .a)
        points = try c.decodeIfPresent([String].self, forKey: .points) ?? []
        cite = try? c.decodeIfPresent(Cite.self, forKey: .cite)
        needs = try c.decodeIfPresent([String].self, forKey: .needs) ?? []
    }

    enum CodingKeys: String, CodingKey { case id, title, kind, q, steps, a, points, cite, needs, teach, sheet, options, answer }
}

struct Lesson: Decodable {
    var title: String
    var cites: [Cite]
    var concepts: [Entry]
    var first: String

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decode(String.self, forKey: .title)
        first = try c.decodeIfPresent(String.self, forKey: .first) ?? ""
        cites = (try? c.decodeIfPresent([Cite].self, forKey: .cites)) ?? []
        concepts = try c.decode([Entry].self, forKey: .concepts)
    }

    enum CodingKeys: String, CodingKey { case title, cites, concepts, first = "try" }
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
    var teach: String
    var tryFirst: String

    static func taught(_ lessonId: String, _ lesson: Lesson, _ slide: String) -> [Concept] {
        lesson.concepts.map { e in
            Concept(id: e.id, title: e.title,
                    cards: [Card(id: FIRST, kind: e.kind, q: e.q, steps: e.steps, a: e.a, points: e.points, cite: e.cite, sheet: e.sheet, options: e.options, answer: e.answer)],
                    lesson: lessonId, heading: lesson.title, cites: lesson.cites, slide: slide, needs: e.needs,
                    teach: e.teach, tryFirst: lesson.first)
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
