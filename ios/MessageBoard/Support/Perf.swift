import Foundation
import os

// Tap-to-content timings (ui-rules.md, rule 1), in the unified log: from a screen appearing to
// its content on screen. Read them with
//   log show --last 10m --predicate 'subsystem == "ai.aurelio.messageboard.perf"'
// (on a simulator: xcrun simctl spawn <device> log show …). Each one also goes to core (Timings), so
// the latency bench reads every device's, the iPhone's too (MB-199). Shared with the Mac.

@MainActor
enum Perf {
    private static let log = Logger(subsystem: "ai.aurelio.messageboard.perf", category: "perf")
    private static var starts: [String: UInt64] = [:]
    /// the first screen with content has shown (it ends "launch")
    private static var launched = false

    /// Something started (a screen appeared, Send was tapped, the app launched).
    static func start(_ name: String) {
        starts[name] = DispatchTime.now().uptimeNanoseconds
    }

    /// A moment worth timing against another, by the log's own clock: "MARK <what>".
    static func mark(_ what: String) {
        log.notice("MARK \(what, privacy: .public)")
    }

    /// It's on screen: logs "PERF <name> <ms> ms [from <cache|prefetched|cold>] <detail>" and keeps it
    /// for core. `as`: the name to keep it under when the key is one of many ("send-<id>" as "send").
    /// The first screen with content also ends "launch", with that screen's name as its detail.
    static func end(_ key: String, _ detail: String = "", from: String? = nil, as name: String? = nil) {
        guard let t = starts.removeValue(forKey: key) else { return }
        let name = name ?? key
        let ms = Double(DispatchTime.now().uptimeNanoseconds - t) / 1_000_000
        let source = from.map { "from \($0) " } ?? ""
        log.notice("PERF \(name, privacy: .public) \(Int(ms)) ms \(source, privacy: .public)\(detail, privacy: .public)")
        Timings.record(name, ms: ms, from: from, detail: detail)
        if !launched, name != "send", name != "launch" {
            launched = true
            end("launch", name)
        }
    }
}
