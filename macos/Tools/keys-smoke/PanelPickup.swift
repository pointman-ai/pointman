import AppKit
import SwiftUI

// Every panel kind picks up the same way (MB-645; James, 1018 [21907]: "there are many panels that I cannot drag for some
// reason - can we standardise and fix please. I can't drag pinned or live trace panels"). Thread 100 on the left (or on
// top), each kind in turn opened beside it (or below), then dragged through the app's own event queue as the mouse drags
// (down, twelve drags, up) from its top: its strip with the bar shown (`app.panes.bar` always), its strip as it shows on
// hover (the pointer moved there first: its hover bar must show), and its top band with the bar
// hidden, onto the thread's half. Each passes when the tree changed: the kind beside the thread on that side. What the
// window hit where the drag started is kept, for why one doesn't. Then what the band hands back (PanelPickup): a click
// and a double-click on Pinned's first row and at a page's top, a click on the Live list's first trace, ⌥-drag at a
// page's top (the page's), Inbox's For you / Followed and the terminal picker's field at once, right-, ⌘-, ⌃- and
// ⇧-drags left alone, Esc, a zoomed panel and a lone one, the band's tooltip; with the bar shown, the strip's ⋯ and ×
// up in the window's header. With KEYS_SMOKE_SHOTS set, paneldrag-pinned and paneldrag-trace mid-drag, by day and by
// night. `KEYS_SMOKE_ONLY=paneldrag` runs just these; they use window points, so they hold with the screen locked.

/// One drag: the kind, the bar, the view the window hit where it started, whether the panel was held mid-drag and
/// whether it landed on the thread's left.
struct PanelPickupRun {
    let kind: String
    let bar: AppConfig.Bar
    let below: Bool
    let hit: String
    let picked: Bool
    let landed: Bool
}

