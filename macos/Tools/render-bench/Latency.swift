import AppKit
import SwiftUI

// MB-728: the Mac's latency budgets, measured off screen (maclat).
// Each interaction is driven through the app's own queue or state; its latency is the main thread's busy time from the
// event to the last busy turn of the run loop that follows it (turns apart by under `gap` count as one run), which
// includes Core Animation's commit: the frame that shows it. Polling turns of this harness (under 0.3 ms) are left out.

/// Every run-loop turn of the main thread: when it woke, when it went back to sleep (after Core Animation committed).
@MainActor final class Turns {
    private(set) var spans: [(start: Double, end: Double)] = []
    private var woke = 0.0
    private var observer: CFRunLoopObserver?
    func start() {
        let all: CFRunLoopActivity = [.afterWaiting, .beforeWaiting]
        observer = CFRunLoopObserverCreateWithHandler(nil, all.rawValue, true, 2_100_000) { [self] _, activity in
            let t = now()
            if activity == .afterWaiting { woke = t } else if woke > 0 { spans.append((woke, t)); woke = 0 }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }
    /// Milliseconds from `t0` to the end of the run of busy turns that starts at it.
    func held(since t0: Double, gap: Double = 0.008) -> Double? {
        let busy = spans.filter { $0.end >= t0 && $0.end - $0.start >= 0.0003 }
        guard var end = busy.first?.end else { return nil }
        for s in busy.dropFirst() {
            if s.start - end > gap { break }
            end = s.end
        }
        return (end - t0) * 1000
    }
    func forget() { spans.removeAll(keepingCapacity: true) }
}

/// The main thread's CPU time (user + system) in seconds: what our code and SwiftUI cost, barely moved by other jobs
/// on the Mac (time spent pre-empted isn't counted; loupe, 26805 [27654]).
nonisolated(unsafe) var mainPort: mach_port_t = 0
func mainCPU() -> Double {
    var info = thread_basic_info()
    var count = mach_msg_type_number_t(MemoryLayout<thread_basic_info>.size / MemoryLayout<integer_t>.size)
    let ok = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { thread_info(mainPort, thread_flavor_t(THREAD_BASIC_INFO), $0, &count) }
    }
    guard ok == KERN_SUCCESS else { return .nan }
    return Double(info.user_time.seconds + info.system_time.seconds) + Double(info.user_time.microseconds + info.system_time.microseconds) / 1e6
}

struct Sample { let cpu: Double; let wall: Double }

struct Budget { let name: String; let ms: Double; let words: String; var worst = false }

let budgets: [Budget] = [
    Budget(name: "hover-row", ms: 8, words: "Hover a thread row (its hover parts show)"),
    Budget(name: "hover-post", ms: 8, words: "Hover a post (its hover parts show)"),
    Budget(name: "click-cached", ms: 50, words: "Click a thread, its cached posts drawn"),
    Budget(name: "open-from-core", ms: 50, words: "A thread's posts from core, drawn"),
    Budget(name: "switch-channel", ms: 50, words: "Switch channel"),
    Budget(name: "switch-panel", ms: 50, words: "Switch panel"),
    Budget(name: "type-key", ms: 8, words: "A key typed in the reply box, shown"),
    Budget(name: "scroll-frame", ms: 16, words: "Scroll thread 1018: the worst frame", worst: true),
]

func percentile(_ xs: [Double], _ p: Double) -> Double {
    let s = xs.sorted()
    guard !s.isEmpty else { return .nan }
    return s[max(0, Int((Double(s.count) * p).rounded(.up)) - 1)]
}

@MainActor final class Latencies {
    var samples: [String: [Sample]] = [:]
    func add(_ name: String, _ s: Sample?) { if let s { samples[name, default: []].append(s) } }

