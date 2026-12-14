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

    static func append(_ folder: String, _ name: String, _ value: some Encodable) {
        appendLine(value, to: tutor.appendingPathComponent(folder).appendingPathComponent(name))
    }

    static func appendLine(_ value: some Encodable, to file: URL) {
        guard let line = jsonLine(value) else { return }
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
        let folders = ((try? FileManager.default.contentsOfDirectory(atPath: tutor.path)) ?? []).filter { !$0.hasPrefix(".") }.sorted()
        var ignored: [String] = []
        let courses = folders.compactMap { Loader.course($0, offset: offset, problems: &ignored) }.filter { !$0.outline.removed }
        func key(_ course: Course) -> [String] {
            course.outline.group.isEmpty ? [course.outline.title, "", course.folder] : [course.outline.group, course.outline.title, course.folder]
        }
        return courses.sorted { key($0).lexicographicallyPrecedes(key($1)) }
    }

    static func logStudied(_ studied: Studied) {
        appendLine(studied, to: studyFile)
    }

    static func loadStudied() -> [Studied] {
        parseLines(read(studyFile) ?? "") { (s: Studied) in s.at }
    }

    static func draftURL(_ ref: ConceptRef) -> URL {
        let safe = "\(ref.folder)|\(cardKey(ref.id, FIRST))".map { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" ? String($0) : "~" }.joined()
        return drafts.appendingPathComponent(safe + ".drawing")
    }
}

struct Saved: Codable {
    var prepared: [String: Card] = [:]
    var marking: [Job] = []
    var returned: [Returned] = []
    var read: Int64?
    var seen: [Int64] = []

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        prepared = c.lenient(.prepared) ?? [:]
        marking = c.lenient(.marking) ?? []
        returned = c.lenient(.returned) ?? []
        read = c.lenient(.read)
        seen = c.lenient(.seen) ?? []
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

    var ref: ConceptRef { ConceptRef(folder: folder, id: conceptOf(key)) }
    var prerequisites: [ConceptRef] { needs.compactMap { $0.count == 2 ? ConceptRef(folder: $0[0], id: $0[1]) : nil } }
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

    var ref: ConceptRef { ConceptRef(folder: folder, id: conceptOf(key)) }
}
