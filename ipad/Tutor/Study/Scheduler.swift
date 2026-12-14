import Foundation

struct Scheduler {
    static let passMark = 50.0
    static let problemEvery = 5

    let courses: [Course]
    let today: Int64
    let offset: Int
    let marking: Set<ConceptRef>
    let waiting: Set<ConceptRef>

    func course(_ folder: String) -> Course? { courses.first { $0.folder == folder } }

    func concept(_ ref: ConceptRef) -> (Course, Concept)? {
        guard let course = course(ref.folder), let concept = course.concept(ref.id) else { return nil }
        return (course, concept)
    }

    func recall(_ state: ConceptState) -> Double {
        Fsrs().retrievability(Double(today - state.lastDay), state.memory.stability)
    }

    func faded(_ course: Course, _ concept: Concept) -> Bool {
        course.states[concept.id].map { recall($0) < Fsrs.retention } ?? false
    }

    func passed(_ course: Course, _ concept: Concept) -> Bool {
        (course.lastAnswer(concept).map { $0.mark ?? 0 } ?? Scheduler.passMark) >= Scheduler.passMark
    }

    func review(_ ref: ConceptRef) -> Item {
        guard case let (course, concept)? = self.concept(ref) else { return .recall(ref) }
        let times = course.reviews.filter { $0.concept == concept.id && $0.via == nil }.count
        return (times + 1) % Scheduler.problemEvery == 0 ? .card(ref) : .recall(ref)
    }

    func faded(_ scope: Scope) -> [ConceptRef] {
        var out: [(Double, ConceptRef)] = []
        for course in courses where scope.holds(course) {
            for concept in course.concepts where scope.holds(course, concept) && !concept.exercise {
                let ref = course.ref(concept)
                guard let state = course.states[concept.id], !marking.contains(ref), !waiting.contains(ref) else { continue }
                let r = recall(state)
                if r < Fsrs.retention { out.append((r, ref)) }
            }
        }
        return out.sorted(on: \.0).map(\.1)
    }

    func prerequisites(_ ref: ConceptRef, depth: Int) -> [(Course, Concept)] {
        guard let start = concept(ref) else { return [] }
        var found: [(Course, Concept)] = []
        var seen: Set<ConceptRef> = [ref]
        var ring = [start]
        for _ in 0..<depth {
            var next: [(Course, Concept)] = []
            for (course, concept) in ring {
                for need in concept.needs {
                    guard let at = Corpus.resolve(courses, from: course, need), seen.insert(at.0.ref(at.1)).inserted else { continue }
                    found.append(at)
                    next.append(at)
                }
            }
            ring = next
        }
        return found
    }

    func ready(_ course: Course, _ exercise: Concept, held: Set<ConceptRef>) -> Bool {
        let answers = course.reviews.filter { $0.concept == exercise.id && $0.via == nil }
        if answers.contains(where: { ($0.mark ?? 0) >= Scheduler.passMark }) { return false }
        if let last = answers.last, day(last.at, offset) >= today { return false }
        guard !exercise.needs.isEmpty else { return false }
        return exercise.needs.allSatisfy { need in
            guard let (home, concept) = Corpus.resolve(courses, from: course, need) else { return false }
            return !held.contains(home.ref(concept)) && home.seen(concept) && passed(home, concept) && !faded(home, concept)
        }
    }

    func open(_ scope: Scope, busy: Set<ConceptRef> = []) -> [(Course, Concept)] {
        let held = marking.union(waiting).union(busy)
        return courses.filter(scope.holds).flatMap { course in
            course.concepts.filter { concept in
                let ref = course.ref(concept)
                guard scope.holds(course, concept), !marking.contains(ref), !busy.contains(ref) else { return false }
                return concept.exercise ? ready(course, concept, held: held) : !course.seen(concept)
            }.map { (course, $0) }
        }
    }

    func courses(_ scope: Scope) -> [Course] {
        var ordered: [Course] = []
        for (course, _) in open(scope) where !ordered.contains(where: { $0 === course }) { ordered.append(course) }
        let recent = ordered.filter { !$0.reviews.isEmpty }.sorted { ($0.reviews.last?.at ?? 0) > ($1.reviews.last?.at ?? 0) }
        return recent + ordered.filter { $0.reviews.isEmpty }
    }

    func nextCourse(_ scope: Scope) -> Course? { courses(scope).first }

    func newWork(_ scope: Scope, busy: Set<ConceptRef> = []) -> [Item] {
        let held = marking.union(waiting).union(busy)
        let open = self.open(scope, busy: busy)
        for course in courses(scope) {
            if let (home, exercise) = open.first(where: { $0.0 === course && $0.1.exercise }) { return [.card(home.ref(exercise))] }
            candidates: for (home, concept) in open where home === course {
                for (needHome, need) in prerequisites(home.ref(concept), depth: 1) {
                    let ref = needHome.ref(need)
                    if held.contains(ref) { continue candidates }
                    guard needHome.seen(need) else {
                        if scope.holds(needHome, need) { continue candidates }
                        continue
                    }
                    if !passed(needHome, need) { return [.card(ref)] }
                    if faded(needHome, need) { return [review(ref)] }
                }
                let ref = home.ref(concept)
                return [.slide(ref), .card(ref)]
            }
        }
        return []
    }
}
