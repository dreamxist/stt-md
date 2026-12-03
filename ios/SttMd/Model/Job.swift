import Foundation

/// One recording, from its first second until its note is in the vault. It
/// lives as a JSON file the whole way, so a crash or a dead battery loses
/// nothing: the next launch picks the work up where it stopped.
struct Job: Codable, Identifiable, Equatable, Sendable {
    enum Status: String, Codable, Sendable {
        case recording
        /// Something is still to be done: transcribe, summarize or upload.
        case pending
        case done
        case failed
        /// Too short, or nobody spoke: there is no note to write.
        case discarded
    }

    /// The recording's timestamp, e.g. `2026-11-10-170018`.
    var id: String
    var startedAt: Date
    var durationSec: Int?
    var status: Status
    var attempts = 0
    var lastError: String?

    var title: String?
    var summaryLine: String?
    var summaryModel: String?
    /// The note's file name without `.md`, once it is written on the phone.
    var noteStem: String?
    /// Where the note went in the repository.
    var notePath: String?
    /// The note on GitHub, once it is there.
    var noteURL: String?

    init(startedAt: Date) {
        id = Stamp.string(startedAt, "yyyy-MM-dd-HHmmss")
        self.startedAt = startedAt
        status = .recording
    }

    var audioFile: String { "\(id).caf" }
    var durationMin: Int { max(1, Int((Double(durationSec ?? 0) / 60).rounded())) }
    var uploaded: Bool { noteURL != nil }

    /// "2 dic 15:30 · 42 min"
    var meta: String {
        guard let durationSec else { return Stamp.label(startedAt) }
        let length = durationSec < 60 ? "\(durationSec) s" : "\(durationMin) min"
        return "\(Stamp.label(startedAt)) · \(length)"
    }
}

/// Where everything lives on the phone.
enum Paths {
    static let root: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appending(path: "stt-md", directoryHint: .isDirectory)
    }()

    static let queue = directory("queue")
    static let recordings = directory("recordings")
    static let transcripts = directory("transcripts")
    static let notes = directory("notes")
    static let models = directory("models")
    static let vocabulary = root.appending(path: "vocabulary.json")
    /// The vault's meeting notes, each kept by its blob's sha.
    static let vault = directory("vault")
    static let vaultIndex = root.appending(path: "vault.json")

    static func audio(_ job: Job) -> URL { recordings.appending(path: job.audioFile) }
    static func transcript(_ job: Job) -> URL { transcripts.appending(path: "\(job.id).json") }
    static func note(_ job: Job) -> URL { notes.appending(path: "\(job.id).md") }
    static func note(_ note: VaultNote) -> URL { vault.appending(path: "\(note.sha).md") }

    private static func directory(_ name: String) -> URL {
        let url = root.appending(path: name, directoryHint: .isDirectory)
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }
}

/// The queue on disk and in memory.
@MainActor
@Observable
final class JobStore {
    /// Newest first.
    private(set) var jobs: [Job] = []

    init() {
        let files = (try? FileManager.default.contentsOfDirectory(at: Paths.queue, includingPropertiesForKeys: nil)) ?? []
        jobs = files
            .filter { $0.pathExtension == "json" }
            .compactMap { try? JSONDecoder.job.decode(Job.self, from: Data(contentsOf: $0)) }
            .sorted { $0.startedAt > $1.startedAt }
    }

    var pending: [Job] { jobs.filter { $0.status == .pending }.reversed() }
    var notes: [Job] { jobs.filter { $0.title != nil } }
    var unfinished: [Job] { jobs.filter { $0.status == .failed || ($0.status == .pending && $0.title == nil) } }

    func job(_ id: String) -> Job? { jobs.first { $0.id == id } }

    /// Through a temporary file and a rename: a crash mid-write leaves the
    /// previous version, not half a JSON.
    func save(_ job: Job) {
        if let index = jobs.firstIndex(where: { $0.id == job.id }) {
            jobs[index] = job
        } else {
            jobs.insert(job, at: 0)
        }
        guard let data = try? JSONEncoder.job.encode(job) else { return }
        try? data.write(to: Paths.queue.appending(path: "\(job.id).json"), options: .atomic)
    }

    func remove(_ job: Job) {
        jobs.removeAll { $0.id == job.id }
        for url in [Paths.queue.appending(path: "\(job.id).json"), Paths.audio(job), Paths.transcript(job), Paths.note(job)] {
            try? FileManager.default.removeItem(at: url)
        }
    }

    /// A job still marked as recording when nothing records is one the app
    /// died on: its audio is on disk, so it goes on to become a note.
    func recoverInterrupted() {
        for var job in jobs where job.status == .recording {
            let bytes = (try? FileManager.default.attributesOfItem(atPath: Paths.audio(job).path)[.size] as? Int) ?? 0
            job.durationSec = bytes / Recorder.bytesPerSecond
            job.status = .pending
            save(job)
        }
    }

    /// Bytes of audio kept on the phone.
    var recordingsSize: Int {
        let files = (try? FileManager.default.contentsOfDirectory(at: Paths.recordings, includingPropertiesForKeys: [.fileSizeKey])) ?? []
        return files.reduce(0) { $0 + ((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }
    }

    /// Drops the audio of the meetings whose note is already in the vault.
    func deleteUploadedAudio() {
        for job in jobs where job.uploaded {
            try? FileManager.default.removeItem(at: Paths.audio(job))
        }
    }
}

extension JSONEncoder {
    static var job: JSONEncoder {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        return encoder
    }
}

extension JSONDecoder {
    static var job: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return decoder
    }
}
