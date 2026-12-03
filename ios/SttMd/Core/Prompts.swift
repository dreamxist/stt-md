import Foundation

/// The summary prompts, word for word the Mac app's (`src/llm/prompts.rs`):
/// a note has to read the same whichever device recorded it.
enum Prompts {
    static let maxFreeTags = 4
    private static let maxTagsInPrompt = 150
    private static let maxWikilinksInPrompt = 100
    static let maxTranscriptBytes = 80_000

    /// Past the budget the middle goes, so the rules above the transcript and
    /// both ends of the meeting always reach the model.
    static func fitTranscript(_ transcript: String) -> String {
        guard transcript.utf8.count > maxTranscriptBytes else { return transcript }
        let headBudget = maxTranscriptBytes * 3 / 5
        let tailBudget = maxTranscriptBytes - headBudget
        let lines = transcript.split(separator: "\n", omittingEmptySubsequences: false)

        var head = ""
        var headBytes = 0
        for line in lines {
            if headBytes + line.utf8.count + 1 > headBudget { break }
            head += line + "\n"
            headBytes += line.utf8.count + 1
        }
        var tail: [Substring] = []
        var tailBytes = 0
        for line in lines.reversed() {
            if tailBytes + line.utf8.count + 1 > tailBudget { break }
            tailBytes += line.utf8.count + 1
            tail.append(line)
        }
        let end = tail.reversed().joined(separator: "\n")
        return "\(head)\n[... tramo intermedio omitido: la reunión excede el contexto del modelo ...]\n\n\(end)\n"
    }

