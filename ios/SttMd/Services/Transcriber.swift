import CoreML
import Foundation
import WhisperKit

/// Whisper on the phone. The model is downloaded once, into the app's own
/// folder, and from then on a meeting is transcribed with no network at all.
///
/// One meeting at a time: `Processor` is the only caller and it runs its
/// queue in order, which is what makes the unchecked `Sendable` true.
final class Transcriber: @unchecked Sendable {
    enum Progress: Equatable, Sendable {
        case downloading(Double)
        case loading
        case transcribing(Double)
    }

    private var kit: WhisperKit?
    private var loaded: String?

    /// Whether `model` is already on the phone.
    static func isDownloaded(_ model: String) -> Bool {
        folder(of: model) != nil
    }

    private static func folder(of model: String) -> URL? {
        guard let relative = UserDefaults.standard.string(forKey: "modelFolder.\(model)") else { return nil }
        let url = Paths.models.appending(path: relative, directoryHint: .isDirectory)
        return FileManager.default.fileExists(atPath: url.path) ? url : nil
    }

    /// Downloads the model if it is missing and loads it. The first load
    /// after a download takes a while: the phone compiles it for its chip.
    func prepare(model: String, report: @escaping @Sendable (Progress) -> Void) async throws {
        if kit != nil, loaded == model { return }
        kit = nil
        loaded = nil

        var folder = Self.folder(of: model)
        if folder == nil {
            report(.downloading(0))
            let downloaded = try await WhisperKit.download(variant: model, downloadBase: Paths.models) { progress in
                report(.downloading(progress.fractionCompleted))
            }
            // Relative, because the app's container moves between installs.
            let relative = String(downloaded.path.dropFirst(Paths.models.path.count).drop { $0 == "/" })
            UserDefaults.standard.set(relative, forKey: "modelFolder.\(model)")
            folder = downloaded
        }
        report(.loading)
        // The mel stage on the CPU and the rest on the Neural Engine: iOS
        // refuses GPU work from the background, where most notes are made.
        let compute = ModelComputeOptions(melCompute: .cpuOnly)
        kit = try await WhisperKit(WhisperKitConfig(
            model: model,
            downloadBase: Paths.models,
            modelFolder: folder?.path,
            tokenizerFolder: Paths.models,
            computeOptions: compute,
            verbose: false,
            logLevel: .error,
            prewarm: true,
            load: true,
            download: false
        ))
        loaded = model
    }

    func transcribe(audio: URL, config: Config, report: @escaping @Sendable (Progress) -> Void) async throws -> [Segment] {
        try await prepare(model: config.whisperModel, report: report)
        guard let kit else { return [] }

        let auto = config.language.isEmpty || config.language == "auto"
        var options = DecodingOptions(
            language: auto ? nil : config.language,
            detectLanguage: auto,
            skipSpecialTokens: true,
            chunkingStrategy: .vad
        )
        if !config.whisperPrompt.isEmpty, let tokenizer = kit.tokenizer {
            options.promptTokens = tokenizer.encode(text: " " + config.whisperPrompt)
                .filter { $0 < tokenizer.specialTokens.specialTokenBegin }
        }

        report(.transcribing(0))
        let progress = kit.progress
        let watcher = Task {
            while !Task.isCancelled {
                report(.transcribing(progress.fractionCompleted))
                try? await Task.sleep(for: .milliseconds(500))
            }
        }
        defer { watcher.cancel() }

        let results = try await kit.transcribe(audioPath: audio.path, decodeOptions: options)
        let segments = results
            .flatMap(\.segments)
            .sorted { $0.start < $1.start }
            .map { Segment(startMs: Int(($0.start * 1000).rounded()), text: $0.text) }
        return TranscriptCleaner.clean(segments, language: config.language, prompt: config.whisperPrompt)
    }

    /// Lets go of the model's memory once the queue is empty.
    func unload() {
        kit = nil
        loaded = nil
    }
}
