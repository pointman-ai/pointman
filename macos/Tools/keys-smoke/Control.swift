import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Remote control in the apps (EXT-60; James, thread 649 [18194]; the design, [18195], [18207]). A screen pane on "air"
// from a hub of the smoke's own, its picture staged (no node, no frames), its grant signed by a stand-in (no Keychain
// here) and posted to a stand-in core, its inputs going to a stand-in stream: nothing reaches a node, and no event goes
// to this Mac. ⌃⌘R signs and posts the grant; the node's `controlled` turns it on and the picture takes the keys; a key,
// ⌘K (never the app's jump), a click and a drag go to air, the drag's moves at most 30 a second; ⌃⌘R gives the keys
// back, Esc twice too, each posting a stop; the extension's note shows when it can't start; and core's
// `pane.controlled` for this Mac shows the banner, whose Stop ends the grant, and for another Mac shows nothing.
// `KEYS_SMOKE_ONLY=control` runs just these; with KEYS_SMOKE_SHOTS set, the window with Control on goes there as
// mac-control-on-day and -night, Control refused as mac-control-refused-day, and the banner as mac-controlled-banner.

/// The panes' stream as the hub sends on it: what went, for the checks to read.
final class ControlSocket: CoreSocket {
    let sent = Locked<[Frame]>([])
    func send(_ frame: Frame) { sent.withLock { $0.append(frame) } }
    func receive() async throws -> Frame {
        while true { try await Task.sleep(for: .seconds(3600)) }
    }
    func close() {}

    /// the input events sent so far, as the node reads them (paneEvent)
    var inputs: [[String: Any]] { sent.withLock { $0 }.compactMap(paneEvent) }
}

/// The node's `controlled` for air's screen pane: held for the next hour by James's MacBook Pro, or by nobody, and why.
func controlled(holding: Bool, reason: String? = nil) -> Frame {
    let said = holding
        ? Components.Schemas.PaneCtlFrameControlled(by: .init(device: .init(id: "dev_3", name: "James's MacBook Pro"), person: .init(id: "mem_1", name: "james")),
                                                    until: Date().addingTimeInterval(3600))
        : Components.Schemas.PaneCtlFrameControlled(reason: reason)
    return Frame(paneCtl: .init(controlled: said, pane: .init("pane_31")))
}

/// A desktop to stand in for air's screen: a wallpaper, a menu bar and a window with some text.
@MainActor func standInDesktop(width: Int = 1440, height: Int = 900) -> CGImage? {
    let image = NSImage(size: NSSize(width: width, height: height), flipped: true) { r in
        NSGradient(starting: NSColor(red: 0.16, green: 0.30, blue: 0.55, alpha: 1), ending: NSColor(red: 0.55, green: 0.33, blue: 0.62, alpha: 1))?
            .draw(in: r, angle: 60)
        NSColor(white: 1, alpha: 0.78).setFill()
        NSRect(x: 0, y: 0, width: r.width, height: 26).fill()
        let menu: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 14, weight: .semibold), .foregroundColor: NSColor.black]
        ("  Finder     File     Edit     View     Go     Window     Help" as NSString).draw(at: NSPoint(x: 8, y: 4), withAttributes: menu)
        let win = NSRect(x: 220, y: 140, width: 900, height: 560)
        NSColor(white: 0.97, alpha: 1).setFill()
        NSBezierPath(roundedRect: win, xRadius: 12, yRadius: 12).fill()
        NSColor(white: 0.88, alpha: 1).setFill()
        NSBezierPath(roundedRect: NSRect(x: win.minX, y: win.minY, width: win.width, height: 44), xRadius: 12, yRadius: 12).fill()
        for (i, c) in [NSColor.systemRed, .systemYellow, .systemGreen].enumerated() {
            c.setFill()
            NSBezierPath(ovalIn: NSRect(x: win.minX + 18 + CGFloat(i) * 22, y: win.minY + 15, width: 14, height: 14)).fill()
        }
        let title: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 15, weight: .semibold), .foregroundColor: NSColor.darkGray]
        ("notes.md — air" as NSString).draw(at: NSPoint(x: win.midX - 50, y: win.minY + 13), withAttributes: title)
        let body: [NSAttributedString.Key: Any] = [.font: NSFont.monospacedSystemFont(ofSize: 18, weight: .regular), .foregroundColor: NSColor.black]
        let lines = ["# Release 34", "", "- remote control from the apps", "- Control on a screen pane: ⌃⌘R", "- Esc twice gives the keys back",
                     "- a banner on the Mac being controlled"]
        for (i, line) in lines.enumerated() {
            (line as NSString).draw(at: NSPoint(x: win.minX + 36, y: win.minY + 76 + CGFloat(i) * 32), withAttributes: body)
        }
        return true
    }
    return image.cgImage(forProposedRect: nil, context: nil, hints: nil)
}

