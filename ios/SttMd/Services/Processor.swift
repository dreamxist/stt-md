import Foundation

/// Turns each recording in the queue into a note in the vault: transcribe,
/// summarize, upload. Every step leaves its result on disk, so a job that is
/// interrupted goes on from the step it was at, not from the audio.
@MainActor
@Observable
final class Processor {
    enum Stage: Equatable {
        case downloadingModel(Double)
        case loadingModel
        case transcribing(Double)
        case summarizing
        case uploading

        var label: String {
            switch self {
            case .downloadingModel: "Descargando el modelo"
            case .loadingModel: "Preparando el modelo"
            case .transcribing: "Transcribiendo"
            case .summarizing: "Resumiendo"
            case .uploading: "Subiendo a GitHub"
            }
        }

        var fraction: Double? {
            switch self {
            case let .downloadingModel(fraction), let .transcribing(fraction): fraction
            default: nil
            }
        }

        /// Where the whole job is, 0…1, for the system's progress bar.
        var overall: Double {
            switch self {
            case .downloadingModel, .loadingModel: 0.02
            case let .transcribing(fraction): 0.05 + fraction * 0.8
            case .summarizing: 0.88
            case .uploading: 0.96
            }
        }
    }

    struct Activity: Equatable {
        /// nil while the model is being fetched ahead of any meeting.
        var job: Job?
        var stage: Stage
    }

    /// A step that could not be done now and is worth trying again as is:
    /// no signal, or a key that is still to be typed in.
    private struct Waiting: Error {
        var message: String
    }

    private(set) var activity: Activity?
    private(set) var isRunning = false
    /// Called with the activity on each change, and with the finished job
    /// when one ends.
    @ObservationIgnored var onChange: (@MainActor (Activity?, Job?) -> Void)?

    private let store: JobStore
    private let settings: Settings
    private let transcriber = Transcriber()
    @ObservationIgnored private var again = false
    @ObservationIgnored private var branches: [String: String] = [:]

    init(store: JobStore, settings: Settings) {
        self.store = store
        self.settings = settings
    }

    /// Works through everything pending. Safe to call at any time: while a
    /// run is on, it asks for one more pass after it.
    func kick() {
        guard !isRunning else {
            again = true
            return
        }
        guard !store.pending.isEmpty else { return }
        isRunning = true
        Task {
            repeat {
                again = false
                for job in store.pending {
                    await process(job)
                }
            } while again
            transcriber.unload()
            activity = nil
            isRunning = false
            onChange?(nil, nil)
        }
    }

    /// Puts a failed job back in the queue.
    func retry(_ job: Job) {
        var job = job
        job.status = .pending
        job.attempts = 0
        job.lastError = nil
        store.save(job)
        kick()
    }

    /// Downloads and loads the model ahead of the first meeting.
    func prepareModel() {
        guard !isRunning else { return }
        isRunning = true
        let model = settings.config.whisperModel
        Task {
            do {
                try await transcriber.prepare(model: model) { [weak self] progress in
                    Task { @MainActor in self?.set(nil, Self.stage(progress)) }
                }
                modelError = nil
            } catch {
                modelError = error.localizedDescription
            }
            activity = nil
            isRunning = false
            kick()
        }
    }

    private(set) var modelError: String?

    private static func stage(_ progress: Transcriber.Progress) -> Stage {
        switch progress {
        case let .downloading(fraction): .downloadingModel(fraction)
        case .loading: .loadingModel
        case let .transcribing(fraction): .transcribing(fraction)
        }
    }

    private func set(_ job: Job?, _ stage: Stage) {
        let next = Activity(job: job, stage: stage)
        guard next != activity else { return }
        activity = next
        onChange?(next, nil)
    }

