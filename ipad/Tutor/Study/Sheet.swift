import Foundation
import PencilKit
import SwiftUI

enum Item: Equatable, Hashable {
    case slide(String, String)
    case card(String, String)
    case feedback(Int64)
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

    func holds(_ course: Course, key: String) -> Bool {
        guard holds(course) else { return false }
        if case .lesson(_, let lesson) = self { return course.concept(conceptOf(key))?.1.lesson == lesson }
        return true
    }
}

struct Sheet {
    var scope: Scope = .all
    var queue: [Item] = []
    var current: Item?
    var turned = false
    var lessons = 0
    var more = false
    var asking: Card?
    var reviewing: Set<String> = []
    var book: String?
    var browsing = false
}
