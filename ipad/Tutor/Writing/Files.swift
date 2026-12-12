import Compression
import Foundation
import PDFKit
import UIKit

enum Files {
    struct Failure: Error, LocalizedError {
        let message: String
        init(_ message: String) { self.message = message }
        var errorDescription: String? { message }
    }

    static func url(_ path: String, writing: Bool) throws -> URL {
        var path = path.trimmed
        for prefix in ["~/.tau/tutor/", "tutor/", "./", "/"] where path.hasPrefix(prefix) { path = String(path.dropFirst(prefix.count)) }
        let parts = path.split(separator: "/", omittingEmptySubsequences: false).map(String.init)
        guard !path.isEmpty, parts.allSatisfy({ !$0.isEmpty && $0 != ".." && $0 != "." && !$0.hasPrefix(".") }) else { throw Failure("\(path) isn't a path in the tutor folder") }
        if writing {
            guard parts.count >= 2 else { throw Failure("Files go in a course's folder, like groups/course.json") }
            if parts.count == 2 && (Store.logs.contains(parts[1]) || parts[1] == "problems.txt") { throw Failure("\(parts[1]) isn't written by you") }
        }
        return Store.tutor.appendingPathComponent(path)
    }

    static func list(_ path: String) throws -> String {
        let root = path.trimmed.isEmpty ? Store.tutor : try url(path, writing: false)
        let fm = FileManager.default
        guard let walker = fm.enumerator(at: root, includingPropertiesForKeys: [.isRegularFileKey, .fileSizeKey], options: [.skipsHiddenFiles]) else { throw Failure("There's no \(path)") }
        let base = Store.tutor.standardizedFileURL.path
        var out: [String] = []
        for case let file as URL in walker {
            guard let values = try? file.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]), values.isRegularFile == true else { continue }
            out.append("\(file.standardizedFileURL.path.dropFirst(base.count + 1))  \(values.fileSize ?? 0) bytes")
            if out.count >= 2000 { break }
        }
        return out.isEmpty ? "Nothing there." : out.sorted().joined(separator: "\n")
    }

    static func read(_ path: String, offset: Int?, limit: Int?) throws -> String {
        let file = try url(path, writing: false)
        guard let text = Store.read(file) else { throw Failure("There's no \(path), or it isn't text") }
        let lines = text.components(separatedBy: "\n")
        let from = max((offset ?? 1) - 1, 0)
        let count = max(limit ?? 600, 1)
        guard from < lines.count else { return "\(path) has \(lines.count) lines." }
        var shown = lines[from..<min(from + count, lines.count)].joined(separator: "\n")
        var cut = false
        if shown.count > 60_000 {
            shown = String(shown.prefix(60_000))
            cut = true
        }
        let end = min(from + count, lines.count)
        if from == 0 && end == lines.count && !cut { return shown }
        return shown + "\n[lines \(from + 1)–\(end) of \(lines.count)\(cut ? ", cut at 60000 characters" : "")]"
    }

    static func trailingComma(_ text: String) -> Int? {
        var inString = false
        var escaped = false
        var comma: Int?
        var line = 1
        for c in text {
            if c == "\n" || c == "\r\n" { line += 1 }
            if inString {
                if escaped { escaped = false } else if c == "\\" { escaped = true } else if c == "\"" { inString = false }
                continue
            }
            switch c {
            case "\"": inString = true; comma = nil
            case ",": comma = line
            case "]", "}": if let comma { return comma }
            case " ", "\n", "\t", "\r", "\r\n": break
            default: comma = nil
            }
        }
        return nil
    }

    static func valid(_ path: String, _ text: String) throws {
        guard path.hasSuffix(".json") else { return }
        if let line = trailingComma(text) { throw Failure("Not written: \(path) isn't valid JSON: a trailing comma on line \(line)") }
        do {
            _ = try JSONSerialization.jsonObject(with: Data(text.utf8))
        } catch {
            let said = (error as NSError).userInfo[NSDebugDescriptionErrorKey] as? String ?? error.localizedDescription
            throw Failure("Not written: \(path) isn't valid JSON: \(said)")
        }
    }

    static func write(_ path: String, _ text: String) throws -> String {
        let file = try url(path, writing: true)
        try valid(path, text)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try text.write(to: file, atomically: true, encoding: .utf8)
        return "Wrote \(path) (\(text.count) characters)."
    }

    static func edit(_ path: String, _ old: String, _ new: String) throws -> String {
        let file = try url(path, writing: true)
        guard let text = Store.read(file) else { throw Failure("There's no \(path)") }
        let found = text.components(separatedBy: old).count - 1
        guard !old.isEmpty, found == 1 else { throw Failure(found == 0 ? "old_text isn't in \(path)" : "old_text is in \(path) \(found) times; give more of it") }
        let changed = text.replacingOccurrences(of: old, with: new)
        try valid(path, changed)
        try changed.write(to: file, atomically: true, encoding: .utf8)
        return "Changed \(path)."
    }

    static func delete(_ path: String) throws -> String {
        let file = try url(path, writing: true)
        var directory: ObjCBool = false
        guard FileManager.default.fileExists(atPath: file.path, isDirectory: &directory) else { throw Failure("There's no \(path)") }
        guard !directory.boolValue else { throw Failure("Delete files one at a time; to put a course away, set \"removed\": true in its course.json") }
        try FileManager.default.removeItem(at: file)
        return "Deleted \(path)."
    }

    static func find(_ path: String, _ passage: String) throws -> String {
        let file = try url(path, writing: false)
        guard let text = Store.read(file) else { throw Failure("There's no \(path)") }
        let haystack = normalized(text)
        let needle = normalized(passage)
        guard !needle.isEmpty else { throw Failure("The passage is empty") }
        if let range = haystack.range(of: needle) {
            let before = haystack[haystack.startIndex..<range.lowerBound].count
            return "Found, at character \(before) of the normalized text."
        }
        let words = needle.split(separator: " ")
        var best = 0
        var bestAt: String.Index?
        for start in 0..<words.count {
            var count = 0
            var at: String.Index?
            for end in start..<words.count {
                let piece = words[start...end].joined(separator: " ")
                guard let found = haystack.range(of: piece) else { break }
                count = end - start + 1
                at = found.lowerBound
            }
            if count > best, let at {
                best = count
                bestAt = at
            }
        }
        guard let bestAt, best > 0 else { return "Not found: none of it is in \(path)." }
        let end = haystack.index(bestAt, offsetBy: 300, limitedBy: haystack.endIndex) ?? haystack.endIndex
        return "Not found. The longest run of its words found is \(best) of \(words.count), here: “\(haystack[bestAt..<end])”"
    }

    static func normalized(_ text: String) -> String {
        var out = ""
        out.reserveCapacity(text.count)
        var space = false
        for scalar in text.unicodeScalars {
            var c: Character
            switch scalar {
            case "\u{2060}", "\u{00AD}", "\u{200B}", "\u{FEFF}": continue
            case "‘", "’", "′": c = "'"
            case "“", "”", "″": c = "\""
            case "–", "—", "−", "‐": c = "-"
            default: c = Character(scalar)
            }
            if scalar.properties.isWhitespace { c = " " }
            if c == " " {
                space = true
                continue
            }
            if space && !out.isEmpty { out.append(" ") }
            space = false
            out.append(contentsOf: String(c).lowercased())
        }
        return out
    }
}
