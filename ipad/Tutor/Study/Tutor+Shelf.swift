import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func shelf() -> [Concept] {
        guard let s = sheet, let place = place(s), let course = course(place.0), let here = course.concept(place.1)?.1 else { return [] }
        let read = Set(course.concepts.filter { $0.lesson == here.lesson || course.seen($0) }.map(\.lesson))
        var shelf: [Concept] = []
        for c in course.concepts where read.contains(c.lesson) {
            if shelf.last?.lesson != c.lesson { shelf.append(c) }
        }
        return shelf
    }

    func place(_ s: Sheet) -> (String, String)? {
        switch s.current {
        case .slide(let folder, let id)?, .attempt(let folder, let id)?: return (folder, id)
        case .card(let folder, let key)?: return (folder, conceptOf(key))
        default: return nil
        }
    }

    func shown() -> (Course, Concept)? {
        guard let s = sheet, case let (folder, id)? = place(s), let course = course(folder), let c = course.concept(s.book ?? id)?.1 else { return nil }
        return (course, c)
    }

    func page(_ by: Int) {
        touch()
        guard let s = sheet, case let (_, id)? = place(s), case let (_, concept)? = shown() else { return }
        let shelf = self.shelf()
        guard let at = shelf.firstIndex(where: { $0.lesson == concept.lesson }) else { return }
        let onCard: Bool
        if case .card? = s.current { onCard = true } else { onCard = false }
        if onCard && s.book == nil {
            if by < 0 { sheet?.book = id }
            return
        }
        let to = at + by
        if to < 0 { return }
        if to >= shelf.count {
            if s.book != nil { sheet?.book = nil }
            if s.browsing { desk() }
            return
        }
        sheet?.book = shelf[to].id
    }

    func browse(_ folder: String, _ id: String) {
        guard course(folder)?.concept(id) != nil else { return }
        clockOut()
        sheet = Sheet(scope: .course(folder), current: .slide(folder, id), book: id, browsing: true)
        clockIn()
    }
}
