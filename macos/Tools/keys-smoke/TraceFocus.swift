import AppKit
import SwiftUI

// A trace pane's panel takes the keys from the panel it was opened beside (MB-619; James, 1018 [19150]: "despite the
// bottom panel (live trace panel) being active, pressing keys is impacting the top panel (chat thread) - so up / down and
// j / k are navigating messages in the top panel"). Thread 100 above with its posts taking the keys, then `/trace live`
// below, opened as core opens it (`opening`, greyed, until its node says it's open), and a thread's trace below as well:
// ↓ and j move the trace, not the thread; with the focus moved back up (⌥⌘↑), j moves the thread, not the trace. And a
// trace beside the thread fits its panel after the window gets narrower (MB-620). `KEYS_SMOKE_ONLY=tracefocus` runs
// just these. They use no screen points, so they hold with the screen locked.

@MainActor func traceFocusChecks(model: AppModel, nav: Navigator, window: NSWindow) async {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../../ios/MessageBoardTests/Panes/trace-17856.json").standardizedFileURL
    guard let data = try? Data(contentsOf: file), let typed = try? BoardV1.decode(Components.Schemas.Block.self, from: data),
          case .object(let fixture)? = TypedBlocks.dict(typed) else {
        check("trace focus: the fixture", false, file.path)
        return
    }
    TraceProbe.on = true
    PostKeys.noting = true
    defer {
        TraceProbe.on = false
        PostKeys.noting = false
    }
    // a hub of the smoke's own: `live` is two compact traces, `trace` the whole one; each opens as core opens it
    func compact(_ id: String, thread: Int) -> JSONValue {
        var b = fixture
        b["id"] = .string(id)
        b["compact"] = .bool(true)
        b["thread"] = .number(Double(thread))
        return .object(b)
    }
    let keptHub = model.paneHubFor
    model.paneHubFor = (model.api?.token ?? "", PaneHub(connect: { QuietSocket() }, open: { r in
        let blocks: JSONValue = r.open == "live" ? .array([compact("one", thread: 17856), compact("two", thread: 17979)])
                                                 : .array([.object(fixture)])
        return PaneOpened(id: "pane_\(r.open)", extension: r.ext, open: r.open, machine: "mac-m4", state: "opening", format: .blocks,
                          title: "Trace", snapshot: .init(format: .blocks, title: "Trace", blocks: blocks))
    }))
    defer { model.paneHubFor = keptHub }
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    for p in nav.panels.tree.leaves.dropFirst() { nav.panels.close(p.id) }
    nav.show(thread: 100)
    window.makeFirstResponder(nil)
    await settle(0.6)
    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async {
        for _ in 0..<Int(seconds * 10) where !done() { await settle(0.1) }
    }
    let thread = nav.panels.focused

    // the thread's posts have the keys
    nav.postsFocus = true
    await settle(0.6)
    PostKeys.last = nil
    await press("k", window: window, gap: 0.3)
    let threadFirst = PostKeys.last
    check("trace focus: thread 100's posts take k while its panel has the focus",
          threadFirst?.thread == 100 && threadFirst?.action == "post.previous", "took \(threadFirst.map { "\($0)" } ?? "nothing")")

    for (open, name) in [("live", "the Live list"), ("trace", "a thread's trace")] {
        // the pane opens in a panel below, and takes the focus; it shows greyed until its node says it's open
        nav.panels.split(.v, content: PanelContent(kind: .pane, pane: .ext("trace", open: open, target: .object([:]))))
        let below = nav.panels.focused
        await until(4) { model.shownPane(nav.panels.tree.leaves.first { $0.id == below }) != nil }
        await settle(0.6)
        model.paneHub?.take(Frame(paneCtl: .init(opened: .init(format: "PANE_FORMAT_BLOCKS", title: "Trace"), pane: .init("pane_\(open)"))))
        await settle(0.8)
        PostKeys.last = nil
        let before = open == "live" ? TraceProbe.list?.selected : TraceProbe.seen["tr"]?.selected
        await press("down", "j", window: window, gap: 0.3)
        let after = open == "live" ? TraceProbe.list?.selected : TraceProbe.seen["tr"]?.selected
        let keys = open == "live" ? TraceProbe.list?.keys == true : TraceProbe.seen["tr"]?.rowsHaveKeys == true
        let leaked = PostKeys.last
        check("trace focus: with \(name)'s panel below focused, ↓ and j move the trace, not the thread above",
              leaked == nil && keys && after != nil && after != before,
              "thread took \(leaked.map { "\($0)" } ?? "nothing"); trace keys \(keys), picked \(before ?? "none") → \(after ?? "none")")

        // the focus back up: the thread takes j, the trace keeps still
        await press("opt+cmd+up", window: window, gap: 0.6)
        let up = nav.panels.focused == thread
        PostKeys.last = nil
        let still = open == "live" ? TraceProbe.list?.selected : TraceProbe.seen["tr"]?.selected
        await press("j", window: window, gap: 0.3)
        let moved = open == "live" ? TraceProbe.list?.selected : TraceProbe.seen["tr"]?.selected
        let released = open == "live" ? TraceProbe.list?.keys == false : TraceProbe.seen["tr"]?.rowsHaveKeys == false
        check("trace focus: with the focus back on the thread (⌥⌘↑), j moves the thread and \(name) lets go",
              up && PostKeys.last?.thread == 100 && PostKeys.last?.action == "post.next" && moved == still && released,
              "focus up \(up); thread took \(PostKeys.last.map { "\($0)" } ?? "nothing"); trace \(still ?? "none") → \(moved ?? "none"), released \(released)")
        nav.panels.close(below)
        nav.panels.focus(thread)
        await settle(0.5)
    }

    // MB-620: a trace beside the thread fits its panel, and still does once the window is narrower. James's panel was
    // wide (a tree column and lanes side by side, PaneTraceView.narrowBelow and up), where bars drawn at a width measured
    // before held the trace at that width once the panel got narrower (before the fix: drawn 566 in a panel 386 wide):
    // so the window is made wide enough for that first
    let frame = window.frame
    window.setFrame(NSRect(x: frame.minX, y: frame.minY, width: 1700, height: frame.height), display: true)
    await settle(0.6)
    nav.panels.split(.h, content: PanelContent(kind: .pane, pane: .ext("trace", open: "trace", target: .object([:]))))
    let beside = nav.panels.focused
    await until(4) { model.shownPane(nav.panels.tree.leaves.first { $0.id == beside }) != nil }
    model.paneHub?.take(Frame(paneCtl: .init(opened: .init(format: "PANE_FORMAT_BLOCKS", title: "Trace"), pane: .init("pane_trace"))))
    await settle(1.0)
    func fits() -> (Bool, String) {
        let room = PanelKeys.frames[beside]?.width ?? 0, drawn = TraceProbe.width["tr"] ?? 0
        return (drawn > 0 && drawn <= room + 1, "drawn \(Int(drawn)) in a panel \(Int(room)) wide")
    }
    let wide = fits()
    let roomWide = PanelKeys.frames[beside]?.width ?? 0
    window.setFrame(NSRect(x: frame.minX, y: frame.minY, width: 1700 - 360, height: frame.height), display: true)
    await settle(1.2)
    let narrow = fits()
    let roomNarrow = PanelKeys.frames[beside]?.width ?? 0
    window.setFrame(frame, display: true)
    await settle(0.6)
    check("trace fit: a wide trace beside the thread fits its panel, and still does once the window is 360 points narrower",
          wide.0 && narrow.0 && roomWide >= PaneTraceView.narrowBelow && roomNarrow < roomWide,
          "before: \(wide.1); after: \(narrow.1)")
    nav.panels.close(beside)
    nav.panels.focus(thread)
    window.makeFirstResponder(nil)
    await settle(0.5)
}
