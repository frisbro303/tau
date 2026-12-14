import Compression
import Foundation
import PDFKit
import UIKit

enum Checker {
    static let queue = DispatchQueue(label: "tutor.check", qos: .userInitiated)

    static func typeset(_ source: String, root: String) async -> [String] {
        await withCheckedContinuation { continuation in
            queue.async {
                let found: String? = source.withCString { src in
                    root.withCString { rootPtr in
                        Store.packages.path.withCString { packages in
                            guard let said = tt_check(src, rootPtr, packages) else { return nil }
                            defer { tt_free_string(said) }
                            return String(cString: said)
                        }
                    }
                }
                continuation.resume(returning: found.map { $0.components(separatedBy: "\n").filter { !$0.isEmpty } } ?? [])
            }
        }
    }

    static func typesets(_ source: String, root: String) async -> [String] {
        await Packages.fetchingMissing({ await typeset(source, root: root) }) { $0 }
    }

    static func problems(_ folder: String, offset: Int) async -> [String] {
        var folder = folder.trimmed
        while folder.hasSuffix("/") { folder.removeLast() }
        guard !folder.isEmpty, !folder.contains("/"), !folder.hasPrefix(".") else { return ["\(folder) isn't a course's folder"] }
        var problems: [String] = []
        guard let course = Loader.course(folder, offset: offset, problems: &problems) else { return problems }
        let dir = Store.tutor.appendingPathComponent(folder)
        problems += checked(course)
        problems += unquoted(course, dir)
        let courses = Store.loadCourses(offset: offset).filter { $0.folder != folder } + [course]
        for concept in course.concepts {
            for need in concept.needs where Corpus.resolve(courses, from: course, need) == nil {
                problems.append("\(concept.id) needs \(need), which isn't a concept here or in its group")
            }
        }
        let root = dir.path
        for slide in course.slides where !slide.text.trimmed.isEmpty {
            for error in await typesets(slide.text, root: root) { problems.append("\(slide.id).typ doesn't typeset: \(error)") }
        }
        for concept in course.concepts {
            let whose = "\(concept.lesson).json, concept \(concept.id)"
            let card = concept.card
            var pieces = [("teach", concept.teach), ("q", card.q), ("a", card.a), ("front", concept.written?.front ?? ""), ("back", concept.written?.back ?? "")]
            pieces += card.steps.enumerated().map { ("step \($0.offset + 1)", $0.element) }
            pieces += card.points.enumerated().map { ("point \($0.offset + 1)", $0.element) }
            for (part, source) in pieces where !source.trimmed.isEmpty {
                for error in await typesets(source, root: root) { problems.append("\(whose), \(part) doesn't typeset: \(error)") }
            }
        }
        return problems
    }

    static func cites(_ course: Course) -> [(String, Cite)] {
        var cites: [(String, Cite)] = []
        for slide in course.slides {
            cites += slide.cites.map { ("\(slide.id)'s slide", $0) }
            for concept in course.lessonConcepts(slide.id) {
                if let cite = concept.card.cite { cites.append(("card \(cardKey(concept.id, concept.card.id))", cite)) }
            }
        }
        return cites
    }

    static func checked(_ course: Course) -> [String] {
        var problems: [String] = []
        var ids = Set<String>()
        for slide in course.slides where slide.cites.isEmpty && slide.id != EXERCISES { problems.append("\(slide.id)'s slide cites nothing") }
        for concept in course.concepts {
            if !ids.insert(concept.id).inserted { problems.append("two concepts are called \(concept.id)") }
            if concept.id.contains("/") { problems.append("\(concept.id) has a / in its id") }
            let key = cardKey(concept.id, concept.card.id)
            if concept.card.steps.isEmpty { problems.append("problem \(key) has no steps") }
            if concept.card.cite == nil { problems.append("card \(key) cites nothing") }
            if concept.exercise && concept.needs.count < 2 { problems.append("chapter problem \(concept.id) needs fewer than two concepts") }
            if concept.written == nil && !concept.exercise { problems.append("\(concept.id) has no recall card (front and back)") }
        }
        for (whose, cite) in cites(course) {
            if course.sources[cite.source] == nil { problems.append("\(whose) cites \(cite.source), which isn't in sources.json") }
            if cite.quote.trimmed.isEmpty { problems.append("\(whose) has no quote") }
        }
        return problems
    }

    static func unquoted(_ course: Course, _ dir: URL) -> [String] {
        var problems: [String] = []
        let cites = self.cites(course)
        for (key, source) in course.sources.sorted(by: { $0.key < $1.key }) {
            guard let file = source.file else { continue }
            let text = Store.read(dir.appendingPathComponent(file)).map(Files.normalized) ?? ""
            if text.isEmpty {
                problems.append("\(key)'s text (\(file)) is missing")
                continue
            }
            for (whose, cite) in cites where cite.source == key && !cite.quote.trimmed.isEmpty && !text.contains(Files.normalized(cite.quote)) {
                problems.append("\(whose) quotes what isn't in \(key)")
            }
        }
        return problems
    }
}
