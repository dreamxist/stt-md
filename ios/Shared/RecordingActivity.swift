import ActivityKit
import Foundation

/// The Live Activity of a meeting: on while it records, and after that until
/// its note exists. iOS only lets an app record from the background while one
/// is showing.
struct RecordingAttributes: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        enum Phase: String, Codable {
            case recording, processing, done, waiting
        }

        var phase: Phase
        /// What is happening, in words: "Transcribiendo", the note's title…
        var detail: String
        /// 0…1 while processing, when the stage can tell.
        var progress: Double?
        /// While recording: counting from here gives the audio recorded so
        /// far, pauses left out.
        var since: Date?
        /// While recording: when the meeting was paused, if it is.
        var pausedAt: Date?
    }

    var startedAt: Date
}
