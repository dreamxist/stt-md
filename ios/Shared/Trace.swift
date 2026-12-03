import Foundation

/// A short diary of what the app did and when, kept on the phone: the
/// Action button runs the app with no screen, so this is how to know what
/// happened there.
enum Trace {
    private static let file: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appending(path: "stt-md", directoryHint: .isDirectory)
        try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        return base.appending(path: "trace.log")
    }()

    private static let queue = DispatchQueue(label: "stt-md.trace")
    private static let limit = 200_000

    static func log(_ message: String) {
        let line = "\(Date.now.formatted(.iso8601.time(includingFractionalSeconds: true))) \(message)\n"
        queue.async {
            let data = Data(line.utf8)
            guard let handle = try? FileHandle(forWritingTo: file) else {
                try? data.write(to: file)
                return
            }
            defer { try? handle.close() }
            if let size = try? handle.seekToEnd(), size > limit {
                try? handle.truncate(atOffset: 0)
            }
            try? handle.write(contentsOf: data)
        }
    }
}
