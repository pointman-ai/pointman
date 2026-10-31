import AppKit
import SwiftUI

// The waterfall block's keys (EXT-53, keys.toml's trace.*; James 17979 [18056]): the real trace (thread 17856's security
// work, ios/MessageBoardTests/Panes/trace-17856.json, the block as the node sends it) in a pane as the Mac draws one
// (PaneView, its blocks, the trace filling the pane), in a window of its own off screen, taking real keyDowns: j/k move,
// h/l fold and unfold, ↩ opens a span's card and asks its extension for its input and output, Esc closes it, z fits the
// time to a row, / filters, ⇧H folds back to agents. What it shows is read from TraceProbe. With KEYS_SMOKE_SHOTS set, the trace folded to agents and
// with @pm-cli's second run open and an error's card, by day and by night. `KEYS_SMOKE_ONLY=trace` runs just these.

@MainActor func traceChecks(model: AppModel, main: NSWindow) async {
    final class Sent: PaneLink {
        var events: [[String: Any]] = []
        var frames: [Frame] = []
        func send(_ frame: Frame) {
            frames.append(frame)
            if let e = paneEvent(frame) { events.append(e) }
        }
    }
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../../ios/MessageBoardTests/Panes/trace-17856.json").standardizedFileURL
    guard let data = try? Data(contentsOf: file), let typed = try? BoardV1.decode(Components.Schemas.Block.self, from: data),
          let block = TypedBlocks.dict(typed) else {
        check("trace: the fixture", false, file.path)
        return
    }
    TraceProbe.on = true
    let sent = Sent()
    let pane = PaneSession(PaneOpened(id: "pane_trace", extension: "trace", machine: "mac-m4", state: "open", format: .blocks,
                                      title: "Trace", snapshot: .init(format: .blocks, title: "Trace", blocks: .array([block]),
                                                                      content: .init(blocks: [typed]))),
                           link: sent)
    let rect = NSRect(x: -9000, y: 100, width: 1280, height: 820)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("trace-smoke")          // not the main window: PanelKeys leaves it be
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

    func seen() -> TraceProbe.Seen? { TraceProbe.seen["tr"] }
    func keys(_ specs: String...) async {
        for s in specs { await press(s, window: window, gap: 0.15) }
        await settle(0.3)
    }
    func shots(_ name: String) async {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let kept = UserDefaults.standard.string(forKey: Look.key)
        defer {
            UserDefaults.standard.set(kept, forKey: Look.key)
            ActiveLook.shared.reload()
        }
        for (look, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            UserDefaults.standard.set(look == "light" ? "day" : "night", forKey: Look.key)     // Pointman's Day and Night
            ActiveLook.shared.reload()
            window.appearance = NSAppearance(named: appearance)
            await settle(0.8)
            guard let image = capture(window) else { continue }
            let rep = NSBitmapImageRep(cgImage: image)
            let url = URL(fileURLWithPath: dir).appending(path: "mac-trace-\(name)-\(look).png")
            try? rep.representation(using: .png, properties: [:])?.write(to: url)
            print("shot:", url.path)
        }
        window.appearance = nil
    }

    let agents = ["a:pm-cli", "a:cairn", "a:editor", "a:search", "a:routeman", "a:secfix-spark", "a:secfix-libs"]
    let start = seen()
    check("trace: folded to its 7 agents, the first selected, and the rows have the keys",
          start?.rows == agents && start?.selected == "a:pm-cli" && start?.rowsHaveKeys == true,
          "rows \(start?.rows ?? []), selected \(start?.selected ?? "none"), keys \(start?.rowsHaveKeys ?? false)")
    await shots("folded")

    await keys("j", "j")
    let down = seen()?.selected
    await keys("k", "k")
    check("trace: j and k move down and up", down == "a:editor" && seen()?.selected == "a:pm-cli",
          "j j → \(down ?? "none"), k k → \(seen()?.selected ?? "none")")

    // l unfolds, l again goes to the first run, h goes back up, h folds
    await keys("l")
    let opened = seen()?.rows ?? []
    await keys("l")
    let child = seen()?.selected
    await keys("h")
    let up = seen()?.selected
    await keys("h")
    check("trace: l unfolds @pm-cli (its 2 runs), l goes into it, h back up, h folds it",
          opened.prefix(3) == ["a:pm-cli", "r:5220", "r:5251"] && opened.count == 9 && child == "r:5220" && up == "a:pm-cli"
            && seen()?.rows == agents,
          "l → \(opened.count) rows, l → \(child ?? "none"), h → \(up ?? "none"), h → \(seen()?.rows.count ?? 0) rows")

    // the axis fits what's open: @pm-cli's second run, by its keys
    await keys("l", "j", "j", "l")
    let fitted = seen()?.axis
    check("trace: opening Run 5251 fits the axis to it", seen()?.selected == "r:5251" && fitted?.from == 568_207,
          "selected \(seen()?.selected ?? "none"), axis from \(fitted?.from ?? -1) to \(fitted?.to ?? -1)")

    // into its first group (Bash ×2), opened with l, and to the error in it: ↩ opens its card and asks for its input
    let error = "t:toolu_016UE4HZiyVHjT8wZUgd9vxT"
    await keys("j")
    let group = seen()?.selected
    await keys("l", "j", "j", "j", "j")
    let onError = seen()?.selected
    sent.events.removeAll()
    await keys("enter")
    let card = seen()?.card
    let asked = sent.events.last
    // the extension's answer: the span put again with its input and output (made up here: the fixture keeps none of the
    // real runs')
    let input = #"{"command": "grep -c 'AAA Certificate Services' cacert.pem", "description": "Check the bundle"}"#
    var span = typed.view?.waterfall?.spans?.first { $0.id == error } ?? .init()
    span.input = input
    span.output = "0\n(grep exits 1 when it finds nothing)"
    pane.receive(Frame(pane: .init(edit: .init(edits: [.init(putItems: .init(block: "tr", items: [.init(span: span)]))]),
                                   pane: .init("pane_trace"), seq: "1")))
    await settle(0.5)
    var filled: String?
    if case .array(let blocks)? = pane.content, case .waterfall(let t)? = PaneBlocks.decode(.array(blocks)).blocks.first?.kind {
        filled = t.spans.first { $0.id == error }?.input
    }
    await shots("agent-open-card")
    check("trace: ↩ on a span opens its card and sends open {block, span}; the extension's edit fills it in",
          group?.hasPrefix("g:") == true && onError == error && card == error && asked?["kind"] as? String == "open"
            && asked?["block"] as? String == "tr" && asked?["span"] as? String == error && filled == input
            && seen()?.card == error && !pane.stale,
          "group \(group ?? "none"), on \(onError ?? "none"), card \(card ?? "none"), sent \(asked ?? [:]), "
            + "input after the edit \(filled == input ? "in" : "missing"), stale \(pane.stale)")
    await keys("k")
    let follows = seen()?.card
    await keys("escape")
    check("trace: the card follows j/k, and Esc closes it", follows == seen()?.selected && follows != error && seen()?.card == nil,
          "k → card on \(follows ?? "none"), Esc → \(seen()?.card ?? "closed")")

    // z fits the time to the row, z again lets it go
    await keys("z")
    let pinned = seen()?.pinned, pinnedAxis = seen()?.axis
    await keys("z")
    check("trace: z fits the time axis to the row, z again back to what's open",
          pinned != nil && pinned == seen()?.selected && pinnedAxis?.from != fitted?.from && seen()?.pinned == nil,
          "z → \(pinned ?? "none") from \(pinnedAxis?.from ?? -1), z → \(seen()?.pinned ?? "none")")

    // / filters by name: typing narrows the rows, Esc clears it and gives the rows the keys back
    await keys("/")
    let filtering = seen()?.filtering
    await keys("w", "e", "b", "f", "e", "t", "c", "h")
    let matched = seen()
    await keys("escape")
    check("trace: / filters by name as you type, Esc clears it",
          filtering == true && matched?.filter == "webfetch" && (matched?.rows.count ?? 0) > 0
            && (matched?.rows.count ?? 0) < 60 && seen()?.filter == "" && seen()?.rowsHaveKeys == true,
          "/ → filtering \(filtering ?? false), typed \(matched?.filter ?? "") → \(matched?.rows.count ?? 0) rows, "
            + "Esc → \"\(seen()?.filter ?? "?")\", keys back \(seen()?.rowsHaveKeys ?? false)")

    // ⇧H folds everything back to agents, keeping the agent the selection was in
    await keys("shift+h")
    check("trace: ⇧H folds back to the agents", seen()?.rows == agents && seen()?.selected == "a:pm-cli",
          "\(seen()?.rows.count ?? 0) rows, selected \(seen()?.selected ?? "none")")

    // EXT-65: the pane opened on two machines is one waterfall of both machines' agents, and ↩ on the second machine's
    // span asks that machine's pane, with its own ids
    if case .object(let o) = block, case .array(let all)? = o["spans"] {
        let mine: Set<String> = ["pm-cli", "cairn", "editor"]
        func part(_ keep: Bool, shift: Double, started: String) -> JSONValue {
            var b = o
            b["spans"] = .array(all.compactMap { v -> JSONValue? in
                guard case .object(var s) = v, mine.contains(s["agent"]?.string ?? "") == keep else { return nil }
                if let t = s["start_ms"]?.double { s["start_ms"] = .number(t - shift) }
                if let t = s["end_ms"]?.double { s["end_ms"] = .number(t - shift) }
                return .object(s)
            })
            b["started"] = .string(started)
            return .array([.object(b)])
        }
        let each = [("pane_m4", "mac-m4", part(true, shift: 0, started: "2026-10-22T02:18:00Z")),
                    ("pane_nix", "nixos", part(false, shift: 30_000, started: "2026-10-22T02:18:30Z"))].map { id, m, blocks in
            PaneOpened(id: id, extension: "trace", machine: m, state: "open", format: .blocks, title: "Trace",
                       snapshot: .init(format: .blocks, title: "Trace", blocks: blocks))
        }
        var first = each[0]
        first.group = each
        let groupSent = Sent()
        let lead = PaneSession(first, link: groupSent)
        window.contentView = NSHostingView(rootView: PaneView(pane: lead)
            .environment(model)
            .environment(\.panelFocused, true)
            .background(Color(nsColor: .windowBackgroundColor))
            .lookScheme())
        await settle(1.5)
        let g = TraceProbe.seen["group"]
        check("trace: a pane on two machines is one waterfall of both machines' agents",
              g?.rows == ["mac-m4/a:pm-cli", "mac-m4/a:cairn", "mac-m4/a:editor", "nixos/a:search", "nixos/a:routeman",
                          "nixos/a:secfix-spark", "nixos/a:secfix-libs"] && g?.rowsHaveKeys == true,
              "rows \(g?.rows ?? []), keys \(g?.rowsHaveKeys ?? false)")
        await shots("group")
        await press("j", "j", "j", "l", "j", window: window, gap: 0.15)
        await settle(0.3)
        let onRun = TraceProbe.seen["group"]?.selected
        groupSent.frames.removeAll()
        await press("enter", window: window)
        await settle(0.3)
        let asked = groupSent.frames.last
        let event = asked.flatMap(paneEvent)
        check("trace: ↩ on the second machine's span asks that machine's pane, with its own ids",
              onRun?.hasPrefix("nixos/r:") == true && asked?.pane?.pane?.id == "pane_nix" && event?["kind"] as? String == "open"
                && event?["block"] as? String == "tr" && (event?["span"] as? String).map { "nixos/" + $0 } == onRun,
              "on \(onRun ?? "none"), sent to \(asked?.pane?.pane?.id ?? "nothing"): \(event ?? [:])")
    }

    window.orderOut(nil)
    TraceProbe.on = false
    main.makeKey()
    await settle(0.3)
}

/// A pane input's event as the node reads it (its fields, and its kind); nil for any other frame.
func paneEvent(_ frame: Frame) -> [String: Any]? {
    guard let input = frame.pane?.input else { return nil }
    var event = input.fields.flatMap { try? BoardV1.protoEncoder.encode($0) }
        .flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] } ?? [:]
    event["kind"] = input.kind
    return event
}
