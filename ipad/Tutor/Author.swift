import Compression
import Foundation
import PDFKit
import UIKit

struct ChatLine: Identifiable, Equatable {
    enum Kind { case user, claude, tool, error }
    let id: Int
    let kind: Kind
    let text: String
}

@MainActor
final class Author: ObservableObject {
    static let folder = Store.documents.appendingPathComponent("author", isDirectory: true)
    static let file = folder.appendingPathComponent("chat.json")
    static let most = 80
    static let compactAbove = 350_000

    @Published var lines: [ChatLine] = []
    @Published var busy = false
    @Published var doing: String?

    weak var tutor: Tutor?
    private var messages: [[String: Any]] = []
    private var task: Task<Void, Never>?
    private var searching = true
    private var wrote = false

    init() {
        if let data = try? Data(contentsOf: Author.file), let saved = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] {
            messages = saved
        }
        rebuild()
    }

    func send(_ text: String) {
        let text = text.trimmed
        guard !text.isEmpty, !busy, let tutor, tutor.able else { return }
        if let last = messages.last, last["role"] as? String == "assistant" {
            let open = Author.blocks(last["content"]).filter { $0["type"] as? String == "tool_use" }.compactMap { $0["id"] as? String }
            if !open.isEmpty {
                messages.append(["role": "user", "content": open.map { ["type": "tool_result", "tool_use_id": $0, "content": "Stopped by the user before this ran.", "is_error": true] }])
            }
        }
        if let last = messages.last, last["role"] as? String == "user" {
            var content = Author.blocks(last["content"])
            content.append(["type": "text", "text": text])
            messages[messages.count - 1]["content"] = content
        } else {
            messages.append(["role": "user", "content": [["type": "text", "text": text]]])
        }
        save()
        rebuild()
        run()
    }

    func resume() {
        guard !busy, messages.last?["role"] as? String == "user" else { return }
        run()
    }

    func stop() {
        task?.cancel()
    }

    func clear() {
        guard !busy else { return }
        messages = []
        save()
        rebuild()
    }

    private func run() {
        busy = true
        UIApplication.shared.isIdleTimerDisabled = true
        task = Task { [weak self] in
            await self?.loop()
            guard let self else { return }
            self.busy = false
            self.doing = nil
            UIApplication.shared.isIdleTimerDisabled = false
            self.task = nil
            if self.wrote {
                self.wrote = false
                self.tutor?.reload()
                self.tutor?.syncLater()
            }
        }
    }

    private func loop() async {
        let background = UIApplication.shared.beginBackgroundTask(withName: "writing a course")
        defer { UIApplication.shared.endBackgroundTask(background) }
        for _ in 0..<Author.most {
            if Task.isCancelled { return }
            guard let tutor else { return }
            doing = "Thinking…"
            compact()
            let reply: [String: Any]
            do {
                reply = try await Claude.call(key: tutor.apiKey, body: body(model: tutor.model), timeout: 600)
            } catch let failure as Claude.Failure where searching && failure.message.localizedCaseInsensitiveContains("web_search") {
                searching = false
                continue
            } catch {
                if Task.isCancelled { return }
                note(error.localizedDescription + " Say “go on” to carry on.")
                return
            }
            if Task.isCancelled { return }
            let content = (reply["content"] as? [[String: Any]] ?? []).map(Author.cleaned)
            let stop = reply["stop_reason"] as? String ?? ""
            if !content.isEmpty {
                messages.append(["role": "assistant", "content": content])
            }
            save()
            rebuild()
            switch stop {
            case "tool_use":
                var results: [[String: Any]] = []
                for block in content where block["type"] as? String == "tool_use" {
                    let id = block["id"] as? String ?? ""
                    let name = block["name"] as? String ?? ""
                    let input = block["input"] as? [String: Any] ?? [:]
                    doing = Author.describe(name, input)
                    let (said, failed) = await tool(name, input)
                    var result: [String: Any] = ["type": "tool_result", "tool_use_id": id, "content": said]
                    if failed { result["is_error"] = true }
                    results.append(result)
                }
                messages.append(["role": "user", "content": results])
                save()
                rebuild()
            case "pause_turn":
                continue
            case "max_tokens":
                var content: [[String: Any]] = content.filter { $0["type"] as? String == "tool_use" }.compactMap { $0["id"] as? String }.map {
                    ["type": "tool_result", "tool_use_id": $0, "content": "Not run: the reply was cut off before this call was whole.", "is_error": true]
                }
                content.append(["type": "text", "text": "(That reply ran out of room. Carry on, writing big files in smaller pieces: a file with write_file, then more of it with edit_file.)"])
                messages.append(["role": "user", "content": content])
                save()
            default:
                return
            }
        }
        note("Stopped after \(Author.most) steps. Say “go on” to let it carry on.")
    }

    private func note(_ text: String) {
        lines.append(ChatLine(id: (lines.last?.id ?? 0) + 1, kind: .error, text: text))
    }

    private func save() {
        try? FileManager.default.createDirectory(at: Author.folder, withIntermediateDirectories: true)
        if let data = try? JSONSerialization.data(withJSONObject: messages) { try? data.write(to: Author.file, options: .atomic) }
    }

    static func blocks(_ content: Any?) -> [[String: Any]] {
        if let text = content as? String { return [["type": "text", "text": text]] }
        return content as? [[String: Any]] ?? []
    }

    static func cleaned(_ block: [String: Any]) -> [String: Any] {
        var block = block
        block.removeValue(forKey: "cache_control")
        return block
    }

    private func compact() {
        let size = (try? JSONSerialization.data(withJSONObject: messages).count) ?? 0
        guard size > Author.compactAbove else { return }
        let keep = max(messages.count - 8, 0)
        for at in 0..<keep {
            var content = Author.blocks(messages[at]["content"])
            var changed = false
            for (i, block) in content.enumerated() where block["type"] as? String == "tool_result" {
                if let text = block["content"] as? String, text.count > 1500 {
                    content[i]["content"] = String(text.prefix(800)) + "\n[… cut to save room: read it again if it's needed]"
                    changed = true
                }
            }
            for (i, block) in content.enumerated() where block["type"] as? String == "tool_use" {
                if var input = block["input"] as? [String: Any], let text = input["content"] as? String, text.count > 1500 {
                    input["content"] = String(text.prefix(400)) + "\n[… cut: the file has it]"
                    content[i]["input"] = input
                    changed = true
                }
            }
            if changed { messages[at]["content"] = content }
        }
        save()
    }

    private func body(model: String) -> [String: Any] {
        var sent = messages
        if var last = sent.last {
            var content = Author.blocks(last["content"])
            if !content.isEmpty {
                content[content.count - 1]["cache_control"] = ["type": "ephemeral"]
                last["content"] = content
                sent[sent.count - 1] = last
            }
        }
        var tools = Author.tools
        if searching { tools.append(["type": "web_search_20250305", "name": "web_search", "max_uses": 8]) }
        return [
            "model": model,
            "max_tokens": 16000,
            "system": [["type": "text", "text": system(), "cache_control": ["type": "ephemeral"]]],
            "tools": tools,
            "messages": sent,
        ]
    }

    private func system() -> String {
        let courses = (tutor?.courses ?? []).map { course in
            let group = course.outline.group.isEmpty ? "" : ", in the group “\(course.outline.group)”"
            return "- \(course.folder)/: “\(course.outline.title)”\(group), \(course.outline.slides.count) slides"
        }.joined(separator: "\n")
        let packages = Packages.installed().joined(separator: ", ")
        return """
        You are writing courses for Tutor on the user's iPad, in the Tutor app's course writer. The guide below was written for tau on the Mac; on the iPad these differ, and win where they disagree:
        - The courses' folder is the iPad's tutor folder, and paths in your tools are relative to it: the guide's ~/.tau/tutor/groups/course.json is groups/course.json here.
        - There's no bash, python, curl or grep. Use your tools: list_files, read_file, write_file, edit_file and delete_file for files; web_search to find sources; fetch(url, save_as) to download a page or PDF as plain text and save it in a course (for a Wikipedia article, fetch the API url the guide gives, and it saves the article's text; its revision id comes back to you for the url in sources.json); find(path, text) in place of grep -F, to check a quote is in a saved source, the way Tutor compares them.
        - In place of problems.txt, call check(course): it reads the course as Tutor will, typesets every slide and every card's question, answer, steps and points, and lists every problem. Call it when you've written a course or changed one, and fix what it finds till it says there are none. Don't write problems.txt.
        - write_file and edit_file refuse a .json file that doesn't parse, and say where.
        - Typst packages on this iPad: \(packages.isEmpty ? "none" : packages). check downloads others from Typst Universe when it meets them, if the iPad is online; prefer these versions.
        - The iPad syncs courses with the user's Mac, so what you write reaches tau too.
        - Your chat replies are shown as plain text with **bold**, _italic_ and `code`, so keep them to short prose and lists; no headings or tables. Math in a reply is written as plain text.
        - The user writes on an iPad: when you show an outline and wait for them, keep it compact.

        Courses here now:
        \(courses.isEmpty ? "(none)" : courses)

        The guide:

        \(Guide.text)
        """
    }

    static let tools: [[String: Any]] = [
        tool("list_files", "List the files in the tutor folder, or in a folder of it, with their sizes.", ["path": string("A folder, relative to the tutor folder, like \"groups\"; empty for all")], []),
        tool("read_file", "Read a text file, by lines.", ["path": string("Relative to the tutor folder, like \"groups/course.json\""), "offset": integer("The line to start at, from 1"), "limit": integer("How many lines, 600 if not given")], ["path"]),
        tool("write_file", "Write a file whole, making its folders. A .json must parse.", ["path": string("Relative to the tutor folder"), "content": string("The file's text")], ["path", "content"]),
        tool("edit_file", "Replace text in a file: old_text must be found exactly once.", ["path": string("Relative to the tutor folder"), "old_text": string("The exact text to replace"), "new_text": string("What replaces it")], ["path", "old_text", "new_text"]),
        tool("delete_file", "Delete a file of a course (never its reviews or answers).", ["path": string("Relative to the tutor folder")], ["path"]),
        tool("fetch", "Download a web page, PDF or the Wikipedia API's JSON, as plain text. With save_as, the text is saved there and its start returned; without, the text is returned.", ["url": string("The address"), "save_as": string("Where to save the text, like \"groups/sources/wikipedia.txt\""), "offset": integer("Without save_as: the character to start from, for a long text")], ["url"]),
        tool("find", "Whether a passage is in a file, compared as Tutor compares quotes: case, spacing, dashes and quote marks ignored. Says where it's found, or the nearest it comes.", ["path": string("Relative to the tutor folder"), "text": string("The passage")], ["path", "text"]),
        tool("check", "Read a course as Tutor will and typeset all its Typst: every problem, or that there are none.", ["course": string("The course's folder, like \"groups\"")], ["course"]),
    ]

    static func tool(_ name: String, _ description: String, _ properties: [String: Any], _ required: [String]) -> [String: Any] {
        ["name": name, "description": description, "input_schema": ["type": "object", "properties": properties, "required": required]]
    }

    static func string(_ description: String) -> [String: Any] { ["type": "string", "description": description] }
    static func integer(_ description: String) -> [String: Any] { ["type": "integer", "description": description] }

    static func describe(_ name: String, _ input: [String: Any]) -> String {
        let path = input["path"] as? String ?? input["course"] as? String ?? input["save_as"] as? String ?? input["url"] as? String ?? ""
        switch name {
        case "list_files": return "Looking at \(path.isEmpty ? "the courses" : path)"
        case "read_file": return "Reading \(path)"
        case "write_file": return "Writing \(path)"
        case "edit_file": return "Changing \(path)"
        case "delete_file": return "Deleting \(path)"
        case "fetch": return "Fetching \(input["url"] as? String ?? "")"
        case "find": return "Looking for a quote in \(path)"
        case "check": return "Checking \(path)"
        default: return name
        }
    }

    private func rebuild() {
        var out: [ChatLine] = []
        func add(_ kind: ChatLine.Kind, _ text: String) {
            let text = text.trimmed
            if !text.isEmpty { out.append(ChatLine(id: out.count + 1, kind: kind, text: text)) }
        }
        for message in messages {
            let user = message["role"] as? String == "user"
            for block in Author.blocks(message["content"]) {
                switch block["type"] as? String {
                case "text": add(user ? .user : .claude, block["text"] as? String ?? "")
                case "tool_use": add(.tool, Author.describe(block["name"] as? String ?? "", block["input"] as? [String: Any] ?? [:]))
                case "server_tool_use": add(.tool, "Searching the web for “\((block["input"] as? [String: Any])?["query"] as? String ?? "")”")
                case "tool_result":
                    if block["is_error"] as? Bool == true { add(.error, String((block["content"] as? String ?? "").prefix(300))) }
                default: break
                }
            }
        }
        lines = out
    }

    // MARK: tools

    func tool(_ name: String, _ input: [String: Any]) async -> (String, Bool) {
        do {
            switch name {
            case "list_files": return (try Files.list(input["path"] as? String ?? ""), false)
            case "read_file": return (try Files.read(Author.text(input, "path"), offset: Author.int(input["offset"]), limit: Author.int(input["limit"])), false)
            case "write_file":
                let said = try Files.write(Author.text(input, "path"), Author.text(input, "content"))
                wrote = true
                return (said, false)
            case "edit_file":
                let said = try Files.edit(Author.text(input, "path"), Author.text(input, "old_text"), input["new_text"] as? String ?? "")
                wrote = true
                return (said, false)
            case "delete_file":
                let said = try Files.delete(Author.text(input, "path"))
                wrote = true
                return (said, false)
            case "fetch":
                let said = try await Fetch.run(Author.text(input, "url"), saveAs: (input["save_as"] as? String)?.nonEmpty, offset: Author.int(input["offset"]) ?? 0)
                if input["save_as"] as? String != nil { wrote = true }
                return (said, false)
            case "find": return (try Files.find(Author.text(input, "path"), Author.text(input, "text")), false)
            case "check":
                let problems = await Checker.problems(try Author.text(input, "course"), offset: tutor?.offset ?? 0)
                return (problems.isEmpty ? "No problems: every file reads, every quote is found, every need resolves and all the Typst typesets." : problems.map { "- \($0)" }.joined(separator: "\n"), false)
            default: return ("There's no tool \(name).", true)
            }
        } catch {
            return (error.localizedDescription, true)
        }
    }

    static func text(_ input: [String: Any], _ key: String) throws -> String {
        guard let value = input[key] as? String else { throw Files.Failure("\(key) is missing") }
        return value
    }

    static func int(_ value: Any?) -> Int? {
        Claude.number(value).map { Int($0) }
    }
}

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

