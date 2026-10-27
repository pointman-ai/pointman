import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Settings › Privacy & Security › Traces kept for by keys (MB-680; James, thread 23172 [23403]). An owner's: → into the
// page, ↓ to the row, → a year (UpdateWorkspace sent traceDays 365), → Forever (0, sent as itself), ← back to a year, ↓ to
// the privacy policy's link. A member's: the same row reads 90 days, → changes nothing and sends nothing, ← goes back to
// the sidebar. Each against a stand-in core (TraceKeepCore). `KEYS_SMOKE_ONLY=tracekeep` runs just these; with
// KEYS_SMOKE_SHOTS set, the page goes there as mac-tracekeep-owner and mac-tracekeep-member.

/// The stand-in core for the workspace's settings: GetMe and GetWorkspace as `role` with `days`, and UpdateWorkspace taking
/// the traceDays it's sent, each body noted. Anything else is a 404.
struct TraceKeepCore: ClientTransport {
    let role: String
    let days: Locked<Int>
    let sent: Locked<[String]>

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = (request.path ?? "").components(separatedBy: "?")[0]
        var status = 200
        var answer: String
        if path.hasSuffix("/me") {
            answer = #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "\#(role)"}]}}"#
        } else if path.hasSuffix("/workspaces/ws_1") {
            if request.method == .patch, let body {
                let data = try await Data(collecting: body, upTo: 1 << 16)
                let given = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
                let sorted = (try? JSONSerialization.data(withJSONObject: given ?? [:], options: .sortedKeys)) ?? Data()
                sent.withLock { $0.append(String(decoding: sorted, as: UTF8.self)) }
                if let d = (given?["changes"] as? [String: Any])?["traceDays"] as? Int { days.withLock { $0 = d } }
            }
            answer = #"{"workspace": {"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "\#(role)", "traceDays": \#(days.withLock { $0 })}}"#
        } else {
            status = 404
            answer = #"{"error": {"code": "not_found", "message": "Not Found"}}"#
        }
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Data(answer.utf8)))
    }
}

@MainActor func traceKeepChecks(model: AppModel) async {
    let settingsNav = SettingsNav.shared
    for (who, role) in [("owner", "ROLE_OWNER"), ("member", "ROLE_MEMBER")] {
        let api = API(baseURL: URL(string: "http://127.0.0.1:9")!, token: "keys-smoke-tracekeep-\(who)")
        let days = Locked(90)
        let sent = Locked<[String]>([])
        BoardV1.answer(api, with: TraceKeepCore(role: role, days: days, sent: sent))
        let keepModel = AppModel(api: api)
        keepModel.me = model.me
        settingsNav.page = .security
        let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 100, width: 880, height: 720),
                                 styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        window.identifier = NSUserInterfaceItemIdentifier("settings-smoke")       // not "main": PanelKeys leaves it alone
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: SettingsView().environment(keepModel).lookScheme())
        window.orderFrontRegardless()
        window.makeKey()
        await settle(1.5)
        await press("right", window: window, gap: 0.6)                // into the page: its first row
        for _ in 0..<6 where settingsNav.keysAt != SettingsItem.traces.id {
            await press("down", window: window, gap: 0.4)
        }
        let reached = settingsNav.keysAt ?? "nowhere"
        if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image = capture(window),
           let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("mac-tracekeep-\(who).png"))
        }
        if who == "owner" {
            var seen: [Int] = []
            for key in ["right", "right", "left"] {
                await press(key, window: window, gap: 0.8)
                seen.append(days.withLock { $0 })
            }
            await press("down", window: window, gap: 0.6)
            let link = settingsNav.keysAt ?? "nowhere"
            check("Traces kept for, an owner's: ↓ to the row, → a year, → Forever (0 sent as itself), ← a year again, ↓ the privacy link",
                  reached == SettingsItem.traces.id && seen == [365, 0, 365]
                  && sent.withLock { $0 } == [#"{"changes":{"traceDays":365}}"#, #"{"changes":{"traceDays":0}}"#, #"{"changes":{"traceDays":365}}"#]
                  && link == SettingRefs.stop(SettingsItem.traces.id, TraceKeep.privacy),
                  "keys at \(reached), days \(seen), sent \(sent.withLock { $0 }), then \(link)")
        } else {
            await press("right", window: window, gap: 0.8)
            let after = days.withLock { $0 }
            await press("left", window: window, gap: 0.6)
            check("Traces kept for, a member's: the row reads, → changes nothing and sends nothing, ← goes back to the sidebar",
                  reached == SettingsItem.traces.id && after == 90 && sent.withLock { $0 }.isEmpty
                  && settingsNav.keysAt != SettingsItem.traces.id,
                  "keys at \(reached), days \(after), sent \(sent.withLock { $0 }), then \(settingsNav.keysAt ?? "nowhere")")
        }
        window.orderOut(nil)
        window.contentView = nil
        await settle(0.4)
    }
}
