import Foundation

/// The vault's repository on GitHub: where the phone leaves each note and
/// reads what the vault already has. GitHub is what keeps the phone and the
/// Mac in step; the phone only ever adds files, so it cannot conflict.
struct GitHub: Sendable, Equatable {
    var repository: String
    var token: String

    enum Failure: LocalizedError {
        case http(Int, String)

        var errorDescription: String? {
            switch self {
            case let .http(status, _) where status == 401: "GitHub rechazó el token (\(status))."
            case let .http(status, _) where status == 403: "El token no tiene permiso sobre el repositorio (\(status))."
            case let .http(status, _) where status == 404: "GitHub no encuentra el repositorio o la rama (\(status))."
            case let .http(status, message): "GitHub respondió \(status): \(message.prefix(160))"
            }
        }
    }

    struct TreeEntry: Decodable, Sendable {
        var path: String
        var type: String
        var sha = ""
    }

    private func request(_ path: String, method: String = "GET", body: Data? = nil, raw: Bool = false) async throws -> (Data, Int) {
        guard let url = Self.endpoint(repository: repository, path: path) else { throw URLError(.badURL) }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.httpBody = body
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue(raw ? "application/vnd.github.raw+json" : "application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("2022-11-28", forHTTPHeaderField: "X-GitHub-Api-Version")
        let (data, response) = try await URLSession.shared.data(for: request)
        return (data, (response as? HTTPURLResponse)?.statusCode ?? 0)
    }

    /// The repository itself has no trailing slash: with one, GitHub answers
    /// 404 whatever the token.
    static func endpoint(repository: String, path: String) -> URL? {
        URL(string: "https://api.github.com/repos/\(repository)" + (path.isEmpty ? "" : "/\(path)"))
    }

    private func checked(_ result: (Data, Int)) throws -> Data {
        guard (200..<300).contains(result.1) else {
            throw Failure.http(result.1, String(decoding: result.0, as: UTF8.self))
        }
        return result.0
    }

    static func encoded(_ path: String) -> String {
        path.split(separator: "/")
            .map { $0.addingPercentEncoding(withAllowedCharacters: .urlPathAllowed.subtracting(CharacterSet(charactersIn: "#?"))) ?? String($0) }
            .joined(separator: "/")
    }

    func defaultBranch() async throws -> String {
        struct Repository: Decodable { var default_branch: String }
        let data = try checked(await request(""))
        return try JSONDecoder().decode(Repository.self, from: data).default_branch
    }

    /// Every path in the repository, in one call.
    func tree(branch: String) async throws -> [TreeEntry] {
        struct Tree: Decodable { var tree: [TreeEntry] }
        let data = try checked(await request("git/trees/\(Self.encoded(branch))?recursive=1"))
        return try JSONDecoder().decode(Tree.self, from: data).tree
    }

    /// A file's text; nil when it is not there.
    func file(_ path: String, branch: String) async throws -> String? {
        let result = try await request("contents/\(Self.encoded(path))?ref=\(Self.encoded(branch))", raw: true)
        if result.1 == 404 { return nil }
        return String(decoding: try checked(result), as: UTF8.self)
    }

    /// A file's page on github.com.
    func page(_ path: String, branch: String) -> String {
        "https://github.com/\(repository)/blob/\(Self.encoded(branch))/\(Self.encoded(path))"
    }

    /// Adds a new file and returns its page on GitHub. A file that is already
    /// there is this same note from an attempt that died before it could say
    /// so, and counts as done.
    func create(_ path: String, content: String, message: String, branch: String) async throws -> String {
        struct Body: Encodable { var message: String, content: String, branch: String }
        struct Created: Decodable {
            struct Content: Decodable { var html_url: String }
            var content: Content
        }
        let body = try JSONEncoder().encode(Body(message: message, content: Data(content.utf8).base64EncodedString(), branch: branch))
        let result = try await request("contents/\(Self.encoded(path))", method: "PUT", body: body)
        if result.1 == 422, try await file(path, branch: branch) != nil {
            return page(path, branch: branch)
        }
        return try JSONDecoder().decode(Created.self, from: checked(result)).content.html_url
    }
}

/// What the vault already has, so the summary can only use tags, links and
/// areas that exist. Links and areas come from the repository's file list;
/// tags are inside the notes, so they come from `.stt-md/vocabulary.json`,
/// the index the Mac app publishes (without it a note carries no tags
/// beyond `meeting`).
struct Vocabulary: Codable, Equatable, Sendable {
    var tags: [String] = []
    var wikilinks: Set<String> = []
    var areas: [String] = []

    static let indexPath = ".stt-md/vocabulary.json"

    static func fetch(from github: GitHub, branch: String, areasDir: String) async throws -> Vocabulary {
        let entries = try await github.tree(branch: branch)
        var vocabulary = Vocabulary.from(tree: entries, areasDir: areasDir)
        if let index = try await github.file(indexPath, branch: branch) {
            struct Index: Decodable { var tags: [String] }
            vocabulary.tags = (try? JSONDecoder().decode(Index.self, from: Data(index.utf8)).tags) ?? []
        }
        return vocabulary
    }

    /// The same reading of the vault as the Mac app's scanner: every note's
    /// name is a link target, and the folders under `areasDir`, two levels
    /// deep, are the areas.
    static func from(tree: [GitHub.TreeEntry], areasDir: String) -> Vocabulary {
        let excluded = [".git/", ".obsidian/", ".smart-env/", ".smart-connections/", "5-ai-log/sessions/", "9-archive/"]
        var vocabulary = Vocabulary()
        for entry in tree {
            let path = "/" + entry.path + "/"
            if excluded.contains(where: { path.contains("/" + $0) }) { continue }
            if entry.type == "blob", entry.path.hasSuffix(".md") {
                let name = entry.path.split(separator: "/").last.map(String.init) ?? entry.path
                vocabulary.wikilinks.insert(String(name.dropLast(3)))
            } else if entry.type == "tree", !areasDir.isEmpty, entry.path.hasPrefix(areasDir + "/") {
                let relative = entry.path.dropFirst(areasDir.count + 1)
                let parts = relative.split(separator: "/")
                if (1...2).contains(parts.count), parts.allSatisfy({ !$0.hasPrefix(".") && !$0.hasPrefix("_") }) {
                    vocabulary.areas.append(String(relative))
                }
            }
        }
        vocabulary.areas.sort()
        return vocabulary
    }

    /// The last one fetched, for a meeting summarized with no signal.
    static func cached() -> Vocabulary? {
        guard let data = try? Data(contentsOf: Paths.vocabulary) else { return nil }
        return try? JSONDecoder().decode(Vocabulary.self, from: data)
    }

    func cache() {
        try? JSONEncoder().encode(self).write(to: Paths.vocabulary, options: .atomic)
    }
}