    static func summary(transcript: String, vocabulary: Vocabulary, now: Date = .now) -> String {
        let tags = vocabulary.tags.sorted().prefix(maxTagsInPrompt).joined(separator: ", ")
        let wikilinks = vocabulary.wikilinks.sorted()
            .filter { $0.utf8.count < 40 && $0.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") } }
            .prefix(maxWikilinksInPrompt)
            .joined(separator: ", ")
        let today = Stamp.string(now, "yyyy-MM-dd (EEEE)")
        let todayShort = Stamp.string(now, "yyyy-MM-dd")

        let areasBlock: String
        let areaSchema: String
        let areaRule: String
        if vocabulary.areas.isEmpty {
            areasBlock = ""
            areaSchema = "null"
            areaRule = "8. \"area\": siempre null."
        } else {
            areasBlock = "\nÁREAS DEL VAULT (lista cerrada — elige la que mejor describe la reunión):\n\(vocabulary.areas.joined(separator: ", "))\n"
            areaSchema = "\"una de la lista de áreas o null\""
            areaRule = "8. \"area\": elige EXACTAMENTE un valor de la lista de áreas (el más específico que aplique). Si ninguna calza claramente, usa null."
        }

        return """
        Eres un asistente que resume reuniones para un vault de Obsidian en español chileno.
        Hoy es \(today).

        VOCABULARIO DE TAGS PERMITIDOS (lista cerrada — NO existe ningún tag fuera de esta lista):
        \(tags)

        WIKILINKS POSIBLES (nombres de archivos del vault — proyectos, personas, conceptos):
        \(wikilinks)
        \(areasBlock)

        REGLAS DURAS:
        1. Responde EXCLUSIVAMENTE con JSON válido. Sin explicaciones, sin markdown fences.
        2. Para "tags": SOLO valores de la lista de vocabulario. Si una palabra no aparece textualmente en el vocabulario, NO la pongas. Mejor lista vacía que tags inventados.
        3. Para "deadline": calcula fechas relativas usando hoy = \(todayShort). "Jueves próximo" = primer jueves estrictamente después de hoy. Si no hay deadline explícito, usa null.
        4. "decisions" = acuerdos tomados sobre qué se va a hacer (sin quién). "action_items" = quién hace qué con deadline opcional. NO dupliques entre decisions y action_items.
        5. Nombres en kebab-case lowercase, solo el nombre de pila, sin tildes ni apellido.
        6. NUNCA inventes personas. Si la transcripción NO menciona nombres propios explícitamente, devuelve people = []. Mejor lista vacía que nombres alucinados.
        7. Si la transcripción es solo un monólogo de prueba o saludo (sin reunión real), title puede ser "Nota rápida", summary breve, decisions/action_items/people vacíos.
        \(areaRule)
        9. Si las líneas traen prefijo de hablante: "yo:" es el usuario local (dueño de esta nota) y "ellos:" son los demás participantes. Úsalo para atribuir decisiones y "who" en action_items: lo que dice "yo" comprometerse a hacer es del usuario local; lo que "ellos" se comprometen es de la persona correspondiente. Ojo con el eco: si la reunión sonó por parlantes, el micrófono también capta a los demás, así que una línea "yo:" que repite casi textual una línea "ellos:" cercana es eco y la dijeron "ellos", no el usuario.

        SCHEMA EXACTO:
        {
          "title": "string corto sin fecha que nombre el tema concreto, nunca 'Reunión de trabajo'",
          "summary_md": "markdown con 4-7 bullets; cada bullet dice QUÉ se dijo con lo concreto (empresas, montos, fechas, sistemas), nunca frases genéricas como 'se discutió sobre X'",
          "decisions": ["frases cortas, una por decisión"],
          "action_items": [
            { "who": "kebab-case o null", "task": "string", "deadline": "YYYY-MM-DD o null" }
          ],
          "people": ["kebab-case lowercase"],
          "tags": ["solo del vocabulario"],
          "project_wikilink": "[[nombre]] o null",
          "area": \(areaSchema)
        }

        TRANSCRIPCIÓN A RESUMIR:
        \(fitTranscript(transcript))

        JSON:
        """
    }

    /// With no vault to draw a closed vocabulary from: the model picks a few
    /// free tags.
    static func simpleSummary(transcript: String, now: Date = .now) -> String {
        let today = Stamp.string(now, "yyyy-MM-dd (EEEE)")
        let todayShort = Stamp.string(now, "yyyy-MM-dd")
        return """
        Eres un asistente que resume reuniones en español chileno neutro.
        Hoy es \(today).

        REGLAS DURAS:
        1. Responde EXCLUSIVAMENTE con JSON válido. Sin explicaciones, sin markdown fences.
        2. "deadline": fechas relativas usando hoy = \(todayShort). "Jueves próximo" = primer jueves estrictamente después de hoy. Si no hay deadline explícito, usa null. Solo formato YYYY-MM-DD.
        3. "decisions" = acuerdos tomados sobre qué se va a hacer (sin quién). "action_items" = quién hace qué con deadline opcional. NO dupliques entre decisions y action_items.
        4. Nombres en kebab-case lowercase sin apellido: "Juan Pérez" → "juan", "María González" → "maria".
        5. NUNCA inventes personas. Si no se mencionan nombres propios explícitamente, devuelve people = [].
        6. "tags": máximo \(maxFreeTags) tags en kebab-case lowercase, descriptivos del contenido (ej: "standup", "planning", "retro", "1on1"). Sin tildes ni símbolos.
        7. project_wikilink: siempre null en este modo.
        8. Si la transcripción es solo una nota rápida o saludo (sin reunión real), title puede ser "Nota rápida", listas vacías.
        9. Si las líneas traen prefijo de hablante: "yo:" es el usuario local (dueño de esta nota) y "ellos:" son los demás participantes. Úsalo para atribuir decisiones y "who" en action_items. Ojo con el eco: si la reunión sonó por parlantes, el micrófono también capta a los demás, así que una línea "yo:" que repite casi textual una línea "ellos:" cercana es eco y la dijeron "ellos", no el usuario.

        SCHEMA EXACTO:
        {
          "title": "string corto sin fecha",
          "summary_md": "markdown con 4-7 bullets sobre lo principal",
          "decisions": ["frases cortas"],
          "action_items": [
            { "who": "kebab-case o null", "task": "string", "deadline": "YYYY-MM-DD o null" }
          ],
          "people": ["kebab-case lowercase"],
          "tags": ["máximo \(maxFreeTags) tags kebab-case"],
          "project_wikilink": null
        }

        TRANSCRIPCIÓN A RESUMIR:
        \(fitTranscript(transcript))

        JSON:
        """
    }
}
