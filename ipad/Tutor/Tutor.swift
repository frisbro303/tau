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

@MainActor
final class Tutor: ObservableObject {
    static let idle: Int64 = 10 * 60_000
    static let needsDepth = 2
    static let needsShown = 8
    static let returnAfter: Int64 = 10 * 60_000

    @Published var courses: [Course] = []
    @Published var sheet: Sheet?
    @Published var saved = Saved.load()
    @Published var message: String?
    @Published var grading: String?
    @Published var writing = false
    @Published var authoring = false
    @Published var tick = Date()
    @Published var apiKey: String = Keychain.get("anthropic") ?? ""
    @Published var model: String = UserDefaults.standard.string(forKey: "model") ?? Claude.defaultModel
    @Published var studied: [Studied] = Store.loadStudied()

    let canvas = CanvasModel()
    let sync = Sync()
    let author = Author()
    private var marker: Task<Void, Never>?
    private var writer: Task<Void, Never>?
    private var writingQueue: [(String, String)] = []
    private var draftSave: Task<Void, Never>?
    private var syncSoon: Task<Void, Never>?
    private var clock: (at: Int64, active: Int64, folder: String, kind: String)?

    var able: Bool { !apiKey.trimmed.isEmpty }

    init() {
        Store.prepare()
        if saved.read == nil { saved.read = wall - 12 * 3_600_000 }
        reload()
        canvas.changed = { [weak self] in self?.drafted() }
        author.tutor = self
        if let key = ProcessInfo.processInfo.environment["TUTOR_API_KEY"]?.trimmed, !key.isEmpty, key != apiKey { setKey(key) }
    }

    var wall: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
    var offset: Int { TimeZone.current.secondsFromGMT() / 60 }
    var today: Int64 { day(wall, offset) }

    func course(_ folder: String) -> Course? { courses.first { $0.folder == folder } }

    private var mapCache: (String, CorpusMap)?

    func corpusMap() -> CorpusMap {
        let marking = self.marking
        let print = "\(today)|\(marking.count)|" + courses.map { "\($0.folder):\($0.reviews.count):\($0.concepts.count)" }.joined(separator: ",")
        if let mapCache, mapCache.0 == print { return mapCache.1 }
        let map = CorpusMap.build(courses, today: today)
        mapCache = (print, map)
        return map
    }

    func reload() {
        courses = Store.loadCourses(offset: offset)
        resumeMarking()
        prepare()
    }

    func setKey(_ key: String) {
        apiKey = key.trimmed
        Keychain.set("anthropic", apiKey)
        resumeMarking()
        prepare()
    }

    func setModel(_ name: String) {
        model = name.trimmed.isEmpty ? Claude.defaultModel : name.trimmed
        UserDefaults.standard.set(model, forKey: "model")
    }

    func persist() { saved.save() }

    var marking: Set<String> {
        Set(saved.marking.map { "\($0.folder)|\(conceptOf($0.key))" })
    }

    func due(_ scope: Scope) -> [(folder: String, key: String)] {
        let marking = self.marking
        let due = Schedule.due(courses.filter(scope.holds), today).filter { item in
            !marking.contains("\(item.folder)|\(conceptOf(item.key))") && (course(item.folder).map { scope.holds($0, key: item.key) } ?? false)
        }
        let all = Set(due.map { "\($0.folder)|\(conceptOf($0.key))" })
        let covers = due.map { item in needs(item.folder, conceptOf(item.key)).contains { all.contains("\($0.0)|\($0.1)") } }
        return zip(due, covers).enumerated().sorted { a, b in a.element.1 != b.element.1 ? a.element.1 : a.offset < b.offset }.map { $0.element.0 }
    }

    func learning(_ scope: Scope) -> [Item] {
        let marking = self.marking
        var out: [Item] = []
        for course in courses where scope.holds(course) {
            for key in course.learning(today) where !marking.contains("\(course.folder)|\(conceptOf(key))") && scope.holds(course, key: key) {
                out.append(.card(course.folder, key))
            }
        }
        return out
    }

    func hasWork(_ scope: Scope) -> Bool {
        if !unread(scope).isEmpty || !learning(scope).isEmpty || nextCourse(scope) != nil { return true }
        let marking = self.marking
        return courses.contains { course in
            scope.holds(course) && course.due(today).contains { !marking.contains("\(course.folder)|\(conceptOf($0.1))") && scope.holds(course, key: $0.1) }
        }
    }

