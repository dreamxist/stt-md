import Foundation
import Testing
@testable import SttMd

private let santiago = TimeZone(identifier: "America/Santiago")!

private func date(_ iso: String) -> Date {
    ISO8601DateFormatter().date(from: iso)!
}

private func summary() -> MeetingSummary {
    MeetingSummary(title: "Revisión del CRM", summaryMd: "- Se acordó migrar en enero\n- Costo: 2 UF")
}

@Suite struct TextTests {
    @Test func slugsMatchTheMacApp() {
        #expect(slugify("María González") == "maria-gonzalez")
        #expect(slugify("  Ñoño  ") == "nono")
        #expect(slugify("@!#") == "")
        #expect(slugify("Revisión del CRM: fase 2") == "revision-del-crm-fase-2")
    }

    @Test func onlyRealDatesAreDeadlines() {
        #expect(isISODate("2026-07-11"))
        #expect(!isISODate("jueves próximo"))
        #expect(!isISODate("2026-7-11"))
        #expect(!isISODate("2026-07-11T10:00"))
    }

    @Test func aPatternExpandsWithTheIsoWeek() {
        // 2026-12-02 15:30 in Santiago, a Wednesday of ISO week 49.
        let when = date("2026-12-02T18:30:00Z")
        #expect(expandPattern("journey/{year}/{month}/semana-{week}/meetings", date: when, timeZone: santiago)
            == "journey/2026/12/semana-49/meetings")
        #expect(expandPattern("daily/{date}.md", date: when, timeZone: santiago) == "daily/2026-12-02.md")
    }

    @Test func yamlTitlesSurviveQuotesAndColons() {
        #expect(yamlQuote("Plan: \"fase 2\"") == "\"Plan: \\\"fase 2\\\"\"")
    }
}

@Suite struct NoteTests {
    @Test func theNoteHasTheMacLayout() {
        var summary = summary()
        summary.decisions = ["Migrar en enero"]
        summary.actionItems = [ActionItem(who: "ana", task: "Cotizar", deadline: "2026-12-10"), ActionItem(who: nil, task: "Avisar", deadline: nil)]
        summary.people = ["ana"]
        summary.tags = ["crm"]
        summary.model = "gemini-test"
        let note = NoteWriter.write(
            summary: summary,
            segments: [Segment(startMs: 0, text: "Hola"), Segment(startMs: 65_000, text: "Ana cotiza")],
            startedAt: date("2026-12-02T18:30:00Z"), durationMin: 42, audioFile: "2026-12-02-153000.caf", timeZone: santiago
        )
        #expect(note.stem == "2026-12-02-1530-revision-del-crm")
        #expect(note.markdown.hasPrefix("---\ndate: 2026-12-02\nday: miércoles\ntime: 15:30\ntitle: \"Revisión del CRM\"\nduration_min: 42\ntags: [meeting, ai-draft, crm]\npeople: [ana]\n"))
        #expect(note.markdown.contains("type: meeting\nsource: stt-md\ndevice: iphone\nsummary_model: gemini-test\n---\n\n# Revisión del CRM\n\n## Resumen\n"))
        #expect(note.markdown.contains("## Action items\n\n- [ ] @ana — Cotizar *(deadline: 2026-12-10)*\n- [ ] Avisar\n"))
        #expect(note.markdown.contains("## Personas\n\n- [[ana]]\n"))
        #expect(note.markdown.contains("[00:00] Hola\n[01:05] Ana cotiza\n\n</details>\n"))
    }

    @Test func theDetailScreenReadsTheNoteBack() {
        let note = NoteWriter.write(
            summary: summary(), segments: [Segment(startMs: 0, text: "Hola")],
            startedAt: date("2026-12-02T18:30:00Z"), durationMin: 1, audioFile: "a.caf", timeZone: santiago
        )
        let body = NoteBody(markdown: note.markdown)
        #expect(body.sections.map(\.title) == ["Resumen"])
        #expect(body.sections.first?.lines == ["- Se acordó migrar en enero", "- Costo: 2 UF"])
        #expect(body.transcript == "[00:00] Hola\n")
    }
}

@Suite struct SummaryTests {
    @Test func anAnswerWrappedInAFenceStillParses() throws {
        let parsed = try MeetingSummary.parse("```json\n{\"title\":\"T\",\"summary_md\":\"- a\",\"action_items\":[{\"task\":\"x\"}]}\n```")
        #expect(parsed.title == "T")
        #expect(parsed.actionItems == [ActionItem(who: nil, task: "x", deadline: nil)])
        #expect(parsed.tags.isEmpty)
    }

