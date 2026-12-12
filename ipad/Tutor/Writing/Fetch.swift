import Compression
import Foundation
import PDFKit
import UIKit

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
