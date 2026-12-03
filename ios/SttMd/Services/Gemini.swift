import Foundation

/// Gemini, asked the way the Mac app asks it (`src/llm/gemini.rs`). Only the
/// transcript's text goes out; the audio stays on the phone.
enum Gemini {
    enum Failure: LocalizedError {
        case http(Int, String)
        case cutShort
        case empty

        var errorDescription: String? {
            switch self {
            case let .http(status, message): "Gemini respondió \(status): \(message.prefix(200))"
            case .cutShort: "Gemini se quedó sin tokens de salida antes de terminar."
            case .empty: "Gemini no devolvió texto."
            }
        }

        /// Worth another try later, as opposed to a request Gemini will
        /// refuse again.
        var isTransient: Bool {
            if case let .http(status, _) = self { return status == 429 || status >= 500 }
            return false
        }
    }

    private struct Request: Encodable {
        struct Content: Encodable {
            struct Part: Encodable { var text: String }
            var parts: [Part]
        }
        struct GenerationConfig: Encodable {
            var responseMimeType: String?
            var temperature: Double
        }
        var contents: [Content]
        var generationConfig: GenerationConfig
    }

    private struct Response: Decodable {
        struct Candidate: Decodable {
            struct Content: Decodable {
                struct Part: Decodable {
                    var text: String?
                    var thought: Bool?
                }
                var parts: [Part]?
            }
            var content: Content?
            var finishReason: String?
        }
        var candidates: [Candidate]?
    }

    static func generate(prompt: String, model: String, key: String, json: Bool) async throws -> String {
        guard let url = URL(string: "https://generativelanguage.googleapis.com/v1beta/models/\(model):generateContent") else {
            throw URLError(.badURL)
        }
        var request = URLRequest(url: url, timeoutInterval: 300)
        request.httpMethod = "POST"
        request.setValue(key, forHTTPHeaderField: "x-goog-api-key")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(Request(
            contents: [.init(parts: [.init(text: prompt)])],
            generationConfig: .init(responseMimeType: json ? "application/json" : nil, temperature: 0.2)
        ))
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw Failure.http(status, String(decoding: data, as: UTF8.self))
        }
        return try parse(data)
    }

    /// The answer out of a response body. Thought parts are never the answer,
    /// and one cut off by the token ceiling is an error, not half a text.
    static func parse(_ data: Data) throws -> String {
        let candidate = try JSONDecoder().decode(Response.self, from: data).candidates?.first
        if candidate?.finishReason == "MAX_TOKENS" { throw Failure.cutShort }
        let text = (candidate?.content?.parts ?? []).filter { $0.thought != true }.compactMap(\.text).joined()
        if text.isEmpty { throw Failure.empty }
        return text
    }
}
