import XCTest
import SwiftUI
@testable import Message_Board

/// Panes (MB-342; James, thread 5179 [5216]: "it must be very fast"): what a node's edit costs to reach
/// the screen, drawn for real in an off-screen window. An edit replaces one stat in a pane holding 300
/// rows; only what it names changes, so it's drawn within a frame on an idle Mac. With MB_PANE_DEMO
/// set, a node's session (opening, ticks, a row added, a refusal, the node away) is drawn frame by frame
/// into the log (logPNG: the test host can't write outside its container), for a video.
@MainActor
final class PaneSpeedTests: XCTestCase {
    private func rows(_ n: Int) -> [[String: Any]] {
        (0..<n).map { ["id": "r\($0)", "title": "Row \($0)", "subtitle": "a list item a node keeps", "badge": "\($0)"] }
    }

    /// the stat and the meter as blocks.proto has them: a Chart's stat, its value in the one row
    private static func stat(_ value: Double) -> [String: Any] {
        ["name": "count", "chart": ["type": "TYPE_STAT", "title": "Taps", "data": ["columns": ["value"], "rows": [[value]]],
                                    "encoding": ["y": ["field": "value", "type": "FIELD_TYPE_QUANTITATIVE"]], "tone": "TONE_INFO"]]
    }

    private static func meter(_ value: Double, tone: String = "TONE_GOOD") -> [String: Any] {
        ["name": "hours", "chart": ["type": "TYPE_STAT", "title": "5 hours", "data": ["columns": ["value"], "rows": [[value]]],
                                    "encoding": ["y": ["field": "value", "type": "FIELD_TYPE_QUANTITATIVE"]], "options": ["max": 100],
                                    "tone": tone]]
    }

    private func pane(rows n: Int) -> PaneSession {
        let pane = PaneSession(PaneOpened(id: "pane_1", extension: "demo", machine: "mac-m4", state: "open", format: .blocks),
                               link: nil)
        pane.receive(PaneFrames.opened("pane_1", "blocks", ["title": "Demo"]))
        pane.receive(PaneFrames.set("pane_1", seq: 0, blocks: [
            ["name": "h", "text": ["markdown": "Demo", "heading": ["level": 1, "subtitle": "a node's pane"]]],
            ["name": "stats", "layout": ["stack": ["horizontal": true, "children": [Self.stat(0), Self.meter(40)]]]],
            ["name": "act", "input": ["actions": ["buttons": [["id": "tap", "title": "Tap"], ["id": "swap", "title": "Swap", "tone": "TONE_WARN"]]]]],
            ["name": "rows", "list": ["style": "STYLE_ROWS", "items": rows(n)]]]))
        return pane
    }

    private func host(_ pane: PaneSession, width: CGFloat = 520, height: CGFloat = 760) -> (NSWindow, NSView) {
        let model = AppModel(api: API(baseURL: URL(string: "https://panes-\(UUID().uuidString).example")!, token: "mb_test"))
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: width, height: height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        let view = NSHostingView(rootView: PaneView(pane: pane).environment(model)
            .background(Color(nsColor: .windowBackgroundColor)).frame(width: width, height: height))
        window.contentView = view
        window.orderFront(nil)
        return (window, view)
    }

    private func settle(_ view: NSView, _ seconds: Double = 0) {
        let end = Date().addingTimeInterval(seconds)
        repeat { RunLoop.main.run(until: Date().addingTimeInterval(0.002)) } while Date() < end
        view.layoutSubtreeIfNeeded()
        view.displayIfNeeded()
    }

    func testAnEditIsDrawnWithinAFrame() {
        let pane = pane(rows: 300)
        let (window, view) = host(pane)
        defer { window.orderOut(nil) }
        settle(view, 0.5)
        var times: [Double] = []
        for i in 1...30 {
            let t0 = CACurrentMediaTime()
            pane.receive(PaneFrames.edit("pane_1", seq: UInt64(i), [["replace": ["block": Self.stat(Double(i))]]]))
            settle(view)
            times.append((CACurrentMediaTime() - t0) * 1000)
        }
        let sorted = times.sorted()
        let median = sorted[sorted.count / 2], p90 = sorted[sorted.count * 9 / 10]
        print("PANE edit to screen, 300 rows: median \(String(format: "%.1f", median)) ms, p90 \(String(format: "%.1f", p90)) ms")
        // 2.6 ms on an idle Mac, 12.6 ms with other builds running: two frames is the line a slow change crosses
        XCTAssertFalse(pane.stale, "every edit applied")
        XCTAssertLessThan(median, 33.4, "an edit is drawn within two frames at 60 Hz, even on a busy Mac")
    }

    /// A node's session, drawn frame by frame (MB_PANE_DEMO=1): JPEGs in the log as pane-NNNNN, for a video
    /// (macos/Tools/render-from-log.py).
    func testDemoFrames() throws {
        guard ProcessInfo.processInfo.environment["MB_PANE_DEMO"] != nil else { throw XCTSkip("MB_PANE_DEMO not set") }
        let pane = pane(rows: 6)
        let (window, view) = host(pane, width: 560, height: 640)
        defer { window.orderOut(nil) }
        var frame = 0
        func shoot(_ seconds: Double) {
            let end = Date().addingTimeInterval(seconds)
            repeat {
                settle(view, 1.0 / 20)
                guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
                view.cacheDisplay(in: view.bounds, to: rep)
                if let jpg = rep.representation(using: .jpeg, properties: [.compressionFactor: 0.85]) {
                    logPNG("pane-\(String(format: "%05d", frame))", jpg)
                }
                frame += 1
            } while Date() < end
        }
        var seq: UInt64 = 1
        func send(_ edits: [[String: Any]]) {
            pane.receive(PaneFrames.edit("pane_1", seq: seq, edits))
            seq += 1
        }
        shoot(1)
        for i in 1...6 {                                              // taps counting up, the meter filling, warm from 5
            send([["replace": ["block": Self.stat(Double(i))]],
                  ["replace": ["block": Self.meter(Double(40 + i * 9), tone: i >= 5 ? "TONE_WARN" : "TONE_GOOD")]]])
            shoot(0.4)
        }
        send([["putItems": ["block": "rows", "items": [["list": ["id": "new", "title": "A row the node added", "badge": "new", "tone": "TONE_INFO"]]]]]])
        shoot(1)
        send([["removeItems": ["block": "rows", "ids": ["r3"]]]])
        shoot(1)
        pane.receive(PaneFrames.pane("pane_1", seq: seq, "refused", ["input": "1", "reason": "rota decides when to swap"]))
        seq += 1
        shoot(1.2)
        pane.receive(PaneFrames.ctl("pane_1", "closed", ["reason": "node_gone", "asOf": "2026-10-09T08:05:00Z"]))
        shoot(1.5)
        print("PANE demo: \(frame) frames")
    }
}
