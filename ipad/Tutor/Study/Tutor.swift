import Foundation
import PencilKit
import SwiftUI

@MainActor
final class Tutor: ObservableObject {
    static let idle: Int64 = 10 * 60_000
    static let needsDepth = 2
    static let needsShown = 8
    static let returnAfter: Int64 = 10 * 60_000
    static let easyScore = 95.0
    static let againAfter = 3

    @Published var courses: [Course] = []
    @Published var sheet: Sheet?
    @Published var saved = Saved.load()
    @Published var message: String?
    @Published var authoring = false
    @Published var tick = Date()
    @Published var apiKey: String = Keychain.get("anthropic") ?? ""
    @Published var model: String = UserDefaults.standard.string(forKey: "model") ?? Claude.defaultModel
    @Published var studied: [Studied] = Store.loadStudied()
    @Published var retention: Double = Fsrs.retention

    let canvas = CanvasModel()
    let author = Author()
    var marker: Task<Void, Never>?
    var draftSave: Task<Void, Never>?
    var clock: (at: Int64, active: Int64, folder: String, kind: String)?

    var able: Bool { !apiKey.trimmed.isEmpty }

    init() {
        Store.prepare()
        if saved.read == nil { saved.read = wall - 12 * 3_600_000 }
        reload()
        canvas.changed = { [weak self] in self?.drafted() }
        author.tutor = self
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
    }

    func removeCourse(_ folder: String) { setRemoved(folder, true) }

    func restoreCourse(_ folder: String) { setRemoved(folder, false) }

    private func setRemoved(_ folder: String, _ removed: Bool) {
        let file = Store.tutor.appendingPathComponent(folder).appendingPathComponent("course.json")
        guard let data = try? Data(contentsOf: file), var outline = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return }
        if removed { outline["removed"] = true } else { outline.removeValue(forKey: "removed") }
        guard let out = try? JSONSerialization.data(withJSONObject: outline, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) else { return }
        try? out.write(to: file, options: .atomic)
        reload()
    }

    func removedCourses() -> [(folder: String, title: String)] {
        let folders = ((try? FileManager.default.contentsOfDirectory(atPath: Store.tutor.path)) ?? []).filter { !$0.hasPrefix(".") }.sorted()
        return folders.compactMap { folder in
            let file = Store.tutor.appendingPathComponent(folder).appendingPathComponent("course.json")
            guard let data = try? Data(contentsOf: file), let outline = try? JSONDecoder().decode(Outline.self, from: data), outline.removed else { return nil }
            return (folder, outline.title.isEmpty ? folder : outline.title)
        }
    }

    func setKey(_ key: String) {
        apiKey = key.trimmed
        Keychain.set("anthropic", apiKey)
        resumeMarking()
    }

    func setModel(_ name: String) {
        model = name.trimmed.isEmpty ? Claude.defaultModel : name.trimmed
        UserDefaults.standard.set(model, forKey: "model")
    }

    func setRetention(_ r: Double) {
        UserDefaults.standard.set(r, forKey: "retention")
        retention = Fsrs.retention
        mapCache = nil
    }

    func persist() { saved.save() }

    func woke() {
        tick = Date()
        resumeMarking()
    }

    var marking: Set<ConceptRef> { Set(saved.marking.map(\.ref)) }

    func waiting() -> Set<ConceptRef> {
        Set(unread().compactMap { item -> ConceptRef? in
            guard case .feedback(let at) = item else { return nil }
            return feedback(at)?.ref
        })
    }

    var scheduler: Scheduler { Scheduler(courses: courses, today: today, offset: offset, marking: marking, waiting: waiting()) }

    func concept(_ ref: ConceptRef) -> (Course, Concept)? {
        guard let course = course(ref.folder), let concept = course.concept(ref.id) else { return nil }
        return (course, concept)
    }

    func faded(_ scope: Scope) -> [ConceptRef] { scheduler.faded(scope) }

    func hasWork(_ scope: Scope) -> Bool {
        let scheduler = self.scheduler
        return !unread(scope).isEmpty || scheduler.nextCourse(scope) != nil || !scheduler.faded(scope).isEmpty
    }

    func needs(_ ref: ConceptRef) -> [(Course, Concept)] {
        Array(scheduler.prerequisites(ref, depth: Tutor.needsDepth).filter { $0.0.seen($0.1) }.prefix(Tutor.needsShown))
    }

    func slideText(_ course: Course, _ concept: Concept) -> String { course.slide(concept.lesson)?.text ?? "" }

    func begun(_ course: Course, _ lesson: String) -> Bool {
        let marking = self.marking
        return course.lessonConcepts(lesson).contains { course.seen($0) || marking.contains(course.ref($0)) }
    }
}
