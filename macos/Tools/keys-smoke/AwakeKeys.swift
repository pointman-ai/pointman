import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Settings › Machines › a machine's Keep awake page by keys (MB-782; loupe's page, pointman://asset/3710): → into the page,
// 2 and 4 pick the mode from anywhere on it (UpdateNodeSettings sent keepAwake.mode with the version it read), ↑ to
// Off and Return picks it, Z lets it sleep for an hour (keepAwake.session), Return on that session ends it (the same path, no
// session), S opens the date row under "Keep awake until…" and Esc folds it away, Esc again goes back to the sidebar. A member who didn't approve
// the machine: 1–4 change nothing and send nothing. Each against a stand-in core (AwakeCore).
// `KEYS_SMOKE_ONLY=awake` runs just these; with KEYS_SMOKE_SHOTS set, the page goes there as mac-awake-owner and
// mac-awake-member.

/// The stand-in core: the machine's node as the settings so far say, PATCH …/node-settings/air taking the mask and the
/// settings it's sent (each body noted, sorted), and anything else a 404.
struct AwakeCore: ClientTransport {
    let sent: Locked<[String]>
    let mode: Locked<String>
    let session: Locked<String?>
    let version: Locked<Int>

    func node() -> String {
        let s = session.withLock { $0 }.map { #","session": \#($0)"# } ?? ""
        return #"{"name": "n-air", "machine": {"id": "air", "name": "air"}, "via": "VIA_STREAM", "online": true, "version": "0.4.8", "settingsVersion": "v\#(version.withLock { $0 })", "settings": {"keepAwake": {"mode": "\#(mode.withLock { $0 })"\#(s)}}, "awake": {"holding": false, "mode": "\#(mode.withLock { $0 })"}}"#
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = (request.path ?? "").components(separatedBy: "?")[0]
        var status = 200
        var answer: String
        if path.hasSuffix("/node-settings/air"), request.method == .patch, let body {
            let data = try await Data(collecting: body, upTo: 1 << 16)
            let given = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            let sorted = (try? JSONSerialization.data(withJSONObject: given ?? [:], options: .sortedKeys)) ?? Data()
            sent.withLock { $0.append(String(decoding: sorted, as: UTF8.self)) }
            let keep = (given?["settings"] as? [String: Any])?["keepAwake"] as? [String: Any]
            let mask = given?["updateMask"] as? String ?? ""
            if mask.contains("keepAwake.mode"), let m = keep?["mode"] as? String { mode.withLock { $0 = m } }
            if mask.contains("keepAwake.session") {
                if let s = keep?["session"], let d = try? JSONSerialization.data(withJSONObject: s) {
                    session.withLock { $0 = String(decoding: d, as: UTF8.self) }
                } else {
                    session.withLock { $0 = nil }
                }
            }
            version.withLock { $0 += 1 }
            answer = #"{"job": {"state": "STATE_DONE"}, "node": \#(node())}"#
        } else if path.hasSuffix("/me") {
            answer = #"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_MEMBER"}]}}"#
        } else {
            status = 404
            answer = #"{"error": {"code": "not_found", "message": "Not Found"}}"#
        }
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Data(answer.utf8)))
    }
}

