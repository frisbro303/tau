import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func shelf() -> [Concept] {
        guard let s = sheet, let place = place(s), case let (course, here)? = concept(place) else { return [] }
        let read = Set(course.concepts.filter { $0.lesson == here.lesson || course.seen($0) }.map(\.lesson))
        var shelf: [Concept] = []
        for c in course.concepts where read.contains(c.lesson) && !c.exercise {
            if shelf.last?.lesson != c.lesson { shelf.append(c) }
        }
        return shelf
    }

    func place(_ s: Sheet) -> ConceptRef? {
        switch s.current {
        case .slide(let ref)?, .card(let ref)?, .recall(let ref)?: return ref
        default: return nil
        }
    }

    func shown() -> (Course, Concept)? {
        guard let s = sheet, let place = place(s) else { return nil }
        return concept(ConceptRef(folder: place.folder, id: s.book ?? place.id))
    }

    func page(_ by: Int) {
        touch()
        guard let s = sheet, let id = place(s)?.id, case let (_, concept)? = shown() else { return }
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

    func browse(_ ref: ConceptRef) {
        guard concept(ref) != nil else { return }
        clockOut()
        sheet = Sheet(scope: .course(ref.folder), current: .slide(ref), book: ref.id, browsing: true)
        clockIn()
    }
}
