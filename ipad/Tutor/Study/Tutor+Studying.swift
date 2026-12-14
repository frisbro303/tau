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

    func learnHere(_ ref: ConceptRef) {
        guard case let (course, concept)? = self.concept(ref) else { return }
        let scope = Scope.lesson(course.folder, concept.lesson)
        let fresh = scheduler.newWork(scope)
        if !fresh.isEmpty { return study(scope, first: fresh, extra: true) }
        let marking = self.marking
        let first = course.lessonConcepts(concept.lesson)
            .filter { course.seen($0) && !marking.contains(course.ref($0)) }
            .map { Item.card(course.ref($0)) }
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
            ats += course.attempts.filter { $0.at > read && !seen.contains($0.at) && !$0.feedback.trimmed.isEmpty && scope.holds(course, id: conceptOf($0.card)) }.map(\.at)
        }
        ats += saved.returned.filter { r in r.error != nil && (course(r.folder).map { scope.holds($0, id: r.ref.id) } ?? false) }.map(\.at)
        return Array(Set(ats)).sorted().map { Item.feedback($0) }
    }

    func feedback(_ at: Int64) -> Returned? {
        if let returned = saved.returned.first(where: { $0.at == at }) { return returned }
        for course in courses {
            guard let attempt = course.attempts.first(where: { $0.at == at }), let card = course.concept(conceptOf(attempt.card))?.card else { continue }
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
        let scheduler = self.scheduler
        let busy = s.busy
        let reviews = scheduler.faded(s.scope).filter { !busy.contains($0) }
        let fresh = scheduler.newWork(s.scope, busy: busy)
        let ready = !fresh.isEmpty
        if !reviews.isEmpty, s.sinceNew < ratio || !ready {
            let here = s.current?.card.flatMap(lessonOf)
            let review = reviews.first { here == nil || lessonOf($0) != here } ?? reviews[0]
            sheet?.queue.append(.card(review))
            sheet?.sinceNew += 1
        } else if ready, !reviews.isEmpty || s.extra {
            sheet?.queue += fresh
            if fresh.contains(where: { if case .slide = $0 { return true } else { return false } }) { sheet?.sinceNew = 0 }
        }
    }

    func lessonOf(_ ref: ConceptRef) -> ConceptRef? {
        concept(ref).map { ConceptRef(folder: ref.folder, id: $0.1.lesson) }
    }

    func reviewing() -> Bool {
        guard let ref = sheet?.current?.card, case let (course, concept)? = concept(ref) else { return false }
        return course.seen(concept)
    }

    func retry(_ at: Int64) -> Item? {
        guard let s = sheet, let returned = feedback(at), returned.error == nil, let score = returned.verdict?.score, score < Scheduler.passMark,
              case let (course, concept)? = concept(returned.ref), s.scope.holds(course, concept), course.seen(concept) else { return nil }
        let item = Item.card(returned.ref)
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
        if let ref = current?.card {
            if case let (course, concept)? = concept(ref), course.seen(concept) {
                sheet?.asking = saved.prepared[ref.key]
            }
            draftSave?.cancel()
            let data = try? Data(contentsOf: Store.draftURL(ref))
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
            let again = retry(at)
            readUpTo(at)
            persist()
            if let again { sheet?.queue.append(again) }
            step()
        case .slide?:
            step()
        case .card?:
            handIn()
        case nil:
            desk()
        }
    }

    func card() -> (Course, Concept, Card)? {
        guard let ref = sheet?.current?.card, case let (course, concept)? = concept(ref) else { return nil }
        return (course, concept, sheet?.asking ?? concept.card)
    }

    func handIn() {
        guard able, case let (course, concept, card)? = card() else { return }
        let ref = course.ref(concept)
        if canvas.empty {
            message = "Write your answer on the sheet first."
            return
        }
        let at = wall
        let pictures = canvas.pictures(prefix: "\(at)")
        guard !pictures.isEmpty else { return }
        let needs = self.needs(ref)
        let lines = pictures.map(\.lines).reduce(0, +)
        let prompt = Grader.prompt(concept, slide: slideText(course, concept), card, needs: needs.map(\.1), pictures: pictures.count, lines: lines)
        saved.marking.append(Job(folder: ref.folder, key: cardKey(concept.id, card.id), card: card, at: at, prompt: prompt, needs: needs.map { [$0.0.folder, $0.1.id] }, pictures: pictures))
        if sheet?.asking != nil { saved.prepared.removeValue(forKey: ref.key) }
        removeDraft(ref)
        next()
        resumeMarking()
    }

    func skip(_ why: Skip) {
        guard case let (course, concept, card)? = card() else { return }
        let ref = course.ref(concept)
        let key = cardKey(concept.id, card.id)
        let at = wall
        switch why {
        case .easy:
            let review = Review(card: key, at: at, score: Tutor.easyScore)
            Store.append(ref.folder, "reviews.jsonl", review)
            course.review(review, offset)
        case .bad:
            Store.append(ref.folder, "skipped.jsonl", Skipped(card: key, at: at, q: card.q, why: why))
            sheet?.skipped.insert(ref)
        case .later:
            sheet?.skipped.insert(ref)
        }
        if sheet?.asking != nil, why != .later { saved.prepared.removeValue(forKey: ref.key) }
        if why == .later { saveDraft() } else { removeDraft(ref) }
        next()
        if why != .later { prepare() }
    }

    func next() {
        persist()
        step()
    }
}