enum Fetch {
    static func run(_ address: String, saveAs: String?, offset: Int) async throws -> String {
        guard let url = URL(string: address.trimmed), ["http", "https"].contains(url.scheme?.lowercased() ?? "") else { throw Files.Failure("\(address) isn't a web address") }
        var request = URLRequest(url: url)
        request.timeoutInterval = 60
        request.setValue("Tutor/1.0 (iPad course writer)", forHTTPHeaderField: "User-Agent")
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else { throw Files.Failure("\(address) answered HTTP \(status)") }
        let type = (response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Content-Type")?.lowercased() ?? ""
        var note = ""
        var text: String
        if type.contains("pdf") || data.starts(with: Array("%PDF".utf8)) {
            guard let document = PDFDocument(data: data) else { throw Files.Failure("The PDF couldn't be read") }
            text = (0..<document.pageCount).compactMap { document.page(at: $0)?.string }.joined(separator: "\n\n")
            note = "A PDF of \(document.pageCount) pages. "
        } else if type.contains("json") || data.first == UInt8(ascii: "{") {
            let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            if let pages = (json?["query"] as? [String: Any])?["pages"] as? [String: Any], let page = pages.values.first as? [String: Any], let extract = page["extract"] as? String {
                text = extract
                let revision = ((page["revisions"] as? [[String: Any]])?.first?["revid"]).map { "\($0)" }
                note = "Wikipedia: “\(page["title"] as? String ?? "")”\(revision.map { ", revision \($0)" } ?? ""). "
            } else {
                text = String(decoding: data, as: UTF8.self)
            }
        } else if type.contains("html") || String(decoding: data.prefix(600), as: UTF8.self).lowercased().contains("<html") {
            text = html(String(decoding: data, as: UTF8.self))
        } else {
            text = String(decoding: data, as: UTF8.self)
        }
        text = text.replacingOccurrences(of: "\r\n", with: "\n")
        if let saveAs {
            _ = try Files.write(saveAs, text)
            return "\(note)Saved \(text.count) characters to \(saveAs). It begins:\n\n\(text.prefix(2500))"
        }
        let start = text.index(text.startIndex, offsetBy: min(max(offset, 0), text.count))
        let shown = text[start...].prefix(40_000)
        let more = text.distance(from: start, to: text.endIndex) > shown.count ? "\n[\(text.count) characters in all; fetch with offset \(offset + shown.count) for more]" : ""
        return note + shown + more
    }

    static func html(_ page: String) -> String {
        var text = page
        for tag in ["script", "style", "noscript", "svg", "head", "nav", "footer"] {
            text = text.replacingOccurrences(of: "<\(tag)\\b[^>]*>[\\s\\S]*?</\(tag)>", with: " ", options: [.regularExpression, .caseInsensitive])
        }
        text = text.replacingOccurrences(of: "<!--[\\s\\S]*?-->", with: " ", options: .regularExpression)
        text = text.replacingOccurrences(of: "<(br|/p|/div|/h[1-6]|/tr|/section|/article|/blockquote|/pre|/table|hr)\\b[^>]*>", with: "\n", options: [.regularExpression, .caseInsensitive])
        text = text.replacingOccurrences(of: "<li\\b[^>]*>", with: "\n- ", options: [.regularExpression, .caseInsensitive])
        text = text.replacingOccurrences(of: "<(td|th)\\b[^>]*>", with: " | ", options: [.regularExpression, .caseInsensitive])
        text = text.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
        text = entities(text)
        text = text.replacingOccurrences(of: "[ \\t\\u{00A0}]+", with: " ", options: .regularExpression)
        text = text.replacingOccurrences(of: " *\\n *", with: "\n", options: .regularExpression)
        text = text.replacingOccurrences(of: "\\n{3,}", with: "\n\n", options: .regularExpression)
        text = text.replacingOccurrences(of: "\n\n- ", with: "\n- ")
        return text.trimmed
    }

    static func entities(_ text: String) -> String {
        let named = ["amp": "&", "lt": "<", "gt": ">", "quot": "\"", "apos": "'", "nbsp": " ", "ndash": "–", "mdash": "—", "hellip": "…", "lsquo": "‘", "rsquo": "’", "ldquo": "“", "rdquo": "”", "minus": "−", "times": "×", "middot": "·", "deg": "°"]
        guard let pattern = try? NSRegularExpression(pattern: "&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);") else { return text }
        var out = ""
        var last = text.startIndex
        for match in pattern.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            guard let whole = Range(match.range, in: text), let inner = Range(match.range(at: 1), in: text) else { continue }
            out += text[last..<whole.lowerBound]
            let name = String(text[inner])
            var said: String?
            if name.hasPrefix("#x") { said = UInt32(name.dropFirst(2), radix: 16).flatMap(Unicode.Scalar.init).map { String(Character($0)) } } else if name.hasPrefix("#") { said = UInt32(name.dropFirst()).flatMap(Unicode.Scalar.init).map { String(Character($0)) } } else { said = named[name] }
            out += said ?? String(text[whole])
            last = whole.upperBound
        }
        out += text[last...]
        return out
    }
}

