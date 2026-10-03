import Foundation
import os

// Tap-to-content timings (ui-rules.md, rule 1), in the unified log: from a screen appearing to
// its content on screen. Read them with
//   log show --last 10m --predicate 'subsystem == "ai.aurelio.messageboard.perf"'
// (on a simulator: xcrun simctl spawn <device> log show …). Shared with the Mac.

@MainActor
enum Perf {
    private static let log = Logger(subsystem: "ai.aurelio.messageboard.perf", category: "perf")
    private static var starts: [String: UInt64] = [:]

    /// Something started (a screen appeared).
    static func start(_ name: String) {
        starts[name] = DispatchTime.now().uptimeNanoseconds
    }

    /// A moment worth timing against another, by the log's own clock: "MARK <what>".
    static func mark(_ what: String) {
        log.notice("MARK \(what, privacy: .public)")
    }

    /// It's on screen: logs "PERF <name> <ms> ms".
    static func end(_ name: String, _ detail: String = "") {
        guard let t = starts.removeValue(forKey: name) else { return }
        let ms = Double(DispatchTime.now().uptimeNanoseconds - t) / 1_000_000
        log.notice("PERF \(name, privacy: .public) \(Int(ms)) ms \(detail, privacy: .public)")
    }
}
