import Foundation
import os
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// Tap-to-content timings (ui-rules.md, rule 1), in the unified log: from a click (or a screen
// appearing) to its content on screen. Read them with
//   log show --last 10m --predicate 'subsystem == "ai.aurelio.messageboard.perf"'
// (on a simulator: xcrun simctl spawn <device> log show …). Anything over 100 ms ends in SLOW, and a
// channel's line names it and what it drew (MB-307), so today's slow clicks are one line:
//   scripts/perf-slow.sh            (log show … 'eventMessage CONTAINS " SLOW"', last day)
// Each one also goes to core (Timings), so the latency bench reads every device's, the iPhone's
// too (MB-199). Requests are tallied beside them (Requests, API.swift). Shared with the Mac.

@MainActor
enum Perf {
    private static let log = Logger(subsystem: "ai.aurelio.messageboard.perf", category: "perf")
    private static var starts: [String: UInt64] = [:]
    /// the first screen with content has shown (it ends "launch")
    private static var launched = false
    /// "launch" timed from coming to the front, not from the process's start (cameToFront)
    private static var launchFrom: String?
    /// a notification's open (pushing): where its post was found, and the screen whose line ends it
    private static var push: (from: String, ends: String)?

    /// over this, a line ends in SLOW (a click should show its content within it; MB-306)
    static let slowMs = 100.0
    /// each line as it's logged, for tests that time a screen (SpeedTests)
    static var onEnd: ((String, Double, String) -> Void)?

    /// Something started (a click, a screen appeared, Send was tapped, the app launched).
    static func start(_ name: String) {
        let now = DispatchTime.now().uptimeNanoseconds
        starts[name] = now
        lastStarted = (name, now)
    }

    /// the click or screen that started last, for a stall's line
    private static var lastStarted: (name: String, at: UInt64)?

    /// The main thread was held up `ms` (MainStalls): "STALL <ms> ms [after <what started just before>]".
    static func stalled(_ ms: Double) {
        let now = DispatchTime.now().uptimeNanoseconds
        let after = lastStarted.flatMap { now - $0.at < 3_000_000_000 + UInt64(ms * 1_000_000) ? " after \($0.name)" : nil } ?? ""
        log.notice("STALL \(Int(ms)) ms\(after, privacy: .public)")
        onStall?(ms)
    }

    /// each stall as it's logged (tests)
    static var onStall: ((Double) -> Void)?

    /// Started unless it already was: a view's own start, when the click that opened it has one.
    static func startIfNeeded(_ name: String) {
        if starts[name] == nil { start(name) }
    }

    /// A moment worth timing against another, by the log's own clock: "MARK <what>".
    static func mark(_ what: String) {
        log.notice("MARK \(what, privacy: .public)")
    }

    /// How a stretch of scrolling drew (ScrollFrames): "FRAMES <what> <s> s: <n> frames, <h> hitches, <ms> ms
    /// late (<ms/s> ms/s), worst <ms> ms".
    static func frames(_ what: String, seconds: Double, frames: Int, hitches: Int, lateMs: Double, worstMs: Double) {
        let line = String(format: "%@ %.1f s: %d frames, %d hitches, %.0f ms late (%.1f ms/s), worst %.0f ms",
                          what, seconds, frames, hitches, lateMs, lateMs / max(seconds, 0.001), worstMs)
        log.notice("FRAMES \(line, privacy: .public)")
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
        if name != "send", name != "launch", name != "page", name != "resume", name != "push" {     // a web page isn't the app's first screen
            shown(name, from: from)
        }
        if let p = push, p.ends == name {
            push = nil
            if let t = starts["push"], DispatchTime.now().uptimeNanoseconds - t < 60_000_000_000 {
                end("push", "\(detail) from \(from ?? "?")", from: p.from)
            } else { starts["push"] = nil }          // its screen never showed: a later open isn't the notification's
        }
    }

    /// A notification's open ("PERF push", from its tap until its channel's or thread's line ends): `from` is where
    /// its post was found, `cache` (the channel as the app had it) or `getpost` (asked core first); `ends`, "channel" or
    /// "thread". Its detail is that line's, and the source the screen opened from.
    static func pushing(from: String, ends: String) { push = (from, ends) }

    /// The app came to the front before its first screen. A process iOS started in the background (a refresh, a
    /// notification's Reply, prewarming) waits there until it's opened, minutes or hours later, and "launch" counted
    /// that wait (core's app_timings, 7 days to 16 Dec: 13 launches, median 15 min). Then it's timed from here, `from
    /// background`; a launch in front comes here within a second of starting.
    static func cameToFront() {
        guard !launched, let t = starts["launch"], DispatchTime.now().uptimeNanoseconds - t > 2_000_000_000 else { return }
        start("launch")
        launchFrom = "background"
    }