enum Packages {
    static func installed() -> [String] {
        let fm = FileManager.default
        var out: [String] = []
        for namespace in (try? fm.contentsOfDirectory(atPath: Store.packages.path)) ?? [] where !namespace.hasPrefix(".") {
            let dir = Store.packages.appendingPathComponent(namespace)
            for name in (try? fm.contentsOfDirectory(atPath: dir.path)) ?? [] where !name.hasPrefix(".") {
                let versions = ((try? fm.contentsOfDirectory(atPath: dir.appendingPathComponent(name).path)) ?? []).filter { !$0.hasPrefix(".") }
                for version in versions { out.append("@\(namespace)/\(name):\(version)") }
            }
        }
        return out.sorted()
    }

    static func missing(_ errors: [String]) -> [(String, String, String)] {
        guard let pattern = try? NSRegularExpression(pattern: "@(preview)/([a-z0-9-]+):([0-9]+\\.[0-9]+\\.[0-9]+)") else { return [] }
        var out: [(String, String, String)] = []
        for error in errors where error.localizedCaseInsensitiveContains("not found") || error.localizedCaseInsensitiveContains("package") {
            for match in pattern.matches(in: error, range: NSRange(error.startIndex..., in: error)) {
                let part = { (i: Int) in Range(match.range(at: i), in: error).map { String(error[$0]) } ?? "" }
                let spec = (part(1), part(2), part(3))
                let dir = Store.packages.appendingPathComponent(spec.0).appendingPathComponent(spec.1).appendingPathComponent(spec.2)
                if !FileManager.default.fileExists(atPath: dir.path) && !out.contains(where: { $0 == spec }) { out.append(spec) }
            }
        }
        return out
    }

