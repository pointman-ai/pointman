import Foundation
import os

// Tap-to-content timings (ui-rules.md, rule 1), in the unified log: from a click (or a screen
// appearing) to its content on screen. Read them with
//   log show --last 10m --predicate 'subsystem == "ai.aurelio.messageboard.perf"'
// (on a simulator: xcrun simctl spawn <device> log show …). Anything over 100 ms ends in SLOW, and a
// thread's line names it and what it drew (MB-307), so today's slow clicks are one line:
//   scripts/perf-slow.sh            (log show … 'eventMessage CONTAINS " SLOW"', last day)
// Each one also goes to core (Timings), so the latency bench reads every device's, the iPhone's
// too (MB-199). Requests are tallied beside them (Requests, API.swift). Shared with the Mac.

@MainActor
enum Perf {
    private static let log = Logger(subsystem: "ai.aurelio.messageboard.perf", category: "perf")
    private static var starts: [String: UInt64] = [:]
    /// the first screen with content has shown (it ends "launch")
    private static var launched = false

    /// over this, a line ends in SLOW (a click should show its content within it; MB-306)
    static let slowMs = 100.0
    /// each line as it's logged, for tests that time a screen (SpeedTests)
    static var onEnd: ((String, Double, String) -> Void)?

    /// Something started (a click, a screen appeared, Send was tapped, the app launched).
    static func start(_ name: String) {
        starts[name] = DispatchTime.now().uptimeNanoseconds
    }

    /// Started unless it already was: a view's own start, when the click that opened it has one.
    static func startIfNeeded(_ name: String) {
        if starts[name] == nil { start(name) }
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
        let slow = ms > slowMs && name != "launch" ? " SLOW" : ""
        log.notice("PERF \(name, privacy: .public) \(Int(ms)) ms \(source, privacy: .public)\(detail, privacy: .public)\(slow, privacy: .public)")
        Timings.record(name, ms: ms, from: from, detail: detail)
        onEnd?(name, ms, detail)
        if !launched, name != "send", name != "launch" {
            launched = true
            end("launch", name)
        }
    }
}

/// What a thread drew, for its PERF line: its posts and the heavy things among them (pages, PDFs,
/// videos, images, charts, cards), so a slow open says what it was drawing (MB-307).
@MainActor
enum PerfDrawn {
    static func thread(_ id: Int, _ posts: [Message], shown: Int? = nil) -> String {
        var kinds: [String: Int] = [:]
        for m in posts.suffix(shown ?? posts.count) {
            for a in m.attachments { kinds[a.asset.kind, default: 0] += 1 }
            if m.chart != nil { kinds["chart", default: 0] += 1 }
            if m.spawn != nil { kinds["spawn", default: 0] += 1 }
            if m.decision != nil { kinds["decision", default: 0] += 1 }
            if m.extensionAnswer != nil { kinds["extension", default: 0] += 1 }
            if m.question != nil { kinds["question", default: 0] += 1 }
        }
        let heavy = kinds.sorted { $0.key < $1.key }.map { "\($0.value) \($0.key)" }.joined(separator: ", ")
        let count = shown.map { "\(min($0, posts.count)) of \(posts.count) posts" } ?? "\(posts.count) posts"
        return "thread \(id): \(count)" + (heavy.isEmpty ? "" : " (\(heavy))")
    }
}