    /// The first screen has content (from this device's cache, or loaded): ends "launch" once it's on
    /// screen, with that screen's name, and marks how long since the process started (which counts
    /// loading the app and its static setup too).
    static func shown(_ screen: String, from: String? = nil) {
        guard !launched else { return }
        #if os(iOS)
        // drawn in the background (a notification's Reply sending): nobody saw it, and the launch isn't over
        guard UIApplication.shared.applicationState != .background else { return }
        #endif
        launched = true
        let detail = screen + (from.map { " from \($0)" } ?? "")
        #if os(iOS)
        FrameClock.next {
            end("launch", detail, from: launchFrom)
            if launchFrom == nil { mark("launch \(Int(FrameClock.sinceExec())) ms since exec") }
            FrameClock.longest(for: 2) { mark("launch: longest frame \(Int($0)) ms in the next 2 s") }
        }
        #else
        end("launch", detail)
        #endif
    }
}

#if os(iOS)
/// Frames, for launch and resume (iolaunch, channel 7376): on screen is the start of the next frame,
/// once what changed has been committed, not the moment a view appears.
@MainActor
enum FrameClock {
    /// when the kernel started this process, in seconds since 1970
    static let processStart: Double = {
        var info = kinfo_proc(), size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return Date().timeIntervalSince1970 }
        let t = info.kp_proc.p_starttime
        return Double(t.tv_sec) + Double(t.tv_usec) / 1_000_000
    }()

    /// the app has been in the background since it last came to the front
    private static var wasAway = false

    static func sinceExec() -> Double { (Date().timeIntervalSince1970 - processStart) * 1000 }

    /// `done` at the start of the next frame.
    static func next(_ done: @escaping () -> Void) {
        Ticks(frames: 1) { _ in done() }.run()
    }

    /// The longest gap between frames over the next `seconds` (a hitch shows as one long frame).
    static func longest(for seconds: Double, _ done: @escaping (Double) -> Void) {
        Ticks(seconds: seconds, done).run()
    }

    /// Coming back to the front, timed: "PERF resume" from the app's will-enter-foreground to its first
    /// frame, then once it's active (iOS's own move to the front takes a few hundred ms more, which isn't
    /// the app's), the longest frame of the second after, where what runs on coming back would show.
    /// Only after the background: a launch enters the foreground too.
    static func watchResumes() {
        let center = NotificationCenter.default
        center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { wasAway = true }
        }
        center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated {
                guard wasAway else { return Perf.cameToFront() }
                wasAway = false
                resuming = DispatchTime.now().uptimeNanoseconds
                Perf.start("resume")
                next { Perf.end("resume") }
            }
        }
        center.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated {
                guard let since = resuming else { return }
                resuming = nil
                Perf.mark("resume: active after \((DispatchTime.now().uptimeNanoseconds - since) / 1_000_000) ms")
                longest(for: 1) { Perf.mark("resume: longest frame \(Int($0)) ms in the next 1 s") }
            }
        }
    }

    /// when the app last began coming back to the front, until it's active
    private static var resuming: UInt64?

    /// A display link that stops itself after `frames` frames or `seconds`, telling the longest gap.
    @MainActor
    private final class Ticks: NSObject {
        let frames: Int?, seconds: Double?, done: (Double) -> Void
        var count = 0, first: CFTimeInterval = 0, last: CFTimeInterval = 0, worst: CFTimeInterval = 0
        var link: CADisplayLink?

        init(frames: Int? = nil, seconds: Double? = nil, _ done: @escaping (Double) -> Void) {
            self.frames = frames; self.seconds = seconds; self.done = done
        }

        func run() {
            let l = CADisplayLink(target: self, selector: #selector(tick(_:)))   // holds this until invalidated
            l.add(to: .main, forMode: .common)
            link = l
        }

        @objc func tick(_ l: CADisplayLink) {
            let now = l.timestamp
            if count == 0 { first = now } else { worst = max(worst, now - last) }
            last = now
            count += 1
            if let frames, count >= frames { return finish() }
            if let seconds, now - first >= seconds { finish() }
        }

        private func finish() {
            link?.invalidate()
            link = nil
            done(worst * 1000)
        }
    }
}
#endif