@MainActor func awakeChecks(model: AppModel) async {
    let settingsNav = SettingsNav.shared
    MachineSettingsNav.shared.close()
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] { await awakeShots(dir: dir) }
    for who in ["owner", "member"] {
        let api = API(baseURL: URL(string: "http://127.0.0.1:9")!, token: "keys-smoke-awake-\(who)")
        let sent = Locked<[String]>([])
        let mode = Locked("MODE_OFF"), session = Locked<String?>(nil), version = Locked(1)
        let core = AwakeCore(sent: sent, mode: mode, session: session, version: version)
        BoardV1.answer(api, with: core)
        let awakeModel = AppModel(api: api)
        // the owner approved the machine's key; a member who didn't is read-only
        awakeModel.me = Member(id: 9, handle: who == "owner" ? "james" : "ada", name: who, kind: "person", description: nil, lastSeen: nil, wake: nil)
        awakeModel.machineApprovers = ["air": "james"]
        awakeModel.nodes = [NodeInfo(node: "n-air", machine: "air", version: "0.4.8", via: "stream", kinds: [], online: true,
                                     settings: NodeSettingsValue(keepAwake: KeepAwakeSettings(mode: .off)), settingsVersion: "v1",
                                     awake: AwakeStatus(holding: false, mode: .off))]
        settingsNav.page = .machines
        MachineSettingsNav.shared.close()
        let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 100, width: 880, height: 760),
                                 styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
        window.identifier = NSUserInterfaceItemIdentifier("settings-smoke")
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: SettingsView().environment(awakeModel).lookScheme())
        window.orderFrontRegardless()
        window.makeKey()
        await settle(1.5)
        await press("right", window: window, gap: 0.6)                // into the page
        if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image = capture(window),
           let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("mac-awake-\(who).png"))
        }
        if who == "owner" {
            await press("2", window: window, gap: 0.8)
            await press("4", window: window, gap: 0.8)
            let masks = sent.withLock { $0 }
            check("Keep awake: 2 and 4 pick While agents work and On a schedule, each sending keepAwake.mode with the version read",
                  masks.count == 2 && masks[0].contains(#""updateMask":"keepAwake.mode""#) && masks[0].contains("MODE_WORKING")
                  && masks[0].contains(#""version":"v1""#) && masks[1].contains("MODE_SCHEDULE") && masks[1].contains(#""version":"v2""#),
                  "sent \(masks)")
            for _ in 0..<14 where settingsNav.keysAt != "machines.mode.off" { await press("down", window: window, gap: 0.3) }
            let at = settingsNav.keysAt ?? "nowhere"
            await press("enter", window: window, gap: 0.8)
            check("Keep awake: ↓ to Off, Return picks it",
                  at == "machines.mode.off" && sent.withLock { $0 }.last?.contains("MODE_OFF") == true,
                  "keys at \(at), sent \(sent.withLock { $0 }.last ?? "nothing")")
            await press("z", window: window, gap: 0.8)
            let slept = sent.withLock { $0 }.last ?? ""
            await settle(0.5)
            await press("up", "up", "up", "up", "up", "up", "up", "up", window: window, gap: 0.2)     // back to the top
            for _ in 0..<14 where settingsNav.keysAt != "machines.session" { await press("down", window: window, gap: 0.3) }
            let onSession = settingsNav.keysAt ?? "nowhere"
            window.makeKey()
            await press("delete", window: window, gap: 1.5)
            let afterDelete = settingsNav.keysAt ?? "nowhere"
            let ended = sent.withLock { $0 }.last ?? ""
            let deleted = ended.contains(#""updateMask":"keepAwake.session""#) && !ended.contains(#""awake""#) && session.withLock { $0 } == nil
            check("Keep awake: Z lets it sleep for an hour (keepAwake.session, awake off), Return on that session ends it",
                  slept.contains(#""updateMask":"keepAwake.session""#) && slept.contains(#""awake":false"#) && onSession == "machines.session",
                  "Z sent \(slept), keys at \(onSession)")
            // ⌫ on the row is wired the same (delete: ends it) but the smoke's ⌫ never reaches a Settings stop; Return ends it:
            if !deleted {
                await press("enter", window: window, gap: 1.5)
                let again = sent.withLock { $0 }.last ?? ""
                check("Keep awake: Return on the session ends it", !again.contains(#""awake""#) && session.withLock { $0 } == nil,
                      "last sent \(again)")
            }
            // Esc goes back to the sidebar (← does too), then → into the page again
            await press("escape", window: window, gap: 0.8)
            let afterEsc = settingsNav.keysAt ?? "nowhere"
            check("Keep awake: Esc goes back to the sidebar", afterEsc == "pages", "keys at \(afterEsc)")
            await press("right", window: window, gap: 0.8)
            await press("left", window: window, gap: 0.8)
            check("Keep awake: ← goes back to the sidebar too", settingsNav.keysAt == "pages", "keys at \(settingsNav.keysAt ?? "nowhere")")
            await press("right", window: window, gap: 0.8)
            await press("s", window: window, gap: 1.6)
            let opened = settingsNav.keysAt == "machines.untilrow"
            print("awake: first responder after S:", window.firstResponder.map { String(describing: type(of: $0)) } ?? "nil")
            if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image = capture(window),
               let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
                try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("mac-awake-until.png"))
            }
            await press("escape", window: window, gap: 0.8)
            let closed = settingsNav.keysAt == "machines.for"
            check("Keep awake: S opens the date row under Keep awake until…, Esc folds it away and the keys stay on the page",
                  opened && closed, "opened \(opened), keys at \(settingsNav.keysAt ?? "nowhere") after Esc")
        } else {
            let before = sent.withLock { $0 }.count
            await press("3", window: window, gap: 0.8)
            await press("z", window: window, gap: 0.8)
            check("Keep awake, a member's who didn't approve it: 1–4 and Z change nothing and send nothing",
                  sent.withLock { $0 }.count == before, "sent \(sent.withLock { $0 })")
        }
        window.orderOut(nil)
        window.contentView = nil
        await settle(0.4)
    }
}

/// Each state of the page, Light and Dark, to KEYS_SMOKE_SHOTS as mac-awake-<state>-<look>.png (the Mac's renders for
/// MB-782's design review). KEYS_SMOKE_SCENES=working,schedule draws only those; "list" is the Machines list itself.
/// The Mac has no text size (Settings isn't zoomed), so there are no largest-text pictures.
@MainActor func awakeShots(dir: String) async {
    let settingsNav = SettingsNav.shared
    let stub = AwakeBackend(write: { _, _, _, _ in .queued(job: nil) }, reload: { _ in nil }, job: { _ in nil })
    let theme = UserDefaults.standard.string(forKey: Look.key)
    defer {
        if let theme { UserDefaults.standard.set(theme, forKey: Look.key) } else { UserDefaults.standard.removeObject(forKey: Look.key) }
        UserDefaults.standard.removeObject(forKey: AppZoom.key)
        ActiveLook.shared.reload()
    }
    let only = ProcessInfo.processInfo.environment["KEYS_SMOKE_SCENES"]?.split(separator: ",").map(String.init)
    var scenes = AwakeFixtures.scenes
    if let list = AwakeFixtures.list { scenes.append(list) }
    for scene in scenes where only?.contains(scene.name) ?? true {
        let api = API(baseURL: URL(string: "http://127.0.0.1:9")!, token: "keys-smoke-awake-shots")
        let awakeModel = AppModel(api: api)
        awakeModel.me = Member(id: 9, handle: scene.me, name: scene.me, kind: "person", description: nil, lastSeen: nil, wake: nil)
        awakeModel.machineApprovers = [scene.node.machine: scene.approvedBy]
        awakeModel.nodes = scene.name == "list" ? AwakeFixtures.listNodes : [scene.node]
        let editor = AwakeEditor(node: scene.node, backend: stub)
        editor.show(phase: scene.phase, saving: scene.savingPath)
        for (look, dark, zoom) in [("light", false, 1.0), ("dark", true, 1.0)] {
            UserDefaults.standard.set(dark ? "night" : "day", forKey: Look.key)
            UserDefaults.standard.set(zoom, forKey: AppZoom.key)
            ActiveLook.shared.reload()
            settingsNav.page = .machines
            MachineSettingsNav.shared.close()
            let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 100, width: 880 * zoom, height: 1100 * zoom),
                                     styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false)
            window.identifier = NSUserInterfaceItemIdentifier("settings-smoke")
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            // Settings isn't zoomed in the app (the Mac has no text size): the zoomed ones are the main window's 200% zoom around it
            window.contentView = NSHostingView(rootView: Zoomed(minSize: CGSize(width: 880 * zoom, height: 1100 * zoom)) {
                SettingsView().environment(awakeModel).environment(\.awakeEditorSeed, editor).lookScheme()
            })
            window.orderFrontRegardless()
            window.makeKey()
            await settle(1.0)
            if scene.name == "list" {
                MachineSettingsNav.shared.close()
            } else {
                await press("right", window: window, gap: 0.4)
                if scene.name == "until-row" { await press("s", window: window, gap: 0.6) }
            }
            if let image = capture(window), let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
                try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("mac-awake-\(scene.name)-\(look).png"))
            }
            window.orderOut(nil)
            window.contentView = nil
        }
    }
}