    static func download(_ namespace: String, _ name: String, _ version: String) async throws {
        guard let url = URL(string: "https://packages.typst.org/\(namespace)/\(name)-\(version).tar.gz") else { return }
        let (data, response) = try await URLSession.shared.data(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw Files.Failure("@\(namespace)/\(name):\(version) isn't on Typst Universe") }
        let tar = try gunzip(data)
        let dir = Store.packages.appendingPathComponent(namespace).appendingPathComponent(name).appendingPathComponent(version)
        let temporary = Store.packages.appendingPathComponent(".\(name)-\(version)-\(UUID().uuidString)")
        try untar(tar, into: temporary)
        try FileManager.default.createDirectory(at: dir.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.moveItem(at: temporary, to: dir)
    }

    static func gunzip(_ data: Data) throws -> Data {
        let bytes = [UInt8](data)
        guard bytes.count > 18, bytes[0] == 0x1f, bytes[1] == 0x8b, bytes[2] == 8 else { throw Files.Failure("not gzip") }
        let flags = bytes[3]
        var at = 10
        if flags & 4 != 0 { at += 2 + Int(bytes[at]) + Int(bytes[at + 1]) << 8 }
        if flags & 8 != 0 { while at < bytes.count && bytes[at] != 0 { at += 1 }; at += 1 }
        if flags & 16 != 0 { while at < bytes.count && bytes[at] != 0 { at += 1 }; at += 1 }
        if flags & 2 != 0 { at += 2 }
        guard at < bytes.count - 8 else { throw Files.Failure("a broken gzip") }
        let deflated = Data(bytes[at..<(bytes.count - 8)])
        return try (deflated as NSData).decompressed(using: .zlib) as Data
    }

    static func untar(_ tar: Data, into dir: URL) throws {
        let bytes = [UInt8](tar)
        let fm = FileManager.default
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        var at = 0
        var longName: String?
        func field(_ from: Int, _ length: Int) -> String {
            let slice = bytes[(at + from)..<(at + from + length)]
            let end = slice.firstIndex(of: 0) ?? slice.endIndex
            return String(decoding: bytes[(at + from)..<end], as: UTF8.self)
        }
        while at + 512 <= bytes.count {
            if bytes[at..<(at + 512)].allSatisfy({ $0 == 0 }) { break }
            let size = Int(field(124, 12).trimmingCharacters(in: .whitespaces), radix: 8) ?? 0
            let type = bytes[at + 156]
            var name = field(0, 100)
            let prefix = field(345, 155)
            if !prefix.isEmpty { name = prefix + "/" + name }
            if let long = longName {
                name = long
                longName = nil
            }
            let start = at + 512
            guard start + size <= bytes.count else { throw Files.Failure("a broken tar") }
            let body = Data(bytes[start..<(start + size)])
            switch type {
            case UInt8(ascii: "L"):
                longName = String(decoding: body, as: UTF8.self).trimmingCharacters(in: CharacterSet(charactersIn: "\0"))
            case UInt8(ascii: "x"):
                for line in String(decoding: body, as: UTF8.self).split(separator: "\n") {
                    if let eq = line.firstIndex(of: "="), line[..<eq].hasSuffix(" path") { longName = String(line[line.index(after: eq)...]) }
                }
            case 0, UInt8(ascii: "0"):
                let parts = name.split(separator: "/").filter { $0 != "." }
                if !parts.isEmpty, !parts.contains("..") {
                    let file = dir.appendingPathComponent(parts.joined(separator: "/"))
                    try fm.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
                    try body.write(to: file)
                }
            default: break
            }
            at = start + (size + 511) / 512 * 512
        }
    }
}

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
            for card in concept.cards {
                let whose = "\(concept.lesson).json, concept \(concept.id)"
                var pieces = [("q", card.q), ("a", card.a)]
                pieces += card.steps.enumerated().map { ("step \($0.offset + 1)", $0.element) }
                pieces += card.points.enumerated().map { ("point \($0.offset + 1)", $0.element) }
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
