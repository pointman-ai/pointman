import AppKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// A long reply sent in a side thread (James, thread 1018 [16905]: "pasting and sending this message caused the thread to
// scroll down a lot and (I guess due to auto collapse behind show more) the thread disappeared"; his paste, [16899], was
// 40 lines of Terminal output in a code block). Against a core of its own: the side thread of a long post with three
// replies; the paste goes in the side thread's reply box as ⌘V puts it, Return sends it, and core answers after 400 ms.
// From Return on, the side panel's scroll view is read every 50 ms: what of it is drawn in its visible part, and whether
// your new post is. `KEYS_SMOKE_ONLY=sidelong` runs just these; with KEYS_SMOKE_SHOTS set, the panel as it goes is kept
// as sidelong-<ms>.png, and its readings as sidelong.txt.

/// James's paste in [16899], as he sent it (its closing fence one backtick longer than its opening, as his was).
let sideLongPaste: String = {
    let head = #"""
    ```
    Last login: Mon Oct  5 16:49:38 on console
    james@Jamess-MacBook-Air ~ % pgrep -lf pointman; launchctl list | grep -i -E "pointman|messageboard"; tail -30 ~/Library/Logs/message-board-node.log
    -\#t78\#tai.aurelio.pointman.node
    12589\#t0\#tapplication.ai.aurelio.messageboard.mac.481876.481892
    """#
    let taking = #"INFO pointman::stream: now taking ["node_ping", "secret_read", "secret_save", "secret_reseal", "secret.reveal", "agent.wake", "agent.prompt", "agent.stop", "agent.run", "terminal.open", "terminal.drive", "session.answer", "permission.add", "permission.list", "spawn", "despawn", "rename_agent", "agent.profile", "health.check", "health.fix", "extension.install", "extension.remove", "agents.register", "agents.move", "mcp.changed", "file.offer", "file.fetch", "file.upload", "cam.clip", "cam.list", "cam.still", "obs.add", "obs.status", "pane.open", "screen.list", "screen.show", "screen.still"]"#
    let logs: [String] = [
        "INFO pointman::stream: GET /v1/node/vault 403 284.3 ms",
        "WARN pointman::extensions::host: extension opendesign stopped (opendesign runs on Python, which this node gets from uv, and it hasn't uv); starting it again in 60 s",
        "INFO pointman::stream: GET /v1/node/vault 403 237.8 ms",
        "WARN pointman::extensions::host: extension opendesign stopped (opendesign runs on Python, which this node gets from uv, and it hasn't uv); starting it again in 60 s",
        "INFO pointman::jobs: command 9032 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::jobs: command 9033 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::jobs: command 9034 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::jobs: command 9035 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::extensions::install: Cairn 0.1.0 installed from core in /Users/james/.local/share/message-board/extensions/cairn/0.1.0",
        "INFO pointman::jobs: command 9032 (extension.install) done in 1358.9 ms",
        "INFO pointman::jobs: command 9036 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::jobs: command 9037 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::jobs: command 9038 (extension.install) for machine jamess-macbook-air",
        "INFO pointman::jobs: command 9039 (health.check) for machine jamess-macbook-air",
        "INFO pointman::stream: GET /v1/node/vault 403 395.2 ms",
        "INFO pointman::jobs: command 9039 (health.check) done in 685.0 ms",
        "INFO pointman::jobs: command 9040 (health.fix) for machine jamess-macbook-air",
        "INFO pointman::extensions::install: Camera 0.1.2 installed from core in /Users/james/.local/share/message-board/extensions/cam/0.1.2",
        "INFO pointman::extensions::host: extension cam 0.1.2 running (pid Some(12141))",
        taking,
        "INFO pointman::jobs: command 9033 (extension.install) done in 7177.0 ms",
        "INFO pointman::extensions::install: Loupe 0.1.0 installed from core in /Users/james/.local/share/message-board/extensions/loupe/0.1.0",
        "INFO pointman::jobs: command 9034 (extension.install) done in 8304.5 ms",
        "INFO pointman::extensions::install: OBS 0.1.0 installed from core in /Users/james/.local/share/message-board/extensions/obs/0.1.0",
        "INFO pointman::health::report: health: jamess-macbook-air's pointman-node is updated to e6c04db and restarting",
        "INFO pointman::extensions::host: extension obs 0.1.0 running (pid Some(12142))",
        taking,
        "INFO pointman::jobs: command 9035 (extension.install) done in 13303.7 ms",
        "INFO pointman::jobs: command 9040 (health.fix) done in 9970.3 ms",
        "INFO pointman: stopping",
    ]
    var lines = head.components(separatedBy: "\n")
    for (i, line) in logs.enumerated() {
        lines.append(String(format: "2026-10-21T06:%02d:%02d.%06dZ  ", 18 + i / 10, (i * 7) % 60, 345_418 + i * 1_001) + line)
    }
    lines.append("````")
    return lines.joined(separator: "\n")
}()

/// Core for the long reply: a thread's side thread, and a reply answered after `delay` as core answers it (with what was
/// sent), in the side thread from then on.
struct SideLongStub: ClientTransport {
    let delay: Duration
    let sent: Locked<[String]>
    let answer: @Sendable (_ method: String, _ path: String, _ body: [String: Any]?) -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = baseURL.path + (request.path ?? "")
        sent.withLock { $0.append("\(request.method.rawValue) \(path)") }
        var json: [String: Any]?
        if let body, let data = try? await Data(collecting: body, upTo: 1 << 20) {
            json = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        }
        if operationID == "createPost" { try? await Task.sleep(for: delay) }
        let (status, data) = answer(request.method.rawValue, path, json)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// What the side panel shows at a moment: where its clip view is in its posts, and what's drawn in sight.
struct SideReading {
    let ms: Int
    let top: CGFloat, height: CGFloat, content: CGFloat
    /// the controls (KeyViewProxy) and texts in sight
    let controls: Int, texts: Int
    /// the new post's text in sight (the sending row's or the sent post's)
    let mine: Bool
    let sending: Bool

    var empty: Bool { controls == 0 && texts == 0 }
    var line: String {
        "\(ms) ms: at \(Int(top)) of \(Int(content)) (shows \(Int(height))), \(controls) controls and \(texts) texts in sight, "
            + "\(mine ? "your post in sight" : "your post out of sight")\(sending ? ", sending" : "")\(empty ? ", EMPTY" : "")"
    }
}

/// The long reply's checks (above). A thread and its side thread open in two panels; the reply box gets the paste.
@MainActor func sideLongChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("long side reply: an API", false); return }
    let now = Date().timeIntervalSince1970
    model.adoptConfig(AppConfig(version: 901, values: [AppConfig.vimKey: .bool(false)]))   // Return sends
    let james = member(9, "james", "James Briggs", kind: "human"), loupe = member(6, "loupe", "Loupe")
    let rootText = "@james the Air's node still hasn't connected. It was last seen at 14:21 your time, before the reinstall. "
        + "Until it connects, nothing can spawn there.\n\nOn the Air, open **Settings › This Mac** and switch it **off, then on**. "
        + "If it already looks on, please send a screenshot of that page so I can see what it says.\n\nThere's a separate bug in "
        + "that list. /spawn offers every machine that has ever reported an agent session, and those entries never expire. That's "
        + "why the old **Jamess-MacBook-Pro-7** still shows, and why the Air can be missing even while it's online.\n\n@shipwright "
        + "this one is core. `spawning.machines()` (src/messageboard/server/spawning.py:94) reads `machine_sessions` with no age "
        + "limit and no node check. It should list the nodes that take `spawn`, online ones first."
    let replies: [(Int, Bool, String)] = [
        (1891, true, "now @loupe ?"),
        (1892, false, "@james not yet: as of 07:07 UTC the Air's node is still offline, last seen 14:21 your time."),
        (1893, true, "`pointman-node` doesn't appear under files and folders"),
    ]
    let thread = decode(ForumThread.self, ["id": 108, "channel_id": 3, "title": "Bug reports", "author": james,
                                           "created_at": now - 86_400, "kind": "thread", "last_post_at": now, "reply_count": 1,
                                           "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    let root = decode(Message.self, ["id": 1890, "channel_id": 3, "thread_id": 108, "author": loupe, "body": rootText, "kind": "message",
                                     "meta": [:], "created_at": now - 600, "deleted": false, "reply_count": 0, "attachments": [],
                                     "attachment_count": 0, "reactions": [], "mentions": [],
                                     "side": ["count": 3, "last_at": now - 60, "last_id": 1893, "people": ["james", "loupe"], "unread": 0]])
    model.threadCache[108] = ThreadDetail(thread: thread, posts: [root])

    let posted = Locked<String?>(nil), sent = Locked<[String]>([])
    // the typed calls' answers (TYPES-11): posts by their ids, the root's side thread in its activity, the people in Linked
    @Sendable func out(_ id: Int, _ text: String, james: Bool, side: Bool) -> [String: Any] {
        var p: [String: Any] = ["id": ["value": "post_\(id)"], "thread": ["value": "thr_108"], "author": ["value": james ? "mem_9" : "mem_6"],
                                "createdAt": ISO8601DateFormatter().string(from: Date(timeIntervalSince1970: now - 600 + Double(id - 1890) * 60)),
                                "blocks": [["text": ["markdown": text]]]]
        if side { p["sideOf"] = ["value": "post_1890"]; p["replyTo"] = ["value": "post_1890"] }
        return p
    }
    let linked: [String: Any] = [
        "members": [["id": ["value": "mem_9"], "handle": "james", "name": "James Briggs", "kind": "KIND_PERSON"],
                    ["id": ["value": "mem_6"], "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"]],
        "threads": [["id": ["value": "thr_108"], "channel": ["value": "ch_3"], "title": "Bug reports"]]]
    @Sendable func json(_ value: Any) -> Data { (try? JSONSerialization.data(withJSONObject: value)) ?? Data() }
    BoardV1.answer(api, with: SideLongStub(delay: .milliseconds(400), sent: sent) { method, path, body in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_108"), path.contains("side_of=post_1890") {
            var posts = [out(1890, rootText, james: false, side: false)]
            posts += replies.map { out($0.0, $0.2, james: $0.1, side: true) }
            if let mine = posted.withLock({ $0 }) { posts.append(out(1899, mine, james: true, side: true)) }
            return (200, json(["posts": posts, "linked": linked]))
        }
        if method == "POST", path.hasSuffix("/next/v1/workspaces/ws_1/posts") {   // its words are its first block's
            let blocks = body?["blocks"] as? [[String: Any]] ?? []
            let text = (blocks.first?["text"] as? [String: Any])?["markdown"] as? String ?? ""
            posted.withLock { $0 = text }
            return (201, json(["post": out(1899, text, james: true, side: true), "linked": linked]))
        }
        if method == "GET", path.contains("/posts?"), path.contains("thread=thr_108") { return (200, Data("{}".utf8)) }   // nothing newer
        if method == "GET", path.contains("/threads/thr_108") {               // the thread, its root's side thread on it
            return (200, json(["thread": ["id": ["value": "thr_108"], "channel": ["value": "ch_3"], "title": "Bug reports",
                                          "createdAt": "2026-10-21T06:00:00Z"],
                               "posts": [out(1890, rootText, james: false, side: false)],
                               "activity": [["post": ["value": "post_1890"],
                                             "side": ["count": 3, "lastAt": "2026-10-21T07:09:00Z", "last": ["value": "post_1893"],
                                                      "people": [["value": "mem_9"], ["value": "mem_6"]]]]],
                               "linked": linked]))
        }
        if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
        if method == "POST", path.hasSuffix("/follows") { return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8)) }
        if method == "PATCH", path.hasSuffix("/readState") { return (200, Data("{}".utf8)) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))

    // the thread in one panel, then its side thread beside it, typing in its reply box
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    nav.show(thread: 108)
    window.makeFirstResponder(nil)
    await settle(1.2)
    func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    /// the panels' own scroll views (not a code block's, inside one), tall enough to be a panel's
    func panelScrolls() -> [NSScrollView] {
        all(window.contentView!).compactMap { $0 as? NSScrollView }
            .filter { $0.superview?.enclosingScrollView == nil && $0.frame.height > 200 && $0.window != nil }
    }
    // in a panel of its own, as side threads opened when this was written (now ⇧⌘O's way; MB-592)
    SideThreads.open(SideRef(thread: 108, root: 1890))
    for _ in 0..<24 where nav.panels.focusedSide != SideRef(thread: 108, root: 1890) { await settle(0.25) }
    nav.panels.moveSideOut()
    for _ in 0..<24 where nav.panels.focusedPanel?.content != .side(108, root: 1890) { await settle(0.25) }
    SideThreads.typingIn = 1890                                     // its reply box typing in its own panel, as it opened
    nav.replyFocus = true
    @MainActor func replyBox() -> NSTextView? { textView(window).flatMap { $0.isFieldEditor ? $0 : nil } }
    for _ in 0..<16 where replyBox() == nil { await settle(0.25) }
    await settle(1.0)
    // the side thread's posts: the panel's scroll view over the reply box that has the keys
    let boxAt = replyBox().map { $0.convert($0.bounds, to: nil).midX }
    guard let box = replyBox(), let x = boxAt,
          let scroll = panelScrolls().first(where: { let f = $0.convert($0.bounds, to: nil); return f.minX <= x && x <= f.maxX }) else {
        check("long side reply: its side thread opens beside the thread, typing", false,
              "focused \(String(describing: nav.panels.focusedPanel?.content)), scroll views \(panelScrolls().count), reply box \(replyBox() != nil)")
        return
    }

    @MainActor func reading(_ ms: Int) -> SideReading {
        let clip = scroll.contentView, seen = clip.bounds
        let controls = clip.subviews.filter { "\(type(of: $0))" == "KeyViewProxy" && $0.frame.intersects(seen) }.count
        let texts = selectableTexts(clip).filter { $0.window != nil && seen.intersects($0.convert($0.bounds, to: clip)) }
        let mine = texts.contains { $0.stringValue.contains("Last login: Mon Oct") }
        return SideReading(ms: ms, top: seen.minY, height: seen.height, content: scroll.documentView?.frame.height ?? 0,
                           controls: controls, texts: texts.count, mine: mine, sending: !(model.outbox[108] ?? []).isEmpty)
    }
    let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"]
    /// The side panel (its posts and its reply box) as drawn, into KEYS_SMOKE_SHOTS.
    @MainActor func shoot(_ name: String) {
        guard let shots, let image = capture(window), let root = window.contentView?.superview else { return }
        let panel = scroll.convert(scroll.bounds, to: nil), scale = Double(image.width) / root.bounds.width
        let crop = CGRect(x: panel.minX * scale, y: 0, width: panel.width * scale, height: (root.bounds.height - 0) * scale)
        guard let part = image.cropping(to: crop),
              let png = NSBitmapImageRep(cgImage: part).representation(using: .png, properties: [:]) else { return }
        try? png.write(to: URL(fileURLWithPath: shots).appendingPathComponent("sidelong-\(name).png"))
    }

    // the paste, as ⌘V puts it (a pasteboard of its own), then Return
    let board = NSPasteboard.withUniqueName()
    board.clearContents()
    board.setString(sideLongPaste, forType: .string)
    let took = box.readSelection(from: board)
    await settle(1.0)
    let opened = reading(0)
    shoot("0-typed")
    await press("enter", window: window, gap: 0)
    let start = Date()
    var readings: [SideReading] = []
    let keep: Set<Int> = [100, 300, 500, 700, 1000, 1500, 3000]
    var kept: Set<Int> = []
    while Date().timeIntervalSince(start) < 4.0 {
        await settle(0.05)
        let ms = Int(Date().timeIntervalSince(start) * 1000)
        readings.append(reading(ms))
        if let at = keep.first(where: { ms >= $0 && !kept.contains($0) }) {
            kept.insert(at)
            shoot("\(at)")
        }
    }
    let last = reading(Int(Date().timeIntervalSince(start) * 1000))
    shoot("4000")
    let lines = ["opened: \(opened.line)"] + readings.map(\.line) + ["last: \(last.line)"]
    if let shots { try? lines.joined(separator: "\n").write(toFile: shots + "/sidelong.txt", atomically: true, encoding: .utf8) }

    let reply = posted.withLock { $0 } ?? ""
    let sendingAt = readings.firstIndex(where: \.sending)
    let sentAt = sendingAt.flatMap { from in readings[from...].firstIndex { !$0.sending } }
    let after = sentAt.map { Array(readings[$0...]) } ?? []
    let blank = readings.filter(\.empty)
    let lost = after.filter { !$0.mine }
    check("long side reply: the paste goes in whole and is posted in the side thread", took && reply == sideLongPaste,
          "pasted \(took), posted \(reply.count) of \(sideLongPaste.count) characters")
    check("long side reply: the side panel never shows an empty panel as it's sent",
          blank.isEmpty && !last.empty, blank.prefix(3).map(\.line).joined(separator: "; ") + (blank.isEmpty ? last.line : ""))
    check("long side reply: your new post stays in sight once it's sent, folded as a long post is",
          sentAt != nil && lost.isEmpty && last.mine,
          (lost.first?.line ?? last.line) + "; \(lost.count) of \(after.count) readings after it was sent without it")
    for r in readings where r.ms < 1600 || r.empty { print("  ", r.line) }
    print("   last:", last.line)

    // the same shrink by hand: your post opened (Show more), the panel at its end, then Show less
    withAnimation(.snappy(duration: 0.2)) { OpenPosts.shared.toggle(1899) }
    await settle(1.0)
    if let doc = scroll.documentView {
        scroll.contentView.scroll(to: NSPoint(x: 0, y: max(0, doc.frame.height - scroll.contentView.bounds.height)))
        scroll.reflectScrolledClipView(scroll.contentView)
    }
    await settle(0.8)
    let opened2 = reading(0)
    shoot("5-opened")
    withAnimation(.snappy(duration: 0.2)) { OpenPosts.shared.toggle(1899) }
    var folding: [SideReading] = []
    let foldStart = Date()
    while Date().timeIntervalSince(foldStart) < 2.0 {
        await settle(0.05)
        folding.append(reading(Int(Date().timeIntervalSince(foldStart) * 1000)))
    }
    shoot("6-folded")
    let folded = reading(2000)
    if let shots {
        let more = ["show more, at the end: \(opened2.line)"] + folding.map(\.line) + ["folded: \(folded.line)"]
        try? (lines + more).joined(separator: "\n").write(toFile: shots + "/sidelong.txt", atomically: true, encoding: .utf8)
    }
    check("long side reply: Show less on your post at the panel's end leaves it in sight, never an empty panel",
          !folding.contains(where: \.empty) && folded.mine,
          "opened at its end: \(opened2.line); \(folding.first(where: \.empty)?.line ?? folded.line)")
}
