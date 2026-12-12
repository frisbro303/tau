import Foundation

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

enum Schedule {
    static func due(_ courses: [Course], _ today: Int64) -> [(folder: String, key: String)] {
        var due: [(Double, String, String)] = []
        for course in courses {
            for (odds, key) in course.due(today) { due.append((odds, course.folder, key)) }
        }
        return due.enumerated().sorted { $0.element.0 == $1.element.0 ? $0.offset < $1.offset : $0.element.0 < $1.element.0 }.map { (folder: $0.element.1, key: $0.element.2) }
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