/// The control surface in a window, while one's there.
@MainActor func controlSurface(_ view: NSView?) -> RemoteCaptureView? {
    guard let view else { return nil }
    if let s = view as? RemoteCaptureView { return s }
    for sub in view.subviews { if let s = controlSurface(sub) { return s } }
    return nil
}

@MainActor func controlChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("control: an API", false); return }
    // the grant signed by a stand-in and posted to a stand-in core: what went, in order
    let posted = Locked<[(pane: String, payload: String?)]>([])
    let kept = (PaneControl.canSign, PaneControl.sign, PaneControl.post)
    PaneControl.canSign = { true }
    PaneControl.sign = { SignedRequest(device: "SMOK-E000-0000-0000", payload: $0, signature: "c2lnbmVk") }
    PaneControl.post = { _, pane, signed in posted.withLock { $0.append((pane, signed?.payload)) } }
    defer { (PaneControl.canSign, PaneControl.sign, PaneControl.post) = kept }
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { _, path, _ in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))

    // a screen pane on air, from a hub of the smoke's own, in a panel beside the thread with its strip on top
    let socket = ControlSocket()
    let keptHub = model.paneHubFor, keptConfig = model.config
    model.paneHubFor = (model.api?.token ?? "", PaneHub(connect: { socket }, open: { r in
        PaneOpened(id: "pane_31", extension: r.ext, open: r.open, machine: "air", state: "open", format: .video, title: "Screen",
                   video: VideoKey(raw: Data(repeating: 7, count: 32), machine: "air"))
    }))
    model.config = AppConfig(values: [AppConfig.barKey: .string("always")])
    defer {
        model.paneHubFor = keptHub
        model.config = keptConfig
    }
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    for p in nav.panels.tree.leaves.dropFirst() { nav.panels.close(p.id) }
    nav.show(thread: 100)
    await settle(0.4)
    let content = PanelContent(kind: .pane, pane: .ext("screen", open: "live", target: .object([:])))
    nav.panels.split(.h, content: content)
    let panel = nav.panels.focused
    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async {
        for _ in 0..<Int(seconds * 10) where !done() { await settle(0.1) }
    }
    var shown: PaneSession? { model.shownPane(nav.panels.tree.leaves.first { $0.id == panel }) }
    await until(4) { shown != nil }
    // the node's opened: the screen extension's open said it takes control (EXT-156 §4)
    shown?.receive(Frame(paneCtl: .init(opened: .init(control: true, format: "PANE_FORMAT_VIDEO", title: "Screen"), pane: .init("pane_31"))))
    guard let pane = shown, let control = pane.control, let feed = pane.video, let picture = standInDesktop() else {
        check("control: the screen pane opens, with its Control", false, "pane \(shown?.id ?? "none")")
        return
    }
    window.inSight = true
    feed.stage(picture)
    window.makeFirstResponder(nil)
    await settle(0.8)
    // (the switch itself is seen in the shots: SwiftUI builds no accessibility tree here without a client)
    let offered = model.shownPane(nav.panels.tree.leaves.first { $0.id == panel })?.control != nil
    check("control: a screen pane on air offers Control, off, and nothing takes the keys",
          !control.on && offered && controlSurface(window.contentView) == nil, "on \(control.on), offered \(offered)")

    // ⌃⌘R: a grant for an hour, signed for this pane and posted
    await press("ctrl+cmd+r", window: window)
    await until(2) { !posted.withLock { $0 }.isEmpty }
    let grant = posted.withLock { $0.first }
    let fields = grant?.payload.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] } ?? [:]
    let ts = (fields["ts"] as? Int) ?? 0, untilAt = (fields["until"] as? Int) ?? 0
    check("⌃⌘R signs a grant for an hour and posts it to the pane's control",
          grant?.pane == "pane_31" && fields["op"] as? String == "pane.control" && fields["extension"] as? String == "screen"
          && fields["pane"] as? String == "pane_31" && fields["machine"] as? String == "air" && fields["ws"] as? String == "ws_1"
          && untilAt - ts == 3600 && control.asking && !control.on,
          "\(grant?.pane ?? "nothing"): \(grant?.payload ?? "")")
    check("…and nothing goes to air before the node says it holds it", socket.inputs.isEmpty, "\(socket.inputs)")

    // the node holds it: on, and the picture takes the keys
    model.paneHub?.take(controlled(holding: true))
    await settle(0.6)
    let surface = controlSurface(window.contentView)
    check("the node's `controlled` turns it on: the picture has the keys", control.on && surface != nil && window.firstResponder === surface,
          "on \(control.on), surface \(surface != nil), first responder \(String(describing: window.firstResponder))")
    await projectShoot("mac-control-on", window)
    let surfaceNow = controlSurface(window.contentView)
    window.makeFirstResponder(surfaceNow)

    // keys: a, ⇧G, and ⌘K, which is air's now and not the app's jump
    await press("a", "shift+g", "cmd+k", window: window)
    await settle(0.3)
    let keys = socket.inputs.filter { $0["kind"] as? String == "key" }
        .map { "\($0["code"] ?? "?") \($0["phase"] ?? "?") \(($0["mods"] as? [String] ?? []).joined(separator: "+"))" }
    check("keys go to air with their modifiers, ⌘K too, and the app's jump stays shut",
          Array(keys.prefix(5)) == ["0 down ", "0 up ", "5 down shift", "5 up shift", "40 down cmd"] && window.attachedSheet == nil,
          "\(keys)")

    // a click on the picture's middle, then a drag across it
    guard let surface = surfaceNow ?? surface else { return }
    let mid = surface.convert(NSPoint(x: surface.bounds.midX, y: surface.bounds.midY), to: nil)
    func mouse(_ type: NSEvent.EventType, _ p: NSPoint, clicks: Int = 1) -> NSEvent? {
        NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                           windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: clicks, pressure: 1)
    }
    let before = socket.inputs.count
    for e in [mouse(.leftMouseDown, mid), mouse(.leftMouseUp, mid)].compactMap({ $0 }) { NSApp.postEvent(e, atStart: false) }
    await settle(0.4)
    let clicks = socket.inputs.dropFirst(before).filter { $0["kind"] as? String == "pointer" }
    let at = clicks.first.map { ((($0["x"] as? Double) ?? -1), (($0["y"] as? Double) ?? -1)) }
    check("a click on the picture's middle goes to air at x 0.5, y 0.5",
          clicks.map { $0["phase"] as? String ?? "" } == ["down", "up"] && at.map { abs($0.0 - 0.5) < 0.01 && abs($0.1 - 0.5) < 0.01 } == true,
          "\(clicks)")

    // a drag of 60 steps over a second: moves at most 30 a second
    let dragStart = socket.inputs.count
    let left = surface.convert(NSPoint(x: surface.bounds.minX + 40, y: surface.bounds.midY), to: nil)
    if let down = mouse(.leftMouseDown, left) { NSApp.postEvent(down, atStart: false) }
    let started = Date()
    for i in 0..<60 {
        if let e = mouse(.leftMouseDragged, NSPoint(x: left.x + CGFloat(i * 8), y: left.y)) { NSApp.postEvent(e, atStart: false) }
        await settle(1.0 / 60)
    }
    if let up = mouse(.leftMouseUp, NSPoint(x: left.x + 480, y: left.y)) { NSApp.postEvent(up, atStart: false) }
    await settle(0.3)
    let took = Date().timeIntervalSince(started)
    let drag = socket.inputs.dropFirst(dragStart)
    let moves = drag.filter { $0["phase"] as? String == "move" }.count
    check("a drag goes down, moves, up, its moves at most 30 a second",
          drag.first?["phase"] as? String == "down" && drag.last?["phase"] as? String == "up" && moves >= 10
          && Double(moves) <= 30 * took + 2, "\(moves) moves in \(String(format: "%.2f", took)) s")

    // ⌃⌘R gives the keys back: off at once, a stop posted, the keys the app's again
    let sentBefore = socket.inputs.count
    await press("ctrl+cmd+r", window: window)
    await until(2) { posted.withLock { $0.count } >= 2 }
    let stop = posted.withLock { $0.last }
    check("⌃⌘R gives the keys back: off, a stop posted, the keys the app's again, and its R never went to air",
          !control.on && stop?.pane == "pane_31" && stop?.payload == nil && controlSurface(window.contentView) == nil
          && !socket.inputs.dropFirst(sentBefore).contains { $0["code"] as? Int == 15 },
          "on \(control.on), last post \(stop?.pane ?? "none") \(stop?.payload ?? "null")")

    // Esc twice gives them back too
    await press("ctrl+cmd+r", window: window)
    await until(2) { posted.withLock { $0.count } >= 3 }
    model.paneHub?.take(controlled(holding: true))
    await settle(0.5)
    let wasOn = control.on
    await press("escape", "escape", window: window, gap: 0.1)
    await until(2) { posted.withLock { $0.count } >= 4 }
    check("Esc twice gives them back too (the first Esc still went to air)",
          wasOn && !control.on && posted.withLock { $0.last?.payload } == nil
          && socket.inputs.filter { $0["code"] as? Int == 53 }.count == 2,
          "was on \(wasOn), on \(control.on), Escs sent \(socket.inputs.filter { $0["code"] as? Int == 53 }.count)")

    // the extension can't: off, and its note shows
    await press("ctrl+cmd+r", window: window)
    await until(2) { posted.withLock { $0.count } >= 5 }
    let note = "Pointman's node needs Accessibility to control this Mac: System Settings › Privacy & Security › Accessibility"
    model.paneHub?.take(controlled(holding: false, reason: note))
    await settle(0.6)
    check("when control can't start, the pane says why, naming the setting (mac-control-refused shows it)",
          !control.on && !control.asking && control.problem == note, control.problem ?? "no problem shown")
    await projectShoot("mac-control-refused", window)

    // the banner: core's pane.controlled for this Mac shows it, another Mac's doesn't, Stop ends it
    let here = ControlledHere.shared, banner = ControlledBanner.shared
    let keptMachine = here.machine, keptArea = banner.area
    here.machine = { "smoke-mac" }
    banner.area = { NSRect(x: -9000, y: 2000, width: 1440, height: 875) }      // off every screen
    defer {
        here.machine = keptMachine
        banner.area = keptArea
    }
    banner.start(model: { model })
    func event(_ machine: String, until: Double?) -> BoardEvent? {   // pane.controlled, as ListEvents sends it (TYPES-11)
        var control: [String: Any] = ["machine": ["name": machine], "extension": ["id": "screen"], "pane": ["id": "pane_31"],
                                      "by": TypedJSON.id("mem", 9), "device": ["name": "James's iPad"]]
        if let until { control["until"] = ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: until)) }
        return TypedJSON.event("c1", "pane.controlled", control, linked: ["members": [TypedJSON.james]])
    }
    if let other = event("mac-m4", until: Date().timeIntervalSince1970 + 3600) { model.apply([other]) }
    await settle(0.4)
    let quiet = banner.shown == nil && here.grants.isEmpty
    if let mine = event("smoke-mac", until: Date().timeIntervalSince1970 + 3600) { model.apply([mine]) }
    await settle(0.6)
    let bannerShown = banner.shown
    let words = here.grants.first.map { ControlledHere.words($0, name: "James") }
    check("core's pane.controlled shows the banner on the Mac it names, and not on another",
          quiet && bannerShown != nil && words == "James is controlling this Mac from James's iPad"
          && bannerShown?.level == .statusBar && bannerShown?.isKeyWindow == false,
          "another's \(quiet ? "quiet" : "shown"), this one's \(bannerShown != nil ? "shown" : "not shown"): \(words ?? "")")
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let bannerShown, let image = capture(bannerShown),
       let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent("mac-controlled-banner.png") as CFURL,
                                                  "public.png" as CFString, 1, nil) {
        CGImageDestinationAddImage(dest, image, nil)
        CGImageDestinationFinalize(dest)
    }
    let postsBefore = posted.withLock { $0.count }
    // a click on Stop, at the strip's right end, as the person would: from the right edge in until one takes
    if let shown = banner.shown {
        let size = shown.frame.size
        for x in stride(from: size.width - 14, to: size.width - 120, by: -10) where posted.withLock({ $0.count }) == postsBefore {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                if let e = NSEvent.mouseEvent(with: type, location: NSPoint(x: x, y: size.height / 2), modifierFlags: [],
                                              timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: shown.windowNumber,
                                              context: nil, eventNumber: 0, clickCount: 1, pressure: 1) { shown.sendEvent(e) }
            }
            await settle(0.3)
        }
    }
    await until(2) { banner.shown == nil }
    let stopped = posted.withLock { $0.count > postsBefore ? $0.last : nil }
    check("the banner's Stop ends the grant at once, and the banner goes",
          stopped?.pane == "pane_31" && stopped?.payload == nil && banner.shown == nil && here.grants.isEmpty,
          "posted \(stopped?.pane ?? "nothing"), banner \(banner.shown == nil ? "gone" : "still there")")
    if let ended = event("smoke-mac", until: nil) { model.apply([ended]) }

    nav.panels.close(panel)
    await settle(0.3)
}
