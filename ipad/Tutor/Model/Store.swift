import Foundation
import Security

enum Store {
    static let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    static let tutor = documents.appendingPathComponent("tutor", isDirectory: true)
    static let packages = documents.appendingPathComponent("packages", isDirectory: true)
    static let work = documents.appendingPathComponent("work", isDirectory: true)
    static let drafts = documents.appendingPathComponent("drafts", isDirectory: true)
    static let stateFile = documents.appendingPathComponent("state.json")
    static let studyFile = documents.appendingPathComponent("study.jsonl")
    static let logs: Set<String> = ["reviews.jsonl", "answers.jsonl"]

    static func prepare() {
        let fm = FileManager.default
        for dir in [tutor, packages, work, drafts] {
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        }
    }

    static func read(_ url: URL) -> String? { try? String(contentsOf: url, encoding: .utf8) }

    static func append(_ folder: String, _ name: String, _ line: String) {
        let file = tutor.appendingPathComponent(folder).appendingPathComponent(name)
        let had = read(file) ?? ""
        let text = (had.isEmpty || had.hasSuffix("\n") ? "" : "\n") + line + "\n"
        if let handle = try? FileHandle(forWritingTo: file) {
            handle.seekToEndOfFile()
            handle.write(Data(text.utf8))
            try? handle.close()
        } else {
            try? text.write(to: file, atomically: true, encoding: .utf8)
        }
    }

    static func loadCourses(offset: Int) -> [Course] {
        let fm = FileManager.default
        let folders = ((try? fm.contentsOfDirectory(atPath: tutor.path)) ?? []).filter { !$0.hasPrefix(".") }.sorted()
        var courses: [Course] = []
        let decoder = JSONDecoder()
        for folder in folders {
            let dir = tutor.appendingPathComponent(folder)
            func text(_ name: String) -> String? { read(dir.appendingPathComponent(name)) }
            guard let outlineText = text("course.json"), let outline = try? decoder.decode(Outline.self, from: Data(outlineText.utf8)), !outline.removed else { continue }
            let course = Course(folder: folder, outline: outline)
            if course.outline.title.isEmpty { course.outline.title = folder }
            if let sources = text("sources.json").flatMap({ try? decoder.decode([String: Source].self, from: Data($0.utf8)) }) {
                course.sources = sources
            }
            for id in outline.slides {
                let slide = text("\(id).typ") ?? ""
                guard let lessonText = text("\(id).json"), let lesson = try? decoder.decode(Lesson.self, from: Data(lessonText.utf8)), !lesson.concepts.isEmpty else { continue }
                course.concepts += Concept.taught(id, lesson, slide)
            }
            course.reviews = parseLines(text("reviews.jsonl") ?? "") { (r: Review) in r.at }
            course.attempts = parseLines(text("answers.jsonl") ?? "") { (a: Attempt) in a.at }
            course.replay(offset)
            courses.append(course)
        }
        courses.sort { a, b in
            let ka = a.outline.group.isEmpty ? (a.outline.title, "", a.folder) : (a.outline.group, a.outline.title, a.folder)
            let kb = b.outline.group.isEmpty ? (b.outline.title, "", b.folder) : (b.outline.group, b.outline.title, b.folder)
            return ka < kb
        }
        return courses
    }

    static func logStudied(_ studied: Studied) {
        guard let line = jsonLine(studied) else { return }
        let text = line + "\n"
        if let handle = try? FileHandle(forWritingTo: studyFile) {
            handle.seekToEndOfFile()
            handle.write(Data(text.utf8))
            try? handle.close()
        } else {
            try? text.write(to: studyFile, atomically: true, encoding: .utf8)
        }
    }

    static func loadStudied() -> [Studied] {
        parseLines(read(studyFile) ?? "") { (s: Studied) in s.at }
    }

    static func draftURL(_ folder: String, _ key: String) -> URL {
        let safe = "\(folder)|\(key)".map { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" ? String($0) : "~" }.joined()
        return drafts.appendingPathComponent(safe + ".drawing")
    }
}

struct Saved: Codable {
    var prepared: [String: Card] = [:]
    var marking: [Job] = []
    var returned: [Returned] = []
    var read: Int64?
    var seen: [Int64] = []
    var localQueue: [Job] = []
    var localMarks: [String: LocalMark] = [:]

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        prepared = (try? c.decodeIfPresent([String: Card].self, forKey: .prepared)) ?? [:]
        marking = (try? c.decodeIfPresent([Job].self, forKey: .marking)) ?? []
        returned = (try? c.decodeIfPresent([Returned].self, forKey: .returned)) ?? []
        read = try? c.decodeIfPresent(Int64.self, forKey: .read)
        seen = (try? c.decodeIfPresent([Int64].self, forKey: .seen)) ?? []
        localQueue = (try? c.decodeIfPresent([Job].self, forKey: .localQueue)) ?? []
        localMarks = (try? c.decodeIfPresent([String: LocalMark].self, forKey: .localMarks)) ?? [:]
    }

    static func load() -> Saved {
        guard let data = try? Data(contentsOf: Store.stateFile), let saved = try? JSONDecoder().decode(Saved.self, from: data) else { return Saved() }
        return saved
    }

    func save() {
        guard let data = try? JSONEncoder().encode(self) else { return }
        try? data.write(to: Store.stateFile, options: .atomic)
    }
}

struct Studied: Codable, Equatable {
    var at: Int64
    var seconds: Double
    var folder: String
    var kind: String
}

struct LocalMark: Codable, Equatable {
    var folder: String
    var key: String
    var model: String
    var verdict: Verdict?
    var error: String?
    var raw: String?
    var seconds: Double = 0
}

struct Job: Codable, Equatable {
    var folder: String
    var key: String
    var card: Card
    var at: Int64
    var prompt: String
    var needs: [[String]]
    var pictures: [Picture]
    var failures: Int = 0
    var error: String?
}

struct Returned: Codable, Equatable {
    var at: Int64
    var folder: String
    var key: String
    var card: Card?
    var answer: String
    var verdict: Verdict?
    var error: String?
    var pictures: [Picture] = []
}
