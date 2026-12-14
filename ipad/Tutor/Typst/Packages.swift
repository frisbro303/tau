import Compression
import Foundation
import PDFKit
import UIKit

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

    static func fetchingMissing<T>(_ run: () async -> T, errors: (T) -> [String]) async -> T {
        var result = await run()
        for _ in 0..<6 {
            let missing = Packages.missing(errors(result))
            guard !missing.isEmpty else { break }
            var got = false
            for (namespace, name, version) in missing {
                if (try? await Packages.download(namespace, name, version)) != nil { got = true }
            }
            guard got else { break }
            result = await run()
        }
        return result
    }

    static func download(_ namespace: String, _ name: String, _ version: String) async throws {
        let dir = Store.packages.appendingPathComponent(namespace).appendingPathComponent(name).appendingPathComponent(version)
        if FileManager.default.fileExists(atPath: dir.path) { return }
        guard let url = URL(string: "https://packages.typst.org/\(namespace)/\(name)-\(version).tar.gz") else { return }
        let (data, response) = try await URLSession.shared.data(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw Files.Failure("@\(namespace)/\(name):\(version) isn't on Typst Universe") }
        let tar = try gunzip(data)
        let temporary = Store.packages.appendingPathComponent(".\(name)-\(version)-\(UUID().uuidString)")
        try untar(tar, into: temporary)
        try FileManager.default.createDirectory(at: dir.deletingLastPathComponent(), withIntermediateDirectories: true)
        do {
            try FileManager.default.moveItem(at: temporary, to: dir)
        } catch {
            try? FileManager.default.removeItem(at: temporary)
            if !FileManager.default.fileExists(atPath: dir.path) { throw error }
        }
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
