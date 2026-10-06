import Foundation

// What the apps time (Perf), sent to core so the latency bench (MB-197) reads every device's, the
// iPhone's included, whose log can't be read from the Mac (MB-199; shape in thread 2255 [3494]):
// POST /v1/workspaces/{ws}/timings {device, app, build, items: [{name, ms, from, detail, at}]}, at
// most once a minute or 50 at once, from the board's refresh. A core without the route stops it for
// the session; one that fails keeps them for the next try (at most 200). Shared with the Mac.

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

    /// What's sent: the device, the app and its build, and the items.
    static func body(_ batch: [Item], device: String) -> [String: Any] {
        let stamp = ISO8601DateFormatter()
        stamp.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let info = Bundle.main.infoDictionary ?? [:]
        let build = "\(info["CFBundleShortVersionString"] as? String ?? "?") (\(info["CFBundleVersion"] as? String ?? "?"))"
        #if os(iOS)
        let app = "ios"
        #else
        let app = "mac"
        #endif
        return ["device": device, "app": app, "build": build, "items": batch.map { i -> [String: Any] in
            var d: [String: Any] = ["name": i.name, "ms": i.ms, "detail": i.detail, "at": stamp.string(from: i.at)]
            if let from = i.from { d["from"] = from }
            return d
        }]
    }

    /// Sends what's kept once there's a minute's worth, or 50 of them (AppModel.refreshBoard calls it).
    static func flush(api: API, ws: String, device: String, now: Bool = false) async {
        guard !unsupported, !items.isEmpty, now || items.count >= 50 || Date().timeIntervalSince(sentAt) >= 60 else { return }
        let batch = items
        items = []
        sentAt = Date()
        struct Nothing: Decodable {}
        do {
            let _: Nothing = try await VaultWrite.send("POST", "v1/workspaces/\(ws)/timings", body(batch, device: device), api: api,
                                                       missing: Self.missing)
        } catch let p as VaultWrite.Problem where p.message == Self.missing {
            unsupported = true                       // this core doesn't take them: the log still has them
        } catch {
            items = Array((batch + items).suffix(keep))
        }
    }

    private static let missing = "This board doesn't take the apps' timings yet."

    /// Starts over: nothing kept, and core asked again (tests; the test host's app may have found
    /// a core without the route).
    static func reset() {
        items = []
        sentAt = .distantPast
        unsupported = false
    }
}
