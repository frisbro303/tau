import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func study(_ scope: Scope = .all, first: [Item] = [], lessons: Int = 0) {
        clockOut()
        sheet = Sheet(scope: scope, queue: unread(scope) + first, lessons: lessons)
        if sheet?.queue.isEmpty == true { refill() }
        step()
    }

    func learnHere(_ folder: String, _ id: String) {
        guard let course = course(folder), case let (at, concept)? = course.concept(id) else { return }
        let marking = self.marking
        let fresh = lesson(course, at).0
        let first: [Item]
        if !fresh.isEmpty {
            first = fresh.compactMap { i in course.concepts[i].cards.first.map { Item.card(folder, cardKey(course.concepts[i].id, $0.id)) } }
        } else {
            first = course.lessonConcepts(concept.lesson)
                .filter { course.seen($0) && !marking.contains("\(folder)|\($0.id)") }
                .compactMap { course.pick($0) }
                .map { Item.card(folder, $0) }
        }
        study(.lesson(folder, concept.lesson), first: first, lessons: fresh.isEmpty ? 0 : 1)
    }

    func desk() {
        clockOut()
        saveDraft()
        sheet = nil
        reload()
    }

    func unread(_ scope: Scope = .all) -> [Item] {
        let read = saved.read ?? Int64.max
        let seen = Set(saved.seen)
        var ats: [Int64] = []
        for course in courses where scope.holds(course) {
            ats += course.attempts.filter { $0.at > read && !seen.contains($0.at) && !$0.feedback.trimmed.isEmpty && scope.holds(course, key: $0.card) }.map(\.at)
        }
        ats += saved.returned.filter { r in r.error != nil && (course(r.folder).map { scope.holds($0, key: r.key) } ?? false) }.map(\.at)
        return Array(Set(ats)).sorted().map { Item.feedback($0) }
    }

    func feedback(_ at: Int64) -> Returned? {
        if let returned = saved.returned.first(where: { $0.at == at }) { return returned }
        for course in courses {
            guard let attempt = course.attempts.first(where: { $0.at == at }), case let (_, card)? = course.card(attempt.card) else { continue }
            let varied = attempt.q.map { $0.trimmed != card.q.trimmed } ?? false
            var shown = card
            shown.q = attempt.q ?? card.q
            shown.a = attempt.a ?? (varied ? "" : card.a)
            let verdict = Verdict(transcript: attempt.answer, feedback: attempt.feedback, score: attempt.score)
            return Returned(at: at, folder: course.folder, key: attempt.card, card: shown, answer: attempt.answer, verdict: verdict, error: nil)
        }
        return nil
    }

    func readUpTo(_ at: Int64) {
        saved.seen.append(at)
        if let returned = saved.returned.first(where: { $0.at == at }) {
            for picture in returned.pictures { try? FileManager.default.removeItem(at: Store.work.appendingPathComponent(picture.file)) }
        }
        saved.returned.removeAll { $0.at == at }
        let floor: Int64
        if case .feedback(let first)? = unread().first { floor = first - 1 } else { floor = saved.seen.max() ?? at }
        saved.read = max(saved.read ?? floor, floor)
        saved.seen.removeAll { $0 <= floor }
    }

    func feedbackSlot() -> Int {
        guard let sheet else { return 0 }
        var block: (String, String)?
        switch sheet.current {
        case .slide(let folder, let id)?:
            if let c = course(folder)?.concept(id)?.1 { block = (folder, c.lesson) }
        case .card(let folder, let key)?:
            if let course = course(folder), let c = course.concept(conceptOf(key))?.1, !course.seen(c) { block = (folder, c.lesson) }
        default: break
        }
        var count = 0
        for item in sheet.queue {
            switch item {
            case .feedback: count += 1; continue
            case .card(let folder, let key):
                guard let block, block.0 == folder, let course = course(folder), let c = course.concept(conceptOf(key))?.1, c.lesson == block.1, !course.seen(c) else { return count }
                count += 1
            case .slide: return count
            }
        }
        return count
    }

    func refill() {
        guard let s = sheet else { return }
        let learning = self.learning(s.scope).filter { $0 != s.current }
        if !learning.isEmpty {
            sheet?.queue += learning
            return
        }
        let reviews = due(s.scope).map { Item.card($0.folder, $0.key) }.filter { $0 != s.current }
        if !reviews.isEmpty {
            for case .card(let folder, let key) in reviews { sheet?.reviewing.insert("\(folder)|\(key)") }
            sheet?.queue += reviews
            return
        }
        guard s.lessons == 0 || s.more else { return }
        let lesson = newLesson(s.scope)
        guard !lesson.isEmpty else { return }
        sheet?.lessons += 1
        sheet?.more = false
        sheet?.queue += lesson
    }

    func passedOver(_ item: Item, others: Bool) -> Bool? {
        guard case .card(let folder, let key) = item, let sheet, sheet.reviewing.contains("\(folder)|\(key)") else { return nil }
        let concept = conceptOf(key)
        guard let state = course(folder)?.states[concept] else { return nil }
        if state.dueDay > today { return true }
        return others && mayBeShown(folder, concept) ? false : nil
    }

    func returnMarked() {
        guard let s = sheet, !s.browsing else { return }
        let last = s.queue.isEmpty
        let now = wall
        let ready = unread(s.scope).filter { if case .feedback(let at) = $0 { return last || at + Tutor.returnAfter <= now } else { return false } }
        let slot = feedbackSlot()
        let fresh = ready.filter { !s.queue.contains($0) && s.current != $0 }
        let at = min(slot, s.queue.count)
        sheet?.queue.insert(contentsOf: fresh, at: at)
    }

    func more() {
        guard sheet != nil else { return }
        sheet?.more = true
        if sheet?.current == nil {
            refill()
            step()
        }
    }

    func step() {
        returnMarked()
        var turns = sheet?.queue.count ?? 0
        var current: Item?
        while var s = sheet, !s.queue.isEmpty {
            let item = s.queue.removeFirst()
            sheet = s
            let others = turns > 0 && !s.queue.isEmpty
            switch passedOver(item, others: others) {
            case true?: continue
            case false?:
                turns -= 1
                sheet?.queue.append(item)
            case nil:
                current = item
            }
            if current != nil { break }
        }
        sheet?.current = current
        clockIn()
        sheet?.book = nil
        sheet?.turned = false
        sheet?.asking = nil
        if case .card(let folder, let key)? = current {
            let concept = conceptOf(key)
            if let course = course(folder), let c = course.concept(concept)?.1, course.seen(c) {
                sheet?.asking = saved.prepared["\(folder)|\(concept)"]
            }
            draftSave?.cancel()
            let data = try? Data(contentsOf: Store.draftURL(folder, key))
            canvas.load(data.flatMap { try? PKDrawing(data: $0) } ?? PKDrawing())
        } else {
            draftSave?.cancel()
            canvas.load(PKDrawing())
        }
        message = nil
    }

    func on() {
        guard let s = sheet else { return }
        if s.book != nil {
            sheet?.book = nil
            return
        }
        switch s.current {
        case .feedback(let at)?:
            readUpTo(at)
            persist()
            if sheet?.queue.isEmpty == true { refill() }
            step()
        case .slide?:
            step()
        case .card?:
            if canGrade { grade(3) } else { handIn() }
        case nil:
            desk()
        }
    }

    func card() -> (Course, Concept, Card)? {
        guard case .card(let folder, let key)? = sheet?.current, let course = course(folder), case let (concept, card)? = course.card(key) else { return nil }
        return (course, concept, sheet?.asking ?? card)
    }

    var canGrade: Bool { !able && card() != nil && sheet?.turned == true }

    func turn() {
        touch()
        sheet?.turned = true
    }

    func handIn() {
        guard case let (_, concept, card)? = card(), case .card(let folder, let key)? = sheet?.current else { return }
        if !able && card.kind == .recall { return turn() }
        if canvas.empty {
            message = "Write your answer on the sheet first."
            return
        }
        if !able { return turn() }
        let at = wall
        let pictures = canvas.pictures(prefix: "\(at)")
        guard !pictures.isEmpty else { return }
        let needs = self.needs(folder, concept.id)
        let shown = needs.compactMap { self.course($0.0)?.concept($0.1)?.1 }
        let lines = pictures.map(\.lines).reduce(0, +)
        let prompt = Grader.prompt(concept, card, needs: shown, pictures: pictures.count, lines: lines)
        let asked = sheet?.asking
        let jobKey = asked.map { cardKey(concept.id, $0.id) } ?? key
        saved.marking.append(Job(folder: folder, key: jobKey, card: card, at: at, prompt: prompt, needs: needs.map { [$0.0, $0.1] }, pictures: pictures))
        if asked != nil { saved.prepared.removeValue(forKey: "\(folder)|\(concept.id)") }
        removeDraft(folder, key)
        removeDraft(folder, cardKey(concept.id, FIRST))
        next()
        resumeMarking()
    }

    func next() {
        persist()
        if sheet?.queue.isEmpty == true { refill() }
        step()
    }

    func grade(_ grade: Int) {
        guard canGrade, case .card(let folder, let key)? = sheet?.current, let course = course(folder) else { return }
        let review = Review(card: key, at: wall, grade: grade)
        course.review(review, offset)
        if let line = jsonLine(review) { Store.append(folder, "reviews.jsonl", line) }
        removeDraft(folder, key)
        next()
    }
}