@MainActor func panelDragChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("paneldrag: an API", false); return }
    // a core of its own: four pins, so Pinned has rows from its top as James's has; nothing else
    @Sendable func json(_ value: Any) -> Data { TypedJSON.data(value) }
    let sent = Locked<[String]>([])                                 // what was asked of it, as "POST /v1/…"
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: sent) { method, path, _ in
        if path.hasSuffix("/me") { return (200, json(TypedJSON.me)) }
        if method == "GET", path.split(separator: "?").first.map(String.init) == TypedJSON.path("/pins") {
            return (200, json(["postPins": (0..<4).map { PinnedCore.pin(7603 - $0, side: false, minute: 50 - $0) }, "linked": PinnedCore.linked]))
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))
    model.pins.forget()

    // the panes, from a hub of the smoke's own: the trace's two (the Live list, a thread's whole trace), Rota's meters
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../../ios/MessageBoardTests/Panes/trace-17856.json").standardizedFileURL
    guard let data = try? Data(contentsOf: file), let typed = try? BoardV1.decode(Components.Schemas.Block.self, from: data),
          case .object(let trace)? = TypedBlocks.dict(typed) else {
        check("paneldrag: the trace fixture", false, file.path)
        return
    }
    func compact(_ id: String, thread: Int) -> JSONValue {
        var b = trace
        b["id"] = .string(id)
        b["compact"] = .bool(true)
        b["thread"] = .number(Double(thread))
        return .object(b)
    }
    let meters: JSONValue? = PaneJSON.value([
        ["type": "heading", "id": "head", "level": 1, "text": "Claude accounts"],
        ["type": "meter", "id": "5h:work", "label": "5-hour", "value": 62.0, "max": 100, "tone": "good"],
    ] as [[String: Any]])
    let keptHub = model.paneHubFor
    model.paneHubFor = (model.api?.token ?? "", PaneHub(connect: { QuietSocket() }, open: { r in
        let blocks: JSONValue? = switch r.open {
        case "live": .array([compact("one", thread: 17856), compact("two", thread: 17979)])
        case "trace": .array([.object(trace)])
        default: meters
        }
        return PaneOpened(id: "pane_\(r.ext)_\(r.open)", extension: r.ext, open: r.open, machine: "mac-m4", state: "open", format: .blocks,
                          title: r.ext == "trace" ? "Trace" : "Claude accounts", snapshot: .init(format: .blocks, title: "Trace", blocks: blocks))
    }))
    let keptConfig = model.config
    let keptFront = window.looksInFront
    window.looksInFront = true                                       // as the window in front: its hovers and first clicks
    defer {
        model.paneHubFor = keptHub
        model.config = keptConfig
        window.looksInFront = keptFront
    }

    // a page with words at its top, as a Spacesheep page has
    var html = "<!doctype html><title>Page</title><style>body{font:15px -apple-system;margin:0}h1{margin:0;padding:8px 12px}</style>"
    html.append("<h1>A page's top</h1>")
    for i in 0..<30 { html.append("<p>Line \(i) of the page.</p>") }
    let page = "data:text/html;base64," + Data(html.utf8).base64EncodedString()
    let shell = TerminalSession(.shell(on: "mac-m4", in: nil))
    model.terminals.append(shell)
    defer { model.dismissTerminal(shell) }

    let kinds: [(String, PanelContent?)] = [
        ("thread", .thread(101)),
        ("inbox", .list(.inbox)),
        ("needs you", .list(.needsYou)),
        ("machines", .list(.machines)),
        ("telemetry", .list(.usage)),
        ("pinned", .list(.pinned)),
        ("workflows", .list(.workflows)),
        ("extensions", PanelContent(kind: .extensions)),
        ("project", .project("MB")),
        ("roadmap", .roadmap),
        ("terminal", PanelContent(kind: .terminal, session: shell.id.uuidString)),
        ("terminal opener", PanelContent(kind: .terminal)),
        ("page", PanelContent(kind: .page, thread: 100, url: page)),
        ("file", PanelContent(kind: .file, asset: 700, title: "shot.jpg")),
        ("artifact", PanelContent(kind: .artifact, asset: 701, title: "notes.md")),
        ("rota", PanelContent(kind: .accounts)),
        ("live traces", PanelContent(kind: .pane, pane: .ext("trace", open: "live", target: .object([:])))),
        ("thread's trace", PanelContent(kind: .pane, pane: .ext("trace", open: "trace", target: .object([:])))),
        ("call", PanelContent(kind: .pane, pane: .call(CallState(id: "call_9", thread: 100, machine: "mac-m4")))),
        ("empty", nil),
    ]


    var pressNumber = 64_500
    @MainActor func inWindow(_ p: CGPoint) -> NSPoint { NSPoint(x: p.x, y: window.contentView!.bounds.height - p.y) }
    /// A mouse event as the mouse makes it, at a point in the content's top-left points, through the app's own queue.
    @MainActor func mouse(_ type: NSEvent.EventType, _ p: CGPoint, _ flags: NSEvent.ModifierFlags = [], clicks: Int = 1) {
        if [.leftMouseDown, .rightMouseDown].contains(type) { pressNumber += 1 }
        let moved = type == .mouseMoved
        if let e = NSEvent.mouseEvent(with: type, location: inWindow(p), modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                      windowNumber: window.windowNumber, context: nil, eventNumber: moved ? 0 : pressNumber,
                                      clickCount: moved ? 0 : clicks,
                                      pressure: [.leftMouseDown, .leftMouseDragged, .rightMouseDown, .rightMouseDragged].contains(type) ? 1 : 0) {
            NSApp.postEvent(e, atStart: false)
        }
    }
    /// Waits until `done`, at most `seconds`: what a check reads updates a moment after the events that change it,
    /// later on a busy Mac (MB-689: fixed sleeps read a different few of the 120 drags as missed on each run).
    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async -> Bool {
        var waited = 0.0
        while !done() && waited < seconds { await settle(0.05); waited += 0.05 }
        return done()
    }
    /// A press at `from`, dragged in twelve steps to `to` and let go there; whether the panel was held just before
    /// it was let go. `escape`: Esc pressed while it's held, before it's let go. One meant to be held is waited for,
    /// 1.5 s at most; one that isn't (`expectHeld: false`: a modified or right drag) is read at once.
    @MainActor func drag(_ id: UUID, _ from: CGPoint, _ to: CGPoint, _ flags: NSEvent.ModifierFlags = [], right: Bool = false,
                         escape: Bool = false, expectHeld: Bool = true) async -> Bool {
        mouse(right ? .rightMouseDown : .leftMouseDown, from, flags)
        await settle(0.06)
        for step in 1...12 {
            let t = CGFloat(step) / 12
            mouse(right ? .rightMouseDragged : .leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t), flags)
            await settle(0.03)
        }
        await settle(0.2)
        let held: Bool
        if expectHeld { held = await until(1.5) { nav.panels.moving.panel == id } } else { held = nav.panels.moving.panel == id }
        if escape { await press("escape", window: window, gap: 0.2) }
        mouse(right ? .rightMouseUp : .leftMouseUp, to, flags)
        await settle(0.7)
        return held
    }
    /// A click at `p` (a double-click with `twice`).
    @MainActor func click(_ p: CGPoint, twice: Bool = false) async {
        for n in twice ? [1, 2] : [1] {
            mouse(.leftMouseDown, p, clicks: n)
            await settle(0.05)
            mouse(.leftMouseUp, p, clicks: n)
            await settle(0.08)
        }
        await settle(0.6)
    }
    /// the views the window hits at `p`, from the one hit up, their names without generics, and how far above the
    /// panel's top (`top`) the one hit starts
    @MainActor func hits(_ p: CGPoint, top: CGFloat) -> (view: NSView?, said: String) {
        let view = window.contentView?.superview?.hitTest(inWindow(p))
        var names: [String] = [], at = view
        while let v = at, names.count < 3 {
            let name = String(describing: type(of: v))
            names.append(String(name.split(separator: "<").first ?? Substring(name)))
            at = v.superview
        }
        let r = view.map { $0.convert($0.bounds, to: nil) } ?? .zero
        let from = window.contentView!.bounds.height - r.maxY
        return (view, names.joined(separator: "<") + " from \(Int(from - top))")
    }
    @MainActor func reset() async {
        if nav.panels.moving.panel != nil { nav.panels.moving.end() }
        if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
        if let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(100) }) { nav.panels.focus(main.id) }
        for p in nav.panels.tree.leaves where p.content != .thread(100) { nav.panels.close(p.id) }
        nav.show(thread: 100)
        window.makeFirstResponder(nil)
        await settle(0.4)
    }
    /// thread 100's panel on the left (or on top, `below`) and `content` opened beside it: their ids and rooms
    @MainActor func open(_ content: PanelContent?, below: Bool = false) async -> (id: UUID, main: UUID, from: CGRect, to: CGRect)? {
        await reset()
        guard let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(100) })?.id else { return nil }
        nav.panels.split(below ? .v : .h, content: content)
        let id = nav.panels.focused
        await settle(0.8)
        if let leaf = nav.panels.tree.panel(id), leaf.content?.kind == .page, let open = nav.panels.webPage(leaf), open.page.held {
            open.page.loadNow()
        }
        await settle(1.2)
        guard let from = PanelKeys.frames[id], let to = PanelKeys.frames[main] else { return nil }
        return (id, main, from, to)
    }
    func bar(_ b: AppConfig.Bar) { model.config = AppConfig(values: [AppConfig.barKey: .string(b.rawValue)]) }
    /// The pointer in at `p`, as AppKit's tracking gives it to the views watching it: each tracking area there that
    /// wants moves, its owner told the pointer came in and where it is. For when moves posted to the queue don't reach
    /// them: SwiftUI's hover hears an active app's pointer only, and the app can't be made active with the screen locked.
    @MainActor func trackIn(_ p: CGPoint, entering: Bool) {
        let at = inWindow(p)
        for view in allViews(window.contentView!) {
            let local = view.convert(at, from: nil)
            for area in view.trackingAreas where area.options.contains(.mouseMoved) {
                guard (area.options.contains(.inVisibleRect) ? view.visibleRect : area.rect).contains(local),
                      let owner = area.owner as? NSResponder else { continue }
                let number = Int(bitPattern: Unmanaged.passUnretained(area).toOpaque())
                if entering, let e = NSEvent.enterExitEvent(with: .mouseEntered, location: at, modifierFlags: [],
                                                             timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                                             context: nil, eventNumber: 0, trackingNumber: number, userData: nil) {
                    owner.mouseEntered(with: e)
                }
                if let e = NSEvent.mouseEvent(with: .mouseMoved, location: at, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                              windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 0, pressure: 0) {
                    owner.mouseMoved(with: e)
                }
            }
        }
    }
    @MainActor func order() -> [UUID] { nav.panels.tree.leaves.map(\.id) }

    // 1. every kind, every bar, beside the thread and below it: picked up by its top and let go on the thread's half.
    // On hover the pointer's moves go to the window, then (as they don't reach SwiftUI's hover in an app that isn't
    // active, and this one never is: it would take the keys from whoever's at the Mac) to the hover's tracking areas
    var runs: [PanelPickupRun] = []
    for b in [AppConfig.Bar.always, .hover, .hidden] {
        bar(b)
        if b == .hover {
            window.makeKey()
            window.acceptsMouseMovedEvents = true
            await settle(0.6)
        }
        for below in [false, true] {
            for (name, content) in kinds {
                guard let o = await open(content, below: below) else {
                    runs.append(PanelPickupRun(kind: name, bar: b, below: below, hit: "no frames", picked: false, landed: false))
                    continue
                }
                // on its title's words in the strip (past its number and icon), where the band starts the strip's too
                let start = CGPoint(x: o.from.minX + min(120, o.from.width / 3), y: o.from.minY + 12)
                let end = below ? CGPoint(x: o.to.midX, y: o.to.minY + o.to.height * 0.2) : CGPoint(x: o.to.minX + o.to.width * 0.2, y: o.to.midY)
                var shown = ""
                if b == .hover {                                     // the pointer comes in from below, to the strip's place
                    for step in 0...4 {
                        mouse(.mouseMoved, CGPoint(x: start.x, y: start.y + CGFloat(4 - step) * 20))
                        await settle(0.05)
                    }
                    await settle(0.5)
                    if PanelPickup.near.contains(o.id) {
                        shown = "hover bar shown"
                    } else {
                        for step in 0...4 {
                            trackIn(CGPoint(x: start.x, y: start.y + CGFloat(4 - step) * 20), entering: step == 0)
                            await settle(0.05)
                        }
                        await settle(0.5)
                        shown = PanelPickup.near.contains(o.id) ? "hover bar shown (its tracking areas told)" : "hover bar not shown"
                    }
                }
                let hit = hits(start, top: o.from.minY)
                if let view = hit.view { FirstMouse.take(view) }
                let picked = await drag(o.id, start, end)
                let landed = await until(2) { nav.panels.tree.neighbour(of: o.id, below ? .down : .right) == o.main }
                let said = [hit.said, shown].filter { !$0.isEmpty }.joined(separator: ", ")
                runs.append(PanelPickupRun(kind: name, bar: b, below: below, hit: said, picked: picked,
                                           landed: landed && (b != .hover || shown.hasPrefix("hover bar shown"))))
                print("paneldrag:", b.rawValue, below ? "below" : "beside", name, picked ? "picked up" : "not picked up",
                      landed ? "landed" : "didn't land", "hit", said)
            }
        }
        if b == .hover { window.acceptsMouseMovedEvents = false }
    }
    await reset()
    for b in [AppConfig.Bar.always, .hover, .hidden] {
        let mine = runs.filter { $0.bar == b }
        let failed = mine.filter { !$0.landed }
        check("paneldrag: with the bar \(b.rawValue), every kind beside the thread and below it, picked up by its \(b == .hidden ? "top band" : "strip"), lands on the thread's half\(b == .hover ? ", its hover bar shown" : "")",
              failed.isEmpty && mine.count == 2 * kinds.count,
              failed.isEmpty ? "\(mine.count) drags" : failed.map { "\($0.kind)\($0.below ? " below" : "") (\($0.picked ? "picked up" : "not picked up"); \($0.hit))" }.joined(separator: ", "))
    }

    // 2. what the band hands back, with the bar hidden: clicks, double-clicks and press-taking controls there still work
    bar(.hidden)
    window.mice = []
    defer { window.mice = nil }
    @MainActor func reached() -> String {
        (window.mice ?? []).map { "\($0.type == .leftMouseDown ? "down" : "up")\($0.clickCount > 1 ? "×\($0.clickCount)" : "")" }.joined(separator: " ")
    }

    // a list's first row: a click selects it, a double-click reaches it whole, and neither moves the panel
    if let o = await open(.list(.pinned)) {
        let table = tables(in: window.contentView!).first { t in
            let r = t.convert(t.bounds, to: nil)
            return r.intersects(CGRect(x: o.from.minX, y: window.contentView!.bounds.height - o.from.maxY, width: o.from.width, height: o.from.height))
        }
        let row = table.map { rowFrame($0, 0) } ?? .zero
        let at = CGPoint(x: o.from.minX + 120, y: o.from.minY + 20)
        let inRow = row.contains(inWindow(at))
        let before = order()
        // its row's own click opens the pin (no core here: it says it couldn't open post 7603), on a press of one click;
        // a double-click's second press it leaves (RowClicks)
        // every notice while it's watched (the app's other failures here share the one line)
        var notices: [String] = []
        let watching = Task { @MainActor in
            while !Task.isCancelled {
                if let n = model.notice, notices.last != n { notices.append(n) }
                await settle(0.02)
            }
        }
        defer { watching.cancel() }
        @MainActor func opened() async -> Bool {
            for _ in 0..<15 where !notices.contains(where: { $0.contains("7603") }) { await settle(0.2) }
            defer { notices.removeAll(); model.notice = nil }
            return notices.contains { $0.contains("7603") }
        }
        model.notice = nil
        await click(at)
        let one = await opened(), picked = table?.selectedRow ?? -1
        await click(at, twice: true)
        let two = await opened()
        check("paneldrag: a click on Pinned's first row in the band selects it and opens its pin, a double-click there opens it again, and neither moves the panel",
              inRow && picked == 0 && one && two && order() == before && nav.panels.moving.panel == nil,
              "row \(inRow ? "under the press" : "not there: \(row)"), selected row \(picked); opened by the click \(one), by the double-click \(two)")
    }

    // a page's top is its own bar (PagePane): its Reload there (a SwiftUI button) reloads the page once, held to the
    // release; up in the window's header and below it, and as it goes with nothing held (the panel zoomed)
    var reloads: [String] = []
    for (way, below, zoom) in [("top, held", false, false), ("top, zoomed", false, true), ("lower, held", true, false)] {
        guard let o = await open(PanelContent(kind: .page, thread: 100, url: page), below: below), let leaf = nav.panels.tree.panel(o.id),
              let web = nav.panels.webPage(leaf)?.page.web else { reloads.append("\(way): no page"); continue }
        if zoom { nav.panels.toggleZoom(); await settle(0.8) }
        let f = PanelKeys.frames[o.id] ?? o.from
        for _ in 0..<20 where web.isLoading { await settle(0.2) }
        _ = try? await web.evaluateJavaScript("window.mark = 7; 0")
        // its bar's buttons from the right: Open in Browser, then Reload, 24 points each, 4 apart, 12 in
        let reload = CGPoint(x: f.maxX - 12 - 24 - 4 - 12, y: f.minY + 17)
        if let view = hits(reload, top: f.minY).view { FirstMouse.take(view) }
        window.mice = []
        var loads = 0
        let watching = Task { @MainActor in
            var was = false
            while !Task.isCancelled {
                if web.isLoading && !was { loads += 1 }
                was = web.isLoading
                await settle(0.02)
            }
        }
        let before = order()
        await click(reload)
        for _ in 0..<20 where web.isLoading { await settle(0.2) }
        await settle(0.6)
        watching.cancel()
        let after = (try? await web.evaluateJavaScript("String(window.mark)")) as? String ?? "-"
        reloads.append("\(way): \(after == "undefined" ? "reloaded" : "not reloaded"), \(loads) loads, the window gave [\(reached())]\(order() == before ? "" : ", panels moved")")
    }
    // posted clicks don't fire SwiftUI's buttons in the window's own host in this never-activated app (zoomed, nothing
    // held, the same): what's checked is that held, they reach the page's bar as down and up, as unheld, and move nothing.
    // A SwiftUI button that does take posted clicks fires once on a held press: the Live list's trace, below
    let same = reloads.count == 3 && reloads.allSatisfy { $0.contains("the window gave [down up]") && !$0.contains("moved") }
        && Set(reloads.map { $0.split(separator: ":")[1].split(separator: ",")[0] }).count == 1
    check("paneldrag: a page's top is its bar: a click on its Reload in the band reaches it as down and up, held or not, up in the header and below it, the panel staying",
          same, reloads.joined(separator: "; "))

    // ⌥ is the way past the band: ⌥-drag across a thread's title in it selects the title's words, the panel stays
    if let o = await open(.thread(101)) {
        let title = selectableTexts(window.contentView!).first { f in
            let r = f.convert(f.bounds, to: nil), top = window.contentView!.bounds.height - r.maxY
            return r.minX >= o.from.minX && r.maxX <= o.from.maxX && top - o.from.minY < PanelPickup.band && r.maxY > 0
        }
        if let f = title {
            let r = f.convert(f.bounds, to: nil)
            let from = CGPoint(x: r.minX + 3, y: window.contentView!.bounds.height - r.midY), to = CGPoint(x: r.maxX - 3, y: from.y)
            let before = order()
            FirstMouse.take(f)
            window.makeFirstResponder(nil)
            let held = await drag(o.id, from, to, .option, expectHeld: false)
            let editor = window.firstResponder as? NSTextView
            let picked = editor.map { ($0.string as NSString).substring(with: $0.selectedRange()) } ?? ""
            check("paneldrag: ⌥-drag across a thread's title in the band selects its words and leaves the panel",
                  !held && order() == before && !picked.isEmpty, "\(held ? "picked the panel up" : "left it"), selected \(picked.debugDescription) of \(f.stringValue.debugDescription)")
        } else {
            check("paneldrag: ⌥-drag across a thread's title", false, "no title in the band")
        }
    }

    // the trace's Live list: a click on its first trace in the band opens it whole (its /trace command), the panel stays
    if let o = await open(PanelContent(kind: .pane, pane: .ext("trace", open: "live", target: .object([:])))) {
        window.mice = []
        let before = order(), asked = sent.withLock { $0.count }
        await click(CGPoint(x: o.from.minX + 60, y: o.from.minY + 22))
        await settle(0.6)
        let calls = sent.withLock { Array($0.dropFirst(asked)) }
        check("paneldrag: a click on the Live list's first trace in the band (a SwiftUI button, held) opens it whole once (asks core for /trace once), and the panel stays",
              calls.filter { $0.hasPrefix("POST") && $0.contains("ommand") }.count == 1 && order() == before,
              "core asked \(calls), the window gave its views [\(reached())]")
    }

    // what acts on a press does so at once: Inbox's For you / Followed (a segmented control), the terminal picker's field
    if let o = await open(.list(.inbox)) {
        let segmented = allViews(window.contentView!).compactMap { $0 as? NSSegmentedControl }.first { s in
            let r = s.convert(s.bounds, to: nil)
            return r.minX >= o.from.minX && r.maxX <= o.from.maxX + 1
        }
        if let s = segmented {
            let r = s.convert(s.bounds, to: nil)
            let p = NSPoint(x: r.minX + r.width * 0.75, y: r.midY)
            let at = CGPoint(x: p.x, y: window.contentView!.bounds.height - p.y)
            window.mice = []
            mouse(.leftMouseDown, at)
            await settle(0.3)
            let atPress = reached()
            mouse(.leftMouseUp, at)
            await settle(0.6)
            check("paneldrag: Inbox's For you / Followed in the band takes its press at once and picks Followed",
                  atPress.hasPrefix("down") && s.selectedSegment == 1 && at.y - o.from.minY < PanelPickup.band,
                  "at \(Int(at.y - o.from.minY)) pt into the panel, while pressed the window gave [\(atPress)], segment \(s.selectedSegment)")
        } else {
            check("paneldrag: Inbox's For you / Followed", false, "no segmented control in its panel")
        }
    }
    let nodesBefore = model.nodes
    model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", kinds: ["terminal.open"], online: true)]
    defer { model.nodes = nodesBefore }
    if let o = await open(PanelContent(kind: .terminal)) {
        let field = allViews(window.contentView!).compactMap { $0 as? NSTextField }.first { f in
            let r = f.convert(f.bounds, to: nil)
            return f.isEditable && r.minX >= o.from.minX && r.maxX <= o.from.maxX + 1
        }
        if let f = field {
            let r = f.convert(f.bounds, to: nil)
            let at = CGPoint(x: r.midX, y: window.contentView!.bounds.height - r.midY)
            window.mice = []
            mouse(.leftMouseDown, at)
            await settle(0.3)
            let atPress = reached()
            mouse(.leftMouseUp, at)
            await settle(0.5)
            let typing = (window.firstResponder as? NSTextView).map { $0.isFieldEditor && $0.delegate === f } ?? false
            check("paneldrag: the terminal picker's field takes its press at once and has the keys",
                  atPress.hasPrefix("down") && typing, "at \(Int(at.y - o.from.minY)) pt into the panel, while pressed [\(atPress)], typing in it \(typing)")
        } else {
            check("paneldrag: the terminal picker's field", false, "no field in its panel")
        }
    }

    // only a plain left press is held: right-, ⌘-, ⌃- and ⇧-drags in the band don't move the panel; nor a drag Esc stopped
    if let o = await open(.thread(101)) {
        let before = order(), from = CGPoint(x: o.from.minX + 120, y: o.from.minY + 12)
        let to = CGPoint(x: o.to.minX + o.to.width * 0.2, y: o.to.midY)
        var moved: [String] = []
        for (name, flags) in [("⌘", NSEvent.ModifierFlags.command), ("⌃", .control), ("⇧", .shift)] {
            _ = await drag(o.id, from, to, flags, expectHeld: false)
            if order() != before { moved.append(name); await reset(); break }
        }
        _ = await drag(o.id, from, to, right: true, expectHeld: false)
        if order() != before { moved.append("right") }
        let held = await drag(o.id, from, to, escape: true)
        let stopped = order() == before && nav.panels.moving.panel == nil
        check("paneldrag: right-, ⌘-, ⌃- and ⇧-drags in the band leave the panel, and one Esc stopped puts it back",
              moved.isEmpty && held && stopped, "moved by \(moved), Esc's \(held ? "held" : "not held") and \(stopped ? "put back" : "dropped")")
    }

    // nothing held while nothing can move: a zoomed panel's band and one panel's give the press at once
    if let o = await open(.thread(101)) {
        nav.panels.toggleZoom()
        await settle(0.6)
        let at = CGPoint(x: o.from.minX + 120, y: o.from.minY + 12)
        window.mice = []
        mouse(.leftMouseDown, at)
        await settle(0.3)
        let zoomed = reached()
        mouse(.leftMouseUp, at)
        await settle(0.4)
        await reset()
        let lone = PanelKeys.frames.values.first ?? .zero
        window.mice = []
        mouse(.leftMouseDown, CGPoint(x: lone.minX + 120, y: lone.minY + 12))
        await settle(0.3)
        let one = reached()
        mouse(.leftMouseUp, CGPoint(x: lone.minX + 120, y: lone.minY + 12))
        await settle(0.4)
        check("paneldrag: a zoomed panel's band and a lone panel's give the press to the views at once",
              zoomed.hasPrefix("down") && one.hasPrefix("down"), "zoomed: [\(zoomed)], one panel: [\(one)]")
    }

    // the band says it moves the panel: a tooltip over each band, which takes no click
    if let o = await open(.list(.pinned)) {
        let at = inWindow(CGPoint(x: o.from.minX + 120, y: o.from.minY + 12))
        let tip = allViews(window.contentView!).first { $0.toolTip == PanelPickup.tip && $0.convert($0.bounds, to: nil).contains(at) }
        let hit = window.contentView?.superview?.hitTest(at)
        check("paneldrag: with the bar hidden each band has its tooltip (\(PanelPickup.tip)), and the tooltip takes no click",
              tip != nil && hit != nil && hit !== tip, "tooltip \(tip == nil ? "none" : "over the band"), the click goes to \(hit.map { "\(type(of: $0))" } ?? "nothing")")
    }

    // 3. the strip's buttons and menu, with the bar shown, beside the thread in the window's header: ⋯ opens its menu on
    // the press, × closes the panel
    bar(.always)
    for (name, content) in [("thread", PanelContent.thread(101)), ("telemetry", .list(.usage))] {
        guard let o = await open(content), let c = PanelPickup.controls[o.id] else {
            saveShot(capture(window), "paneldrag-strip-\(name)")
            check("paneldrag: \(name)'s strip's buttons", false,
                  "no strip controls: the panels \(order()), focused \(nav.panels.focused), controls for \(Array(PanelPickup.controls.keys)), bar \((model.config ?? AppConfig()).panesBar)")
            continue
        }
        // × is the last, 24 points; ⋯ before it
        let close = CGPoint(x: o.from.minX + c.maxX - 12, y: o.from.minY + c.midY)
        let more = CGPoint(x: close.x - 24 - Space.s, y: close.y)
        let seen = PanelSeenMenu()
        let began = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: nil) { note in
            MainActor.assumeIsolated {
                guard seen.menu == nil, let menu = note.object as? NSMenu, menu.supermenu == nil else { return }
                seen.menu = menu
                RunLoop.main.add(Timer(timeInterval: 0.3, repeats: false) { _ in MainActor.assumeIsolated { menu.cancelTracking() } },
                                 forMode: .eventTracking)
            }
        }
        @MainActor func pressed(_ at: CGPoint) async -> String {
            if let view = hits(at, top: o.from.minY).view { FirstMouse.take(view) }
            window.mice = []
            mouse(.leftMouseDown, at)
            await settle(0.15)
            for _ in 0..<5 where seen.menu == nil { await settle(0.1) }
            let now = reached()
            mouse(.leftMouseUp, at)
            await settle(0.6)
            return now
        }
        let atMore = await pressed(more)
        let opened = seen.menu.map { $0.items.filter { !$0.isSeparatorItem }.map(\.title) } ?? []
        NotificationCenter.default.removeObserver(began)
        let atClose = await pressed(close)
        let closed = nav.panels.tree.panel(o.id) == nil
        // the press is the button's at once, never held (what a SwiftUI button in the window's host then does, posted
        // clicks don't show in this app: see the page's Reload)
        check("paneldrag: \(name)'s strip up in the header: a press on ⋯ and on × is theirs at once, not held, and the panel stays put",
              atMore.hasPrefix("down") && atClose.hasPrefix("down") && nav.panels.moving.panel == nil,
              "while pressed the window gave ⋯ [\(atMore)], × [\(atClose)]; ⋯'s menu \(opened.isEmpty ? "not seen" : "\(opened)"), × \(closed ? "closed it" : "left it")")
    }

    // 4. renders: a drag under way on Pinned and on a thread's trace, the thread's half it would take lit, by day and by night
    bar(.hidden)
    if let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] {
        for (name, content) in [("pinned", PanelContent.list(.pinned)),
                                ("trace", PanelContent(kind: .pane, pane: .ext("trace", open: "trace", target: .object([:]))))] {
            guard let o = await open(content) else { continue }
            let from = CGPoint(x: o.from.minX + 120, y: o.from.minY + 12), to = CGPoint(x: o.to.minX + o.to.width * 0.25, y: o.to.midY)
            mouse(.leftMouseDown, from)
            await settle(0.06)
            for step in 1...12 {
                let t = CGFloat(step) / 12
                mouse(.leftMouseDragged, CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t))
                await settle(0.03)
            }
            await settle(0.4)
            let kept = UserDefaults.standard.string(forKey: Look.key)
            for (look, appearance) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
                UserDefaults.standard.set(look, forKey: Look.key)
                ActiveLook.shared.reload()
                window.appearance = NSAppearance(named: appearance)
                await settle(0.8)
                if let image = capture(window), let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
                    let url = URL(fileURLWithPath: dir).appending(path: "paneldrag-\(name)-\(look).png")
                    try? png.write(to: url)
                    print("shot:", url.path, nav.panels.moving.target.map { "over \($0.zone)" } ?? "over nothing")
                }
            }
            UserDefaults.standard.set(kept, forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = nil
            await press("escape", window: window, gap: 0.2)
            mouse(.leftMouseUp, to)
            await settle(0.6)
        }
    }
    await reset()
}

/// What the menu observer sees while it tracks (its closure is @Sendable: no captured vars).
@MainActor private final class PanelSeenMenu { var menu: NSMenu? }

/// Every view in a view, it first.
@MainActor func allViews(_ view: NSView) -> [NSView] { [view] + view.subviews.flatMap(allViews) }
