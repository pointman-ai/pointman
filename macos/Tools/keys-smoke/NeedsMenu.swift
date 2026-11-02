import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// Mark Complete and Dismiss in the Mac's Needs you (MB-616; James, thread 649 [18966]: "the "needs you" ones - right
// click > dismiss / mark complete"): a row's right-click menu has both (a record's own button first; a blocked record's
// says it can't be dismissed yet when core has no dismiss), and ⌘↩ and ⌘⌫ on the selected row do them. The row goes at
// once with an Undo toast, the selection on to the next, and the call goes after the toast: done with its reason for a
// post, seen for a done record, dismiss for any other, each with the version shown. Its own window, model and stand-in
// core. `KEYS_SMOKE_ONLY=needsmenu` runs just these; with KEYS_SMOKE_SHOTS set, the menu on a row and the toast, by day
// and by night, as needsmenu-*.png.

/// The stand-in core for these checks: Needs you's records, and each act asked of it with its body.
enum NeedsMenuCore {
    /// "POST /v1/workspaces/ws_1/needsYou:clear {"post":{"id":"post_9101"},"reason":"REASON_COMPLETE"}" (the typed calls)
    static let acts = Locked<[String]>([])
    /// false: a core before release 45, which answers a dismiss as a route it hasn't got
    static let dismissRoute = Locked(true)

    static func answer(_ method: String, _ path: String, _ body: String) -> (Int, String) {
        if path.hasSuffix("/me") {
            return (200, #"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
        }
        if method == "POST", path.hasSuffix("/needsYou:clear") || path.hasSuffix("/needRecords:acknowledge") || path.hasSuffix("/needRecords:dismiss") {
            if path.hasSuffix(":dismiss"), !dismissRoute.withLock({ $0 }) {
                return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
            }
            acts.withLock { $0.append("\(method) \(path) \(body)".trimmingCharacters(in: .whitespaces)) }
            return (200, "{}")
        }
        // the lists are the model's as set here: a GET of them fails, so the screen keeps what it has
        return (503, #"{"error": {"code": "unavailable", "message": "core is resting"}}"#)
    }
}

/// Core's answers from NeedsMenuCore, each request's body as one line, its keys sorted.
private struct NeedsMenuTransport: ClientTransport {
    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body, let data = try? await Data(collecting: body, upTo: 1 << 16),
           let value = try? JSONSerialization.jsonObject(with: data),
           let sorted = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) {
            sent = String(decoding: sorted, as: UTF8.self)
        }
        let (status, text) = NeedsMenuCore.answer(request.method.rawValue, baseURL.path + (request.path ?? ""), sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(text))
    }
}

/// A flag the list's `asked` binding reads: its keys, once it's on screen.
@MainActor private final class Asked { var on = true }

/// A row's right-click menu as it opens: its items, and its window as the window server draws it (nil when it can't
/// be found). The menu is closed again at once.
@MainActor struct OpenedMenu {
    let items: [(title: String, enabled: Bool)]
    let image: CGImage?
    /// where it opened, in screen points (for the composite)
    let bounds: CGRect
    let menu: NSMenu?
}

/// What the observer and timers see of the menu while it tracks (their closures are @Sendable: no captured vars).
@MainActor private final class SeenMenu {
    var menu: NSMenu?
    var image: CGImage?
    var bounds = CGRect.zero
}

/// A right-click on `row` of `table`: the menu SwiftUI opens for it, read and drawn while it tracks, then closed.
@MainActor func rightClick(_ table: NSTableView, row: Int, window: NSWindow) async -> OpenedMenu {
    let r = table.rect(ofRow: row)
    let at = table.convert(NSPoint(x: r.minX + 60, y: r.midY), to: nil)
    let seen = SeenMenu()
    let began = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: nil) { note in
        MainActor.assumeIsolated {
            guard seen.menu == nil, let menu = note.object as? NSMenu, menu.supermenu == nil else { return }
            seen.menu = menu
            // once it's drawn: the window server's picture of it, then closed
            let later = Timer(timeInterval: 0.45, repeats: false) { _ in
                MainActor.assumeIsolated {
                    if let w = menuWindow() { seen.image = w.image; seen.bounds = w.bounds }
                    menu.cancelTracking()
                }
            }
            RunLoop.main.add(later, forMode: .eventTracking)
            RunLoop.main.add(Timer(timeInterval: 3, repeats: false) { _ in MainActor.assumeIsolated { menu.cancelTracking() } },
                             forMode: .eventTracking)                   // never left open
        }
    }
    defer { NotificationCenter.default.removeObserver(began) }
    for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] {
        if let e = NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                      windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) {
            NSApp.postEvent(e, atStart: false)
        }
    }
    for _ in 0..<20 where seen.menu == nil || (seen.image == nil && seen.bounds == .zero) { await settle(0.15) }
    await settle(0.3)
    let items = (seen.menu?.items ?? []).map { (title: $0.isSeparatorItem ? "—" : $0.title, enabled: $0.isEnabled) }
    return OpenedMenu(items: items, image: seen.image, bounds: seen.bounds, menu: seen.menu)
}