    @Test func tagsAndLinksOutsideTheVaultAreDropped() {
        var summary = summary()
        summary.tags = ["Acme", "roadmap", "invented", "acme"]
        summary.projectWikilink = "[[no-existe]]"
        summary.people = ["María González"]
        summary.actionItems = [ActionItem(who: "Juan Pérez", task: "x", deadline: "jueves próximo")]
        summary.enforceVocabulary(Vocabulary(tags: ["acme", "Roadmap"], wikilinks: ["acme"], areas: []))
        #expect(summary.tags == ["acme", "Roadmap", "meeting"])
        #expect(summary.projectWikilink == nil)
        #expect(summary.people == ["maria-gonzalez"])
        #expect(summary.actionItems == [ActionItem(who: "juan-perez", task: "x", deadline: nil)])
    }

    @Test func aRealProjectLinkStaysAndADailyNoteDoesNot() {
        var summary = summary()
        summary.projectWikilink = "[[acme]]"
        summary.enforceVocabulary(Vocabulary(tags: [], wikilinks: ["acme", "2026-12-02"], areas: []))
        #expect(summary.projectWikilink == "[[acme]]")
        summary.projectWikilink = "[[2026-12-02]]"
        summary.enforceVocabulary(Vocabulary(tags: [], wikilinks: ["acme", "2026-12-02"], areas: []))
        #expect(summary.projectWikilink == nil)
    }

    @Test func peopleNobodyNamedAreDropped() {
        var summary = summary()
        summary.people = ["ana", "juan"]
        summary.actionItems = [ActionItem(who: "juan", task: "x", deadline: nil), ActionItem(who: "ana", task: "y", deadline: nil)]
        summary.enforceGrounding(transcript: "[00:00] Ana va a cotizar el CRM\n")
        #expect(summary.people == ["ana"])
        #expect(summary.actionItems.map(\.who) == [nil, "ana"])
    }

    @Test func anAreaHasToBeOneOfTheVaults() {
        var summary = summary()
        summary.area = "Work/Acme/"
        summary.enforceArea(["work", "work/acme"])
        #expect(summary.area == "work/acme")
        summary.area = "inventada"
        summary.enforceArea(["work"])
        #expect(summary.area == nil)
    }
}

@Suite struct PromptTests {
    private func transcript(lines: Int) -> String {
        (0..<lines).map { String(format: "[%02d:%02d] línea número \($0) de la reunión\n", $0 / 60, $0 % 60) }.joined()
    }

    @Test func aShortTranscriptPassesThrough() {
        let text = transcript(lines: 100)
        #expect(Prompts.fitTranscript(text) == text)
    }

    @Test func aLongTranscriptKeepsBothEnds() {
        let fitted = Prompts.fitTranscript(transcript(lines: 4000))
        #expect(fitted.utf8.count <= Prompts.maxTranscriptBytes + 200)
        #expect(fitted.contains("línea número 0 "))
        #expect(fitted.contains("línea número 3999 "))
        #expect(fitted.contains("tramo intermedio omitido"))
    }

    @Test func theRulesSurviveALongMeeting() {
        let prompt = Prompts.summary(transcript: transcript(lines: 4000), vocabulary: Vocabulary(tags: ["crm"], wikilinks: ["acme"], areas: ["work"]))
        #expect(prompt.hasPrefix("Eres un asistente"))
        #expect(prompt.contains("REGLAS DURAS"))
        #expect(prompt.contains("SCHEMA EXACTO"))
        #expect(prompt.contains("ÁREAS DEL VAULT"))
        #expect(prompt.hasSuffix("JSON:"))
    }
}

@Suite struct TranscriptTests {
    @Test func whatWhisperInventsOverSilenceIsDropped() {
        let cleaned = TranscriptCleaner.clean([
            Segment(startMs: 0, text: " Hola, partamos. "),
            Segment(startMs: 1000, text: "¡Gracias por ver el video!"),
            Segment(startMs: 2000, text: "[Música]"),
            Segment(startMs: 3000, text: "la рубemma del barco"),
            Segment(startMs: 4000, text: "<|0.00|>"),
            Segment(startMs: 5000, text: "Gracias por venir, Ana."),
        ], language: "es", prompt: "")
        #expect(cleaned.map(\.text) == ["Hola, partamos.", "Gracias por venir, Ana."])
    }

    @Test func aLoopIsDroppedAndARepeatedWordIsNot() {
        let loop = (0..<25).map { Segment(startMs: $0 * 1000, text: "¿Puedo?") }
        let few = (0..<5).map { Segment(startMs: $0 * 1000, text: "Sí.") }
        #expect(TranscriptCleaner.dropRepetitionRuns(loop + [Segment(startMs: 30_000, text: "Sigamos")]).map(\.text) == ["Sigamos"])
        #expect(TranscriptCleaner.dropRepetitionRuns(few).count == 5)
        #expect(TranscriptCleaner.dropRepetitionRuns([]).isEmpty)
    }
}

