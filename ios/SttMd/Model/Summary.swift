import Foundation

struct ActionItem: Codable, Equatable, Sendable {
    var who: String?
    var task: String
    var deadline: String?
}

/// What the model answers, in the Mac app's schema.
struct MeetingSummary: Equatable, Sendable {
    var title: String
    var summaryMd: String
    var decisions: [String] = []
    var actionItems: [ActionItem] = []
    var people: [String] = []
    var tags: [String] = []
    var projectWikilink: String?
    var area: String?
    /// Which model wrote it; nil for a note that carries the transcript alone.
    var model: String?
}

extension MeetingSummary: Decodable {
    private enum CodingKeys: String, CodingKey {
        case title, decisions, people, tags, area
        case summaryMd = "summary_md"
        case actionItems = "action_items"
        case projectWikilink = "project_wikilink"
    }

    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        title = try values.decode(String.self, forKey: .title)
        summaryMd = try values.decode(String.self, forKey: .summaryMd)
        decisions = try values.decodeIfPresent([String].self, forKey: .decisions) ?? []
        actionItems = try values.decodeIfPresent([ActionItem].self, forKey: .actionItems) ?? []
        people = try values.decodeIfPresent([String].self, forKey: .people) ?? []
        tags = try values.decodeIfPresent([String].self, forKey: .tags) ?? []
        projectWikilink = try values.decodeIfPresent(String.self, forKey: .projectWikilink)
        area = try values.decodeIfPresent(String.self, forKey: .area)
        model = nil
    }
}

extension MeetingSummary {
    /// The JSON object inside an answer that came wrapped in a fence or a
    /// sentence.
    static func parse(_ raw: String) throws -> MeetingSummary {
        var json = raw
        if let start = raw.firstIndex(of: "{"), let end = raw.lastIndex(of: "}"), start < end {
            json = String(raw[start...end])
        }
        return try JSONDecoder().decode(MeetingSummary.self, from: Data(json.utf8))
    }

    /// What to write when the summary fails: the transcript is the part worth
    /// keeping, and a meeting must not disappear over a broken answer.
    static func unsummarized(_ reason: String) -> MeetingSummary {
        MeetingSummary(
            title: "Reunión sin resumen",
            summaryMd: "El resumen automático falló, así que esta nota trae la transcripción sola. Motivo: \(reason)"
        )
    }

    /// Simple mode, with no vault to check against: clean names, drop
    /// deadlines that are not dates, keep a few kebab-case tags.
    mutating func normalizeSimple(maxTags: Int) {
        normalizePeopleAndItems()
        tags = Array(Set(tags.map(slugify).filter { !$0.isEmpty })).sorted()
        tags = Array(tags.prefix(maxTags))
        projectWikilink = nil
        area = nil
    }

    /// Drops the tags and the project link the vault does not have.
    mutating func enforceVocabulary(_ vocabulary: Vocabulary) {
        var canonical: [String: String] = [:]
        for tag in vocabulary.tags {
            canonical[tag.lowercased()] = tag
        }
        var seen = Set<String>()
        tags = tags.compactMap { canonical[$0.lowercased()] }.filter { seen.insert($0).inserted }
        if !tags.contains("meeting") {
            tags.append("meeting")
        }
        if let link = projectWikilink {
            var cleaned = link
            if cleaned.hasPrefix("[[") { cleaned.removeFirst(2) }
            if cleaned.hasSuffix("]]") { cleaned.removeLast(2) }
            // A daily note is a real link target, never a meeting's project.
            if !vocabulary.wikilinks.contains(cleaned) || isISODate(cleaned) {
                projectWikilink = nil
            }
        }
        normalizePeopleAndItems()
    }

    /// Keeps `area` only when it is one of the vault's, in its own casing.
    mutating func enforceArea(_ areas: [String]) {
        guard let wanted = area?.trimmingCharacters(in: .whitespaces).trimmingCharacters(in: CharacterSet(charactersIn: "/")).lowercased() else {
            return
        }
        area = areas.first { $0.lowercased() == wanted }
    }

    /// Drops people the transcript never names, and takes their action items
    /// off them: a name nobody said cannot be right.
    mutating func enforceGrounding(transcript: String) {
        let said = Set(transcript.split { !$0.isLetter && !$0.isNumber }.map { slugify(String($0)) }.filter { !$0.isEmpty })
        func named(_ person: String) -> Bool {
            person != "yo" && person != "ellos" && person.split(separator: "-").allSatisfy { said.contains(String($0)) }
        }
        people.removeAll { !named($0) }
        for index in actionItems.indices {
            if let who = actionItems[index].who, !named(who) {
                actionItems[index].who = nil
            }
        }
    }

    private mutating func normalizePeopleAndItems() {
        people = Array(Set(people.map(slugify).filter { !$0.isEmpty })).sorted()
        for index in actionItems.indices {
            if let deadline = actionItems[index].deadline, !isISODate(deadline) {
                actionItems[index].deadline = nil
            }
            if let who = actionItems[index].who {
                let name = slugify(who)
                actionItems[index].who = name.isEmpty ? nil : name
            }
        }
    }
}
