import Foundation
import PencilKit
import SwiftUI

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
    @Published var authoring = false
    @Published var tick = Date()
    @Published var apiKey: String = Keychain.get("anthropic") ?? ""
    @Published var model: String = UserDefaults.standard.string(forKey: "model") ?? Claude.defaultModel
    @Published var studied: [Studied] = Store.loadStudied()
    @Published var ratio: Int = min(max(UserDefaults.standard.object(forKey: "reviewsPerNew") as? Int ?? 3, 1), 10)

    let canvas = CanvasModel()
    let author = Author()
    var marker: Task<Void, Never>?
    var writer: Task<Void, Never>?
    var writingQueue: [(String, String)] = []
    var draftSave: Task<Void, Never>?
    var clock: (at: Int64, active: Int64, folder: String, kind: String)?

    var able: Bool { !apiKey.trimmed.isEmpty }

    init() {
        Store.prepare()
        if saved.read == nil { saved.read = wall - 12 * 3_600_000 }
        reload()
        canvas.changed = { [weak self] in self?.drafted() }
        author.tutor = self
        #if DEBUG
        if let key = ProcessInfo.processInfo.environment["TUTOR_API_KEY"]?.trimmed, !key.isEmpty, key != apiKey { setKey(key) }
        #endif
    }

    var wall: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
    var offset: Int { TimeZone.current.secondsFromGMT() / 60 }
    var today: Int64 { day(wall, offset) }

    func course(_ folder: String) -> Course? { courses.first { $0.folder == folder } }

    var mapCache: (String, CorpusMap)?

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

    func setRatio(_ n: Int) {
        ratio = min(max(n, 1), 10)
        UserDefaults.standard.set(ratio, forKey: "reviewsPerNew")
    }

    func persist() { saved.save() }

    var marking: Set<String> {
        Set(saved.marking.map { "\($0.folder)|\(conceptOf($0.key))" })
    }

    func recall(_ state: ConceptState) -> Double {
        Fsrs().retrievability(Double(today - state.lastDay), state.memory.stability)
    }

    func waiting() -> Set<String> {
        Set(unread().compactMap { item -> String? in
            guard case .feedback(let at) = item, let returned = feedback(at) else { return nil }
            return "\(returned.folder)|\(conceptOf(returned.key))"
        })
    }

    func faded(_ scope: Scope) -> [(folder: String, key: String)] {
        let marking = self.marking
        let waiting = self.waiting()
        var out: [(Double, String, String)] = []
        for course in courses where scope.holds(course) {
            for c in course.concepts where scope.holds(course, c) {
                let id = "\(course.folder)|\(c.id)"
                guard let state = course.states[c.id], !marking.contains(id), !waiting.contains(id), let key = course.pick(c) else { continue }
                let r = recall(state)
                if r < Fsrs.retention { out.append((r, course.folder, key)) }
            }
        }
        return out.enumerated().sorted { $0.element.0 == $1.element.0 ? $0.offset < $1.offset : $0.element.0 < $1.element.0 }.map { (folder: $0.element.1, key: $0.element.2) }
    }

    func hasWork(_ scope: Scope) -> Bool {
        !unread(scope).isEmpty || nextCourse(scope) != nil || !faded(scope).isEmpty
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

    func nextNew(_ course: Course, _ scope: Scope = .all) -> Int? {
        let marking = self.marking
        return course.concepts.firstIndex { scope.holds(course, $0) && !course.seen($0) && !$0.cards.isEmpty && !marking.contains("\(course.folder)|\($0.id)") }
    }

    func nextCourse(_ scope: Scope) -> Course? {
        let open = courses.filter { scope.holds($0) && nextNew($0, scope) != nil }
        if let c = open.filter({ !$0.reviews.isEmpty }).max(by: { ($0.reviews.last?.at ?? 0) < ($1.reviews.last?.at ?? 0) }) { return c }
        return open.first
    }

    func directNeeds(_ course: Course, _ c: Concept) -> [(Course, Concept)] {
        let members = Corpus.members(courses, course.map)
        guard let from = members.firstIndex(where: { $0.folder == course.folder }) else { return [] }
        return c.needs.compactMap { Corpus.resolve(members, from, $0) }.map { (members[$0.0], members[$0.0].concepts[$0.1]) }
    }

    func passed(_ course: Course, _ c: Concept) -> Bool {
        guard let last = course.reviews.last(where: { $0.concept == c.id && $0.via == nil }) else { return true }
        return last.scoreOrGrade >= 50
    }

    func newWork(_ scope: Scope, busy: Set<String> = []) -> [Item] {
        let marking = self.marking
        let waiting = self.waiting()
        let open = courses.filter { scope.holds($0) && nextNew($0, scope) != nil }
        let recent = open.filter { !$0.reviews.isEmpty }.sorted { ($0.reviews.last?.at ?? 0) > ($1.reviews.last?.at ?? 0) }
        let ordered = recent + open.filter { $0.reviews.isEmpty }
        for course in ordered {
            candidates: for c in course.concepts where scope.holds(course, c) && !course.seen(c) && !c.cards.isEmpty {
                let id = "\(course.folder)|\(c.id)"
                if marking.contains(id) || busy.contains(id) { continue }
                for (home, need) in directNeeds(course, c) {
                    let nid = "\(home.folder)|\(need.id)"
                    if marking.contains(nid) || waiting.contains(nid) || busy.contains(nid) { continue candidates }
                    guard let state = home.states[need.id] else {
                        if scope.holds(home, need) { continue candidates }
                        continue
                    }
                    if recall(state) < Fsrs.retention || !passed(home, need) {
                        guard let key = home.pick(need) else { continue candidates }
                        return [.card(home.folder, key)]
                    }
                }
                guard let card = c.cards.first else { continue }
                let begun = course.lessonConcepts(c.lesson).contains { course.seen($0) || marking.contains("\(course.folder)|\($0.id)") }
                var items: [Item] = []
                if !begun && !c.tryFirst.trimmed.isEmpty { items.append(.attempt(course.folder, c.id)) }
                items.append(.slide(course.folder, c.id))
                items.append(.card(course.folder, cardKey(c.id, card.id)))
                return items
            }
        }
        return []
    }

    func begun(_ course: Course, _ lesson: String) -> Bool {
        let marking = self.marking
        return course.lessonConcepts(lesson).contains { course.seen($0) || marking.contains("\(course.folder)|\($0.id)") }
    }
}
