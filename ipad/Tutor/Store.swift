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
        seed()
    }

    static func seed() {
        guard let bundled = Bundle.main.url(forResource: "Seed", withExtension: nil) else { return }
        let stamp = documents.appendingPathComponent(".seeded")
        let version = (Bundle.main.infoDictionary?["CFBundleVersion"] as? String ?? "0") + "-" + ((try? String(contentsOf: bundled.appendingPathComponent("stamp"), encoding: .utf8)) ?? "")
        if (try? String(contentsOf: stamp, encoding: .utf8)) == version { return }
        let fm = FileManager.default
        let started = ((try? fm.contentsOfDirectory(atPath: tutor.path)) ?? []).contains { !$0.hasPrefix(".") }
        for (from, to) in [(bundled.appendingPathComponent("tutor"), tutor), (bundled.appendingPathComponent("packages"), packages)] where !(started && to == tutor) {
            guard let walker = fm.enumerator(at: from, includingPropertiesForKeys: [.isDirectoryKey]) else { continue }
            for case let file as URL in walker {
                guard (try? file.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) != true else { continue }
                let relative = String(file.standardizedFileURL.path.dropFirst(from.standardizedFileURL.path.count + 1))
                let target = to.appendingPathComponent(relative)
                try? fm.createDirectory(at: target.deletingLastPathComponent(), withIntermediateDirectories: true)
                if logs.contains(file.lastPathComponent) {
                    let had = (try? String(contentsOf: target, encoding: .utf8)) ?? ""
                    let theirs = (try? String(contentsOf: file, encoding: .utf8)) ?? ""
                    try? union(had, theirs).write(to: target, atomically: true, encoding: .utf8)
                } else if !fm.fileExists(atPath: target.path) {
                    try? fm.copyItem(at: file, to: target)
                }
            }
        }
        try? version.write(to: stamp, atomically: true, encoding: .utf8)
    }

    static func lineKey(_ line: Substring) -> String? {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, let object = try? JSONSerialization.jsonObject(with: Data(trimmed.utf8)) as? [String: Any] else { return nil }
        guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes]) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func union(_ mine: String, _ theirs: String) -> String {
        var seen = Set<String>()
        var lines: [(Int64, Int, String)] = []
        for (n, line) in (mine.split(whereSeparator: \.isNewline) + theirs.split(whereSeparator: \.isNewline)).enumerated() {
            guard let key = lineKey(line), seen.insert(key).inserted else { continue }
            let at = ((try? JSONSerialization.jsonObject(with: Data(key.utf8))) as? [String: Any]).flatMap { Claude.number($0["at"]) }.map { Int64($0) } ?? 0
            lines.append((at, n, line.trimmingCharacters(in: .whitespaces)))
        }
        lines.sort { $0.0 == $1.0 ? $0.1 < $1.1 : $0.0 < $1.0 }
        return lines.map { $0.2 + "\n" }.joined()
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

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        prepared = (try? c.decodeIfPresent([String: Card].self, forKey: .prepared)) ?? [:]
        marking = (try? c.decodeIfPresent([Job].self, forKey: .marking)) ?? []
        returned = (try? c.decodeIfPresent([Returned].self, forKey: .returned)) ?? []
        read = try? c.decodeIfPresent(Int64.self, forKey: .read)
        seen = (try? c.decodeIfPresent([Int64].self, forKey: .seen)) ?? []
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

enum Keychain {
    static func get(_ account: String) -> String? {
        let query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "tutor", kSecAttrAccount as String: account, kSecReturnData as String: true]
        var item: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess, let data = item as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func set(_ account: String, _ value: String?) {
        let query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "tutor", kSecAttrAccount as String: account]
        SecItemDelete(query as CFDictionary)
        guard let value, !value.isEmpty else { return }
        var add = query
        add[kSecValueData as String] = Data(value.utf8)
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlock
        SecItemAdd(add as CFDictionary, nil)
    }
}
