import CryptoKit
import Foundation
import Network

final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false

    func first() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if done { return false }
        done = true
        return true
    }
}

@MainActor
final class Sync: ObservableObject {
    struct Found: Identifiable, Hashable {
        let name: String
        let endpoint: NWEndpoint
        var id: String { name }
    }

    @Published var found: [Found] = []
    @Published var running = false
    @Published var said: String?
    @Published var last: Date? = UserDefaults.standard.object(forKey: "syncedAt") as? Date
    @Published var address: String = UserDefaults.standard.string(forKey: "syncAddress") ?? ""
    @Published var service: String = UserDefaults.standard.string(forKey: "syncService") ?? ""
    @Published var code: String = Keychain.get("syncCode") ?? ""

    private var browser: NWBrowser?
    private var shas: [String: (Date, Int, String)] = [:]

    var paired: Bool { !code.isEmpty && (!address.isEmpty || !service.isEmpty) }

    func browse() {
        guard browser == nil else { return }
        let browser = NWBrowser(for: .bonjour(type: "_tutorsync._tcp", domain: nil), using: .tcp)
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let found: [Found] = results.compactMap { result in
                if case let .service(name, _, _, _) = result.endpoint { return Found(name: name, endpoint: result.endpoint) }
                return nil
            }
            Task { @MainActor in self?.found = found.sorted { $0.name < $1.name } }
        }
        browser.start(queue: .main)
        self.browser = browser
    }

    func pair(service: String, address: String, code: String) {
        self.service = service
        self.address = address
        self.code = code.trimmingCharacters(in: .whitespaces).uppercased()
        UserDefaults.standard.set(service, forKey: "syncService")
        UserDefaults.standard.set(address, forKey: "syncAddress")
        Keychain.set("syncCode", self.code)
    }

    func unpair() {
        pair(service: "", address: "", code: "")
    }

    private func resolve(_ endpoint: NWEndpoint) async -> String? {
        let parameters = NWParameters.tcp
        if let ip = parameters.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options { ip.version = .v4 }
        let connection = NWConnection(to: endpoint, using: parameters)
        return await withCheckedContinuation { continuation in
            let once = Once()
            let finish: @Sendable (String?) -> Void = { value in
                guard once.first() else { return }
                connection.cancel()
                continuation.resume(returning: value)
            }
            connection.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    if case let .hostPort(host, port) = connection.currentPath?.remoteEndpoint {
                        var name = "\(host)"
                        if let at = name.firstIndex(of: "%") { name = String(name[..<at]) }
                        if name.contains(":") { name = "[\(name)]" }
                        finish("\(name):\(port.rawValue)")
                    } else {
                        finish(nil)
                    }
                case .failed, .cancelled:
                    finish(nil)
                default:
                    break
                }
            }
            connection.start(queue: .global())
            DispatchQueue.global().asyncAfter(deadline: .now() + 6) { finish(nil) }
        }
    }

    private func base() async throws -> URL {
        if !service.isEmpty {
            browse()
            for _ in 0..<20 where !found.contains(where: { $0.name == service }) {
                try await Task.sleep(nanoseconds: 150_000_000)
            }
            if let match = found.first(where: { $0.name == service }), let host = await resolve(match.endpoint), let url = URL(string: "http://\(host)") {
                return url
            }
        }
        var typed = address.trimmingCharacters(in: .whitespaces)
        if !typed.isEmpty {
            if !typed.contains(":") || typed.hasSuffix("]") { typed += ":47321" }
            if let url = URL(string: "http://\(typed)") { return url }
        }
        throw Failure("Couldn't find the Mac. Is tutor-sync running there, on the same network?")
    }

    struct Failure: Error, LocalizedError {
        let message: String
        var conflict = false
        init(_ message: String, conflict: Bool = false) {
            self.message = message
            self.conflict = conflict
        }
        var errorDescription: String? { message }
    }

    private func get(_ base: URL, _ path: String, query: [String: String] = [:]) async throws -> Data {
        var parts = URLComponents(url: base.appendingPathComponent(path), resolvingAgainstBaseURL: false)!
        if !query.isEmpty { parts.queryItems = query.map { URLQueryItem(name: $0.key, value: $0.value) } }
        var request = URLRequest(url: parts.url!)
        request.timeoutInterval = 30
        request.setValue(code, forHTTPHeaderField: "X-Tutor-Code")
        let (data, response) = try await URLSession.shared.data(for: request)
        try check(response, data)
        return data
    }

    static let baseFile = Store.documents.appendingPathComponent("sync-base.json")
    static let conflicts = Store.documents.appendingPathComponent("conflicts", isDirectory: true)

    static func loadBase() -> [String: String]? {
        guard let data = try? Data(contentsOf: baseFile) else { return nil }
        return try? JSONDecoder().decode([String: String].self, from: data)
    }

    static func saveBase(_ base: [String: String]) {
        if let data = try? JSONEncoder().encode(base) { try? data.write(to: baseFile, options: .atomic) }
    }

    static func isContent(_ path: String) -> Bool {
        let parts = path.split(separator: "/", omittingEmptySubsequences: false).map(String.init)
        guard parts.count >= 3, parts[0] == "tutor", parts.allSatisfy({ !$0.isEmpty && !$0.hasPrefix(".") && $0 != ".." }) else { return false }
        return !(parts.count == 3 && (Store.logs.contains(parts[2]) || parts[2] == "problems.txt"))
    }

    static func folder(_ path: String) -> String {
        path.split(separator: "/").prefix(2).joined(separator: "/")
    }

    private func contentFiles() -> [String: String] {
        var out: [String: String] = [:]
        let root = Store.tutor.standardizedFileURL.path
        guard let walker = FileManager.default.enumerator(at: Store.tutor, includingPropertiesForKeys: [.isRegularFileKey], options: [.skipsHiddenFiles]) else { return out }
        for case let file as URL in walker.allObjects {
            guard (try? file.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else { continue }
            let path = "tutor/" + String(file.standardizedFileURL.path.dropFirst(root.count + 1))
            if Sync.isContent(path), let sha = sha(file) { out[path] = sha }
        }
        return out
    }

    private func download(_ base: URL, _ path: String, to url: URL) async throws {
        let data = try await get(base, "file", query: ["path": path])
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: url, options: .atomic)
    }

    private func stash(_ url: URL, _ path: String) {
        let format = DateFormatter()
        format.dateFormat = "yyyy-MM-dd HHmmss"
        let stamp = format.string(from: Date())
        let to = Sync.conflicts.appendingPathComponent(stamp).appendingPathComponent(path)
        try? FileManager.default.createDirectory(at: to.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? FileManager.default.copyItem(at: url, to: to)
    }

    private func prune(_ dir: URL) {
        var dir = dir.standardizedFileURL
        let root = Store.tutor.standardizedFileURL.path
        while dir.path.count > root.count + 1, (try? FileManager.default.contentsOfDirectory(atPath: dir.path))?.isEmpty == true {
            try? FileManager.default.removeItem(at: dir)
            dir = dir.deletingLastPathComponent()
        }
    }

    private func post(_ base: URL, _ path: String, query: [String: String], body: Data) async throws -> Data {
        var parts = URLComponents(url: base.appendingPathComponent(path), resolvingAgainstBaseURL: false)!
        parts.queryItems = query.map { URLQueryItem(name: $0.key, value: $0.value) }
        var request = URLRequest(url: parts.url!)
        request.httpMethod = "POST"
        request.timeoutInterval = 30
        request.setValue(code, forHTTPHeaderField: "X-Tutor-Code")
        request.httpBody = body
        let (data, response) = try await URLSession.shared.data(for: request)
        try check(response, data)
        return data
    }

    private func check(_ response: URLResponse, _ data: Data) throws {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 { throw Failure("The Mac didn't take the code. Run `tutor-sync code` on it to see it.") }
        if status == 409 { throw Failure("Changed on the Mac meanwhile", conflict: true) }
        if status != 200 {
            let error = ((try? JSONSerialization.jsonObject(with: data)) as? [String: Any])?["error"] as? String
            throw Failure("The Mac said: \(error ?? "HTTP \(status)")")
        }
    }

    private func sha(_ url: URL) -> String? {
        guard let values = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]),
              let modified = values.contentModificationDate, let size = values.fileSize else { return nil }
        if case let (at, was, sha)? = shas[url.path], at == modified, was == size { return sha }
        guard let data = try? Data(contentsOf: url) else { return nil }
        let sha = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        shas[url.path] = (modified, size, sha)
        return sha
    }

    private func local(_ path: String) -> URL? {
        let parts = path.split(separator: "/").map(String.init)
        guard parts.count >= 2, parts.allSatisfy({ !$0.isEmpty && $0 != ".." && !$0.hasPrefix(".") }) else { return nil }
        switch parts[0] {
        case "tutor": return Store.tutor.appendingPathComponent(parts.dropFirst().joined(separator: "/"))
        case "packages": return Store.packages.appendingPathComponent(parts.dropFirst().joined(separator: "/"))
        default: return nil
        }
    }

    func run() async -> Bool {
        guard paired, !running else { return false }
        running = true
        said = "Syncing…"
        defer { running = false }
        do {
            let base = try await base()
            let manifest = try JSONSerialization.jsonObject(with: try await get(base, "manifest")) as? [String: Any] ?? [:]
            let files = manifest["files"] as? [[String: Any]] ?? []
            let name = manifest["name"] as? String ?? "the Mac"
            var remote: [String: String] = [:]
            for file in files {
                guard let path = file["path"] as? String, let sha = file["sha"] as? String, local(path) != nil else { continue }
                remote[path] = sha
            }
            var fetched = 0
            var sent = 0
            var pushed = 0
            var kept: [String] = []
            for (path, sha) in remote where path.hasPrefix("packages/") {
                guard let url = local(path), self.sha(url) != sha else { continue }
                try await download(base, path, to: url)
                fetched += 1
            }
            let fm = FileManager.default
            let had = Sync.loadBase()
            var agreed = had ?? [:]
            let mine = contentFiles()
            let theirs = remote.filter { Sync.isContent($0.key) }
            func order(_ path: String) -> (Int, String) { (path.hasSuffix("/course.json") ? 1 : 0, path) }
            let paths = Set(mine.keys).union(theirs.keys).union(agreed.keys).sorted { order($0) < order($1) }
            for path in paths {
                guard let url = local(path) else { continue }
                let (r, l, b) = (theirs[path], mine[path], agreed[path])
                if r == l {
                    agreed[path] = r
                    continue
                }
                let takeTheirs: Bool
                if had == nil { takeTheirs = r != nil || theirs.keys.contains { $0.hasPrefix(Sync.folder(path) + "/") } } else if l == b { takeTheirs = true } else if r == b { takeTheirs = false } else {
                    if l != nil {
                        stash(url, path)
                        kept.append(path)
                    }
                    takeTheirs = true
                }
                if takeTheirs {
                    if r != nil {
                        try await download(base, path, to: url)
                        fetched += 1
                    } else {
                        try? fm.removeItem(at: url)
                        prune(url.deletingLastPathComponent())
                    }
                    agreed[path] = r
                    continue
                }
                do {
                    if l != nil {
                        _ = try await post(base, "put", query: ["path": path, "base": r ?? ""], body: try Data(contentsOf: url))
                    } else {
                        _ = try await post(base, "remove", query: ["path": path, "base": r ?? ""], body: Data())
                    }
                    agreed[path] = l
                    pushed += 1
                } catch let failure as Failure where failure.conflict {
                    continue
                }
            }
            Sync.saveBase(agreed)
            let theirCourses = Set(agreed.keys.compactMap { path -> String? in
                let parts = path.split(separator: "/").map(String.init)
                return parts.count == 3 && parts[0] == "tutor" && parts[2] == "course.json" ? parts[1] : nil
            })
            let courses = Set(((try? fm.contentsOfDirectory(atPath: Store.tutor.path)) ?? []).filter { !$0.hasPrefix(".") }).union(theirCourses).sorted()
            for course in courses {
                try? fm.createDirectory(at: Store.tutor.appendingPathComponent(course), withIntermediateDirectories: true)
                let remoteHas = theirCourses.contains(course)
                for name in Store.logs {
                    let path = "tutor/\(course)/\(name)"
                    let url = Store.tutor.appendingPathComponent(course).appendingPathComponent(name)
                    let mine = Store.read(url) ?? ""
                    var theirs = ""
                    if remote[path] != nil {
                        theirs = String(decoding: try await get(base, "file", query: ["path": path]), as: UTF8.self)
                    }
                    let merged = Store.union(mine, theirs)
                    if merged != mine && !(merged.isEmpty && mine.isEmpty) {
                        try merged.write(to: url, atomically: true, encoding: .utf8)
                    }
                    guard remoteHas else { continue }
                    let known = Set(theirs.split(whereSeparator: \.isNewline).compactMap(Store.lineKey))
                    let missing = mine.split(whereSeparator: \.isNewline).filter { line in Store.lineKey(line).map { !known.contains($0) } ?? false }
                    if !missing.isEmpty {
                        let reply = try await post(base, "append", query: ["path": path], body: Data((missing.joined(separator: "\n") + "\n").utf8))
                        sent += ((try? JSONSerialization.jsonObject(with: reply)) as? [String: Any]).flatMap { Claude.number($0["added"]) }.map { Int($0) } ?? 0
                    }
                }
            }
            last = Date()
            UserDefaults.standard.set(last, forKey: "syncedAt")
            var parts: [String] = []
            if fetched > 0 { parts.append("\(fetched) file\(fetched == 1 ? "" : "s") from \(name)") }
            if pushed > 0 { parts.append("\(pushed) file\(pushed == 1 ? "" : "s") to \(name)") }
            if sent > 0 { parts.append("\(sent) new from this iPad") }
            if !kept.isEmpty { parts.append("\(kept.count) changed on both: \(name)'s kept, this iPad's in Files → Tutor → conflicts") }
            said = parts.isEmpty ? "In step with \(name)." : parts.joined(separator: ", ") + "."
            return true
        } catch {
            said = error.localizedDescription
            return false
        }
    }
}