    func needs(_ folder: String, _ concept: String) -> [(String, String)] {
        guard let course = course(folder) else { return [] }
        let members = Corpus.members(courses, course.map)
        guard let from = members.firstIndex(where: { $0.folder == folder }) else { return [] }
        var found: [(Int, Int)] = []
        var ring: [(Int, Int)] = members[from].concepts.firstIndex { $0.id == concept }.map { [(from, $0)] } ?? []
        let start = ring
        for _ in 0..<Tutor.needsDepth {
            var next: [(Int, Int)] = []
            for (c, i) in ring {
                for need in members[c].concepts[i].needs {
                    if let at = Corpus.resolve(members, c, need), !found.contains(where: { $0 == at }), !start.contains(where: { $0 == at }) {
                        found.append(at)
                        next.append(at)
                    }
                }
            }
            ring = next
        }
        return found.filter { members[$0.0].seen(members[$0.0].concepts[$0.1]) }.prefix(Tutor.needsShown).map { (members[$0.0].folder, members[$0.0].concepts[$0.1].id) }
    }

    func mayBeShown(_ folder: String, _ concept: String) -> Bool {
        saved.marking.contains { job in job.needs.contains { $0.count == 2 && $0[0] == folder && $0[1] == concept } }
    }

    func nextNew(_ course: Course, _ scope: Scope = .all) -> Int? {
        let marking = self.marking
        return course.concepts.firstIndex { scope.holds(course, $0) && !course.seen($0) && !$0.cards.isEmpty && !marking.contains("\(course.folder)|\($0.id)") }
    }

    func lesson(_ course: Course, _ at: Int) -> ([Int], Bool) {
        let marking = self.marking
        let lesson = course.concepts[at].lesson
        func begun(_ c: Concept) -> Bool { course.seen(c) || marking.contains("\(course.folder)|\(c.id)") }
        let fresh = course.concepts.indices.filter { course.concepts[$0].lesson == lesson && !begun(course.concepts[$0]) && !course.concepts[$0].cards.isEmpty }
        return (fresh, !course.lessonConcepts(lesson).contains(where: begun))
    }

    func nextCourse(_ scope: Scope) -> Course? {
        let open = courses.filter { scope.holds($0) && nextNew($0, scope) != nil }
        if let c = open.filter({ !$0.reviews.isEmpty }).max(by: { ($0.reviews.last?.at ?? 0) < ($1.reviews.last?.at ?? 0) }) { return c }
        return open.first
    }

    private func newLesson(_ scope: Scope) -> [Item] {
        guard let course = nextCourse(scope), let at = nextNew(course, scope) else { return [] }
        let (fresh, slide) = lesson(course, at)
        var items: [Item] = slide ? [.slide(course.folder, course.concepts[at].id)] : []
        items += fresh.compactMap { i in course.concepts[i].cards.first.map { Item.card(course.folder, cardKey(course.concepts[i].id, $0.id)) } }
        return items
    }

    // MARK: studying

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

