import Foundation

struct Segment: Codable, Equatable, Sendable {
    var startMs: Int
    var text: String

    /// `[MM:SS] texto`, the line of the note and of the prompt.
    var line: String {
        String(format: "[%02d:%02d] %@\n", startMs / 60_000, (startMs % 60_000) / 1000, text)
    }
}

/// The text filters of the Mac app's `whisper.rs`: what Whisper invents over
/// silence and noise is told apart by what it says, not by its confidence.
enum TranscriptCleaner {
    static func clean(_ segments: [Segment], language: String, prompt: String) -> [Segment] {
        let kept = segments.compactMap { segment -> Segment? in
            let text = stripMarkers(segment.text)
            guard !text.isEmpty,
                  !isKnownHallucination(text),
                  !isForeignScript(text, language: language),
                  !recitesPrompt(text, prompt: prompt)
            else { return nil }
            return Segment(startMs: segment.startMs, text: text)
        }
        return dropRepetitionRuns(kept)
    }

    /// `<|0.00|>` and the like, when the decoder leaves them in.
    static func stripMarkers(_ text: String) -> String {
        text.replacingOccurrences(of: "<\\|[^|]*\\|>", with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Credits and sound captions from the training data, matched against the
    /// whole segment so a real "gracias" inside a sentence survives.
    static func isKnownHallucination(_ text: String) -> Bool {
        let phrases: Set<String> = [
            "gracias por ver el video", "gracias por ver", "suscríbete al canal", "suscríbete",
            "subtítulos realizados por la comunidad de amara.org", "subtítulos por la comunidad de amara.org",
            "thanks for watching", "thank you for watching",
        ]
        let trimmed = text.trimmingCharacters(in: .whitespaces)
        let bare = trimmed.trimmingCharacters(in: CharacterSet.punctuationCharacters.union(.symbols)).lowercased()
        let bracketed = [("*", "*"), ("[", "]"), ("(", ")")].contains { trimmed.hasPrefix($0.0) && trimmed.hasSuffix($0.1) && trimmed.count > 1 }
        return bracketed || phrases.contains(bare)
    }

    /// Text in a script the meeting's language does not use.
    static func isForeignScript(_ text: String, language: String) -> Bool {
        if text.contains("\u{FFFD}") { return true }
        guard ["es", "en", "pt"].contains(language) else { return false }
        let strangers: Set<Character> = ["ð", "Ð", "þ", "Þ", "ı", "ğ", "ş", "ő", "ű", "ł"]
        return text.contains { character in
            if strangers.contains(character) { return true }
            return character.unicodeScalars.contains { scalar in
                switch scalar.value {
                case 0x0400...0x04FF, 0x0600...0x06FF, 0x1100...0x11FF, 0x3040...0x30FF,
                     0x4E00...0x9FFF, 0xAC00...0xD7AF, 0x1EA0...0x1EF9:
                    return true
                default:
                    return false
                }
            }
        }
    }

    /// A segment that is the vocabulary prompt read back.
    static func recitesPrompt(_ text: String, prompt: String) -> Bool {
        let said = text.lowercased().trimmingCharacters(in: .whitespacesAndNewlines)
        return said.count >= 12 && prompt.lowercased().contains(said)
    }

    /// Whisper's loops run to dozens of identical segments; people repeat
    /// themselves a handful of times at most.
    static func dropRepetitionRuns(_ segments: [Segment], threshold: Int = 20) -> [Segment] {
        let normalized = segments.map { $0.text.trimmingCharacters(in: .whitespaces).lowercased() }
        var keep = Array(repeating: true, count: segments.count)
        var runStart = 0
        for index in 1...max(normalized.count, 1) {
            if index < normalized.count, normalized[index] == normalized[index - 1] { continue }
            if index - runStart >= threshold {
                for dropped in runStart..<min(index, keep.count) { keep[dropped] = false }
            }
            runStart = index
        }
        return zip(segments, keep).filter(\.1).map(\.0)
    }
}