/// What a channel drew, for its PERF line: its posts and the heavy things among them (pages, PDFs,
/// videos, images, charts, cards), so a slow open says what it was drawing (MB-307).
@MainActor
enum PerfDrawn {
    static func channel(_ id: Int, _ posts: [Message], shown: Int? = nil) -> String {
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
        return "channel \(id): \(count)" + (heavy.isEmpty ? "" : " (\(heavy))")
    }
}

#if os(macOS)
/// The main thread held up long enough to feel stuck: logged once it's free as "STALL <ms> ms", with
/// the click or screen that started just before, so jank in daily use is in the log beside the PERF
/// lines, to match with the hang catcher's samples (optimisation sprint, channel 6216: opens that took
/// 40 ms in tests took 100-250 ms in James's app). A timer off the main thread asks it for a moment
/// every 50 ms; how long that waited is how long it was held. Only while the app is in front: one in
/// the background is slowed on purpose (App Nap). The Mac's only: a phone shouldn't wake 20 times a second.
enum MainStalls {
    static let stallMs = 250.0
    private static let queue = DispatchQueue(label: "ai.aurelio.messageboard.stalls", qos: .utility)
    nonisolated(unsafe) private static var timer: DispatchSourceTimer?
    /// a moment asked of the main thread and not given yet (only touched on `queue`)
    nonisolated(unsafe) private static var asked = false
    /// the app isn't in front: nothing is asked of the main thread (only touched on `queue`)
    nonisolated(unsafe) private static var paused = false

    /// `inFront`: only while the app is in front (tests: always)
    @MainActor static func start(inFront: Bool = true) {
        guard timer == nil else { return }
        if inFront {                                // in the background it doesn't wake the app at all
            let center = NotificationCenter.default
            let initially = !NSApplication.shared.isActive
            queue.async { paused = initially }
            center.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: nil) { _ in queue.async { paused = true } }
            center.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: nil) { _ in queue.async { paused = false } }
        }
        let t = DispatchSource.makeTimerSource(queue: queue)
        t.schedule(deadline: .now() + 2, repeating: .milliseconds(50), leeway: .milliseconds(10))
        t.setEventHandler {
            guard !asked, !paused else { return }
            asked = true
            let sent = DispatchTime.now().uptimeNanoseconds
            DispatchQueue.main.async {
                let ms = Double(DispatchTime.now().uptimeNanoseconds - sent) / 1_000_000
                queue.async { asked = false }
                guard ms > stallMs else { return }
                MainActor.assumeIsolated { if !inFront || NSApplication.shared.isActive { Perf.stalled(ms) } }
            }
        }
        timer = t
        t.resume()
    }
}
#endif

#if os(iOS)
/// The frames a scroll view drew while it moved, by the display's own clock (iothread, channel 7376:
/// Instruments' Animation Hitches doesn't run on the simulator): a frame that came more than half a
/// frame after its slot is a hitch, late by the difference. Runs only while something scrolls, and
/// logs one FRAMES line when it stops.
@MainActor
final class ScrollFrames: NSObject {
    static let shared = ScrollFrames()
    private var link: CADisplayLink?
    private var what = ""
    private var first: CFTimeInterval = 0
    private var last: CFTimeInterval = 0
    private var frames = 0
    private var hitches = 0
    private var lateMs = 0.0
    private var worstMs = 0.0

    /// Scrolling started (or goes on: a second start is the same stretch).
    func start(_ what: String) {
        guard link == nil else { return }
        self.what = what
        (first, last, frames, hitches, lateMs, worstMs) = (0, 0, 0, 0, 0, 0)
        let link = CADisplayLink(target: self, selector: #selector(tick(_:)))
        link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    @objc private func tick(_ link: CADisplayLink) {
        defer { last = link.timestamp }
        guard last > 0 else { first = link.timestamp; return }
        frames += 1
        let slot = link.targetTimestamp - link.timestamp
        let gap = link.timestamp - last
        if gap > slot * 1.5 {
            hitches += 1
            lateMs += (gap - slot) * 1000
        }
        worstMs = max(worstMs, gap * 1000)
    }

    /// It stopped: one line for the stretch (none for a moment's touch).
    func stop() {
        guard let link else { return }
        link.invalidate()
        self.link = nil
        let seconds = last - first
        guard seconds > 0.25 else { return }
        Perf.frames(what, seconds: seconds, frames: frames, hitches: hitches, lateMs: lateMs, worstMs: worstMs)
    }
}

extension View {
    /// FRAMES lines for this scroll view's scrolling, named `what` (ScrollFrames).
    func timesScrolling(_ what: String) -> some View {
        onScrollPhaseChange { _, phase in
            if phase == .idle { ScrollFrames.shared.stop() } else { ScrollFrames.shared.start(what) }
        }
    }
}
#endif
