import Foundation

/// The vault's file-name shape: ASCII kebab-case. Same rules as the Mac
/// app's `slugify`, so a note written on the phone is named like its siblings.
func slugify(_ text: String) -> String {
    var out = ""
    var previousDash = true
    for character in text {
        let folded: Character
        switch character {
        case "á", "à", "ä", "â", "Á", "À", "Ä", "Â": folded = "a"
        case "é", "è", "ë", "ê", "É", "È", "Ë", "Ê": folded = "e"
        case "í", "ì", "ï", "î", "Í", "Ì", "Ï", "Î": folded = "i"
        case "ó", "ò", "ö", "ô", "Ó", "Ò", "Ö", "Ô": folded = "o"
        case "ú", "ù", "ü", "û", "Ú", "Ù", "Ü", "Û": folded = "u"
        case "ñ", "Ñ": folded = "n"
        default: folded = character
        }
        if folded.isASCII, folded.isLetter || folded.isNumber {
            out.append(contentsOf: folded.lowercased())
            previousDash = false
        } else if !previousDash {
            out.append("-")
            previousDash = true
        }
    }
    return out.trimmingCharacters(in: CharacterSet(charactersIn: "-"))
}

/// YAML double-quoted scalar: safe for titles with `:`, `#`, quotes.
func yamlQuote(_ text: String) -> String {
    let oneLine = text.replacingOccurrences(of: "\n", with: " ").replacingOccurrences(of: "\r", with: " ")
    let escaped = oneLine.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
    return "\"\(escaped)\""
}

/// `YYYY-MM-DD` and nothing else.
func isISODate(_ text: String) -> Bool {
    let bytes = Array(text.utf8)
    guard bytes.count == 10 else { return false }
    return bytes.enumerated().allSatisfy { index, byte in
        index == 4 || index == 7 ? byte == UInt8(ascii: "-") : (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(byte)
    }
}

enum Stamp {
    private static func formatter(_ format: String, locale: String = "en_US_POSIX") -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: locale)
        formatter.dateFormat = format
        return formatter
    }

    static func string(_ date: Date, _ format: String, timeZone: TimeZone = .current) -> String {
        let formatter = formatter(format)
        formatter.timeZone = timeZone
        return formatter.string(from: date)
    }

    /// "lunes", "martes"…
    static func dayNameEs(_ date: Date, timeZone: TimeZone = .current) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let names = ["domingo", "lunes", "martes", "miércoles", "jueves", "viernes", "sábado"]
        return names[calendar.component(.weekday, from: date) - 1]
    }

    /// "2 dic 15:30", for lists.
    static func label(_ date: Date) -> String {
        let months = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"]
        let parts = Calendar.current.dateComponents([.day, .month], from: date)
        return "\(parts.day ?? 0) \(months[(parts.month ?? 1) - 1]) \(string(date, "HH:mm"))"
    }
}

/// Expands `{year}`, `{month}`, `{week}` (ISO, two digits) and `{date}` in a
/// vault-relative path, like the Mac app's `expand_pattern`.
func expandPattern(_ pattern: String, date: Date, timeZone: TimeZone = .current) -> String {
    var iso = Calendar(identifier: .iso8601)
    iso.timeZone = timeZone
    let week = iso.component(.weekOfYear, from: date)
    return pattern
        .replacingOccurrences(of: "{year}", with: Stamp.string(date, "yyyy", timeZone: timeZone))
        .replacingOccurrences(of: "{month}", with: Stamp.string(date, "MM", timeZone: timeZone))
        .replacingOccurrences(of: "{week}", with: String(format: "%02d", week))
        .replacingOccurrences(of: "{date}", with: Stamp.string(date, "yyyy-MM-dd", timeZone: timeZone))
}

/// The other way round from `expandPattern`: whether a path in the
/// repository is a note inside one of the pattern's folders.
struct FolderPattern {
    private let regex: NSRegularExpression?

    init(_ pattern: String) {
        let placeholders = [("{year}", #"\d{4}"#), ("{month}", #"\d{2}"#), ("{week}", #"\d{1,2}"#), ("{date}", #"\d{4}-\d{2}-\d{2}"#)]
        var expression = ""
        var rest = Substring(pattern)
        while let first = rest.first {
            if let (placeholder, digits) = placeholders.first(where: { rest.hasPrefix($0.0) }) {
                expression += digits
                rest = rest.dropFirst(placeholder.count)
            } else {
                expression += NSRegularExpression.escapedPattern(for: String(first))
                rest = rest.dropFirst()
            }
        }
        regex = try? NSRegularExpression(pattern: "^\(expression)/[^/]+\\.md$")
    }

    func contains(_ path: String) -> Bool {
        regex?.firstMatch(in: path, range: NSRange(path.startIndex..., in: path)) != nil
    }
}