    private func readUpTo(_ at: Int64) {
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

    private func feedbackSlot() -> Int {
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

    private func refill() {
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

    private func passedOver(_ item: Item, others: Bool) -> Bool? {
        guard case .card(let folder, let key) = item, let sheet, sheet.reviewing.contains("\(folder)|\(key)") else { return nil }
        let concept = conceptOf(key)
        guard let state = course(folder)?.states[concept] else { return nil }
        if state.dueDay > today { return true }
        return others && mayBeShown(folder, concept) ? false : nil
    }

    private func returnMarked() {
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

    private func step() {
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

    private func next() {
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
        syncLater()
    }

    // MARK: drafts

    private func drafted() {
        touch()
        draftSave?.cancel()
        draftSave = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 800_000_000)
            guard !Task.isCancelled else { return }
            self?.saveDraft()
        }
    }

    func saveDraft() {
        guard case .card(let folder, let key)? = sheet?.current else { return }
        let url = Store.draftURL(folder, key)
        if canvas.empty { try? FileManager.default.removeItem(at: url) } else { try? canvas.canvas.drawing.dataRepresentation().write(to: url, options: .atomic) }
    }

    private func removeDraft(_ folder: String, _ key: String) {
        draftSave?.cancel()
        try? FileManager.default.removeItem(at: Store.draftURL(folder, key))
    }

    // MARK: going back through the slides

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
        case .slide(let folder, let id)?: return (folder, id)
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

    // MARK: the study clock

    private func clockIn() {
        clockOut()
        guard let s = sheet else { return }
        let now = wall
        switch s.current {
        case .slide(let folder, _)?: clock = (now, now, folder, "slide")
        case .card(let folder, _)?: clock = (now, now, folder, "card")
        case .feedback(let at)?: clock = feedback(at).map { (now, now, $0.folder, "feedback") }
        case nil: break
        }
    }

    func clockOut() {
        guard let c = clock else { return }
        clock = nil
        let seconds = Double(min(wall, c.active + Tutor.idle) - c.at) / 1000
        guard seconds >= 1 else { return }
        let studied = Studied(at: c.at, seconds: seconds.rounded(), folder: c.folder, kind: c.kind)
        Store.logStudied(studied)
        self.studied.append(studied)
    }

    private func touch() {
        guard let c = clock else { return }
        if wall - c.active > Tutor.idle { clockIn() } else { clock?.active = wall }
    }

    func paused() {
        clockOut()
    }

    func resumed() {
        if clock == nil, sheet != nil { clockIn() }
    }

    // MARK: marking

    func resumeMarking() {
        guard able, marker == nil, !saved.marking.isEmpty else { return }
        marker = Task { [weak self] in
            await self?.markAll()
            self?.marker = nil
        }
    }

    private func markAll() async {
        while able, let job = saved.marking.first {
            grading = "Marking \(saved.marking.count == 1 ? "an answer" : "\(saved.marking.count) answers")…"
            let images = job.pictures.compactMap { try? Data(contentsOf: Store.work.appendingPathComponent($0.file)) }.map { Claude.Image(png: $0) }
            do {
                let said = try await Claude.ask(key: apiKey, model: model, system: Grader.system, text: job.prompt, images: images)
                if let verdict = Grader.read(said) {
                    marked(job, verdict: verdict, error: nil)
                } else if job.failures >= 2 {
                    marked(job, verdict: nil, error: "Its answer couldn't be read.")
                } else {
                    saved.marking[0].failures += 1
                }
            } catch let failure as Claude.Failure where failure.retry {
                saved.marking[0].error = failure.message
                grading = "Will mark when Claude can be reached."
                persist()
                return
            } catch {
                if job.failures >= 2 {
                    marked(job, verdict: nil, error: error.localizedDescription)
                } else {
                    saved.marking[0].failures += 1
                    saved.marking[0].error = error.localizedDescription
                    grading = error.localizedDescription
                    persist()
                    return
                }
            }
        }
        grading = nil
    }

    private func marked(_ job: Job, verdict: Verdict?, error: String?) {
        saved.marking.removeAll { $0.at == job.at && $0.key == job.key }
        if let verdict {
            let score = verdict.score ?? 75
            let marks = verdict.marks.map { "\($0.ok ? "✓" : "✗") line \($0.line) “\($0.quote.trimmed)”: \($0.note.trimmed)" }.joined(separator: "\n")
            let implied = self.implied(job, verdict)
            let used = implied.compactMap { pair -> String? in
                let (folder, review) = pair
                guard let c = course(folder)?.concept(review.concept)?.1 else { return nil }
                let s = review.score ?? 0
                return "\(s >= 50 ? "✓" : "✗") \(c.title) (\(Int(s.rounded())))"
            }
            let usedText = used.isEmpty ? "" : "Also used: " + used.joined(separator: ", ")
            let feedback = [verdict.verdict, verdict.feedback, marks, usedText].filter { !$0.isEmpty }.joined(separator: "\n\n")
            let grade = gradeOf(score)
            let attempt = Attempt(card: job.key, at: job.at, q: job.card.q, a: job.card.a, answer: verdict.transcript, feedback: feedback, grade: grade, score: score)
            let review = Review(card: job.key, at: job.at, grade: grade, score: score)
            if let line = jsonLine(attempt) { Store.append(job.folder, "answers.jsonl", line) }
            if let line = jsonLine(review) { Store.append(job.folder, "reviews.jsonl", line) }
            for (folder, review) in implied {
                if let line = jsonLine(review) { Store.append(folder, "reviews.jsonl", line) }
            }
            if let course = course(job.folder) {
                course.review(review, offset)
                course.attempts.append(attempt)
            }
            for (folder, review) in implied { course(folder)?.review(review, offset) }
        }
        saved.returned.append(Returned(at: job.at, folder: job.folder, key: job.key, card: job.card, answer: verdict?.transcript ?? "", verdict: verdict, error: error, pictures: job.pictures))
        persist()
        objectWillChange.send()
        prepare()
        if let s = sheet, s.current == nil, s.queue.isEmpty, !s.browsing {
            step()
            if sheet?.current == nil {
                refill()
                if sheet?.queue.isEmpty == false { step() }
            }
        }
        syncLater()
    }

    private func implied(_ job: Job, _ verdict: Verdict) -> [(String, Review)] {
        let via = "\(job.folder)/\(job.key)"
        var out: [(String, Review)] = []
        for use in verdict.uses {
            guard use.id.hasPrefix("p"), let n = Int(use.id.dropFirst()), n >= 1, n <= job.needs.count, job.needs[n - 1].count == 2 else { continue }
            let (folder, concept) = (job.needs[n - 1][0], job.needs[n - 1][1])
            if out.contains(where: { $0.0 == folder && $0.1.concept == concept }) { continue }
            out.append((folder, Review(card: cardKey(concept, FIRST), at: job.at, grade: gradeOf(use.score), score: use.score, via: via)))
        }
        return out
    }

    // MARK: the writer

    func prepare() {
        guard able else { return }
        let marking = self.marking
        let fm = FileManager.default
        for course in courses {
            for c in course.concepts {
                let key = "\(course.folder)|\(c.id)"
                guard let card = saved.prepared[key], let written = Int64(card.id.dropFirst()) else { continue }
                let file = Store.tutor.appendingPathComponent(course.folder).appendingPathComponent("\(c.lesson).json")
                if let edited = (try? fm.attributesOfItem(atPath: file.path))?[.modificationDate] as? Date, Int64(edited.timeIntervalSince1970 * 1000) > written {
                    saved.prepared.removeValue(forKey: key)
                }
            }
        }
        let horizon = today + 1
        for course in courses {
            for c in course.concepts {
                let key = "\(course.folder)|\(c.id)"
                guard let state = course.states[c.id], state.dueDay <= horizon, saved.prepared[key] == nil, !marking.contains(key) else { continue }
                if writingQueue.contains(where: { $0.0 == course.folder && $0.1 == c.id }) { continue }
                writingQueue.append((course.folder, c.id))
            }
        }
        guard writer == nil, !writingQueue.isEmpty else { return }
        writer = Task { [weak self] in
            await self?.writeAll()
            self?.writer = nil
        }
    }

    private func writeAll() async {
        writing = true
        defer { writing = false }
        while able, !writingQueue.isEmpty {
            let (folder, id) = writingQueue.removeFirst()
            guard let course = course(folder), let c = course.concept(id)?.1 else { continue }
            let asked = Array(course.attempts.filter { conceptOf($0.card) == id }.suffix(6))
            do {
                let needs = self.needs(folder, id).compactMap { self.course($0.0)?.concept($0.1)?.1 }
                let said = try await Claude.ask(key: apiKey, model: model, system: Writer.system, text: Writer.prompt(c, needs: needs, asked))
                if let card = Writer.read(said, c, at: wall) {
                    saved.prepared["\(folder)|\(id)"] = card
                    persist()
                }
            } catch {
                writingQueue.removeAll()
                return
            }
        }
    }

    // MARK: syncing

    func syncNow() async {
        guard !author.busy else { return }
        saveDraft()
        if await sync.run() {
            reload()
            if sheet == nil { objectWillChange.send() }
        }
    }

    func syncLater() {
        syncSoon?.cancel()
        syncSoon = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 8_000_000_000)
            guard !Task.isCancelled, let self, self.sync.paired, !self.author.busy else { return }
            if await self.sync.run() {
                let current = self.sheet
                self.courses = Store.loadCourses(offset: self.offset)
                self.sheet = current
            }
        }
    }

    #if DEBUG
    func demoMark(_ said: String) {
        guard case let (_, _, card)? = card(), case .card(let folder, let key)? = sheet?.current else { return }
        let at = wall
        let job = Job(folder: folder, key: key, card: card, at: at, prompt: "", needs: [], pictures: canvas.pictures(prefix: "\(at)"))
        removeDraft(folder, key)
        next()
        marked(job, verdict: Grader.read(said), error: nil)
    }
    #endif

    func woke() {
        tick = Date()
        resumeMarking()
    }
}
