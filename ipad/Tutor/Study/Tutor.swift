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
    @Published var localState: String?
    @Published var model: String = UserDefaults.standard.string(forKey: "model") ?? Claude.defaultModel
    @Published var studied: [Studied] = Store.loadStudied()

    let canvas = CanvasModel()
    let author = Author()
    var marker: Task<Void, Never>?
    var localTask: Task<Void, Never>?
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

    func newLesson(_ scope: Scope) -> [Item] {
        guard let course = nextCourse(scope), let at = nextNew(course, scope) else { return [] }
        let (fresh, slide) = lesson(course, at)
        var items: [Item] = slide ? [.slide(course.folder, course.concepts[at].id)] : []
        items += fresh.compactMap { i in course.concepts[i].cards.first.map { Item.card(course.folder, cardKey(course.concepts[i].id, $0.id)) } }
        return items
    }
}
