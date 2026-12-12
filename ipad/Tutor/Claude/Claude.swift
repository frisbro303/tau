import Foundation

enum Claude {
    static let defaultModel = "claude-opus-5-5"

    struct Failure: Error, LocalizedError {
        let message: String
        let retry: Bool
        var errorDescription: String? { message }
    }

    struct Image {
        let png: Data
    }

    static func ask(key: String, model: String, system: String, text: String, images: [Image] = [], maxTokens: Int = 4096) async throws -> String {
        var content: [[String: Any]] = images.map { image in
            ["type": "image", "source": ["type": "base64", "media_type": "image/png", "data": image.png.base64EncodedString()]]
        }
        content.append(["type": "text", "text": text])
        let body: [String: Any] = [
            "model": model,
            "max_tokens": maxTokens,
            "system": system,
            "messages": [["role": "user", "content": content]],
        ]
        let json = try await call(key: key, body: body, timeout: 300)
        let blocks = json["content"] as? [[String: Any]] ?? []
        return blocks.compactMap { $0["type"] as? String == "text" ? $0["text"] as? String : nil }.joined()
    }

    static func call(key: String, body: [String: Any], timeout: TimeInterval) async throws -> [String: Any] {
        var request = URLRequest(url: URL(string: "https://api.anthropic.com/v1/messages")!)
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue(key, forHTTPHeaderField: "x-api-key")
        request.setValue("2023-06-01", forHTTPHeaderField: "anthropic-version")
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        var wait: UInt64 = 2
        for attempt in 0..<5 {
            let data: Data
            let response: URLResponse
            do {
                (data, response) = try await URLSession.shared.data(for: request)
            } catch {
                throw Failure(message: "Couldn't reach Claude: \(error.localizedDescription)", retry: true)
            }
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            if status == 200, let json { return json }
            let message = (json?["error"] as? [String: Any])?["message"] as? String ?? "HTTP \(status)"
            let transient = status == 429 || status == 529 || status >= 500
            if transient && attempt < 4 {
                try await Task.sleep(nanoseconds: wait * 1_000_000_000)
                wait *= 2
                continue
            }
            throw Failure(message: "Claude: \(message)", retry: transient)
        }
        throw Failure(message: "Claude is busy", retry: true)
    }

    static func object(_ said: String) -> [String: Any]? {
        guard let start = said.firstIndex(of: "{"), let end = said.lastIndex(of: "}"), start < end else { return nil }
        return (try? JSONSerialization.jsonObject(with: Data(said[start...end].utf8))) as? [String: Any]
    }

    static func number(_ value: Any?) -> Double? {
        if let n = value as? NSNumber { return n.doubleValue }
        if let s = value as? String { return Double(s.trimmingCharacters(in: .whitespaces)) }
        return nil
    }
}

extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
    var nonEmpty: String? { isEmpty ? nil : self }
}