    /// The table, one `RESULT lat` line a row, judged on the main thread's CPU time (wall time beside it); with
    /// RENDER_BENCH_JSON a file of the same numbers. Returns whether every budget held.
    func report() -> Bool {
        var ok = true
        var json: [[String: Any]] = []
        for b in budgets {
            let xs = samples[b.name] ?? []
            guard !xs.isEmpty else { print("RESULT lat \(b.name): NO SAMPLES"); ok = false; continue }
            let cpu = xs.map(\.cpu), wall = xs.map(\.wall)
            let p50 = percentile(cpu, 0.5), p95 = percentile(cpu, 0.95), top = cpu.max() ?? 0
            let judged = b.worst ? top : p95
            let pass = judged <= b.ms
            ok = ok && pass
            print(String(format: "RESULT lat %@: n=%d cpu p50 %.1f ms, p95 %.1f ms, max %.1f ms, budget %.0f ms (%@) %@; wall p50 %.1f, p95 %.1f, max %.1f", b.name, xs.count,
                         p50, p95, top, b.ms, b.worst ? "max" : "p95", pass ? "PASS" : "FAIL",
                         percentile(wall, 0.5), percentile(wall, 0.95), wall.max() ?? 0))
            json.append(["name": b.name, "what": b.words, "n": xs.count, "p50": p50, "p95": p95, "max": top, "budget": b.ms,
                         "judged": b.worst ? "max" : "p95", "pass": pass, "gate": !b.name.hasPrefix("hover"),
                         "wall_p50": percentile(wall, 0.5), "wall_p95": percentile(wall, 0.95), "wall_max": wall.max() ?? 0])
        }
        if let path = ProcessInfo.processInfo.environment["RENDER_BENCH_JSON"],
           let data = try? JSONSerialization.data(withJSONObject: json, options: [.prettyPrinted, .sortedKeys]) {
            FileManager.default.createFile(atPath: path, contents: data)
        }
        return ok
    }
}

/// The pointer in at `p` (window coordinates) or out of it, as AppKit's tracking gives it to the views watching it
/// (an app that isn't active hears no hover; keys-smoke's PanelPickup does the same).
@MainActor func hoverAreas(in window: NSWindow) -> [(view: NSView, area: NSTrackingArea, frame: NSRect)] {
    var out: [(NSView, NSTrackingArea, NSRect)] = []
    func walk(_ v: NSView) {
        for area in v.trackingAreas where area.options.contains(.mouseEnteredAndExited) && area.owner is NSResponder {
            let r = area.options.contains(.inVisibleRect) ? v.visibleRect : area.rect
            let inWindow = v.convert(r, to: nil)
            if inWindow.width > 20, inWindow.height > 10 { out.append((v, area, inWindow)) }
        }
        v.subviews.forEach(walk)
    }
    if let root = window.contentView { walk(root) }
    return out
}

enum Pointer { case entered, moved, exited }

@MainActor func pointer(_ area: NSTrackingArea, at p: NSPoint, _ kind: Pointer, window: NSWindow) {
    guard let owner = area.owner as? NSResponder else { return }
    let number = Int(bitPattern: Unmanaged.passUnretained(area).toOpaque())
    let at = ProcessInfo.processInfo.systemUptime
    switch kind {
    case .moved:
        if let e = NSEvent.mouseEvent(with: .mouseMoved, location: p, modifierFlags: [], timestamp: at, windowNumber: window.windowNumber,
                                      context: nil, eventNumber: 0, clickCount: 0, pressure: 0) { owner.mouseMoved(with: e) }
    case .entered, .exited:
        if let e = NSEvent.enterExitEvent(with: kind == .entered ? .mouseEntered : .mouseExited, location: p, modifierFlags: [], timestamp: at,
                                          windowNumber: window.windowNumber, context: nil, eventNumber: 0, trackingNumber: number, userData: nil) {
            if kind == .entered { owner.mouseEntered(with: e) } else { owner.mouseExited(with: e) }
        }
    }
}

/// A key as the keyboard makes it, plain letters only.
@MainActor func typed(_ ch: Character, window: NSWindow) -> [NSEvent] {
    let s = String(ch)
    return [NSEvent.EventType.keyDown, .keyUp].compactMap {
        NSEvent.keyEvent(with: $0, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                         windowNumber: window.windowNumber, context: nil, characters: s, charactersIgnoringModifiers: s,
                         isARepeat: false, keyCode: 0)
    }
}

func allSubviews(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(allSubviews) }
