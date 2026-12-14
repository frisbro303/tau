import Foundation

enum Loader {
    static func course(_ folder: String, offset: Int, problems: inout [String]) -> Course? {
        let dir = Store.tutor.appendingPathComponent(folder)
        func text(_ name: String) -> String? { Store.read(dir.appendingPathComponent(name)) }
        guard let outlineText = text("course.json") else {
            problems.append("there's no \(folder)/course.json")
            return nil
        }
        guard let outline = decoded(Outline.self, outlineText, "course.json", into: &problems) else { return nil }
        let course = Course(folder: folder, outline: outline)
        if course.outline.title.isEmpty { course.outline.title = folder }
        if let sourcesText = text("sources.json") {
            if let sources = decoded([String: Source].self, sourcesText, "sources.json", into: &problems) { course.sources = sources }
        } else {
            problems.append("there's no sources.json")
        }
        for id in outline.slides {
            let typ = text("\(id).typ") ?? ""
            if typ.trimmed.isEmpty { problems.append("\(id) has no slide (\(id).typ)") }
            guard let lessonText = text("\(id).json") else {
                problems.append("there's no \(id).json")
                continue
            }
            guard let lesson = decoded(Lesson.self, lessonText, "\(id).json", into: &problems) else { continue }
            guard !lesson.concepts.isEmpty else {
                problems.append("\(id).json teaches no concepts")
                continue
            }
            course.slides.append(Slide(id: id, title: lesson.title, cites: lesson.cites, text: typ))
            course.concepts += lesson.concepts.map { Concept(id: $0.id, title: $0.title, lesson: id, needs: $0.needs, teach: $0.teach, card: $0.card, written: $0.recall) }
        }
        if let exercisesText = text("\(EXERCISES).json"), let lesson = decoded(Lesson.self, exercisesText, "\(EXERCISES).json", into: &problems) {
            course.slides.append(Slide(id: EXERCISES, title: lesson.title, cites: lesson.cites, text: ""))
            course.concepts += lesson.concepts.map { Concept(id: $0.id, title: $0.title, lesson: EXERCISES, needs: $0.needs, teach: $0.teach, card: $0.card, written: nil) }
        }
        course.reviews = parseLines(text("reviews.jsonl") ?? "") { (r: Review) in r.at }
        course.attempts = parseLines(text("answers.jsonl") ?? "") { (a: Attempt) in a.at }
        course.replay(offset)
        return course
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
            problems.append("\(name): \(place(context.codingPath))\(key.stringValue) is missing")
        } catch let DecodingError.typeMismatch(_, context) {
            problems.append("\(name): \(place(context.codingPath))\(context.debugDescription)")
        } catch let DecodingError.valueNotFound(_, context) {
            problems.append("\(name): \(place(context.codingPath))\(context.debugDescription)")
        } catch let DecodingError.dataCorrupted(context) {
            problems.append("\(name): \(place(context.codingPath))\(context.debugDescription)")
        } catch {
            problems.append("\(name): \(error.localizedDescription)")
        }
        return nil
    }

    private static func place(_ path: [CodingKey]) -> String {
        path.isEmpty ? "" : "at " + path.map { $0.intValue.map(String.init) ?? $0.stringValue }.joined(separator: ".") + ": "
    }
}
