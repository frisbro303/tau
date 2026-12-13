import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func study(_ scope: Scope = .all, first: [Item] = [], extra: Bool = false) {
        guard able else { return }
        clockOut()
        sheet = Sheet(scope: scope, queue: first, extra: extra || faded(scope).isEmpty)
        if sheet?.queue.isEmpty == true { fill() }
        sheet?.queue += unread(scope)
        step()
    }

    func learnHere(_ folder: String, _ id: String) {
        guard let course = course(folder), case let (_, concept)? = course.concept(id) else { return }
        let scope = Scope.lesson(folder, concept.lesson)
        let fresh = newWork(scope)
        if !fresh.isEmpty { return study(scope, first: fresh, extra: true) }
        let marking = self.marking
        let first = course.lessonConcepts(concept.lesson)
            .filter { course.seen($0) && !marking.contains("\(folder)|\($0.id)") }
            .compactMap { course.pick($0) }
            .map { Item.card(folder, $0) }
        study(scope, first: first, extra: true)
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

    func fill() {
        guard let s = sheet, !s.browsing else { return }
        let busy = Set(([s.current].compactMap { $0 } + s.queue).compactMap { item -> String? in
            if case .card(let folder, let key) = item { return "\(folder)|\(conceptOf(key))" }
            return nil
        })
        let reviews = faded(s.scope).filter { !busy.contains("\($0.folder)|\(conceptOf($0.key))") }
        let fresh = newWork(s.scope, busy: busy)
        let ready = !fresh.isEmpty
        if !reviews.isEmpty, s.sinceNew < ratio || !ready {
            let here = lessonOf(s.current)
            let review = reviews.first { lessonOf(.card($0.folder, $0.key)) != here || here == nil } ?? reviews[0]
            sheet?.queue.append(.card(review.folder, review.key))
            sheet?.sinceNew += 1
        } else if ready, !reviews.isEmpty || s.extra {
            sheet?.queue += fresh
            if fresh.contains(where: { if case .slide = $0 { return true } else { return false } }) { sheet?.sinceNew = 0 }
        }
    }

    func lessonOf(_ item: Item?) -> String? {
        guard case .card(let folder, let key)? = item, let c = course(folder)?.concept(conceptOf(key))?.1 else { return nil }
        return "\(folder)|\(c.lesson)"
    }

    func reviewing() -> Bool {
        guard case .card(let folder, let key)? = sheet?.current, let course = course(folder), let c = course.concept(conceptOf(key))?.1 else { return false }
        return course.seen(c)
    }

    func retry(_ at: Int64) -> Item? {
        guard let s = sheet, let returned = feedback(at), returned.error == nil, let score = returned.verdict?.score, score < 50,
              let course = course(returned.folder), s.scope.holds(course, key: returned.key),
              let concept = course.concept(conceptOf(returned.key))?.1, course.seen(concept), let key = course.pick(concept) else { return nil }
        let item = Item.card(returned.folder, key)
        return s.queue.contains(item) || s.current == item ? nil : item
    }

    func returnMarked() {
        guard let s = sheet, !s.browsing else { return }
        let now = wall
        let ready = unread(s.scope).filter { if case .feedback(let at) = $0 { return at + Tutor.returnAfter <= now } else { return false } }
        sheet?.queue += ready.filter { !s.queue.contains($0) && s.current != $0 }
    }

    func extra() {
        guard sheet != nil else { return }
        sheet?.extra = true
        if sheet?.current == nil { step() }
    }

    func step() {
        returnMarked()
        if sheet?.queue.isEmpty == true { fill() }
        if let s = sheet, s.queue.isEmpty, !s.browsing { sheet?.queue += unread(s.scope) }
        let current = sheet?.queue.isEmpty == false ? sheet?.queue.removeFirst() : nil
        sheet?.current = current
        clockIn()
        sheet?.book = nil
        sheet?.asking = nil
        sheet?.chosen = nil
        canvas.unprint()
        if case .card(let folder, let key)? = current {
            let concept = conceptOf(key)
            if let course = course(folder), let c = course.concept(concept)?.1, course.seen(c) {
                sheet?.asking = saved.prepared["\(folder)|\(concept)"]
            }
            draftSave?.cancel()
            let data = try? Data(contentsOf: Store.draftURL(folder, key))
            canvas.load(data.flatMap { try? PKDrawing(data: $0) } ?? PKDrawing())
            if case let (_, _, card)? = card(), card.kind != .choose, !card.sheet.trimmed.isEmpty {
                let root = Store.tutor.appendingPathComponent(folder).path
                Task { await canvas.print(card.sheet, root: root) }
            }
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
            let again = retry(at)
            readUpTo(at)
            persist()
            if let again { sheet?.queue.append(again) }
            step()
        case .slide?, .attempt?:
            step()
        case .card?:
            if card()?.2.kind == .choose {
                if sheet?.chosen != nil { next() }
            } else {
                handIn()
            }
        case nil:
            desk()
        }
    }

    func card() -> (Course, Concept, Card)? {
        guard case .card(let folder, let key)? = sheet?.current, let course = course(folder), case let (concept, card)? = course.card(key) else { return nil }
        return (course, concept, sheet?.asking ?? card)
    }

    func handIn() {
        guard able, case let (_, concept, card)? = card(), card.kind != .choose, case .card(let folder, let key)? = sheet?.current else { return }
        if canvas.empty {
            message = "Write your answer on the sheet first."
            return
        }
        let at = wall
        let pictures = canvas.pictures(prefix: "\(at)")
        guard !pictures.isEmpty else { return }
        let needs = self.needs(folder, concept.id)
        let shown = needs.compactMap { self.course($0.0)?.concept($0.1)?.1 }
        let lines = pictures.map(\.lines).reduce(0, +)
        let prompt = Grader.prompt(concept, card, needs: shown, pictures: pictures.count, lines: lines, printed: canvas.printedLines)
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
        step()
    }

    func choose(_ i: Int) {
        guard sheet?.chosen == nil, case let (course, concept, card)? = card(), card.kind == .choose, card.options.indices.contains(i),
              case .card(let folder, let key)? = sheet?.current else { return }
        touch()
        sheet?.chosen = i
        let right = card.answer == i
        let score: Double = right ? 85 : 20
        let at = wall
        let asked = sheet?.asking
        let jobKey = asked.map { cardKey(concept.id, $0.id) } ?? key
        let feedback = (right ? "Right." : "Not this one.") + (card.a.trimmed.isEmpty ? "" : "\n\n" + card.a.trimmed)
        let attempt = Attempt(card: jobKey, at: at, q: card.q, a: card.a, answer: card.options[i], feedback: feedback, grade: gradeOf(score), score: score)
        let review = Review(card: jobKey, at: at, grade: gradeOf(score), score: score)
        if let line = jsonLine(attempt) { Store.append(folder, "answers.jsonl", line) }
        if let line = jsonLine(review) { Store.append(folder, "reviews.jsonl", line) }
        course.review(review, offset)
        course.attempts.append(attempt)
        readUpTo(at)
        if asked != nil { saved.prepared.removeValue(forKey: "\(folder)|\(concept.id)") }
        if !right, let again = course.pick(concept) { sheet?.queue.append(.card(folder, again)) }
        persist()
        objectWillChange.send()
        prepare()
    }
}
