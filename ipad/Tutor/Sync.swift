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
        init(_ message: String) { self.message = message }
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

    private func post(_ base: URL, _ path: String, query: [String: String], body: String) async throws -> Data {
        var parts = URLComponents(url: base.appendingPathComponent(path), resolvingAgainstBaseURL: false)!
        parts.queryItems = query.map { URLQueryItem(name: $0.key, value: $0.value) }
        var request = URLRequest(url: parts.url!)
        request.httpMethod = "POST"
        request.timeoutInterval = 30
        request.setValue(code, forHTTPHeaderField: "X-Tutor-Code")
        request.httpBody = Data(body.utf8)
        let (data, response) = try await URLSession.shared.data(for: request)
        try check(response, data)
        return data
    }

    private func check(_ response: URLResponse, _ data: Data) throws {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 { throw Failure("The Mac didn't take the code. Run `tutor-sync code` on it to see it.") }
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
            var fetched = 0
            var sent = 0
            for file in files {
                guard let path = file["path"] as? String, let sha = file["sha"] as? String, let url = local(path) else { continue }
                remote[path] = sha
                let isLog = path.hasPrefix("tutor/") && Store.logs.contains(url.lastPathComponent)
                if isLog { continue }
                if self.sha(url) == sha { continue }
                let data = try await get(base, "file", query: ["path": path])
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: .atomic)
                fetched += 1
            }
            let fm = FileManager.default
            let theirCourses = remote.keys.compactMap { path -> String? in
                let parts = path.split(separator: "/").map(String.init)
                return parts.count == 3 && parts[0] == "tutor" && parts[2] == "course.json" ? parts[1] : nil
            }
            let courses = Set(((try? fm.contentsOfDirectory(atPath: Store.tutor.path)) ?? []).filter { !$0.hasPrefix(".") } + theirCourses).sorted()
            for course in courses {
                try? fm.createDirectory(at: Store.tutor.appendingPathComponent(course), withIntermediateDirectories: true)
                let remoteHas = remote["tutor/\(course)/course.json"] != nil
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
                        let reply = try await post(base, "append", query: ["path": path], body: missing.joined(separator: "\n") + "\n")
                        sent += ((try? JSONSerialization.jsonObject(with: reply)) as? [String: Any]).flatMap { Claude.number($0["added"]) }.map { Int($0) } ?? 0
                    }
                }
                guard remoteHas, let walker = fm.enumerator(at: Store.tutor.appendingPathComponent(course), includingPropertiesForKeys: [.isDirectoryKey]) else { continue }
                for case let file as URL in walker.allObjects {
                    guard (try? file.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) != true, !Store.logs.contains(file.lastPathComponent) else { continue }
                    let relative = String(file.standardizedFileURL.path.dropFirst(Store.tutor.standardizedFileURL.path.count + 1))
                    if remote["tutor/\(relative)"] == nil { try? fm.removeItem(at: file) }
                }
            }
            last = Date()
            UserDefaults.standard.set(last, forKey: "syncedAt")
            var parts: [String] = []
            if fetched > 0 { parts.append("\(fetched) file\(fetched == 1 ? "" : "s") from \(name)") }
            if sent > 0 { parts.append("\(sent) new from this iPad") }
            said = parts.isEmpty ? "In step with \(name)." : parts.joined(separator: ", ") + "."
            return true
        } catch {
            said = error.localizedDescription
            return false
        }
    }
}
