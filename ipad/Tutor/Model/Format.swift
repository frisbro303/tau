import Foundation

let DAY: Int64 = 86_400_000

let ROLLOVER_HOURS: Int64 = 4

let FIRST = "first"

let IMPLIED = 0.5

extension KeyedDecodingContainer {
    func value<T: Decodable>(_ key: Key, or fallback: T) throws -> T {
        try decodeIfPresent(T.self, forKey: key) ?? fallback
    }

    func lenient<T: Decodable>(_ key: Key) -> T? {
        (try? decodeIfPresent(T.self, forKey: key)) ?? nil
    }
}

struct Outline: Codable, Equatable {
    var title: String
    var about: String = ""
    var slides: [String] = []
    var group: String = ""
    var removed: Bool = false

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.value(.title, or: "")
        about = try c.value(.about, or: "")
        slides = try c.decode([String].self, forKey: .slides)
        group = try c.value(.group, or: "")
        removed = try c.value(.removed, or: false)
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
        title = try c.value(.title, or: "")
        authors = try c.value(.authors, or: [])
        year = c.lenient(.year)
        kind = try c.value(.kind, or: "")
        url = c.lenient(.url)
        file = c.lenient(.file)
    }
}

struct Cite: Codable, Equatable {
    var source: String
    var at: String
    var quote: String = ""

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        source = try c.value(.source, or: "")
        at = try c.value(.at, or: "")
        quote = try c.value(.quote, or: "")
    }
}

struct Card: Codable, Equatable {
    var id: String
    var q: String
    var steps: [String] = []
    var a: String
    var points: [String] = []
    var cite: Cite?

    init(id: String, q: String, steps: [String], a: String, points: [String], cite: Cite?) {
        (self.id, self.q, self.steps, self.a, self.points, self.cite) = (id, q, steps, a, points, cite)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        q = try c.decode(String.self, forKey: .q)
        steps = try c.value(.steps, or: [])
        a = try c.decode(String.self, forKey: .a)
        points = try c.value(.points, or: [])
        cite = c.lenient(.cite)
    }
}

struct Entry: Decodable {
    var id: String
    var title: String
    var needs: [String]
    var teach: String
    var card: Card

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        title = try c.decode(String.self, forKey: .title)
        needs = try c.value(.needs, or: [])
        teach = try c.value(.teach, or: "")
        card = try Card(from: decoder)
        card.id = FIRST
    }

    enum CodingKeys: String, CodingKey { case id, title, needs, teach }
}

struct Lesson: Decodable {
    var title: String
    var cites: [Cite]
    var concepts: [Entry]

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decode(String.self, forKey: .title)
        cites = c.lenient(.cites) ?? []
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
    var teach: String

    static func taught(_ lessonId: String, _ lesson: Lesson, _ slide: String) -> [Concept] {
        lesson.concepts.map { e in
            Concept(id: e.id, title: e.title,
                    cards: [e.card],
                    lesson: lessonId, heading: lesson.title, cites: lesson.cites, slide: slide, needs: e.needs,
                    teach: e.teach)
        }
    }
}

struct Review: Codable, Equatable {
    var card: String
    var at: Int64
    var score: Double?
    var grade: Int?
    var via: String?

    init(card: String, at: Int64, score: Double, via: String? = nil) {
        (self.card, self.at, self.score, self.via) = (card, at, score, via)
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(card, forKey: .card)
        try c.encode(at, forKey: .at)
        try c.encodeIfPresent(score, forKey: .score)
        try c.encodeIfPresent(via, forKey: .via)
    }

    static func score(forGrade grade: Int) -> Double {
        [25, 55, 80, 95][min(max(grade, 1), 4) - 1]
    }

    var mark: Double? { score ?? grade.map(Review.score(forGrade:)) }

    var rating: Double? { mark.map(Fsrs.rating) }

    var concept: String { conceptOf(card) }
}

struct Attempt: Codable, Equatable {
    var card: String
    var at: Int64
    var q: String?
    var a: String?
    var answer: String
    var feedback: String
    var score: Double?

    init(card: String, at: Int64, q: String?, a: String?, answer: String, feedback: String, score: Double?) {
        (self.card, self.at, self.q, self.a, self.answer, self.feedback, self.score) = (card, at, q, a, answer, feedback, score)
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        card = try c.decode(String.self, forKey: .card)
        at = try c.decode(Int64.self, forKey: .at)
        q = c.lenient(.q)
        a = c.lenient(.a)
        answer = try c.value(.answer, or: "")
        feedback = try c.value(.feedback, or: "")
        score = c.lenient(.score) ?? (c.lenient(.grade) as Int?).map(Review.score(forGrade:))
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(card, forKey: .card)
        try c.encode(at, forKey: .at)
        try c.encodeIfPresent(q, forKey: .q)
        try c.encodeIfPresent(a, forKey: .a)
        try c.encode(answer, forKey: .answer)
        try c.encode(feedback, forKey: .feedback)
        try c.encodeIfPresent(score, forKey: .score)
    }

    enum CodingKeys: String, CodingKey { case card, at, q, a, answer, feedback, score, grade }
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

extension Sequence {
    func sorted<K: Comparable>(on key: (Element) -> K) -> [Element] {
        enumerated().sorted { a, b in
            let (ka, kb) = (key(a.element), key(b.element))
            return ka == kb ? a.offset < b.offset : ka < kb
        }.map(\.element)
    }
}

func parseLines<T: Decodable & Equatable>(_ text: String, at: (T) -> Int64) -> [T] {
    let decoder = JSONDecoder()
    let values = text.split(whereSeparator: \.isNewline).compactMap { line -> T? in
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty ? nil : try? decoder.decode(T.self, from: Data(trimmed.utf8))
    }
    var deduped: [T] = []
    for value in values.sorted(on: at) where deduped.last != value { deduped.append(value) }
    return deduped
}
