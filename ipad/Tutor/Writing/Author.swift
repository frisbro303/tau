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
        You are writing courses for Tutor on the user's iPad, in the Tutor app's course writer. The guide below speaks of a shell (bash, curl, grep, python3), ~/.tau/tutor and problems.txt; here these differ, and win where they disagree:
        - The courses' folder is the iPad's tutor folder, and paths in your tools are relative to it: the guide's ~/.tau/tutor/groups/course.json is groups/course.json here.
        - There's no bash, python, curl or grep. Use your tools: list_files, read_file, write_file, edit_file and delete_file for files; web_search to find sources; fetch(url, save_as) to download a page or PDF as plain text and save it in a course (for a Wikipedia article, fetch the API url the guide gives, and it saves the article's text; its revision id comes back to you for the url in sources.json); find(path, text) in place of grep -F, to check a quote is in a saved source, the way Tutor compares them.
        - In place of problems.txt, call check(course): it reads the course as Tutor will, typesets every slide and every card's question, answer, steps and points, and lists every problem. Call it when you've written a course or changed one, and fix what it finds till it says there are none. Don't write problems.txt.
        - write_file and edit_file refuse a .json file that doesn't parse, and say where.
        - Typst packages on this iPad: \(packages.isEmpty ? "none" : packages). check downloads others from Typst Universe when it meets them, if the iPad is online; prefer these versions.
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
