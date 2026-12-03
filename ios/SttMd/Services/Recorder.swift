import AVFoundation
import Foundation

/// The microphone, to a file. 16 kHz mono PCM in a CAF: what Whisper wants,
/// and a container that is still readable if the app dies mid-meeting.
@MainActor
@Observable
final class Recorder {
    enum Failure: LocalizedError {
        case noPermission
        case couldNotStart

        var errorDescription: String? {
            switch self {
            case .noPermission: "stt-md no tiene permiso de micrófono. Ábrela y concédelo."
            case .couldNotStart: "El micrófono no quiso empezar a grabar."
            }
        }
    }

    static let sampleRate = 16_000
    static let bytesPerSecond = sampleRate * 2

    private(set) var startedAt: Date?
    /// When the meeting was paused, by hand or by a phone call.
    private(set) var pausedAt: Date?
    /// 0…1, for the wave on the home screen.
    private(set) var level: Double = 0

    @ObservationIgnored private var recorder: AVAudioRecorder?
    @ObservationIgnored private var meter: Timer?
    @ObservationIgnored private var interruptions: NSObjectProtocol?
    @ObservationIgnored private var pausedTotal: TimeInterval = 0
    /// Paused by the system, not by hand: it picks up again on its own.
    @ObservationIgnored private var interrupted = false
    /// Called when it pauses or picks up again.
    @ObservationIgnored var onPause: (@MainActor () -> Void)?

    var isRecording: Bool { startedAt != nil }
    var isPaused: Bool { pausedAt != nil }

    /// Counting from here gives the audio recorded so far, pauses left out.
    var since: Date? { startedAt.map { $0 + pausedTotal } }

    func elapsed(at date: Date) -> TimeInterval {
        guard let since else { return 0 }
        return max(0, (pausedAt ?? date).timeIntervalSince(since))
    }

    static var hasPermission: Bool { AVAudioApplication.shared.recordPermission == .granted }
    static var permissionUndetermined: Bool { AVAudioApplication.shared.recordPermission == .undetermined }

    static func requestPermission() async -> Bool {
        await AVAudioApplication.requestRecordPermission()
    }

    func start(to url: URL, at date: Date) throws {
        guard Self.hasPermission else { throw Failure.noPermission }
        let session = AVAudioSession.sharedInstance()
        // Mixable: iOS refuses to start a session that would silence other
        // apps from the background, which is where the Action button runs.
        try session.setCategory(.playAndRecord, mode: .default, options: [.mixWithOthers])
        try session.setActive(true)

        let settings: [String: Any] = [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: Self.sampleRate,
            AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
        ]
        let recorder = try AVAudioRecorder(url: url, settings: settings)
        recorder.isMeteringEnabled = true
        guard recorder.record() else { throw Failure.couldNotStart }
        self.recorder = recorder
        startedAt = date

        meter = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.readLevel() }
        }
        // A phone call pauses the recorder; when it ends the meeting goes on
        // in the same file.
        interruptions = NotificationCenter.default.addObserver(
            forName: AVAudioSession.interruptionNotification, object: session, queue: .main
        ) { [weak self] notification in
            let ended = (notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt)
                == AVAudioSession.InterruptionType.ended.rawValue
            let reason = notification.userInfo?[AVAudioSessionInterruptionReasonKey] as? UInt
            Trace.log("audio: interruption \(ended ? "ended" : "began") reason \(reason.map(String.init) ?? "-")")
            MainActor.assumeIsolated {
                guard let self, self.isRecording else { return }
                if !ended, !self.isPaused {
                    self.interrupted = true
                    self.pausedAt = .now
                    self.onPause?()
                } else if ended, self.interrupted {
                    self.interrupted = false
                    try? self.resume()
                }
            }
        }
    }

    func pause() {
        guard isRecording, !isPaused else { return }
        recorder?.pause()
        pausedAt = .now
        level = 0
        onPause?()
    }

    func resume() throws {
        guard let pausedAt else { return }
        try AVAudioSession.sharedInstance().setActive(true)
        guard recorder?.record() == true else { throw Failure.couldNotStart }
        pausedTotal += Date.now.timeIntervalSince(pausedAt)
        self.pausedAt = nil
        interrupted = false
        onPause?()
    }

    /// Stops and returns how many seconds of audio were written.
    @discardableResult
    func stop() -> Int {
        let seconds = Int(elapsed(at: .now).rounded())
        recorder?.stop()
        recorder = nil
        meter?.invalidate()
        meter = nil
        if let interruptions {
            NotificationCenter.default.removeObserver(interruptions)
        }
        interruptions = nil
        startedAt = nil
        pausedAt = nil
        pausedTotal = 0
        interrupted = false
        level = 0
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        return seconds
    }

    private func readLevel() {
        guard let recorder, !isPaused else { return }
        recorder.updateMeters()
        // -50 dB and below reads as silence.
        level = max(0, min(1, (Double(recorder.averagePower(forChannel: 0)) + 50) / 50))
    }
}
