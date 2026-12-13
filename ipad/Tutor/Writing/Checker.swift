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
        var errors = await typeset(source, root: root)
        for _ in 0..<6 {
            let missing = Packages.missing(errors)
            guard !missing.isEmpty else { break }
            var got = false
            for (namespace, name, version) in missing {
                if (try? await Packages.download(namespace, name, version)) != nil { got = true }
            }
            guard got else { break }
            errors = await typeset(source, root: root)
        }
        return errors
    }

    static func decoded<T: Decodable>(_ type: T.Type, _ text: String, _ name: String, into problems: inout [String]) -> T? {
        if let line = Files.trailingComma(text) {
            problems.append("\(name): a trailing comma on line \(line)")
            return nil
        }
        do {
            _ = try JSONSerialization.jsonObject(with: Data(text.utf8))
        } catch {
            problems.append("\(name): \((error as NSError).userInfo[NSDebugDescriptionErrorKey] as? String ?? "isn't valid JSON")")
            return nil
        }
        do {
            return try JSONDecoder().decode(type, from: Data(text.utf8))
        } catch let DecodingError.keyNotFound(key, context) {
            problems.append("\(name): \(where_(context.codingPath))\(key.stringValue) is missing")
        } catch let DecodingError.typeMismatch(_, context) {
            problems.append("\(name): \(where_(context.codingPath))\(context.debugDescription)")
        } catch let DecodingError.valueNotFound(_, context) {
            problems.append("\(name): \(where_(context.codingPath))\(context.debugDescription)")
        } catch let DecodingError.dataCorrupted(context) {
            problems.append("\(name): \(where_(context.codingPath))\(context.debugDescription)")
        } catch {
            problems.append("\(name): \(error.localizedDescription)")
        }
        return nil
    }

    static func where_(_ path: [CodingKey]) -> String {
        path.isEmpty ? "" : "at " + path.map { $0.intValue.map(String.init) ?? $0.stringValue }.joined(separator: ".") + ": "
    }

    static func problems(_ folder: String, offset: Int) async -> [String] {
        var folder = folder.trimmed
        while folder.hasSuffix("/") { folder.removeLast() }
        guard !folder.isEmpty, !folder.contains("/"), !folder.hasPrefix(".") else { return ["\(folder) isn't a course's folder"] }
        let dir = Store.tutor.appendingPathComponent(folder)
        func text(_ name: String) -> String? { Store.read(dir.appendingPathComponent(name)) }
        var problems: [String] = []
        guard let outlineText = text("course.json") else { return ["there's no \(folder)/course.json"] }
        guard let outline = decoded(Outline.self, outlineText, "course.json", into: &problems) else { return problems }
        let course = Course(folder: folder, outline: outline)
        if let sourcesText = text("sources.json") {
            if let sources = decoded([String: Source].self, sourcesText, "sources.json", into: &problems) { course.sources = sources }
        } else {
            problems.append("there's no sources.json")
        }
        var slides: [(String, String)] = []
        for id in outline.slides {
            let slide = text("\(id).typ") ?? ""
            if slide.trimmed.isEmpty { problems.append("\(id) has no slide (\(id).typ)") }
            slides.append((id, slide))
            guard let lessonText = text("\(id).json") else {
                problems.append("there's no \(id).json")
                continue
            }
            guard let lesson = decoded(Lesson.self, lessonText, "\(id).json", into: &problems) else { continue }
            if lesson.concepts.isEmpty {
                problems.append("\(id).json teaches no concepts")
                continue
            }
            course.concepts += Concept.taught(id, lesson, slide)
        }
        course.reviews = parseLines(text("reviews.jsonl") ?? "") { (r: Review) in r.at }
        course.replay(offset)
        problems += checked(course)
        problems += unquoted(course, dir)
        var courses = Store.loadCourses(offset: offset).filter { $0.folder != folder }
        courses.append(course)
        let members = Corpus.members(courses, course.map)
        if let me = members.firstIndex(where: { $0.folder == folder }) {
            for concept in course.concepts {
                for need in concept.needs where Corpus.resolve(members, me, need) == nil {
                    problems.append("\(concept.id) needs \(need), which isn't a concept here or in its group")
                }
            }
        }
        let root = dir.path
        for (id, slide) in slides where !slide.trimmed.isEmpty {
            for error in await typesets(slide, root: root) { problems.append("\(id).typ doesn't typeset: \(error)") }
        }
        for concept in course.concepts {
            if !concept.teach.trimmed.isEmpty {
                for error in await typesets(concept.teach, root: root) { problems.append("\(concept.lesson).json, concept \(concept.id), teach doesn't typeset: \(error)") }
            }
            if concept.id == course.lessonConcepts(concept.lesson).first?.id, !concept.tryFirst.trimmed.isEmpty {
                for error in await typesets(concept.tryFirst, root: root) { problems.append("\(concept.lesson).json, try doesn't typeset: \(error)") }
            }
            for card in concept.cards {
                let whose = "\(concept.lesson).json, concept \(concept.id)"
                var pieces = [("q", card.q), ("a", card.a)]
                pieces += card.steps.enumerated().map { ("step \($0.offset + 1)", $0.element) }
                pieces += card.points.enumerated().map { ("point \($0.offset + 1)", $0.element) }
                pieces += card.options.enumerated().map { ("option \($0.offset + 1)", $0.element) }
                pieces.append(("sheet", card.sheet))
                for (part, source) in pieces where !source.trimmed.isEmpty {
                    for error in await typesets(source, root: root) { problems.append("\(whose), \(part) doesn't typeset: \(error)") }
                }
            }
        }
        return problems
    }

    static func checked(_ course: Course) -> [String] {
        var problems: [String] = []
        var ids = Set<String>()
        for (at, concept) in course.concepts.enumerated() {
            if !ids.insert(concept.id).inserted { problems.append("two concepts are called \(concept.id)") }
            if concept.id.contains("/") { problems.append("\(concept.id) has a / in its id") }
            if concept.cards.isEmpty { problems.append("\(concept.id) has no cards") }
            let first = at == 0 || course.concepts[at - 1].lesson != concept.lesson
            if first && concept.cites.isEmpty { problems.append("\(concept.lesson)'s slide cites nothing") }
            var cites: [(String, Cite)] = first ? concept.cites.map { ("\(concept.lesson)'s slide", $0) } : []
            for card in concept.cards {
                let key = cardKey(concept.id, card.id)
                if card.kind == .problem && card.steps.isEmpty { problems.append("problem \(key) has no steps") }
                if card.kind == .write && card.a.trimmed.isEmpty && card.points.isEmpty { problems.append("\(key) has nothing to grade by: no answer or points") }
                if card.kind == .choose {
                    if card.options.count < 2 { problems.append("choice \(key) needs at least two options") }
                    if !(card.answer.map { card.options.indices.contains($0) } ?? false) { problems.append("choice \(key) has no answer: the index, from 0, of its right option") }
                }
                if card.kind == .recall && !card.sheet.trimmed.isEmpty { problems.append("recall card \(key) has a sheet; only problems and explanations do") }
                if let cite = card.cite { cites.append(("card \(key)", cite)) } else { problems.append("card \(key) cites nothing") }
            }
            for (whose, cite) in cites {
                if course.sources[cite.source] == nil { problems.append("\(whose) cites \(cite.source), which isn't in sources.json") }
                if cite.quote.trimmed.isEmpty { problems.append("\(whose) has no quote") }
            }
        }
        return problems
    }

    static func unquoted(_ course: Course, _ dir: URL) -> [String] {
        var problems: [String] = []
        for (key, source) in course.sources.sorted(by: { $0.key < $1.key }) {
            guard let file = source.file else { continue }
            let text = Store.read(dir.appendingPathComponent(file)).map(Files.normalized) ?? ""
            if text.isEmpty {
                problems.append("\(key)'s text (\(file)) is missing")
                continue
            }
            for (at, concept) in course.concepts.enumerated() {
                let first = at == 0 || course.concepts[at - 1].lesson != concept.lesson
                var cites: [(String, Cite)] = first ? concept.cites.map { ("\(concept.lesson)'s slide", $0) } : []
                cites += concept.cards.compactMap { card in card.cite.map { ("card \(cardKey(concept.id, card.id))", $0) } }
                for (whose, cite) in cites where cite.source == key && !cite.quote.trimmed.isEmpty && !text.contains(Files.normalized(cite.quote)) {
                    problems.append("\(whose) quotes what isn't in \(key)")
                }
            }
        }
        return problems
    }
}