    private func process(_ job: Job) async {
        var job = job
        let config = settings.config
        do {
            let segments = try await transcript(of: job, config: config)
            if segments.isEmpty {
                job.status = .discarded
                job.lastError = "No se detectó voz en la grabación."
                store.save(job)
                onChange?(activity, job)
                return
            }

            if job.noteStem == nil || !FileManager.default.fileExists(atPath: Paths.note(job).path) {
                set(job, .summarizing)
                let summary = try await summarize(segments, config: config)
                let note = NoteWriter.write(
                    summary: summary, segments: segments, startedAt: job.startedAt,
                    durationMin: job.durationMin, audioFile: job.audioFile
                )
                try note.markdown.write(to: Paths.note(job), atomically: true, encoding: .utf8)
                job.noteStem = note.stem
                job.title = summary.title
                job.summaryLine = Self.firstLine(summary.summaryMd)
                job.summaryModel = summary.model
                store.save(job)
            }

            guard let github = config.github, let stem = job.noteStem else {
                throw Waiting(message: "Falta conectar GitHub en Ajustes: la nota está solo en el teléfono.")
            }
            set(job, .uploading)
            let branch = try await branch(of: github, config: config)
            let path = "\(expandPattern(config.meetingsDir, date: job.startedAt))/\(stem).md"
            let markdown = try String(contentsOf: Paths.note(job), encoding: .utf8)
            job.noteURL = try await github.create(
                path, content: markdown, message: "meeting: \(job.title ?? stem) (stt-md iPhone)", branch: branch
            )
            job.notePath = path
            job.status = .done
            job.lastError = nil
        } catch let waiting as Waiting {
            job.lastError = waiting.message
        } catch is URLError {
            job.lastError = "Sin conexión: se termina sola cuando vuelva la señal."
        } catch {
            job.attempts += 1
            job.lastError = error.localizedDescription
            if job.attempts >= 3 {
                job.status = .failed
            }
        }
        store.save(job)
        onChange?(activity, job)
    }

    private func transcript(of job: Job, config: Config) async throws -> [Segment] {
        if let data = try? Data(contentsOf: Paths.transcript(job)),
           let saved = try? JSONDecoder().decode([Segment].self, from: data) {
            return saved
        }
        guard (job.durationSec ?? 0) >= 1, FileManager.default.fileExists(atPath: Paths.audio(job).path) else {
            return []
        }
        set(job, .loadingModel)
        let segments = try await transcriber.transcribe(audio: Paths.audio(job), config: config) { [weak self] progress in
            Task { @MainActor in self?.set(job, Self.stage(progress)) }
        }
        try JSONEncoder().encode(segments).write(to: Paths.transcript(job), options: .atomic)
        return segments
    }

    private func summarize(_ segments: [Segment], config: Config) async throws -> MeetingSummary {
        guard let key = config.geminiKey else {
            throw Waiting(message: "Falta la API key de Gemini en Ajustes: la transcripción ya está guardada.")
        }
        let transcript = segments.map(\.line).joined()

        var vocabulary: Vocabulary?
        if let github = config.github {
            do {
                let branch = try await branch(of: github, config: config)
                let fetched = try await Vocabulary.fetch(from: github, branch: branch, areasDir: config.areasDir)
                fetched.cache()
                vocabulary = fetched
            } catch is URLError {
                vocabulary = Vocabulary.cached()
            }
        }
        let prompt = vocabulary.map { Prompts.summary(transcript: transcript, vocabulary: $0) }
            ?? Prompts.simpleSummary(transcript: transcript)

        var summary: MeetingSummary
        do {
            summary = try await ask(prompt, config: config, key: key)
        } catch let failure as Gemini.Failure where failure.isTransient {
            throw Waiting(message: "Gemini está ocupado: se reintenta sola.")
        } catch is DecodingError {
            // A model that answers broken JSON twice is not going to fix it
            // on a third try, and the transcript is the part worth keeping.
            return .unsummarized("\(config.geminiModel) devolvió un JSON inválido")
        }
        summary.model = config.geminiModel
        if let vocabulary {
            summary.enforceVocabulary(vocabulary)
            summary.enforceArea(vocabulary.areas)
        } else {
            summary.normalizeSimple(maxTags: Prompts.maxFreeTags)
        }
        summary.enforceGrounding(transcript: transcript)
        return summary
    }

    private func ask(_ prompt: String, config: Config, key: String) async throws -> MeetingSummary {
        do {
            return try MeetingSummary.parse(await Gemini.generate(prompt: prompt, model: config.geminiModel, key: key, json: true))
        } catch is DecodingError {
            return try MeetingSummary.parse(await Gemini.generate(prompt: prompt, model: config.geminiModel, key: key, json: true))
        }
    }

    func branch(of github: GitHub, config: Config) async throws -> String {
        if !config.branch.isEmpty { return config.branch }
        if let known = branches[github.repository] { return known }
        let branch = try await github.defaultBranch()
        branches[github.repository] = branch
        return branch
    }

    /// The first bullet of the summary, bare, for a list row.
    static func firstLine(_ markdown: String) -> String {
        let line = markdown.split(separator: "\n").first { !$0.trimmingCharacters(in: .whitespaces).isEmpty } ?? ""
        return line.trimmingCharacters(in: CharacterSet(charactersIn: "-*• ").union(.whitespaces))
            .replacingOccurrences(of: "**", with: "")
    }
}
