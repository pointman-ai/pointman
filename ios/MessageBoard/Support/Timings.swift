import Foundation

// What the apps time (Perf), sent to core so the latency bench (MB-197) reads every device's, the
// iPhone's included, whose log can't be read from the Mac (MB-199; shape in channel 2255 [3494]):
// RecordTimings {device, app, build, items: [{name, took, origin, detail, at}]}, at most once a minute
// or 50 at once, from the board's refresh. A core without the call stops it for the session; one that
// fails keeps them for the next try (at most 200). Shared with the Mac.

@MainActor
enum Timings {
    struct Item: Equatable {
        let name: String
        let ms: Int
        let from: String?
        let detail: String
        let at: Date
    }

    private(set) static var items: [Item] = []
    private static var sentAt = Date.distantPast
    private static var unsupported = false
    static let keep = 200

    static func record(_ name: String, ms: Double, from: String?, detail: String, at: Date = .now) {
        guard !unsupported else { return }
        items.append(Item(name: name, ms: Int(ms.rounded()), from: from, detail: detail, at: at))
        if items.count > keep { items.removeFirst(items.count - keep) }
    }

    /// What's sent (RecordTimings): the device, the app and its build, and the items, each one's time as a Duration.
    static func body(_ batch: [Item], device: String) -> Components.Schemas.RecordTimingsRequest {
        let info = Bundle.main.infoDictionary ?? [:]
        let build = "\(info["CFBundleShortVersionString"] as? String ?? "?") (\(info["CFBundleVersion"] as? String ?? "?"))"
        #if os(iOS)
        let app = "TIMING_APP_IOS"
        #else
        let app = "TIMING_APP_MAC"
        #endif
        return .init(app: app, build: build, device: device, items: batch.map {
            .init(at: $0.at, detail: $0.detail, name: $0.name, origin: $0.from, took: BoardV1.duration(Double($0.ms) / 1000))
        })
    }

    /// Sends what's kept once there's a minute's worth, or 50 of them (AppModel.refreshBoard calls it).
    static func flush(api: API, ws: String, device: String, now: Bool = false) async {
        guard !unsupported, !items.isEmpty, now || items.count >= 50 || Date().timeIntervalSince(sentAt) >= 60 else { return }
        let batch = items
        items = []
        sentAt = Date()
        do {
            switch try await BoardV1(api).client.recordTimings(path: .init(workspace_id: ws), body: .json(body(batch, device: device))) {
            case .ok: return
            case .undocumented(404, _): unsupported = true          // this core doesn't take them: the log still has them
            case .undocumented: items = Array((batch + items).suffix(keep))
            }
        } catch {
            items = Array((batch + items).suffix(keep))
        }
    }

    /// Starts over: nothing kept, and core asked again (tests; the test host's app may have found
    /// a core without the route).
    static func reset() {
        items = []
        sentAt = .distantPast
        unsupported = false
    }
}
