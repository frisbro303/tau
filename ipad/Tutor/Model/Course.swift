import Foundation

struct ConceptRef: Hashable, Codable {
    var folder: String
    var id: String

    var key: String { "\(folder)|\(id)" }
}

struct Slide {
    var id: String
    var title: String
    var cites: [Cite]
    var text: String
}

struct Concept {
    var id: String
    var title: String
    var lesson: String
    var needs: [String]
    var teach: String
    var card: Card
    var written: Recall?

    var recall: Recall { written ?? Recall(front: card.q, back: card.a) }
    var exercise: Bool { lesson == EXERCISES }
}

final class Course {
    let folder: String
    var outline: Outline
    var sources: [String: Source] = [:]
    var slides: [Slide] = []
    var concepts: [Concept] = []
    var reviews: [Review] = []
    var attempts: [Attempt] = []
    var states: [String: ConceptState] = [:]

    init(folder: String, outline: Outline) {
        self.folder = folder
        self.outline = outline
    }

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
                states[concept] = ConceptState(memory: memory, firstDay: state.firstDay, lastDay: today)
                continue
            }
            let memory = had.map { fsrs.next($0.memory, Int(max(today - $0.lastDay, 0)), rating) } ?? fsrs.first(rating)
            states[concept] = ConceptState(memory: memory, firstDay: had?.firstDay ?? today, lastDay: today)
        }
    }

    func review(_ review: Review, _ offset: Int) {
        reviews.append(review)
        reviews = reviews.sorted(on: \.at)
        replay(offset)
    }

    func ref(_ concept: Concept) -> ConceptRef { ConceptRef(folder: folder, id: concept.id) }

    func seen(_ concept: Concept) -> Bool { states[concept.id] != nil }

    var conceptsSeen: Int { concepts.filter(seen).count }

    func lastAnswer(_ concept: Concept) -> Review? {
        reviews.last { $0.concept == concept.id && $0.via == nil }
    }

    func concept(_ id: String) -> Concept? { concepts.first { $0.id == id } }

    func slide(_ id: String) -> Slide? { slides.first { $0.id == id } }

    func lessonConcepts(_ lesson: String) -> [Concept] { concepts.filter { $0.lesson == lesson } }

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

enum Corpus {
    static func members(_ courses: [Course], _ map: String) -> [Course] {
        courses.filter { $0.outline.group == map || ($0.outline.group.isEmpty && $0.folder == map) }
    }

    static func resolve(_ courses: [Course], from course: Course, _ need: String) -> (Course, Concept)? {
        let parts = need.split(separator: "/", maxSplits: 1).map(String.init)
        var home: Course? = course
        var id = need
        if parts.count == 2 {
            home = members(courses, course.map).first { $0.folder == parts[0] }
            id = parts[1]
        }
        guard let home, let concept = home.concept(id) else { return nil }
        return (home, concept)
    }
}