/// This app's open menu's window (the pop-up menu's level), as the window server draws it, and where it is.
@MainActor func menuWindow() -> (image: CGImage, bounds: CGRect)? {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
    let pid = ProcessInfo.processInfo.processIdentifier
    guard let info = list.first(where: { ($0[kCGWindowOwnerPID as String] as? Int32) == pid
                                         && ($0[kCGWindowLayer as String] as? Int) ?? 0 >= Int(CGWindowLevelForKey(.popUpMenuWindow)) }),
          let number = info[kCGWindowNumber as String] as? UInt32,
          let b = info[kCGWindowBounds as String] as? [String: CGFloat] else { return nil }
    typealias Create = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
    guard let sym = dlsym(dlopen(nil, RTLD_NOW), "CGWindowListCreateImage"),
          let image = unsafeBitCast(sym, to: Create.self)(.null, 1 << 3, number, 1 | 8)?.takeRetainedValue() else { return nil }
    return (image, CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0))
}

/// The window's picture with the menu's laid over it where the right-click was (its top left there), as it looks on a
/// screen: the window is off-screen, so the menu opened on the screen beside it.
@MainActor func withMenu(_ base: CGImage, _ menu: OpenedMenu, at point: NSPoint, in window: NSWindow) -> CGImage? {
    guard let shown = menu.image, menu.bounds.width > 0 else { return nil }
    let scale = CGFloat(base.width) / window.frame.width
    let w = menu.bounds.width * scale, h = menu.bounds.height * scale
    guard let ctx = CGContext(data: nil, width: base.width, height: base.height, bitsPerComponent: 8, bytesPerRow: 0,
                              space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return nil }
    ctx.draw(base, in: CGRect(x: 0, y: 0, width: base.width, height: base.height))
    ctx.draw(shown, in: CGRect(x: point.x * scale, y: point.y * scale - h, width: w, height: h))
    return ctx.makeImage()
}

@MainActor func saveShot(_ image: CGImage?, _ name: String) {
    guard let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"], let image,
          let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: shots).appendingPathComponent("\(name).png") as CFURL,
                                                     "public.png" as CFString, 1, nil) else { return }
    CGImageDestinationAddImage(dest, image, nil)
    CGImageDestinationFinalize(dest)
}