@Suite struct VaultTests {
    @Test func theRepositorysOwnAddressHasNoTrailingSlash() {
        #expect(GitHub.endpoint(repository: "ana/vault", path: "")?.absoluteString == "https://api.github.com/repos/ana/vault")
        #expect(GitHub.endpoint(repository: "ana/vault", path: "git/trees/main?recursive=1")?.absoluteString
            == "https://api.github.com/repos/ana/vault/git/trees/main?recursive=1")
    }

    @Test func aRepositoryIsReadFromWhateverWasPasted() {
        for typed in ["ana/vault", " ana/vault\n", "https://github.com/ana/vault", "https://github.com/ana/vault.git",
                      "git@github.com:ana/vault.git", "github.com/ana/vault/", "https://github.com/ana/vault/tree/main/daily"] {
            #expect(Config.repositoryName(typed) == "ana/vault")
        }
        #expect(Config.repositoryName("vault") == "vault")
        #expect(Config.repositoryName("") == "")
    }

    @Test func theRepositoryTreeGivesLinksAndAreas() {
        let tree = [
            ("areas", "tree"), ("areas/work", "tree"), ("areas/work/acme", "tree"), ("areas/work/acme/notas", "tree"),
            ("areas/_plantillas", "tree"), ("areas/work/acme/acme.md", "blob"), ("daily/2026-12-02.md", "blob"),
            (".obsidian/app.json", "blob"), ("9-archive/viejo.md", "blob"), ("assets/logo.png", "blob"),
        ].map { GitHub.TreeEntry(path: $0.0, type: $0.1) }
        let vocabulary = Vocabulary.from(tree: tree, areasDir: "areas")
        #expect(vocabulary.wikilinks == ["acme", "2026-12-02"])
        #expect(vocabulary.areas == ["work", "work/acme"])
        #expect(Vocabulary.from(tree: tree, areasDir: "").areas.isEmpty)
    }

    @Test func theMeetingsFolderIsFoundFromItsPattern() {
        let folder = FolderPattern("journey/{year}/{month}/semana-{week}/meetings")
        #expect(folder.contains("journey/2026/11/semana-48/meetings/2026-11-28-1416-revision-del-crm.md"))
        #expect(folder.contains("journey/2026/04/semana-7/meetings/a.md"))
        #expect(!folder.contains("journey/2026/11/semana-48/meetings/sub/a.md"))
        #expect(!folder.contains("journey/2026/11/semana-48/meetings/a.png"))
        #expect(!folder.contains("journey/2026/11/semana-48/notas/a.md"))
        #expect(!folder.contains("xjourney/2026/11/semana-48/meetings/a.md"))
        #expect(FolderPattern("2-calendar/{year}/{month}/meetings").contains("2-calendar/2026/12/meetings/a.md"))
    }

    @Test func aVaultNoteIsReadFromItsFrontmatter() {
        let note = NoteWriter.write(
            summary: summary(), segments: [Segment(startMs: 0, text: "Hola")],
            startedAt: date("2026-12-02T18:30:00Z"), durationMin: 42, audioFile: "a.caf", timeZone: santiago
        )
        let read = VaultNote(path: "m/\(note.stem).md", sha: "abc", markdown: note.markdown, timeZone: santiago)
        #expect(read.title == "Revisión del CRM")
        #expect(read.date == date("2026-12-02T18:30:00Z"))
        #expect(read.durationMin == 42)
        #expect(read.summaryLine == "Se acordó migrar en enero")

        let bare = VaultNote(path: "m/2026-12-02-1530-algo.md", sha: "x", markdown: "# Algo\n", timeZone: santiago)
        #expect(bare.title == "Algo")
        #expect(bare.date == date("2026-12-02T18:30:00Z"))
        #expect(bare.durationMin == nil)
    }

    @Test func geminisThoughtsAreNotTheAnswer() throws {
        let body = #"{"candidates":[{"content":{"parts":[{"text":"pensando","thought":true},{"text":"{\"a\":1}"}]},"finishReason":"STOP"}]}"#
        #expect(try Gemini.parse(Data(body.utf8)) == "{\"a\":1}")
        let cut = #"{"candidates":[{"content":{"parts":[{"text":"{"}]},"finishReason":"MAX_TOKENS"}]}"#
        #expect(throws: Gemini.Failure.self) { try Gemini.parse(Data(cut.utf8)) }
    }
}
