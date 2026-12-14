import Foundation

enum Item: Equatable, Hashable {
    case slide(ConceptRef)
    case card(ConceptRef)
    case feedback(Int64)

    var card: ConceptRef? {
        if case .card(let ref) = self { return ref }
        return nil
    }
}

enum Scope: Equatable {
    case all
    case group(String)
    case course(String)
    case lesson(String, String)

    func holds(_ course: Course) -> Bool {
        switch self {
        case .all: return true
        case .group(let group): return course.outline.group == group
        case .course(let folder), .lesson(let folder, _): return course.folder == folder
        }
    }

    func holds(_ course: Course, _ concept: Concept) -> Bool {
        guard holds(course) else { return false }
        if case .lesson(_, let lesson) = self { return concept.lesson == lesson }
        return true
    }

    func holds(_ course: Course, id: String) -> Bool {
        guard holds(course) else { return false }
        if case .lesson(_, let lesson) = self { return course.concept(id)?.lesson == lesson }
        return true
    }
}

enum Skip: String, Codable {
    case easy, bad, later
}

struct Skipped: Codable {
    var card: String
    var at: Int64
    var q: String
    var why: Skip
}

struct Sheet {
    var scope: Scope = .all
    var queue: [Item] = []
    var current: Item?
    var asking: Card?
    var book: String?
    var browsing = false
    var extra = false
    var sinceNew = 0
    var skipped: Set<ConceptRef> = []

    var busy: Set<ConceptRef> { skipped.union(([current].compactMap { $0 } + queue).compactMap(\.card)) }
}
