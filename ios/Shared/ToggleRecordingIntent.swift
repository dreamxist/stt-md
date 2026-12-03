import AppIntents
import Foundation

/// How the intent reaches the app. The intent's file is part of the widget
/// extension too (the Control lives there), but the system runs an
/// `AudioRecordingIntent` in the app's process, where the app set this.
@MainActor
enum RecordingBridge {
    static var toggle: (@MainActor () async throws -> Void)?
    static var pause: (@MainActor () async throws -> Void)?

    /// Launched cold for an intent, the app may still be setting up.
    static func ready(_ action: @MainActor () -> (@MainActor () async throws -> Void)?) async throws -> @MainActor () async throws -> Void {
        for _ in 0..<20 where action() == nil {
            try await Task.sleep(for: .milliseconds(100))
        }
        guard let found = action() else { throw RecordingIntentError.appNotReady }
        return found
    }
}

enum RecordingIntentError: Error, CustomLocalizedStringResourceConvertible {
    case appNotReady

    var localizedStringResource: LocalizedStringResource {
        "stt-md no alcanzó a abrirse. Ábrela una vez y vuelve a intentar."
    }
}

/// Starts a meeting, or stops the one being recorded. Behind the Action
/// button, the Control, the Live Activity's button and the Shortcut.
///
/// `AudioRecordingIntent` is what lets it open the microphone from the
/// background; `LiveActivityIntent` is what makes the system run it in the
/// app instead of in the widget extension, where there is no recorder.
struct ToggleRecordingIntent: AudioRecordingIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Grabar reunión"
    static let description = IntentDescription("Empieza a grabar una reunión, o detiene la que se está grabando y arma su nota.")
    static let openAppWhenRun = false

    @MainActor
    func perform() async throws -> some IntentResult {
        Trace.log("intent: perform")
        defer { Trace.log("intent: done") }
        try await RecordingBridge.ready { RecordingBridge.toggle }()
        return .result()
    }
}

/// Pauses the meeting being recorded, or picks it up again in the same
/// file. Behind the pause button of the Live Activity.
struct PauseRecordingIntent: AudioRecordingIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Pausar reunión"
    static let description = IntentDescription("Pausa la reunión que se está grabando, o la continúa.")
    static let openAppWhenRun = false

    @MainActor
    func perform() async throws -> some IntentResult {
        Trace.log("intent: pause")
        try await RecordingBridge.ready { RecordingBridge.pause }()
        return .result()
    }
}
