import AppKit
import SwiftUI

// The trace navigator's keys (EXT-70; James, 17979 [19168]; loupe [19172]): `/trace live` as Trace 0.2.0 sends it, a
// `traces` list with a running trace's compact waterfall, in a pane as the Mac draws one, in a window of its own off
// screen, taking real keyDowns. j/k move down the list, ↩ opens the picked trace on the right and gives it the keys, its
// j moves the trace and not the list, Esc gives the list the keys back and Esc again closes the trace, ⌥↩ asks for it in
// a panel of its own, / searches. What it shows is read from TraceProbe.navigator. `KEYS_SMOKE_ONLY=tracenav` runs just
// these. They use no screen points, so they hold with the screen locked.

@MainActor func traceNavChecks(model: AppModel, main: NSWindow) async {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../../ios/MessageBoardTests/Panes/trace-17856.json").standardizedFileURL
    guard let data = try? Data(contentsOf: file), let typed = try? BoardV1.decode(Components.Schemas.Block.self, from: data),
          case .object(let fixture)? = TypedBlocks.dict(typed) else {
        check("trace navigator: the fixture", false, file.path)
        return
    }
    TraceProbe.on = true
    TraceProbe.seen = [:]                                   // the trace checks' own trace drew as "tr" too
    TraceProbe.navigator = nil
    TraceProbe.popped = nil
    defer { TraceProbe.on = false }

    // a picked trace opens through the hub: the whole fixture, open at once
    var asked: [PaneRequest] = []
    let keptHub = model.paneHubFor
    model.paneHubFor = (model.api?.token ?? "", PaneHub(connect: { QuietSocket() }, open: { r in
        asked.append(r)
        return PaneOpened(id: "pane_side_\(asked.count)", extension: r.ext, open: r.open, machine: "mac-m4", state: "open", format: .blocks,
                          title: "Trace", snapshot: .init(format: .blocks, title: "Trace", blocks: .array([.object(fixture)])))
    }))
    defer { model.paneHubFor = keptHub }

    func iso(_ ago: Double) -> JSONValue { .string(PaneTime.text(Date().addingTimeInterval(-ago))) }
    func item(_ thread: Int, _ title: String, live: Bool = false, ago: Double, agents: [String]) -> JSONValue {
        var o: [String: JSONValue] = ["id": .string("\(thread)"), "thread": .number(Double(thread)), "title": .string(title),
                                      "state": .string(live ? "live" : "done"), "start": iso(ago + 3600),
                                      "agents": .array(agents.map { .string($0) }), "machines": .array([.string("mac-m4")]),
                                      "totals": .object(["cost_usd": .number(1.5)])]
        if !live { o["end"] = iso(ago) }
        return .object(o)
    }
    var compact = fixture
    compact["id"] = .string("now")
    compact["compact"] = .bool(true)
    compact["state"] = .string("live")
    compact["thread"] = .number(17856)
    // started as long ago as its spans run, so now is just past its last, as a running trace's is
    var last = 0.0
    if case .array(let spans)? = fixture["spans"] {
        for case .object(let span) in spans {
            if case .number(let ms)? = span["end_ms"] ?? span["start_ms"] { last = max(last, ms) }
        }
    }
    compact["started"] = .string(PaneTime.text(Date().addingTimeInterval(-last / 1000 - 20)))
    let list: JSONValue = .object(["type": .string("traces"), "id": .string("recent"), "days": .number(7), "more": .bool(false),
                                   "items": .array([item(17856, "Security fixes", live: true, ago: 0, agents: ["pm-cli", "cairn"]),
                                                    item(17979, "Agent visualizers", ago: 3600, agents: ["loupe", "waterfall"]),
                                                    item(1018, "Bug reports", ago: 7200, agents: ["loupe"]),
                                                    item(649, "Mac app", ago: 30 * 3600, agents: ["cairn"])])])
    let pane = PaneSession(PaneOpened(id: "pane_live", extension: "trace", machine: "mac-m4", state: "open", format: .blocks,
                                      title: "Live traces", snapshot: .init(format: .blocks, title: "Live traces",
                                                                            blocks: .array([list, .object(compact)]))),
                           link: nil)
    let rect = NSRect(x: -9000, y: 100, width: 1280, height: 820)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("tracenav-smoke")      // not the main window: PanelKeys leaves it be
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: PaneView(pane: pane)
        .environment(model)
        .environment(\.panelFocused, true)
        .background(Color(nsColor: .windowBackgroundColor))
        .lookScheme())
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    window.makeKey()
    await settle(1.5)

    func nav() -> (shown: [String], selected: String?, opened: Int?, keys: String?)? { TraceProbe.navigator }
    func keys(_ specs: String...) async {
        for s in specs { await press(s, window: window, gap: 0.2) }
        await settle(0.4)
    }
    func shot(_ name: String) async {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let kept = UserDefaults.standard.string(forKey: Look.key)
        defer {
            UserDefaults.standard.set(kept, forKey: Look.key)
            ActiveLook.shared.reload()
        }
        for (look, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            UserDefaults.standard.set(look == "light" ? "day" : "night", forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = NSAppearance(named: appearance)
            await settle(0.8)
            guard let image = capture(window) else { continue }
            let url = URL(fileURLWithPath: dir).appending(path: "mac-tracenav-\(name)-\(look).png")
            try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
            print("shot:", url.path)
        }
        window.appearance = nil
    }

    let start = nav()
    check("trace navigator: the running trace first, then by when they ended; the list has the keys",
          start?.shown == ["17856", "17979", "1018", "649"] && start?.selected == "17856" && start?.keys == "list",
          "shown \(start?.shown ?? []), picked \(start?.selected ?? "none"), keys \(start?.keys ?? "none")")
    await shot("list")

    await keys("j", "j")
    let down = nav()?.selected
    await keys("k")
    check("trace navigator: j and k move down and up the list", down == "1018" && nav()?.selected == "17979",
          "j j → \(down ?? "none"), k → \(nav()?.selected ?? "none")")

    // ↩ opens the picked trace on the right, through the hub, and gives it the keys
    await keys("enter")
    await settle(1.0)
    let opened = nav()
    let request = asked.last
    let traceStart = TraceProbe.seen["tr"]?.selected
    await keys("j")
    let traceMoved = TraceProbe.seen["tr"]?.selected
    check("trace navigator: ↩ opens thread 17979's trace on the right, and its j moves the trace, not the list",
          opened?.opened == 17979 && opened?.keys == "trace" && request?.open == "trace"
            && request?.target == .object(["thread": .number(17979)]) && TraceProbe.seen["tr"]?.rowsHaveKeys == true
            && traceMoved != traceStart && nav()?.selected == "17979",
          "opened \(opened?.opened.map { "\($0)" } ?? "none"), keys \(opened?.keys ?? "none"), asked \(request.map { "\($0.open) \($0.target)" } ?? "nothing"), "
            + "trace \(traceStart ?? "none") → \(traceMoved ?? "none"), list on \(nav()?.selected ?? "none")")
    await shot("open")

    // Esc: the list has the keys back, the trace stays open; j moves the list and picking another replaces the trace
    await keys("escape")
    let back = nav()
    await keys("j")
    let listMoved = nav()?.selected
    check("trace navigator: Esc gives the list its keys back and keeps the trace open",
          back?.keys == "list" && back?.opened == 17979 && listMoved == "1018" && TraceProbe.seen["tr"]?.rowsHaveKeys == false,
          "keys \(back?.keys ?? "none"), open \(back?.opened.map { "\($0)" } ?? "none"), j → \(listMoved ?? "none")")
    await keys("enter")
    await settle(0.8)
    let replaced = nav()?.opened
    await keys("escape", "escape")
    check("trace navigator: ↩ on another replaces the trace on the right; Esc, Esc closes it",
          replaced == 1018 && asked.last?.target == .object(["thread": .number(1018)]) && nav()?.opened == nil && nav()?.keys == "list",
          "replaced by \(replaced.map { "\($0)" } ?? "none"), then open \(nav()?.opened.map { "\($0)" } ?? "none"), keys \(nav()?.keys ?? "none")")

    // ⌥↩: the picked trace in a panel of its own
    await keys("opt+enter")
    let popped = TraceProbe.popped
    check("trace navigator: ⌥↩ opens the picked trace in a panel of its own, and not on the right",
          popped?.kind == .pane && popped?.pane == .ext("trace", open: "trace", target: .object(["thread": .number(1018)]))
            && nav()?.opened == nil,
          "panel \(popped?.pane.map { "\($0)" } ?? "none"), right \(nav()?.opened.map { "\($0)" } ?? "none")")

    // / searches: typing narrows the list, Esc clears it, Esc again gives the list the keys
    await keys("/")
    let searching = nav()?.keys
    await keys("b", "u", "g")
    let found = nav()?.shown
    await keys("escape")
    let cleared = nav()?.shown.count
    await keys("escape")
    check("trace navigator: / searches the titles and agents as you type; Esc clears it, Esc again back to the list",
          searching == "search" && found == ["1018"] && cleared == 4 && nav()?.keys == "list",
          "/ → \(searching ?? "none"), \"bug\" → \(found ?? []), Esc → \(cleared ?? 0) shown, Esc → keys \(nav()?.keys ?? "none")")

    window.orderOut(nil)
    main.makeKey()
    await settle(0.3)
}
