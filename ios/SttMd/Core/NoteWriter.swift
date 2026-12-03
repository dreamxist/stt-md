import Foundation

/// The meeting note, in the Mac app's layout (`src/vault/meeting_writer.rs`).
enum NoteWriter {
    struct Note: Equatable, Sendable {
        /// File name without `.md`: what a wikilink to the note says.
        var stem: String
        var markdown: String
    }

    static func write(
        summary: MeetingSummary,
        segments: [Segment],
        startedAt: Date,
        durationMin: Int,
        audioFile: String,
        timeZone: TimeZone = .current
    ) -> Note {
        let stem = "\(Stamp.string(startedAt, "yyyy-MM-dd-HHmm", timeZone: timeZone))-\(slugify(summary.title))"

        var body = "---\n"
        body += "date: \(Stamp.string(startedAt, "yyyy-MM-dd", timeZone: timeZone))\n"
        body += "day: \(Stamp.dayNameEs(startedAt, timeZone: timeZone))\n"
        body += "time: \(Stamp.string(startedAt, "HH:mm", timeZone: timeZone))\n"
        body += "title: \(yamlQuote(summary.title))\n"
        body += "duration_min: \(durationMin)\n"
        body += "tags: \(tagsYaml(summary.tags))\n"
        body += "people: \(listYaml(summary.people))\n"
        if let link = summary.projectWikilink {
            body += "project: \"\(link)\"\n"
        }
        if let area = summary.area {
            body += "area: \(yamlQuote(area))\n"
        }
        body += "audio: \(audioFile)\n"
        body += "type: meeting\n"
        body += "source: stt-md\n"
        // Tells the Mac app this note arrived from the phone, so it is the
        // one to link it from the daily note.
        body += "device: iphone\n"
        if let model = summary.model {
            body += "summary_model: \(model)\n"
        }
        body += "---\n\n"

        body += "# \(summary.title)\n\n"
        body += "## Resumen\n\n\(summary.summaryMd.trimmingCharacters(in: .whitespacesAndNewlines))\n\n"

        if !summary.decisions.isEmpty {
            body += "## Decisiones\n\n"
            for decision in summary.decisions {
                body += "- \(decision)\n"
            }
            body += "\n"
        }
        if !summary.actionItems.isEmpty {
            body += "## Action items\n\n"
            for item in summary.actionItems {
                let who = item.who.map { "@\($0) — " } ?? ""
                let deadline = item.deadline.map { " *(deadline: \($0))*" } ?? ""
                body += "- [ ] \(who)\(item.task)\(deadline)\n"
            }
            body += "\n"
        }
        if !summary.people.isEmpty {
            body += "## Personas\n\n"
            for person in summary.people {
                body += "- [[\(person)]]\n"
            }
            body += "\n"
        }

        body += "## Transcripción\n\n<details>\n<summary>Ver transcripción completa</summary>\n\n"
        for segment in segments {
            body += segment.line
        }
        body += "\n</details>\n"
        return Note(stem: stem, markdown: body)
    }

    /// `meeting` first and `ai-draft` after it: the note is a machine's draft
    /// until someone reads it.
    static func tagsYaml(_ tags: [String]) -> String {
        var all = tags
        if !all.contains("meeting") {
            all.insert("meeting", at: 0)
        }
        if !all.contains("ai-draft") {
            all.insert("ai-draft", at: (all.firstIndex(of: "meeting") ?? -1) + 1)
        }
        return "[\(all.joined(separator: ", "))]"
    }

    static func listYaml(_ items: [String]) -> String {
        "[\(items.joined(separator: ", "))]"
    }
}
