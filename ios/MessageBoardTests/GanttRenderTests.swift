import SwiftUI
import XCTest
@testable import MessageBoard

/// Renders of the Timeline and the Roadmap (MB-533, thread 2141), and the time a frame takes as MB's Timeline
/// scrolls 300 rows, from a fixture of a board's items as core serves them ({projects, items: {KEY: […]},
/// initiatives, sprints, milestones}; `pointman tasks search … --json`). On the iPad: PFE and MB as they open and
/// at Quarter, and the Roadmap, landscape, day and night. On the iPhone: the Schedule. PNGs and the timing go to
/// GANTT_PROOF_DIR, named with GANTT_TAG (before, after); skipped without GANTT_FIXTURE.
@MainActor
final class GanttRenderTests: XCTestCase {
    func testRenderGantt() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let fixture = env["GANTT_FIXTURE"], let dir = env["GANTT_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("GANTT_FIXTURE and GANTT_PROOF_DIR not set")
        }
        let tag = env["GANTT_TAG"] ?? "after"
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let data = try XCTUnwrap(FileManager.default.contents(atPath: fixture), "no fixture at \(fixture)")
        let json = try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        let defaults = UserDefaults.standard
        defaults.set("2026-10-20", forKey: "GanttToday")
        defer { defaults.removeObject(forKey: "GanttToday") }
        let pad = UIDevice.current.userInterfaceIdiom == .pad
        let owners = Set(((json["items"] as? [String: [[String: Any]]]) ?? [:]).values.flatMap { $0 }
            .compactMap { ($0["owner"] as? String).map { $0.hasPrefix("@") ? String($0.dropFirst()) : $0 } }).sorted()

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        if pad {                                              // the iPad on its side, as a timeline's read
            scene.requestGeometryUpdate(.iOS(interfaceOrientations: .landscapeRight)) { error in print("rotate:", error) }
            try await Task.sleep(for: .seconds(1))
            if scene.interfaceOrientation.isPortrait {
                UIDevice.current.setValue(UIInterfaceOrientation.landscapeRight.rawValue, forKey: "orientation")
                try await Task.sleep(for: .seconds(2))
            }
            print("orientation:", scene.interfaceOrientation.rawValue, scene.coordinateSpace.bounds.size)
        }
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }

        func board() -> AppModel {
            let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_gantt_\(UUID().uuidString.prefix(8))")
            BoardV1.answer(api, with: StubTransport { _, path, _ in Self.answer(path, from: json) })
            let model = AppModel(api: api)
            model.members = owners.enumerated().map { i, handle in
                Member(id: i + 1, handle: handle, name: handle.capitalized, kind: handle == "james" ? "human" : "agent",
                       description: nil, lastSeen: nil, wake: nil)
            }
            return model
        }
        func show(_ view: some View, model: AppModel, dark: Bool) {
            defaults.removeObject(forKey: Look.key)
            ActiveLook.shared.reload()
            window.overrideUserInterfaceStyle = dark ? .dark : .light
            window.rootViewController = UIHostingController(rootView: NavigationStack { view }.environment(model).lookScheme())
        }
        func save(_ name: String) throws {
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("\(pad ? "ipad" : "iphone")-\(name)-\(tag).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }

        for dark in [true, false] {
            let look = dark ? "night" : "day"
            for key in ["PFE", "MB"] {
                defaults.set("timeline", forKey: "projectView")
                defaults.set(91.0, forKey: "ganttDays")
                show(ProjectBoardView(key: key, open: { _ in }).navigationBarTitleDisplayMode(.inline), model: board(), dark: dark)
                try await Task.sleep(for: .seconds(4))
                try save("\(key.lowercased())-\(pad ? "open" : "schedule")-\(look)")
                if pad {
                    defaults.set(91.0, forKey: "ganttDays")
                    try await Task.sleep(for: .seconds(2.5))
                    try save("\(key.lowercased())-quarter-\(look)")
                }
            }
            if pad {
                defaults.set(160.0, forKey: "ganttDays")
                show(ProjectBoardView(roadmap: { _ in }).navigationBarTitleDisplayMode(.inline), model: board(), dark: dark)
                try await Task.sleep(for: .seconds(5))
                try save("roadmap-\(look)")
            }
        }
        guard pad else { return }

        // a frame's time: MB's Timeline at Month, scrolled down 300 rows in 20-point steps
        defaults.set("timeline", forKey: "projectView")
        defaults.set(35.0, forKey: "ganttDays")
        show(ProjectBoardView(key: "MB", open: { _ in }).navigationBarTitleDisplayMode(.inline), model: board(), dark: true)
        try await Task.sleep(for: .seconds(5))
        defaults.set(35.0, forKey: "ganttDays")
        try await Task.sleep(for: .seconds(2))
        let scroll = try XCTUnwrap(Self.scrollView(in: window), "no scroll view")
        func frame() {
            for _ in 0..<2 {
                RunLoop.main.run(until: Date())
                window.layoutIfNeeded()
                CATransaction.flush()
            }
        }
        let steps = Int(300.0 * 28 / 20)
        var times: [Double] = []
        for run in 0..<2 {                              // the first run warms up; the second is measured
            scroll.contentOffset.y = -scroll.adjustedContentInset.top
            frame()
            for _ in 0..<steps {
                let t = CACurrentMediaTime()
                scroll.contentOffset.y += 20
                frame()
                if run == 1 { times.append((CACurrentMediaTime() - t) * 1000) }
            }
        }
        try save("mb-scrolled-night")
        let sorted = times.sorted()
        let mean = times.reduce(0, +) / Double(max(times.count, 1))
        let p95 = sorted[min(sorted.count - 1, Int(Double(sorted.count) * 0.95))]
        let line = String(format: "perf %@ ipad (simulator): %d steps, mean %.2f ms, p95 %.2f ms, max %.2f ms, over 16.7 ms: %d; scrolled to y %.0f of %.0f",
                          tag, times.count, mean, p95, sorted.last ?? 0, times.filter { $0 > 16.7 }.count,
                          scroll.contentOffset.y, scroll.contentSize.height)
        print(line)
        try (line + "\n").write(to: dir.appendingPathComponent("perf-ipad-\(tag).txt"), atomically: true, encoding: .utf8)
    }

    /// Core's answers from the fixture: the projects, a project's items, the initiatives, sprints and milestones.
    nonisolated static func answer(_ path: String, from json: [String: Any]) -> (Int, Data) {
        let url = URLComponents(string: "https://x.invalid" + path)
        let route = url?.path ?? path
        let query = Dictionary((url?.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a })
        func page(_ items: Any) -> (Int, Data) {
            (200, (try? JSONSerialization.data(withJSONObject: ["items": items, "next": NSNull()])) ?? Data())
        }
        if route.hasSuffix("/me") {
            return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
        }
        if route.hasSuffix("/items") {
            if query["level"] == "project" { return page(json["projects"] ?? []) }
            if query["level"] == "initiative" { return page(json["initiatives"] ?? []) }
            if let key = query["project"] { return page((json["items"] as? [String: Any])?[key] ?? []) }
            return page([])
        }
        for list in ["sprints", "milestones"] where route.hasSuffix("/\(list)") {
            return (200, (try? JSONSerialization.data(withJSONObject: json[list] ?? [])) ?? Data())
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    }

    /// The chart's scroll view: the one whose content is taller than a few screens.
    static func scrollView(in view: UIView) -> UIScrollView? {
        if let s = view as? UIScrollView, s.contentSize.height > 3000 { return s }
        for sub in view.subviews { if let s = scrollView(in: sub) { return s } }
        return nil
    }
}
