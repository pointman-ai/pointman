import AppKit
import SwiftUI

// Every panel kind picks up the same way (MB-645; James, 1018 [21907]: "there are many panels that I cannot drag for some
// reason - can we standardise and fix please. I can't drag pinned or live trace panels"). Thread 100 on the left, each
// kind in turn opened beside it on the right, then dragged through the app's own event queue as the mouse drags (down,
// twelve drags, up) from its top: its strip with the bar shown (`app.panes.bar` always), its strip as it shows on hover
// (the pointer moved there first), and its top band with the bar hidden, onto the thread's left half. Each passes when
// it was picked up and the tree changed: the kind on the left of the thread. What the window hit where the drag started
// is kept, for why one doesn't. `KEYS_SMOKE_ONLY=paneldrag` runs just these; they use window points, so the screen
// must be unlocked.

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
    BoardV1.answer(api, with: SideLongStub(delay: .zero, sent: Locked([])) { method, path, _ in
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
    @MainActor func mouse(_ type: NSEvent.EventType, _ p: CGPoint) {
        if type == .leftMouseDown { pressNumber += 1 }
        if let e = NSEvent.mouseEvent(with: type, location: inWindow(p), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                      windowNumber: window.windowNumber, context: nil, eventNumber: type == .mouseMoved ? 0 : pressNumber,
                                      clickCount: type == .mouseMoved ? 0 : 1, pressure: type == .leftMouseDown || type == .leftMouseDragged ? 1 : 0) {
            NSApp.postEvent(e, atStart: false)
        }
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

    var runs: [PanelPickupRun] = []
    for bar in [AppConfig.Bar.always, .hover, .hidden] {
        model.config = AppConfig(values: [AppConfig.barKey: .string(bar.rawValue)])
        for below in [false, true] {
        for (name, content) in kinds {
            await reset()
            guard let main = nav.panels.tree.leaves.first(where: { $0.content == .thread(100) })?.id else {
                check("paneldrag: thread 100's panel", false)
                return
            }
            nav.panels.split(below ? .v : .h, content: content)
            let id = nav.panels.focused
            await settle(0.8)
            if let leaf = nav.panels.tree.panel(id), leaf.content?.kind == .page, let open = nav.panels.webPage(leaf), open.page.held {
                open.page.loadNow()
            }
            await settle(1.2)
            guard let from = PanelKeys.frames[id], let to = PanelKeys.frames[main] else {
                runs.append(PanelPickupRun(kind: name, bar: bar, below: below, hit: "no frames", picked: false, landed: false))
                continue
            }
            // on its title's words in the strip (past its number and icon), where the band starts the strip's too
            let start = CGPoint(x: from.minX + min(120, from.width / 3), y: from.minY + 12)
            let end = below ? CGPoint(x: to.midX, y: to.minY + to.height * 0.2) : CGPoint(x: to.minX + to.width * 0.2, y: to.midY)
            if bar == .hover {                                       // the pointer comes in from below, to the strip's place
                for step in 0...4 { mouse(.mouseMoved, CGPoint(x: start.x, y: start.y + CGFloat(4 - step) * 20)) }
                await settle(0.5)
            }
            let shown = bar == .hover ? (PanelHoverProbe.near.contains(id) ? " hover bar shown" : " hover bar not shown") : ""
            let hit = hits(start, top: from.minY)
            if let view = hit.view { FirstMouse.take(view) }
            mouse(.leftMouseDown, start)
            await settle(0.06)
            for step in 1...12 {
                let t = CGFloat(step) / 12
                mouse(.leftMouseDragged, CGPoint(x: start.x + (end.x - start.x) * t, y: start.y + (end.y - start.y) * t))
                await settle(0.03)
            }
            await settle(0.2)
            let picked = nav.panels.moving.panel == id
            mouse(.leftMouseUp, end)
            await settle(0.7)
            let landed = nav.panels.tree.neighbour(of: id, below ? .down : .right) == main
            runs.append(PanelPickupRun(kind: name, bar: bar, below: below, hit: hit.said + shown, picked: picked, landed: landed))
            print("paneldrag:", bar.rawValue, below ? "below" : "beside", name, picked ? "picked up" : "not picked up", landed ? "landed" : "didn't land",
                  "hit", hit.said + shown)
        }
        }
    }
    await reset()

    for bar in [AppConfig.Bar.always, .hover, .hidden] {
        let mine = runs.filter { $0.bar == bar }
        let failed = mine.filter { !$0.landed }
        check("paneldrag: with the bar \(bar.rawValue), every kind picked up by its \(bar == .hidden ? "top band" : "strip") lands on the thread's left half",
              failed.isEmpty && mine.count == 2 * kinds.count,
              failed.isEmpty ? "\(mine.count) kinds" : failed.map { "\($0.kind)\($0.below ? " below" : "") (\($0.picked ? "picked up" : "not picked up"); hit \($0.hit))" }.joined(separator: ", "))
    }
}