@MainActor func needsMenuChecks(model main: AppModel) async {
    NeedsMenuCore.acts.withLock { $0 = [] }
    NeedsMenuCore.dismissRoute.withLock { $0 = true }
    let api = API(baseURL: URL(string: "https://needsmenu-smoke.example")!, token: "keys-smoke-needsmenu")
    BoardV1.answer(api, with: NeedsMenuTransport())
    let model = AppModel(api: api)
    model.me = main.me
    model.members = main.members
    model.channels = main.channels
    model.needsUndoFor = .milliseconds(700)
    _ = try? await model.workspaceID(BoardV1(api))
    let now = Date().timeIntervalSince1970
    func post(_ id: Int, _ kind: String, _ who: [String: Any], _ body: String, ago: Double, title: String) -> NeedsYouItem {
        let m = decode(Message.self, ["id": id, "channel_id": 3, "thread_id": 649, "author": who, "body": body, "kind": "message",
                                      "meta": [:], "created_at": now - ago, "deleted": false, "reply_count": 0, "attachments": [],
                                      "attachment_count": 0, "reactions": [], "mentions": ["james"]])
        return NeedsYouItem(kind: kind, message: m, thread: ThreadRef(id: 649, title: title),
                            channel: ChannelBrief(id: 3, name: "board-eng", kind: "channel"))
    }
    let asked = post(9101, "question", member(5, "configurate", "Configurate"), "@james Keep the old sidebar order, or the new one?",
                     ago: 60, title: "UI/UX")
    let later = post(9102, "request", member(6, "shipwright", "Shipwright"), "@james Release 45 is ready: can I ship it tonight?",
                     ago: 200, title: "Release 45")
    let blocked = NeedRecord(id: "mac-m4/terminals/term_42/id/apply", state: "blocked", kind: "permission", app: "terraform",
                             title: "terraform apply", msg: "Apply 3 to add, 1 to change?", progress: 60,
                             action: NeedAction(label: "Open the terminal", open: "pointman://terminal/term_42"), version: 7,
                             updatedAt: now - 30)
    let built = NeedRecord(id: "mac-m4/health/build", state: "done", app: "cargo", title: "cargo build --release",
                           msg: "built in 3 min", version: 4, updatedAt: now - 120)
    model.keepNeedsYou([asked, later])
    model.keepNeedsRecords([blocked, built])
    let nav = Navigator()
    let ask = Asked()
    let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 300, width: 560, height: 620),
                             styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    // on the theme's sky, as its panel puts it (PanelsView): bare, the shots showed the system's list background
    window.contentView = NSHostingView(rootView: NeedsYouListView(asked: Binding(get: { ask.on }, set: { ask.on = $0 }))
        .paneBackdrop(.sky)
        .overlay(alignment: .bottom) { NeedsUndoToast() }
        .animation(.smooth, value: model.needsPending)
        .environment(model).environment(nav).lookScheme())
    window.orderFrontRegardless()
    window.makeKey()
    await settle(2.0)
    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    var table: NSTableView? { all(window.contentView!).compactMap { $0 as? NSTableView }.first }
    func acts() -> [String] { NeedsMenuCore.acts.withLock { $0 } }
    var shown: [String] { model.shownNeeds(NeedsEntry.merge(posts: model.needsYouCache ?? [], records: model.needsRecords)).map(\.id) }
    func said() -> String {
        "rows \(shown), pending \(model.needsPending.map { "\($0.act) \($0.target)" }), notice \(model.notice ?? "-"), acts \(acts())"
    }
    /// keys into the list until the selected row is `id` (j from the top)
    @MainActor func select(_ id: String) async {
        let ids = shown
        guard let i = ids.firstIndex(of: id), let table else { return }
        table.selectRowIndexes([i], byExtendingSelection: false)
        window.makeFirstResponder(table)
        await press("k", "j", window: window, gap: 0.3)                    // the list's own move, so its selection is SwiftUI's
        if i == 0 { await press("k", window: window, gap: 0.3) }
        await settle(0.3)
    }
    @MainActor func until(_ done: () -> Bool) async { for _ in 0..<30 where !done() { await settle(0.15) } }

    // the rows, newest first: the blocked terminal, the question, the done build, the request
    check("needsmenu: Needs you's rows, records and posts newest first",
          shown == ["record:\(blocked.id)", "post_9101", "record:\(built.id)", "post_9102"] && table?.numberOfRows == 4,
          "\(said()), table rows \(table?.numberOfRows ?? -1)")

    // 1. a post's right-click: Mark Complete and Dismiss; a record's: its button, then the two
    let theme = UserDefaults.standard.string(forKey: Look.key)
    var postMenu: OpenedMenu?
    for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
        UserDefaults.standard.set(look, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = NSAppearance(named: named)
        await settle(0.9)
        guard let table else { break }
        let base = capture(window)
        let r = table.rect(ofRow: 1)
        let opened = await rightClick(table, row: 1, window: window)
        postMenu = postMenu ?? opened
        if let base { saveShot(withMenu(base, opened, at: table.convert(NSPoint(x: r.minX + 60, y: r.midY), to: nil), in: window), "needsmenu-row-menu-\(look)") }
    }
    UserDefaults.standard.set(theme, forKey: Look.key)
    ActiveLook.shared.reload()
    window.appearance = nil
    await settle(0.4)
    check("a post's right-click: Mark Complete and Dismiss",
          postMenu?.items.map { $0.title } == ["Mark Complete", "Dismiss"] && postMenu?.items.allSatisfy { $0.enabled } == true,
          "items \(postMenu?.items.map { "\($0.title)\($0.enabled ? "" : " (off)")" } ?? []), drawn \(postMenu?.image != nil)")
    var recordMenu: OpenedMenu?
    if let t = table { recordMenu = await rightClick(t, row: 0, window: window) }
    check("a record's right-click: its button, then Mark Complete and Dismiss",
          // then, past a divider, what it names (MB-660): its machine. Its button isn't one of them
          recordMenu?.items.map { $0.title } == ["Open the terminal", "—", "Mark Complete", "Dismiss", "—", "Open mac-m4"],
          "items \(recordMenu?.items.map { $0.title } ?? [])")

    // 2. ⌘↩ on the selected question: it goes at once with Undo, the selection on to the next, then done {complete}
    await select("post_9101")
    let picked = table?.selectedRow ?? -1
    await press("cmd+enter", window: window, gap: 0.2)
    let goneAtOnce = !shown.contains("post_9101") && model.needsPending.last?.act == .complete && model.needsPending.last?.undoable == true
    let next = table?.selectedRow ?? -1
    await until { !acts().isEmpty && model.needsPending.isEmpty }
    check("⌘↩ marks the selected one complete: off at once with Undo, the selection on to the next, then done {complete}",
          picked == 1 && goneAtOnce && next == 1 && acts() == [#"POST \#(TypedJSON.path("/needsYou:clear")) {"post":{"id":"post_9101"},"reason":"REASON_COMPLETE"}"#]
          && model.needsYou == 3,
          "selected \(picked) → \(next), at once \(goneAtOnce), badge \(model.needsYou), \(said())")

    // 3. ⌘⌫ on the done build (now selected) and then on the blocked terminal: seen and dismiss, each at its version
    await select("record:\(built.id)")
    await press("cmd+delete", window: window, gap: 0.2)
    await until { acts().count == 2 && model.needsPending.isEmpty }
    await select("record:\(blocked.id)")
    await press("cmd+delete", window: window, gap: 0.2)
    await until { acts().count == 3 && model.needsPending.isEmpty }
    check("⌘⌫ dismisses: a done record's is a seen, a blocked one's a dismiss, each at the version shown",
          Array(acts().dropFirst()) == [#"POST \#(TypedJSON.path("/needRecords:acknowledge")) {"record":{"id":"mac-m4\/health\/build"},"version":"4"}"#,
                                        #"POST \#(TypedJSON.path("/needRecords:dismiss")) {"record":{"id":"mac-m4\/terminals\/term_42\/id\/apply"},"version":"7"}"#]
          && shown == ["post_9102"] && model.needsYou == 1,
          said())

    // 4. the toast's Undo: the request back, nothing sent; then the menu's Dismiss does it
    model.needsUndoFor = .seconds(20)
    await select("post_9102")
    await press("cmd+delete", window: window, gap: 0.3)
    let toast = model.needsPending.last
    await projectShoot("needsmenu-undo", window)
    if let toast { model.undoNeeds(toast) }
    await settle(0.5)
    check("Undo while the toast's up: back at once, and nothing goes to core",
          toast?.act == .dismissed && shown == ["post_9102"] && model.needsPending.isEmpty && acts().count == 3, said())
    model.needsUndoFor = .milliseconds(700)
    if let t = table {
        let opened = await rightClick(t, row: 0, window: window)
        if let menu = opened.menu, let i = menu.items.firstIndex(where: { $0.title == "Dismiss" }) { menu.performActionForItem(at: i) }
    }
    await until { acts().count == 4 && model.needsPending.isEmpty }
    check("the menu's Dismiss: off with Undo, then done {dismissed}",
          acts().last == #"POST \#(TypedJSON.path("/needsYou:clear")) {"post":{"id":"post_9102"},"reason":"REASON_DISMISSED"}"# && shown.isEmpty, said())

    // 5. a workflow's card (core's failed run, MB-657): no button, so its menu's first item opens its workflow, and
    // nothing after its acts repeats that or reads "workflows" as a machine (MB-677)
    let failed = NeedRecord(id: "workflows/canary", state: "error", app: "workflows", title: "Workflow canary failed",
                            msg: "step post: core is resting", version: 2, updatedAt: now - 5)
    model.keepNeedsRecords([failed])
    await settle(0.6)
    var flowMenu: OpenedMenu?
    if let t = table { flowMenu = await rightClick(t, row: 0, window: window) }
    check("a workflow's card: Open Workflow, then Mark Complete and Dismiss, and nothing that repeats it",
          shown == ["record:\(failed.id)"] && flowMenu?.items.map { $0.title } == ["Open Workflow", "—", "Mark Complete", "Dismiss"],
          "\(said()), menu \(flowMenu?.items.map { $0.title } ?? [])")

    // 6. a core with no dismiss (before release 45): the record's back, the app says so, and its menu says it can't be
    // dismissed yet
    NeedsMenuCore.dismissRoute.withLock { $0 = false }
    let stuck = NeedRecord(id: "mac-m4/sessions/scene/permission", state: "blocked", kind: "permission", app: "claude-code",
                           title: "Bash", msg: "rm -rf build?", version: 3, updatedAt: now - 10)
    model.keepNeedsRecords([stuck])
    await settle(0.6)
    await select("record:\(stuck.id)")
    await press("cmd+delete", window: window, gap: 0.2)
    await until { model.needsPending.isEmpty && model.notice != nil }
    var stuckMenu: OpenedMenu?
    if let t = table { stuckMenu = await rightClick(t, row: 0, window: window) }
    check("a core without dismiss: the record's back, the app says so, and its menu says it can't be dismissed yet",
          shown == ["record:\(stuck.id)"] && model.recordDismissMissing && model.notice?.contains("can't dismiss") == true
          && stuckMenu?.items.map { $0.title } == ["Can't Be Dismissed Yet", "—", "Open mac-m4", "Open @scene"]   // + its refs (MB-660)
          && stuckMenu?.items.first?.enabled == false,
          "\(said()), menu \(stuckMenu?.items.map { "\($0.title)\($0.enabled ? "" : " (off)")" } ?? [])")
    window.orderOut(nil)
}
