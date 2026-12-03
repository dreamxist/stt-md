import ActivityKit
import BackgroundTasks
import Foundation
import Network
import UIKit

/// The app's one object: it owns the recorder and the queue, and is what the
/// button on screen and the Action button both talk to.
@MainActor
@Observable
final class AppModel {
    static let shared = AppModel()

    let settings = Settings()
    let store = JobStore()
    let recorder = Recorder()
    let processor: Processor
    let vault = VaultSync()

    /// A problem worth a line on the home screen.
    var notice: String?

    @ObservationIgnored private var current: Job?
    @ObservationIgnored private var live: ActivityKit.Activity<RecordingAttributes>?
    @ObservationIgnored private var lastLiveState: RecordingAttributes.ContentState?
    /// The meeting the Live Activity is about; nil when the app was
    /// relaunched under one and can no longer tell.
    @ObservationIgnored private var liveJob: String?
    @ObservationIgnored private let network = NWPathMonitor()
    @ObservationIgnored private var graceToken = UIBackgroundTaskIdentifier.invalid

    private init() {
        processor = Processor(store: store, settings: settings)
        store.recoverInterrupted()
        processor.onChange = { [weak self] activity, finished in
            self?.reflect(activity, finished: finished)
        }
        RecordingBridge.toggle = { [weak self] in
            try await self?.toggle()
        }
        RecordingBridge.pause = { [weak self] in
            try self?.togglePause()
        }
        recorder.onPause = { [weak self] in
            self?.showRecording()
        }
        // A note left waiting for signal goes up when the signal returns.
        network.pathUpdateHandler = { [weak self] path in
            guard path.status == .satisfied else { return }
            Task { @MainActor in
                self?.processor.kick()
                await self?.syncVault()
            }
        }
        network.start(queue: .main)
        live = ActivityKit.Activity<RecordingAttributes>.activities.first
        processor.kick()
    }

    var isRecording: Bool { recorder.isRecording }

    /// Brings the vault's meetings to the phone. Unasked, it skips when the
    /// last sync is a couple of minutes old.
    func syncVault(force: Bool = false) async {
        let config = settings.config
        await vault.sync(github: config.github, meetingsDir: config.meetingsDir, force: force) { [processor] github in
            try await processor.branch(of: github, config: config)
        }
    }

    func toggle() async throws {
        if recorder.isRecording {
            stop()
        } else {
            try await start()
        }
    }

    func togglePause() throws {
        guard isRecording else { return }
        if recorder.isPaused {
            do {
                try recorder.resume()
                Trace.log("resume")
            } catch {
                Trace.log("resume failed: \(error)")
                notice = error.localizedDescription
                throw error
            }
        } else {
            recorder.pause()
            Trace.log("pause")
        }
    }

    func start() async throws {
        if Recorder.permissionUndetermined, UIApplication.shared.applicationState == .active {
            _ = await Recorder.requestPermission()
        }
        let job = Job(startedAt: .now)
        Trace.log("start: app \(UIApplication.shared.applicationState.name)")
        // The Live Activity first: iOS lets a recording started from the
        // background go on only while one is up.
        startLive(job)
        do {
            try recorder.start(to: Paths.audio(job), at: job.startedAt)
        } catch {
            Trace.log("start: recorder failed: \(error)")
            endLive(detail: "No se pudo grabar", after: 10, phase: .waiting)
            notice = error.localizedDescription
            throw error
        }
        Trace.log("start: recording")
        notice = nil
        store.save(job)
        current = job
    }

    func stop() {
        Trace.log("stop: app \(UIApplication.shared.applicationState.name)")
        guard var job = current else { return }
        current = nil
        job.durationSec = recorder.stop()
        if (job.durationSec ?? 0) < 2 {
            // A slip of the finger, not a meeting.
            store.remove(job)
            endLive(detail: "Grabación descartada", after: 5)
            return
        }
        job.status = .pending
        store.save(job)
        updateLive(.init(phase: .processing, detail: "En cola"))
        keepRunning(for: job)
        processor.kick()
    }

    // MARK: Background

    /// Asks iOS to let the note be finished with the app in the background.
    /// When it says no, the work stops with the app and goes on from the
    /// same step the next time it is opened.
    private func keepRunning(for job: Job) {
        let identifier = "\(Bundle.main.bundleIdentifier ?? "stt-md").process.\(job.id)"
        let registered = BGTaskScheduler.shared.register(forTaskWithIdentifier: identifier, using: .main) { task in
            MainActor.assumeIsolated {
                guard let task = task as? BGContinuedProcessingTask else {
                    task.setTaskCompleted(success: false)
                    return
                }
                AppModel.shared.follow(task)
            }
        }
        if registered {
            let request = BGContinuedProcessingTaskRequest(
                identifier: identifier, title: "Armando la nota", subtitle: "Transcribiendo la reunión"
            )
            request.strategy = .queue
            try? BGTaskScheduler.shared.submit(request)
        }
        // A short grace period either way, enough for a brief meeting.
        endGrace()
        graceToken = UIApplication.shared.beginBackgroundTask { [weak self] in
            MainActor.assumeIsolated { self?.endGrace() }
        }
    }

