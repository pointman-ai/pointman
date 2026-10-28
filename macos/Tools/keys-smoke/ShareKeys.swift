import AppKit
import SwiftUI

// Sharing in a call (VOICE-35, docs/dev/call-video.md; keys.toml's call.share_screen, call.share_camera,
// call.stop_sharing, call.next_share): a call staged as if a node had said it, Ana sharing her screen and then her
// camera, their pictures stand-ins drawn here (no node, no path). The stage shows the newest large with the faces
// beside, and ] puts the next one there. Core is a stand-in that shares (StartCallShare, StopCallShare). S and C start
// your screen and your camera through stand-in sources, never macOS's picker, the screen or the camera: each is yours,
// in the Sharing pill, its pictures kept for a path that never comes. ⇧S stops them all, here at once and on core.
// Nothing's taken while the panel doesn't have the focus. With KEYS_SMOKE_SHOTS set: the stage wide and narrow, by day
// and by night. `KEYS_SMOKE_ONLY=share` runs just these.

@MainActor func shareChecks(model: AppModel) async {
    let me = model.me?.handle ?? "james"
    let keptMembers = model.members
    defer { model.members = keptMembers }
    func member(_ id: Int, _ handle: String, _ name: String, agent: Bool) -> Member {
        Member(id: id, handle: handle, name: name, kind: agent ? "agent" : "person", description: nil, lastSeen: nil, wake: agent)
    }
    model.members = keptMembers.filter { !["loupe", "ana"].contains($0.handle) }
        + [member(16, "loupe", "Loupe", agent: true), member(18, "ana", "Ana", agent: false)]
    let events: [[String: Any]] = [
        ["kind": "members", "members": [["handle": me, "role": "person"], ["handle": "ana", "role": "person"], ["handle": "loupe", "role": "agent"]]],
        ["kind": "share", "id": "share_1", "no": 1, "handle": "ana", "share": "screen", "title": "Xcode: CallShareTests.swift", "on": true],
        ["kind": "share", "id": "share_2", "no": 2, "handle": "ana", "share": "camera", "title": "FaceTime HD Camera", "on": true],
        ["kind": "caption", "id": "a1", "handle": "ana", "text": "Loupe, what's wrong with this test?", "final": true],
        ["kind": "caption", "id": "l1", "handle": "loupe", "text": "Line 412 expects 4471; the stand-in answers 4417.", "final": false],
        ["kind": "speaking", "handle": "loupe", "on": true],
    ]
    let core = SmokeShareCalls()
    let (keptAPI, keptMe, keptOpener) = (model.calls.api, model.calls.me, model.calls.opener)
    let (keptScreen, keptCamera) = (CallSharePicker.pickScreen, CallSharePicker.pickCamera)
    defer {
        model.calls.reset(api: keptAPI, me: keptMe)
        model.calls.opener = keptOpener
        CallSharePicker.pickScreen = keptScreen
        CallSharePicker.pickCamera = keptCamera
    }
    model.calls.opener = nil
    model.calls.reset(api: core, me: model.me.map { "mem_\($0.id)" } ?? "mem_1")
    _ = try? await model.calls.join("call_7")
    var sources: [SmokeShareSource] = []
    CallSharePicker.pickScreen = { model in
        let source = SmokeShareSource()
        sources.append(source)
        Task { await CallSharePicker.start(.screen, title: "Display 1", source: source, model: model) }
    }
    CallSharePicker.pickCamera = { model in
        let source = SmokeShareSource()
        sources.append(source)
        Task { await CallSharePicker.start(.camera, title: "FaceTime HD Camera", source: source, model: model) }
    }

    var opened = PaneOpened(id: "pane_50", extension: "", machine: "mac-m4", state: "open", title: "Call in #board-eng")
    opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
    let pane = PaneSession(opened, request: .call("call_7", machine: "mac-m4"), link: nil)
    guard let feed = pane.call else {
        check("share: a call pane's session has its feed", false)
        return
    }
    feed.stage(events, since: Date().addingTimeInterval(-372))
    feed.stageFrame(1, smokeScreen(1600, 1000))
    feed.stageFrame(2, smokeFace(640, 360))

    let wide = NSRect(x: -9000, y: 100, width: 980, height: 680), narrow = NSRect(x: -9000, y: 100, width: 440, height: 760)
    let window = SmokeWindow(contentRect: wide, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("share-smoke")
    window.isReleasedWhenClosed = false
    defer { window.orderOut(nil) }
    func show(focused: Bool = true, in rect: NSRect = wide) async {
        window.contentView = NSHostingView(rootView: PaneView(pane: pane)
            .environment(\.paneLeave, {})
            .environment(\.panelFocused, focused)
            .environment(model)
            .background(Color(nsColor: .windowBackgroundColor))
            .lookScheme())
        window.setFrame(rect, display: true)
        window.orderFrontRegardless()
        window.makeKey()
        await settle(1.2)
    }
    func keys(_ specs: String...) async {
        for s in specs { await press(s, window: window, gap: 0.15) }
        await settle(0.4)
    }
    func shots(_ name: String) async {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let kept = UserDefaults.standard.string(forKey: Look.key)
        defer {
            UserDefaults.standard.set(kept, forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = nil
        }
        for (look, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            UserDefaults.standard.set(look == "light" ? "day" : "night", forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = NSAppearance(named: appearance)
            await settle(0.8)
            guard let image = capture(window) else { continue }
            let url = URL(fileURLWithPath: dir).appending(path: "mac-share-\(name)-\(look).png")
            try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
            print("shot:", url.path)
        }
    }

    await show()
    check("share: staged, Ana's two shares are on the stage, the newest large",
          feed.room.shares.map(\.id) == ["share_1", "share_2"] && feed.stageShare?.id == "share_2" && feed.frames.count == 2,
          "shares \(feed.room.shares.map(\.id)), large \(feed.stageShare?.id ?? "none"), pictures \(feed.frames.count)")
    await keys("]")
    let next = feed.stageShare?.id
    await keys("]")
    check("share: ] puts the next share on the stage, round to the first", next == "share_1" && feed.stageShare?.id == "share_2",
          "] → \(next ?? "none"), ] → \(feed.stageShare?.id ?? "none")")
    await keys("]")
    await shots("wide")

    await keys("s")
    await settle(0.6)
    let screen = model.calls.myShares.map(\.kind)
    await keys("c")
    await settle(0.6)
    let both = model.calls.myShares.map(\.kind)
    check("share: S shares your screen and C your camera, each yours and in the pill",
          screen == [.screen] && both == [.screen, .camera] && sources.count == 2 && sources.allSatisfy(\.started),
          "S → \(screen), C → \(both), sources \(sources.count) started \(sources.map(\.started))")
    let started = await core.log
    check("share: core hears each (StartCallShare)", started == ["start screen Display 1", "start camera FaceTime HD Camera"], "\(started)")
    // your screen is on your stage as a card (a picture of itself would hold the call inside it), with the faces
    feed.stage([["kind": "share", "id": model.calls.myShares[0].id, "no": Int(model.calls.myShares[0].no), "handle": me,
                 "share": "screen", "title": "Display 1", "on": true]])
    await show(in: narrow)
    await shots("narrow")

    await show(focused: false)
    await keys("shift+s")
    check("share: another panel with the focus, ⇧S isn't the call's", model.calls.myShares.count == 2, "\(model.calls.myShares.count) shared")

    await show()
    await keys("shift+s")
    await settle(0.4)
    let stopped = await core.log.filter { $0.hasPrefix("stop") }
    check("share: ⇧S stops everything of yours at once, its sources too, and core hears each (StopCallShare)",
          model.calls.myShares.isEmpty && sources.allSatisfy(\.stopped) && stopped.count == 2,
          "shared \(model.calls.myShares.count), stopped \(sources.map(\.stopped)), core \(stopped)")
    pane.close()
}

/// A share's source for the checks: one stand-in picture as it starts, then nothing; never the screen or the camera.
@MainActor final class SmokeShareSource: CallShareSource {
    private(set) var started = false
    private(set) var stopped = false

    func start(_ frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void) {
        started = true
        if let picture = CallShareJPEG.encode(smokeScreen(320, 200), most: CallShareJPEG.mostScreen) { frame(picture) }
    }

    func stop() { stopped = true }
}

/// a stand-in screen: an editor's dark page, lines of code, one in red
@MainActor func smokeScreen(_ w: Int, _ h: Int) -> CGImage {
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                        bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue)!
    ctx.setFillColor(CGColor(red: 0.12, green: 0.13, blue: 0.16, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    ctx.setFillColor(CGColor(red: 0.18, green: 0.19, blue: 0.23, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: w / 6, height: h))
    let line = max(4, h / 40)
    for i in 0..<(h / (line * 2) - 2) {
        let width = w / 8 + (i * 137) % (w / 2)
        ctx.setFillColor(i == 11 ? CGColor(red: 0.9, green: 0.3, blue: 0.3, alpha: 0.9)
                                 : CGColor(red: 0.55 + Double(i % 3) * 0.1, green: 0.7, blue: 0.9 - Double(i % 4) * 0.1, alpha: 0.75))
        ctx.fill(CGRect(x: w / 5 + (i % 5) * line * 2, y: h - (i + 2) * line * 2, width: width, height: line))
    }
    return ctx.makeImage()!
}

/// a stand-in camera: a soft face-shaped circle on a warm wall
@MainActor func smokeFace(_ w: Int, _ h: Int) -> CGImage {
    let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                        bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue)!
    ctx.setFillColor(CGColor(red: 0.78, green: 0.66, blue: 0.55, alpha: 1))
    ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
    ctx.setFillColor(CGColor(red: 0.35, green: 0.3, blue: 0.32, alpha: 1))
    ctx.fillEllipse(in: CGRect(x: w / 2 - h / 3, y: -h / 4, width: h * 2 / 3, height: h / 2))
    ctx.setFillColor(CGColor(red: 0.93, green: 0.78, blue: 0.66, alpha: 1))
    ctx.fillEllipse(in: CGRect(x: w / 2 - h / 6, y: h / 5, width: h / 3, height: h * 2 / 5))
    return ctx.makeImage()!
}

/// Core's CallService for the share checks: one live call, `call_7`, that shares.
actor SmokeShareCalls: CallsAPI {
    private(set) var log: [String] = []
    private var call = CallState(id: "call_7", thread: 7, machine: "mac-m4", post: 812)
    private var count = 0

    func start(thread: Int, agents: [String], machine: String?) async throws -> CallState { call }
    func join(_ id: String) async throws -> CallState { call }
    func leave(_ id: String) async throws -> CallState { call }
    func update(_ id: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState { call }
    func invite(_ id: String, agents: [String], force: Bool) async throws -> CallState { call }
    func show(_ id: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int { 1 }
    func end(_ id: String) async throws -> CallState { call }
    func get(_ id: String) async throws -> CallState { call }
    func list(thread: Int?, live: Bool?) async throws -> [CallState] { [call] }

    func startShare(_ id: String, kind: CallShare.Kind, title: String, pane: String?) async throws -> CallShare {
        log.append("start \(kind.rawValue) \(title)")
        count += 1
        return CallShare(id: "share_\(10 + count)", no: UInt16(10 + count), member: "mem_1", kind: kind, title: title, pane: pane)
    }

    func stopShare(_ id: String, share: String) async throws -> CallState {
        log.append("stop \(share)")
        return call
    }
}
