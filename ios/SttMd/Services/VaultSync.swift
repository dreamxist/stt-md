import Foundation

/// A meeting note in the vault, whichever app wrote it.
struct VaultNote: Codable, Identifiable, Hashable, Sendable {
    var path: String
    /// The blob's sha: a note whose sha did not change is not downloaded again.
    var sha: String
    var title: String
    var date: Date
    var durationMin: Int?
    var summaryLine: String?

    var id: String { path }

    var meta: String {
        Stamp.label(date) + (durationMin.map { " · \($0) min" } ?? "")
    }

    /// What the list shows, read out of the note itself: the frontmatter
    /// and the first line of its summary. A field a note lacks comes from
    /// its file name, `yyyy-MM-dd-HHmm-slug.md`.
    init(path: String, sha: String, markdown: String, timeZone: TimeZone = .current) {
        self.path = path
        self.sha = sha
        let name = String(path.split(separator: "/").last ?? Substring(path))
        let stem = name.hasSuffix(".md") ? String(name.dropLast(3)) : name

        var fields: [String: String] = [:]
        let lines = markdown.split(separator: "\n", omittingEmptySubsequences: false)
        if lines.first == "---" {
            for line in lines.dropFirst() {
                if line == "---" { break }
                guard let colon = line.firstIndex(of: ":") else { continue }
                fields[String(line[..<colon])] = line[line.index(after: colon)...].trimmingCharacters(in: .whitespaces)
            }
        }

        let heading = lines.first { $0.hasPrefix("# ") }.map { String($0.dropFirst(2)) }
        title = fields["title"].map(Self.unquoted).flatMap { $0.isEmpty ? nil : $0 } ?? heading ?? stem

        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = timeZone
        formatter.dateFormat = "yyyy-MM-dd HH:mm"
        let fromFields = fields["date"].flatMap { day in formatter.date(from: "\(day) \(fields["time"] ?? "00:00")") }
        formatter.dateFormat = "yyyy-MM-dd-HHmm"
        date = fromFields ?? formatter.date(from: String(stem.prefix(15))) ?? .distantPast

        durationMin = fields["duration_min"].flatMap { Int($0) }
        summaryLine = NoteBody(markdown: markdown).sections.first { $0.title == "Resumen" }?.lines.first.map { line in
            line.hasPrefix("- ") || line.hasPrefix("* ") ? String(line.dropFirst(2)) : line
        }
    }

    /// The way `yamlQuote` wrote it.
    private static func unquoted(_ value: String) -> String {
        guard value.count >= 2, value.hasPrefix("\""), value.hasSuffix("\"") else { return value }
        return String(value.dropFirst().dropLast())
            .replacingOccurrences(of: "\\\"", with: "\"")
            .replacingOccurrences(of: "\\\\", with: "\\")
    }
}

/// The vault's meetings on the phone: every note under the meetings folder,
/// from the Mac or from here, kept on disk so the list opens with no signal.
@MainActor
@Observable
final class VaultSync {
    /// Newest first.
    private(set) var notes: [VaultNote] = []
    private(set) var syncing = false
    private(set) var lastSync: Date?
    /// Why the last sync did not finish; the list keeps what it had.
    private(set) var problem: String?
    private(set) var github: GitHub?
    private(set) var branch: String?

    /// A sync that is not asked for skips when the last one is this fresh.
    private static let freshFor: TimeInterval = 120
    private nonisolated static let downloadsAtOnce = 6

    init() {
        if let data = try? Data(contentsOf: Paths.vaultIndex),
           let saved = try? JSONDecoder.job.decode([VaultNote].self, from: data) {
            notes = saved
        }
    }

    func markdown(_ note: VaultNote) -> String {
        (try? String(contentsOf: Paths.note(note), encoding: .utf8)) ?? ""
    }

    func note(_ path: String) -> VaultNote? {
        notes.first { $0.path == path }
    }

    func url(_ note: VaultNote) -> URL? {
        guard let github, let branch else { return nil }
        return URL(string: github.page(note.path, branch: branch))
    }

    func sync(
        github: GitHub?,
        meetingsDir: String,
        force: Bool,
        branch resolve: @MainActor (GitHub) async throws -> String
    ) async {
        guard !syncing else { return }
        guard let github else {
            problem = "Conecta GitHub en Ajustes para ver las reuniones del vault."
            return
        }
        if !force, self.github == github, let lastSync, Date.now.timeIntervalSince(lastSync) < Self.freshFor {
            return
        }
        syncing = true
        defer { syncing = false }

        do {
            let branch = try await resolve(github)
            let folder = FolderPattern(meetingsDir)
            let found = try await github.tree(branch: branch).filter { $0.type == "blob" && folder.contains($0.path) }

            let known = Dictionary(notes.map { ($0.path, $0) }, uniquingKeysWith: { first, _ in first })
            var kept: [VaultNote] = []
            var missing: [GitHub.TreeEntry] = []
            for entry in found {
                if let note = known[entry.path], note.sha == entry.sha,
                   FileManager.default.fileExists(atPath: Paths.note(note).path) {
                    kept.append(note)
                } else {
                    missing.append(entry)
                }
            }

            let downloaded = try await Self.download(missing, from: github, branch: branch)
            for (entry, markdown) in downloaded {
                let note = VaultNote(path: entry.path, sha: entry.sha, markdown: markdown)
                try? markdown.write(to: Paths.note(note), atomically: true, encoding: .utf8)
                kept.append(note)
            }

            notes = kept.sorted { $0.date > $1.date }
            self.github = github
            self.branch = branch
            lastSync = .now
            problem = nil
            save()
            removeStaleFiles()
        } catch is URLError {
            problem = "Sin conexión: se ve lo último que se bajó."
        } catch {
            problem = error.localizedDescription
        }
    }

    /// A few at a time: one request per note, and a vault can have hundreds.
    private nonisolated static func download(
        _ entries: [GitHub.TreeEntry], from github: GitHub, branch: String
    ) async throws -> [(GitHub.TreeEntry, String)] {
        try await withThrowingTaskGroup(of: (GitHub.TreeEntry, String?).self) { group in
            var queue = entries[...]
            var results: [(GitHub.TreeEntry, String)] = []
            for _ in 0..<downloadsAtOnce {
                guard let entry = queue.popFirst() else { break }
                group.addTask { (entry, try await github.file(entry.path, branch: branch)) }
            }
            while let (entry, markdown) = try await group.next() {
                if let markdown { results.append((entry, markdown)) }
                if let next = queue.popFirst() {
                    group.addTask { (next, try await github.file(next.path, branch: branch)) }
                }
            }
            return results
        }
    }

    private func save() {
        guard let data = try? JSONEncoder.job.encode(notes) else { return }
        try? data.write(to: Paths.vaultIndex, options: .atomic)
    }

    /// The copies of notes that changed or left the folder.
    private func removeStaleFiles() {
        let current = Set(notes.map { "\($0.sha).md" })
        let files = (try? FileManager.default.contentsOfDirectory(at: Paths.vault, includingPropertiesForKeys: nil)) ?? []
        for file in files where !current.contains(file.lastPathComponent) {
            try? FileManager.default.removeItem(at: file)
        }
    }
}