    private func endGrace() {
        guard graceToken != .invalid else { return }
        UIApplication.shared.endBackgroundTask(graceToken)
        graceToken = .invalid
    }

    private func follow(_ task: BGContinuedProcessingTask) {
        task.progress.totalUnitCount = 100
        processor.kick()
        Task {
            var creep: Int64 = 0
            while processor.isRunning {
                if let stage = processor.activity?.stage {
                    creep = max(creep + 1, Int64(stage.overall * 100))
                    task.progress.completedUnitCount = min(creep, 99)
                    task.updateTitle("Armando la nota", subtitle: stage.label)
                }
                try? await Task.sleep(for: .seconds(1))
            }
            task.progress.completedUnitCount = 100
            task.setTaskCompleted(success: true)
        }
    }

    // MARK: Live Activity

    private func reflect(_ activity: Processor.Activity?, finished: Job?) {
        UIApplication.shared.isIdleTimerDisabled = processor.isRunning
        if !processor.isRunning { endGrace() }
        if let finished {
            if finished.status == .done {
                Task { await syncVault(force: true) }
            }
            guard liveJob == nil || liveJob == finished.id else { return }
            switch finished.status {
            case .done:
                endLive(detail: finished.title ?? "Nota guardada", after: 300)
            case .discarded:
                endLive(detail: "Sin voz: no hay nota", after: 30)
            case .failed:
                endLive(detail: "No se pudo armar la nota", after: 300, phase: .waiting)
            case .pending:
                endLive(detail: finished.lastError ?? "En espera", after: 300, phase: .waiting)
            case .recording:
                break
            }
            return
        }
        guard let activity, let job = activity.job, liveJob == nil || liveJob == job.id else { return }
        // Whole steps of 5 %: a Live Activity is not meant to tick.
        let progress = activity.stage.fraction.map { ($0 * 20).rounded(.down) / 20 }
        updateLive(.init(phase: .processing, detail: activity.stage.label, progress: progress))
    }

    private func startLive(_ job: Job) {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            Trace.log("live: disabled in Settings")
            return
        }
        for stale in ActivityKit.Activity<RecordingAttributes>.activities {
            // ActivityKit's handle is safe to use from any task; the SDK
            // just does not say so.
            nonisolated(unsafe) let stale = stale
            Task { await stale.end(nil, dismissalPolicy: .immediate) }
        }
        let state = RecordingAttributes.ContentState(phase: .recording, detail: "Grabando", since: job.startedAt)
        lastLiveState = state
        liveJob = job.id
        do {
            live = try ActivityKit.Activity.request(
                attributes: RecordingAttributes(startedAt: job.startedAt),
                content: .init(state: state, staleDate: nil)
            )
            Trace.log("live: started")
        } catch {
            Trace.log("live: failed: \(error)")
        }
    }

    /// The Live Activity of the meeting being recorded: its clock, and
    /// whether it is paused.
    private func showRecording() {
        guard let live, isRecording else { return }
        let state = RecordingAttributes.ContentState(
            phase: .recording, detail: recorder.isPaused ? "En pausa" : "Grabando",
            since: recorder.since, pausedAt: recorder.pausedAt
        )
        guard state != lastLiveState else { return }
        lastLiveState = state
        nonisolated(unsafe) let handle = live
        Task { await handle.update(.init(state: state, staleDate: nil)) }
    }

    private func updateLive(_ state: RecordingAttributes.ContentState) {
        guard let live, state != lastLiveState, !isRecording else { return }
        lastLiveState = state
        nonisolated(unsafe) let handle = live
        Task { await handle.update(.init(state: state, staleDate: nil)) }
    }

    private func endLive(detail: String, after seconds: TimeInterval, phase: RecordingAttributes.ContentState.Phase = .done) {
        // Another meeting already took the Live Activity over.
        guard let live, !isRecording else { return }
        self.live = nil
        lastLiveState = nil
        liveJob = nil
        let state = RecordingAttributes.ContentState(phase: phase, detail: detail)
        nonisolated(unsafe) let handle = live
        Task {
            await handle.end(.init(state: state, staleDate: nil), dismissalPolicy: .after(.now + seconds))
        }
    }
}

extension UIApplication.State {
    var name: String {
        switch self {
        case .active: "active"
        case .inactive: "inactive"
        case .background: "background"
        @unknown default: "unknown"
        }
    }
}
