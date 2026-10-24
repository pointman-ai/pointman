import SwiftUI
import XCTest
@testable import MessageBoard

/// Renders of replies and side threads (docs/dev/replies.md), as the screens draw them from a stand-in core: a thread
/// whose posts have quotes and a side thread's line, the side thread open (beside the thread in the iPad's tiles,
/// pushed in on the iPhone), and the inbox's For you and Followed, light and dark. PNGs go to REPLY_RENDER_DIR
/// (TEST_RUNNER_REPLY_RENDER_DIR); without it, skipped.
@MainActor
final class ReplyRenderTests: XCTestCase {
    private let at = "2026-10-18T04:38:00Z"

    // the people: James, Loupe and Replycore, as Linked names them
    private let james = 1, loupe = 2, replycore = 3
    private var people: [[String: Any]] {
        [Typed.member(1, "james", name: "James", kind: "person"), Typed.member(2, "loupe", name: "Loupe"),
         Typed.member(3, "replycore", name: "Replycore")]
    }

    /// A typed post in thread 649 (or `thread`), with what it answers (`extra`: replyTo, sideOf, alsoInThread).
    private func post(_ id: Int, _ by: Int, _ text: String, minute: Int, _ extra: [String: Any] = [:], thread: Int = 649) -> [String: Any] {
        Typed.post(id, thread: thread, author: by, text: text, at: "2026-10-18T04:\(String(format: "%02d", minute)):00Z", extra: extra)
    }

    /// What a post answers, by its id: its quote comes from the answered post's summary in Linked.
    private func quote(_ id: Int) -> [String: Any] { ["replyTo": Typed.id("post", id)] }
    private func side(_ root: Int, _ extra: [String: Any] = [:]) -> [String: Any] {
        extra.merging(["sideOf": Typed.id("post", root)]) { a, _ in a }
    }

    /// the posts the quotes name, as Linked summarizes them
    private var quoted: [[String: Any]] {
        [Typed.postSummary(649, thread: 649, author: 1, preview: "Busy threads lose track"),
         Typed.postSummary(901, thread: 649, author: 2, preview: "Three ways to do it, from the research. My pick is a reply link on every post plus optional side threads."),
         Typed.postSummary(906, thread: 649, author: 1, preview: "Keep docs in Spacesheep please.")]
    }

    private func linked(threads: [[String: Any]] = []) -> [String: Any] {
        Typed.linked(members: people, threads: [Typed.threadSummary(649, title: "UI/UX")] + threads,
                     channels: [Typed.channelSummary(3, name: "board-eng"), Typed.channelSummary(9, name: "replycore", kind: "dm")],
                     posts: quoted)
    }

    /// the thread's main stream: a question with a side thread under it, a quoted answer, and one shown from the side thread
    private var stream: [[String: Any]] {
        [post(649, james, "Busy threads lose track: can we get reply threads?", minute: 2),
         post(901, loupe, "Three ways to do it, from the research. My pick is a reply link on every post plus optional side threads.", minute: 10),
         post(902, james, "Go with the recommended structure.", minute: 21, quote(901)),
         post(908, replycore, "Core's half is pushed: reply_to, side_of and the follows.", minute: 40,
              side(901, quote(901).merging(["alsoInThread": true]) { a, _ in a })),
        ]
    }

    /// what's around the stream's posts: 901's side thread
    private var streamActivity: [[String: Any]] {
        [["post": Typed.id("post", 901),
          "side": ["count": 3, "lastAt": at, "last": Typed.id("post", 907), "people": [Typed.id("mem", 3), Typed.id("mem", 1)], "unread": 1]]]
    }

    /// the side thread under post 901: its root, then its replies, one answering another
    private var sidePosts: [[String: Any]] {
        [post(901, loupe, "Three ways to do it, from the research. My pick is a reply link on every post plus optional side threads.", minute: 10),
         post(905, replycore, "Taking your schema names as they are.", minute: 30, side(901, quote(901))),
         post(906, james, "Keep docs in Spacesheep please.", minute: 33, side(901)),
         post(907, loupe, "Done: the spec is a page of the same site.", minute: 38, side(901, quote(906))),
        ]
    }

    private var threadOut: [String: Any] {
        Typed.thread(649, title: "UI/UX", replies: 3, extra: ["createdAt": "2026-10-18T04:02:00Z", "lastPostAt": at])
    }

    private func inboxItem(_ why: String, _ p: [String: Any], unread: Bool) -> [String: Any] {
        ["post": p, "why": "WHY_\(why.uppercased())", "unread": unread]
    }

    /// A model on a stand-in core that answers the typed calls; `unread`: the thread's posts you haven't read. `reply`: a
    /// reply posted is answered after 400 ms as core answers one, with these words, in the side thread from then on.
    private func model(unread: Int = 0, reply: String? = nil, more: Int = 0) throws -> AppModel {
        let api = API(baseURL: URL(string: "https://replies-render-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"me": {"id": {"value": "mem_5"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#
        var head = threadOut
        head["unread"] = unread
        let thread: [String: Any] = ["thread": head, "posts": stream, "activity": streamActivity, "linked": linked()]
        let replied = reply.map { text in post(909, james, text, minute: 39, side(901, quote(901))) }
        let posted = Locked(false)
        let sideAll = sidePosts + (0..<more).map {                 // more replies than a screen shows
            post(920 + $0, $0 % 2 == 0 ? self.james : self.loupe, "Reply \($0 + 4) in the side thread, one line of it.", minute: 40, side(901))
        }
        let sideLinked = linked()
        let follows: [String: Any] = [
            "follows": [["post": Typed.id("post", 901), "thread": Typed.id("thr", 649), "latest": Typed.id("post", 907), "unread": 2,
                         "reason": "REASON_REPLIED", "followedAt": at],
                        ["post": Typed.id("post", 870), "thread": Typed.id("thr", 649), "latest": Typed.id("post", 871), "done": true,
                         "reason": "REASON_STARTED", "followedAt": at]],
            "linked": Typed.linked(members: people, threads: [Typed.threadSummary(649, title: "UI/UX")], posts: quoted + [
                Typed.postSummary(907, thread: 649, author: 2, preview: "Done: the spec is a page of the same site."),
                Typed.postSummary(870, thread: 649, author: 3, preview: "Should agents' answers default to the side thread that woke them?"),
                Typed.postSummary(871, thread: 649, author: 1, preview: "Yes, unless they say otherwise.")])]
        let inbox: [String: Any] = ["unread": 2, "items": [
            inboxItem("reply", post(902, loupe, "Building the recommended structure, phase 1.", minute: 22, quote(649)), unread: true),
            inboxItem("side", post(907, loupe, "Done: the spec is a page of the same site.", minute: 38, side(901)), unread: true),
            inboxItem("mention", post(910, replycore, "@james first cut is pushed.", minute: 41), unread: false),
            inboxItem("needs", post(911, loupe, "@james a key clash: which way?", minute: 44), unread: false),
            inboxItem("dm", post(912, replycore, "Tests and docs come next.", minute: 45, thread: 912), unread: false),   // a DM's: its own thread
        ], "linked": linked(threads: [Typed.threadSummary(912, channel: 9, title: "Core's tests")])]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/posts?"), path.contains("side_of=") {
                let all = (replied.flatMap { r in posted.withLock { $0 } ? [r] : nil } ?? [])
                return (200, Typed.json(["posts": sideAll + all, "linked": sideLinked]))
            }
            if method == "POST", path == Typed.path("/posts"), let replied {
                try await Task.sleep(for: .milliseconds(400))
                posted.withLock { $0 = true }
                return (201, Typed.json(["post": replied, "linked": sideLinked]))
            }
            if method == "GET", path.contains("/threads/thr_649") { return (200, Typed.json(thread)) }
            if method == "GET", path.contains("/follows") { return (200, Typed.json(follows)) }
            if method == "GET", path.contains("/inbox") { return (200, Typed.json(inbox)) }
            if method == "GET", path.contains("/needsYou") { return (200, Data("{}".utf8)) }
            if method == "POST" || method == "PATCH" { return (200, Data("{}".utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let members = [("james", "James", "person"), ("loupe", "Loupe", "agent"), ("replycore", "Replycore", "agent")]
        model.members = try members.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        model.threadCache[649] = V1Models.detail(try BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: Typed.json(thread)))
        model.channels = try [(3, "board-eng", "channel"), (9, "replycore", "dm")].map { id, name, kind in
            try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
                "id": id, "name": name, "kind": kind, "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": name]))
        }
        return model
    }

    /// Tiles of their own, never the test host's.
    private func tiles() throws -> TouchTiles {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "reply-render"))
        kept.removePersistentDomain(forName: "reply-render")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    /// One screen in a window of its own, drawn after `wait`, light then dark.
    private func shoot(_ name: String, in dir: URL, wait: Double = 2.5, _ screen: @escaping () throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderReplies() async throws {
        guard let dir = ProcessInfo.processInfo.environment["REPLY_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("REPLY_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let pad = UIDevice.current.userInterfaceIdiom == .pad
        if pad {
            // the thread, and its side thread in a tile beside it
            try await shoot("thread-side", in: dir) {
                let model = try self.model()
                model.columns = true
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                tiles.split(.h, content: .side(649, root: 901))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
            // its side thread inside the thread's own tile, beside it (James, thread 649 [18017]; MB-592): a tile with room
            // for two side by side, then a narrow one in a split, which stacks them
            try await shoot("side-inside", in: dir, wait: 3) {
                let model = try self.model()
                model.columns = true
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                tiles.openSide(SideRef(thread: 649, root: 901))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
            try await shoot("side-inside-stacked", in: dir, wait: 3) {
                let model = try self.model()
                model.columns = true
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                tiles.split(.h, content: PanelContent(kind: .inbox))
                tiles.focus(tiles.tree.leaves[0].id)
                tiles.openSide(SideRef(thread: 649, root: 901))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
        } else {
            try await shoot("thread", in: dir) {
                let model = try self.model()
                return AnyView(NavigationStack { ThreadView(threadId: 649) }.environment(model).environment(try self.tiles()).lookScheme())
            }
            try await shoot("side", in: dir) {
                let model = try self.model()
                return AnyView(NavigationStack { SideThreadView(thread: 649, root: 901) }.environment(model).environment(try self.tiles()).lookScheme())
            }
        }
        // a side thread longer than the screen, at its newest reply: its header pinned over the replies (James, thread 649
        // [17184]; MB-573)
        try await shoot("side-pinned", in: dir, wait: 3) {
            let model = try self.model(more: 16)
            if pad {
                model.columns = true
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                tiles.split(.h, content: .side(649, root: 901))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
            return AnyView(NavigationStack { SideThreadView(thread: 649, root: 901) }.environment(model).environment(try self.tiles()).lookScheme())
        }
        // a post a jump landed on (James, thread 649 [14218]): the highlight, and its bar on the leading edge
        try await shoot("landed", in: dir, wait: 3) {
            let model = try self.model()
            if pad {
                model.columns = true
                model.detailRoot = .thread(649, focus: 902)
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
            return AnyView(NavigationStack { ThreadView(threadId: 649, focus: 902) }.environment(model).environment(try self.tiles()).lookScheme())
        }
        try await shoot("inbox", in: dir) {
            let model = try self.model()
            return AnyView(NavigationStack { InboxView() }.environment(model).environment(try self.tiles()).lookScheme())
        }
        try await shoot("inbox-followed", in: dir) {
            let model = try self.model()
            return AnyView(NavigationStack { InboxView(followed: true) }.environment(model).environment(try self.tiles()).lookScheme())
        }
    }

    /// Where opening a thread lands (MB-572; James, thread 649 [17099]), marked as a jump's post is: on the iPhone a thread
    /// pushed in at its newest post, one with posts you hadn't read at the first of them, and a side thread at its newest
    /// reply; on the iPad a thread picked in the list at its newest post in its tile, and its side thread beside it. PNGs go
    /// to OPEN_RENDER_DIR (TEST_RUNNER_OPEN_RENDER_DIR); without it, skipped.
    func testRenderOpenMarks() async throws {
        guard let dir = ProcessInfo.processInfo.environment["OPEN_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("OPEN_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if UIDevice.current.userInterfaceIdiom == .pad {
            try await shoot("open-newest", in: dir, wait: 3) {
                let model = try self.model()
                model.columns = true
                model.show(.thread(649))                    // its row in the list
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
            try await shoot("open-side", in: dir, wait: 3) {
                let model = try self.model()
                model.columns = true
                model.show(.thread(649))
                let tiles = try self.tiles()
                tiles.set(tiles.focused, content: .thread(649))
                tiles.split(.h, content: .side(649, root: 901))
                return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
            }
        } else {
            try await shoot("open-newest", in: dir, wait: 3) {
                AnyView(NavigationStack { ThreadView(threadId: 649) }.environment(try self.model()).environment(try self.tiles()).lookScheme())
            }
            try await shoot("open-unread", in: dir, wait: 3) {
                AnyView(NavigationStack { ThreadView(threadId: 649) }.environment(try self.model(unread: 2)).environment(try self.tiles())
                    .lookScheme())
            }
            try await shoot("open-side", in: dir, wait: 3) {
                AnyView(NavigationStack { SideThreadView(thread: 649, root: 901) }.environment(try self.model())
                    .environment(try self.tiles()).lookScheme())
            }
        }
    }
}

/// A long reply sent in a side thread (James, thread 1018 [16905]: "pasting and sending this message caused the thread to
/// scroll down a lot and (I guess due to auto collapse behind show more) the thread disappeared"): 40 lines of Terminal
/// output in a code block, as in [16899], sent with the reply box's Send, core answering after 400 ms. From Send on, the
/// side thread's scroll view is read every 50 ms; the screen as it goes goes to REPLY_RENDER_DIR as
/// iphone-side-long-<ms>.png, the readings as side-long.txt. Fails when the panel shows none of its posts, or ends
/// without your post in sight.
extension ReplyRenderTests {
    /// James's paste, its lines as long as his (his closing fence a backtick longer than its opening)
    static let paste: String = {
        var lines = ["```", "Last login: Mon Oct  5 16:49:38 on console",
                     #"james@Jamess-MacBook-Air ~ % pgrep -lf pointman; launchctl list | grep -i -E "pointman|messageboard"; tail -30 ~/Library/Logs/message-board-node.log"#,
                     "-\t78\tai.aurelio.pointman.node", "12589\t0\tapplication.ai.aurelio.messageboard.mac.481876.481892"]
        let logs = [
            "INFO pointman::stream: GET /v1/node/vault 403 284.3 ms",
            "WARN pointman::extensions::host: extension opendesign stopped (opendesign runs on Python, which this node gets from uv, and it hasn't uv); starting it again in 60 s",
            "INFO pointman::jobs: command 9032 (extension.install) for machine jamess-macbook-air",
            "INFO pointman::extensions::install: Cairn 0.1.0 installed from core in /Users/james/.local/share/message-board/extensions/cairn/0.1.0",
            "INFO pointman::jobs: command 9039 (health.check) done in 685.0 ms",
            #"INFO pointman::stream: now taking ["node_ping", "secret_read", "secret_save", "secret_reseal", "secret.reveal", "agent.wake", "agent.prompt", "agent.stop", "agent.run", "terminal.open", "terminal.drive", "session.answer", "permission.add", "permission.list", "spawn", "despawn"]"#,
        ]
        for i in 0..<34 { lines.append(String(format: "2026-10-21T06:%02d:%02d.%06dZ  ", 18 + i / 10, (i * 7) % 60, 345_418 + i * 1_001) + logs[i % logs.count]) }
        lines.append("````")
        return lines.joined(separator: "\n")
    }()

    func testLongSideReplyStaysInSight() async throws {
        guard let dir = ProcessInfo.processInfo.environment["REPLY_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("REPLY_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        Drafts.save(Self.paste, "side-901")                    // in the reply box as it opens, as pasted
        defer { Drafts.save("", "side-901") }
        let model = try self.model(reply: Self.paste)
        model.columns = false
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack { SideThreadView(thread: 649, root: 901) }
            .environment(model).environment(try self.tiles()).lookScheme())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(3))

        func all(_ v: UIView) -> [UIView] { [v] + v.subviews.flatMap(all) }
        let scroll = try XCTUnwrap(all(window).compactMap { $0 as? UIScrollView }
            .filter { $0.bounds.height > 300 }.max { $0.bounds.height < $1.bounds.height }, "the side thread's scroll view")
        func element(_ id: String, in object: NSObject) -> NSObject? {
            if (object as? UIAccessibilityIdentification)?.accessibilityIdentifier == id { return object }
            var children = (object.accessibilityElements as? [NSObject]) ?? []
            let n = object.accessibilityElementCount()
            if children.isEmpty, n != NSNotFound, n > 0 { children = (0..<n).compactMap { object.accessibilityElement(at: $0) as? NSObject } }
            if let view = object as? UIView { children += view.subviews }
            for c in children { if let found = element(id, in: c) { return found } }
            return nil
        }
        /// where the scroll view is in its posts, and whether its end (your post, the newest) is in sight
        func reading(_ ms: Int) -> (line: String, empty: Bool, end: Bool) {
            let top = scroll.contentOffset.y + scroll.adjustedContentInset.top
            let seen = scroll.bounds.height - scroll.adjustedContentInset.top - scroll.adjustedContentInset.bottom
            let content = scroll.contentSize.height
            let empty = top >= content - 20 || top + seen <= 20
            let end = top + seen >= content - 30 && !empty
            let sending = !(model.outbox[649] ?? []).isEmpty
            return ("\(ms) ms: at \(Int(top)) of \(Int(content)) (shows \(Int(seen)))\(sending ? ", sending" : "")\(empty ? ", EMPTY" : "")\(end ? ", at its end" : "")",
                    empty, end)
        }
        func shoot(_ name: String) throws {
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: false)
            }
            try XCTUnwrap(image.pngData()).write(to: dir.appendingPathComponent("iphone-side-long-\(name).png"))
        }
        try shoot("0-typed")
        // Send, pressed; where a unit test's host has no accessibility elements to press it by, what it does: the post
        // queued, the side thread to its bottom 50 ms later, then delivered by core and in the side thread
        var how = "Send pressed"
        if let send = element("send", in: window), send.accessibilityActivate() {
        } else {
            how = "Send's steps"
            Drafts.save("", "side-901")
            let id = model.queue(Self.paste, files: [], answer: PostAnswer(replyTo: 901, sideOf: 901, alsoInThread: false, quote: nil), in: 649)
            Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(50))
                let bottom = scroll.contentSize.height - scroll.bounds.height + scroll.adjustedContentInset.bottom
                scroll.setContentOffset(CGPoint(x: 0, y: max(-scroll.adjustedContentInset.top, bottom)), animated: true)
                guard let m = await model.deliver(id, in: 649) else { return }
                withAnimation(.easeOut(duration: 0.2)) {
                    _ = model.unqueue(id, in: 649)
                    model.sideArrived[901] = [m]
                }
            }
        }
        let start = Date()
        var lines: [String] = [], blank: [String] = [], sentAt: Int?, wasSending = false
        var kept: Set<Int> = []
        while Date().timeIntervalSince(start) < 4 {
            try await Task.sleep(for: .milliseconds(50))
            let ms = Int(Date().timeIntervalSince(start) * 1000), r = reading(ms)
            lines.append(r.line)
            if r.empty { blank.append(r.line) }
            let sending = !(model.outbox[649] ?? []).isEmpty
            if sentAt == nil, wasSending, !sending { sentAt = ms }
            wasSending = wasSending || sending
            if let at = [100, 300, 500, 700, 1000, 1500, 3000].first(where: { ms >= $0 && !kept.contains($0) }) {
                kept.insert(at)
                try shoot("\(at)")
            }
        }
        let last = reading(4000)
        try shoot("4000")
        try ([how] + lines + ["last: \(last.line)"]).joined(separator: "\n").write(to: dir.appendingPathComponent("side-long.txt"), atomically: true, encoding: .utf8)
        print("side-long (\(how)):", lines.prefix(30).joined(separator: "\n"), "\nlast:", last.line)
        XCTAssertNotNil(sentAt, "the reply was sent")
        XCTAssertTrue(blank.isEmpty, "the side thread showed none of its posts: \(blank.prefix(3))")
        XCTAssertTrue(last.end && !last.empty, "your post out of sight at the end: \(last.line)")
    }

    /// The keyboard in a side thread (MB-630; James, thread 649 [20276]): opened to read, its reply box doesn't take the
    /// keys; opened to reply, it does; and dragging its posts down puts the keyboard away, as in the thread. Needs no
    /// REPLY_RENDER_DIR. (A tap on the posts, and the drag itself: MessageBoardUITests.testSideThreadPutsTheKeyboardAway.)
    func testTheSideThreadsReplyBoxTakesTheKeysOnlyToReply() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func all(_ v: UIView) -> [UIView] { [v] + v.subviews.flatMap(all) }
        defer { SideThreads.typingIn = nil }
        for typing in [false, true] {
            SideThreads.ready(SideRef(thread: 649, root: 901), typing: typing)
            let model = try self.model()
            model.columns = false
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.rootViewController = UIHostingController(rootView: NavigationStack { SideThreadView(thread: 649, root: 901) }
                .environment(model).environment(try self.tiles()).lookScheme())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2))
            let views = all(window)
            let editing = views.contains { $0.isFirstResponder && $0 is UITextInput }
            XCTAssertEqual(editing, typing, typing ? "Reply: the cursor in its box" : "its line: the keyboard stays down")
            XCTAssertNil(SideThreads.typingIn, "taken once, as it opened")
            let scroll = try XCTUnwrap(views.compactMap { $0 as? UIScrollView }.filter { $0.bounds.height > 300 }
                .max { $0.bounds.height < $1.bounds.height }, "the side thread's scroll view")
            let interactive: [UIScrollView.KeyboardDismissMode] = [.interactive, .interactiveWithAccessory]
            XCTAssertTrue(interactive.contains(scroll.keyboardDismissMode),
                          "dragging its posts down puts the keyboard away (\(scroll.keyboardDismissMode.rawValue))")
            window.endEditing(true)
            window.isHidden = true
        }
    }
}

/// Renders of posts linked to tasks (MB-527, thread 14876): a thread whose posts carry task chips (one in its header, one
/// under a post by the same person), a task's card with its Posts from other threads, and a project's settings with Auto
/// mode, light and dark, from a stand-in core in autoproj/core's shape. PNGs go to TASK_RENDER_DIR
/// (TEST_RUNNER_TASK_RENDER_DIR); without it, skipped.
@MainActor
final class TaskRenderTests: XCTestCase {
    nonisolated private func author(_ handle: String, _ name: String, kind: String = "agent") -> String {
        #"{"id": "mem_\#(handle.count)", "handle": "\#(handle)", "name": "\#(name)", "kind": "\#(kind)"}"#
    }

    nonisolated private func item(_ ref: String, _ title: String, _ state: String, _ category: String) -> String {
        #"{"id": "item_\#(ref.split(separator: "-").last ?? "1")", "ref": "\#(ref)", "title": "\#(title)", "state": "\#(state)", "category": "\#(category)"}"#
    }

    nonisolated private func post(_ id: Int, _ by: String, _ text: String, minute: Int, task: String? = nil, thread: Int = 880) -> String {
        let linked = task.map { #", "item": \#($0)"# } ?? ""
        return #"{"id": "post_\#(id)", "thread": "thr_\#(thread)", "channel": "ch_3", "author": \#(by), "text": "\#(text)", "created_at": "2026-10-19T14:\#(String(format: "%02d", minute)):00Z"\#(linked)}"#
    }

    private func model(auto: Bool? = true) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://task-render-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let james = author("james", "James", kind: "person"), loupe = author("loupe", "Loupe"), autoproj = author("autoproj", "Autoproj")
        let pfe12 = item("PFE-12", "Ship the Singapore relay", "In progress", "active")
        let pfe13 = item("PFE-13", "Relay costs on the dashboard", "Todo", "todo")
        let me = #"{"me": {"id": {"value": "mem_5"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#
        let stream = [
            post(880, james, "Relays for the editors' Macs: where are we?", minute: 2),
            post(881, autoproj, "The Singapore relay is up on the staging cell, latency 38 ms from Bali.", minute: 6, task: pfe12),
            post(882, autoproj, "Next: the cost guard, so a stuck stream can't run up the bill.", minute: 7, task: pfe13),
            post(883, loupe, "The apps show the relay a terminal is on, under its title.", minute: 12),
            post(884, james, "Good. Ship it once the guard's in.", minute: 15),
        ]
        let threadOut = #"{"id": "thr_880", "channel": "ch_3", "title": "Relays", "created_at": "2026-10-19T14:02:00Z", "replies": 4, "last_post_at": "2026-10-19T14:15:00Z""#
        let thread = threadOut + #", "posts": [\#(stream.joined(separator: ", "))]}"#
        let card = #"{"id": "item_12", "ref": "PFE-12", "level": "task", "kind": "feature", "title": "Ship the Singapore relay", "body": "An iroh relay in Singapore, for the editors in Bali and Manila.", "state": "In progress", "category": "active", "owner": "autoproj", "doers": ["autoproj"], "rank": "a", "ready": true, "revision": 4, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:20:00Z", "post_count": 3}"#
        let elsewhere = [
            (post(881, autoproj, "The Singapore relay is up on the staging cell, latency 38 ms from Bali.", minute: 6, task: pfe12), threadOut + "}"),
            (post(860, loupe, "Terminals over the Singapore relay feel local from Bali: typing echoes in under 50 ms.", minute: 1, task: pfe12, thread: 850),
             #"{"id": "thr_850", "channel": "ch_3", "title": "Terminals away from home", "created_at": "2026-10-19T13:00:00Z", "replies": 12}"#),
            (post(842, autoproj, "Relay registry has the Singapore entry; the nodes pick it by latency.", minute: 0, task: pfe12, thread: 840),
             #"{"id": "thr_840", "channel": "ch_3", "title": "Relay registry", "created_at": "2026-10-19T12:00:00Z", "replies": 5}"#),
        ].map { #"{"post": \#($0.0), "thread": \#($0.1)}"# }
        let project = #"{"id": "item_1", "ref": "PFE", "level": "project", "kind": "project", "title": "Pointman for Editors", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"\#(auto.map { #", "auto": \#($0)"# } ?? "")}"#
        // a search for "PFE-12" (thread 9495): that task under Tasks, then the threads whose posts name it
        let tasks = [(12, "Ship the Singapore relay", "In progress", "active"), (13, "Relay costs on the dashboard", "Todo", "todo"),
                     (15, "Relay registry picks by latency", "In review", "review")].map { n, title, state, category in
            #"{"id": "item_\#(n)", "ref": "PFE-\#(n)", "level": "task", "kind": "feature", "title": "\#(title)", "state": "\#(state)", "category": "\#(category)", "project": "PFE", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:20:00Z"}"#
        }
        // the thread and the search, as the typed calls answer them: each post's task in `about`, its summary in Linked
        func summary(_ n: Int, _ title: String, _ state: String, _ category: String) -> [String: Any] {
            ["id": Typed.id("task", n), "ref": "PFE-\(n)", "title": title, "state": ["name": state, "category": "CATEGORY_\(category.uppercased())"]]
        }
        let summaries = [summary(12, "Ship the Singapore relay", "In progress", "active"), summary(13, "Relay costs on the dashboard", "Todo", "todo"),
                         summary(15, "Relay registry picks by latency", "In review", "review")]
        func typedPost(_ id: Int, _ by: Int, _ text: String, minute: Int, task: Int? = nil, thread: Int = 880) -> [String: Any] {
            Typed.post(id, thread: thread, author: by, text: text, at: "2026-10-19T14:\(String(format: "%02d", minute)):00Z",
                       extra: task.map { ["about": [["task": Typed.id("task", $0)]]] } ?? [:])
        }
        let people = [Typed.member(1, "james", name: "James", kind: "person"), Typed.member(2, "loupe", name: "Loupe"),
                      Typed.member(8, "autoproj", name: "Autoproj")]
        let threads = [Typed.threadSummary(880, title: "Relays"), Typed.threadSummary(850, title: "Terminals away from home")]
        let typedThread: [String: Any] = [
            "thread": Typed.thread(880, title: "Relays", replies: 4, startedBy: 1,
                                   extra: ["createdAt": "2026-10-19T14:02:00Z", "lastPostAt": "2026-10-19T14:15:00Z"]),
            "posts": [typedPost(880, 1, "Relays for the editors' Macs: where are we?", minute: 2),
                      typedPost(881, 8, "The Singapore relay is up on the staging cell, latency 38 ms from Bali.", minute: 6, task: 12),
                      typedPost(882, 8, "Next: the cost guard, so a stuck stream can't run up the bill.", minute: 7, task: 13),
                      typedPost(883, 2, "The apps show the relay a terminal is on, under its title.", minute: 12),
                      typedPost(884, 1, "Good. Ship it once the guard's in.", minute: 15)],
            "linked": Typed.linked(members: people, threads: threads, tasks: summaries)]
        let found: [String: Any] = [
            "posts": [typedPost(886, 2, "PFE-12 is next: the relay in Singapore, then its costs.", minute: 20),
                      typedPost(861, 8, "Terminals over PFE-12's relay feel local from Bali.", minute: 3, thread: 850)],
            "threads": [Typed.thread(880, title: "Relays", replies: 4, extra: ["lastPostAt": "2026-10-19T14:15:00Z"]),
                        Typed.thread(850, title: "Terminals away from home", replies: 12)],
            "items": [12, 13, 15].map { ["task": Typed.id("task", $0)] },
            "linked": Typed.linked(members: people, threads: threads, tasks: summaries)]
        // PFE-12's card, its posts in other threads, and the projects, as the typed calls answer them
        let pfe = Typed.projectSummary(1, key: "PFE", title: "Pointman for Editors")
        let typedCard: [String: Any] = [
            "task": Typed.task(12, "Ship the Singapore relay", "In progress", "active", ref: "PFE-12", kind: "feature", revision: 4,
                               work: ["body": "An iroh relay in Singapore, for the editors in Bali and Manila.", "owner": Typed.id("mem", 8),
                                      "doers": [Typed.id("mem", 8)], "postCount": 3, "createdAt": "2026-10-19T14:00:00Z",
                                      "updatedAt": "2026-10-19T14:20:00Z"]),
            "linked": Typed.linkedItems(members: people, projects: [pfe])]
        let typedElsewhere: [String: Any] = [
            "posts": [typedPost(881, 8, "The Singapore relay is up on the staging cell, latency 38 ms from Bali.", minute: 6, task: 12),
                      typedPost(860, 2, "Terminals over the Singapore relay feel local from Bali: typing echoes in under 50 ms.", minute: 1,
                                task: 12, thread: 850),
                      typedPost(842, 8, "Relay registry has the Singapore entry; the nodes pick it by latency.", minute: 0, task: 12, thread: 840)],
            "linked": Typed.linked(members: people, threads: threads + [Typed.threadSummary(840, title: "Relay registry")], tasks: summaries)]
        let typedProjects: [String: Any] = ["projects": [Typed.project(1, key: "PFE", title: "Pointman for Editors",
                                                                       extra: auto == true ? ["auto": true] : [:])]]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "POST", path.hasSuffix("/posts:search") { return (200, Typed.json(found)) }
            if method == "GET", path.contains("/threads/thr_880") { return (200, Typed.json(typedThread)) }
            if method == "GET", path.hasPrefix(Typed.path("/posts") + "?"), path.contains("task=task_12") { return (200, Typed.json(typedElsewhere)) }
            if method == "GET", path.hasPrefix(Typed.path("/moves") + "?") { return (200, Data("{}".utf8)) }
            if method == "GET", path == Typed.path("/tasks/PFE-12") || path == Typed.path("/tasks/task_12") { return (200, Typed.json(typedCard)) }
            if method == "GET", path == Typed.path("/projects") { return (200, Typed.json(typedProjects)) }
            if method == "GET", path.hasPrefix(Typed.path("/tasks") + "?") || path.hasPrefix(Typed.path("/epics") + "?") { return (200, Data("{}".utf8)) }
            if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
            if method == "POST" { return (204, Data()) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let directory = [("james", "James", "person"), ("loupe", "Loupe", "agent"), ("autoproj", "Autoproj", "agent")]
        model.members = try directory.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        model.threadCache[880] = V1Models.detail(try BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: Typed.json(typedThread)))
        model.channels = [try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "pfe", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "pfe"]))]
        await model.projects.loadProjects(api, ws: "ws_1")
        return model
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 2.5, _ screen: @escaping () async throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try await screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderTaskLinks() async throws {
        guard let dir = ProcessInfo.processInfo.environment["TASK_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("TASK_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let tiles = { () throws -> TouchTiles in
            let kept = try XCTUnwrap(UserDefaults(suiteName: "task-render"))
            kept.removePersistentDomain(forName: "task-render")
            return TouchTiles(defaults: kept, key: "tiles")
        }
        try await shoot("thread-chips", in: dir) {
            let model = try await self.model()
            model.columns = false
            return AnyView(NavigationStack { ThreadView(threadId: 880) }.environment(model).environment(try tiles()).lookScheme())
        }
        try await shoot("card-posts", in: dir, wait: 3) {
            let model = try await self.model()
            model.columns = false
            return AnyView(NavigationStack { ProjectItemView(id: "PFE-12") }.environment(model).environment(try tiles()).lookScheme())
        }
        try await shoot("project-settings", in: dir) {
            let model = try await self.model()
            return AnyView(ProjectSettingsView(key: "PFE").environment(model).lookScheme())
        }
        try await shoot("project-settings-older-core", in: dir) {      // a core without MB-528: no `auto` on its projects
            let model = try await self.model(auto: nil)
            return AnyView(ProjectSettingsView(key: "PFE").environment(model).lookScheme())
        }
    }

    /// A task's ref typed into the board's search (James, thread 9495 [16508]): Tasks above the threads, each its chip and
    /// title, three from core here (the ref's own first, as core puts it).
    func testRenderSearchTasks() async throws {
        guard let dir = ProcessInfo.processInfo.environment["TASK_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("TASK_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try await shoot("search-tasks", in: dir, wait: 3) {
            let model = try await self.model()
            model.columns = false
            return AnyView(NavigationStack { BoardSearchView(query: .constant("PFE-12")).navigationTitle("Board") }
                .environment(model).lookScheme())
        }
    }
}

/// Renders of a project picked in the iPad's Projects (James, thread 2141 [15646]: "the loading screen for projects
/// always goes grey"), loading and loaded, light and dark, from a stand-in core that holds the board back while asked.
/// The same code draws main's screen pushed over the tiles and the Project tile, for before and after. PNGs go to
/// PROJECT_RENDER_DIR (TEST_RUNNER_PROJECT_RENDER_DIR); without it, skipped.
@MainActor
final class ProjectTileRenderTests: XCTestCase {
    /// A card on PFE's board as typed /v1 answers it: a task (under epic `parent`), or an epic, from `from` days to `to`.
    nonisolated private static func item(_ n: Int, _ title: String, _ state: String, _ category: String, rank: String,
                                         level: String = "task", parent: Int? = nil, from: Int = 0, to: Int = 14) -> [String: Any] {
        let work: [String: Any] = ["start": ymd(from), "target": ymd(to), "ready": true]
        if level == "epic" { return Typed.epic(n, title, state, category, ref: "PFE-\(n)", rank: rank, work: work) }
        return Typed.task(n, title, state, category, ref: "PFE-\(n)", rank: rank, kind: "feature", work: work,
                          extra: parent.map { ["epic": Typed.id("epic", $0)] } ?? [:])
    }

    /// A day `offset` days from today, so the Roadmap has bars to draw (google.type.Date)
    nonisolated private static func ymd(_ offset: Int) -> [String: Any] {
        let c = Calendar.current.dateComponents([.year, .month, .day], from: Date(timeIntervalSinceNow: Double(offset) * 86_400))
        return ["year": c.year ?? 0, "month": c.month ?? 0, "day": c.day ?? 0]
    }

    /// A model on a stand-in core: one project and its cards, the board held back while `hold` says so.
    private func model(hold: Locked<Bool>) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://project-tiles-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"me": {"id": {"value": "mem_5"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#
        let project = Typed.json(["projects": [Typed.project(1, key: "PFE", title: "Pointman for Editors")]])
        let cards = [Self.item(12, "Ship the Singapore relay", "In progress", "active", rank: "a", parent: 21, from: -10, to: 6),
                     Self.item(13, "Relay costs on the dashboard", "Todo", "todo", rank: "b", parent: 21, from: 4, to: 18),
                     Self.item(14, "Cost guard for stuck streams", "Todo", "todo", rank: "c", parent: 22, from: 12, to: 30),
                     Self.item(15, "Relay registry picks by latency", "In review", "review", rank: "d", parent: 21, from: -6, to: 2),
                     Self.item(11, "Relays for the editors' Macs", "Done", "done", rank: "e", parent: 22, from: -24, to: -9),
                     Self.item(21, "Relays near every editor", "In progress", "active", rank: "f", level: "epic", from: -14, to: 24),
                     Self.item(22, "Costs we can see", "Todo", "todo", rank: "g", level: "epic", from: -24, to: 40)]
        let linked = Typed.linkedItems(epics: [Typed.epicSummary(21, "Relays near every editor", "In progress", "active", ref: "PFE-21"),
                                               Typed.epicSummary(22, "Costs we can see", ref: "PFE-22")],
                                       projects: [Typed.projectSummary(1, key: "PFE", title: "Pointman for Editors")])
        let epic = { (card: [String: Any]) in ((card["id"] as? [String: Any])?["value"] as? String)?.hasPrefix("epic_") == true }
        let tasks = Typed.json(["tasks": cards.filter { !epic($0) }, "linked": linked])
        let epics = Typed.json(["epics": cards.filter(epic), "linked": linked])
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path == Typed.path("/projects") { return (200, project) }
            for (list, answer) in [("/tasks", tasks), ("/epics", epics)] where method == "GET" && path.hasPrefix(Typed.path(list) + "?")
                && path.contains("project=PFE") {
                while hold.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(100)) }
                return (200, answer)
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        model.me = try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": 1, "handle": "james", "name": "James", "kind": "person"]))
        model.channels = [try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "pfe", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "pfe"]))]
        await model.projects.loadProjects(api, ws: "ws_1")
        return model
    }

    /// The iPad's columns, Projects picked in the sidebar and PFE (or the Roadmap) in its list: what the right-hand column
    /// shows.
    private func picked(hold: Locked<Bool>, route: Route = .project("PFE")) async throws -> AnyView {
        let model = try await self.model(hold: hold)
        model.columns = true
        model.sidebarPick = .projects
        let kept = try XCTUnwrap(UserDefaults(suiteName: "project-tiles"))
        kept.removePersistentDomain(forName: "project-tiles")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.connect(model)
        model.show(route, replace: true)
        return AnyView(SplitView().environment(model).environment(tiles).lookScheme())
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 3, _ screen: @escaping () async throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try await screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("ipad-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderAProjectPickedOnTheIPad() async throws {
        guard let dir = ProcessInfo.processInfo.environment["PROJECT_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("PROJECT_RENDER_DIR not set")
        }
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's columns") }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let held = Locked(true)
        try await shoot("project-loading", in: dir) { try await self.picked(hold: held) }
        held.withLock { $0 = false }
        try await shoot("project-loaded", in: dir) { try await self.picked(hold: held) }
        try await shoot("roadmap-loaded", in: dir) { try await self.picked(hold: held, route: .roadmap) }   // 2141 [16126]
    }
}

/// Renders of posts with components (James, thread 649 [16405]): an agent's status report (a heading, three stats, a
/// table and a chart) under its summary in a thread, and every display block in one post, light and dark, from a
/// stand-in core. PNGs go to COMPONENTS_RENDER_DIR (TEST_RUNNER_COMPONENTS_RENDER_DIR); without it, skipped.
@MainActor
final class ComponentsRenderTests: XCTestCase {
    /// A model on a stand-in core holding thread 649: James's question, then `answer` from shipwright.
    private func model(_ answer: [String: Any]) throws -> AppModel {
        let api = API(baseURL: URL(string: "https://components-render-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"me": {"id": {"value": "mem_5"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#
        let ask = try PostFixture.typedPost(649, by: "james", "@shipwright where's release 18?", minute: 31)
        let thread: [String: Any] = [   // GetThread with its posts, as typed /v1 answers it
            "thread": Typed.thread(649, replies: 2, startedBy: "james".count, extra: ["createdAt": "2026-10-21T02:00:00Z",
                                                                                     "lastPostAt": PostFixture.at]),
            "posts": [ask, answer],
            "linked": Typed.linked(members: [Typed.member("james".count, "james", name: "James", kind: "person"),
                                             Typed.member("shipwright".count, "shipwright", name: "Shipwright")],
                                   threads: [Typed.threadSummary(649)])]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/posts?") { return (200, Data("{}".utf8)) }
            if method == "GET", path.contains("/threads/thr_649") { return (200, Typed.json(thread)) }
            if method == "GET", path.contains("/follows") { return (200, Data("{}".utf8)) }
            if method == "POST" || method == "PATCH" { return (200, Data("{}".utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("shipwright", "Shipwright", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        model.threadCache[649] = V1Models.detail(try BoardV1.decode(Components.Schemas.GetThreadResponse.self, from: Typed.json(thread)))
        model.channels = [try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "board-eng", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": "board-eng"]))]
        return model
    }

    /// One screen in a window of its own, drawn after `wait`, light then dark.
    private func shoot(_ name: String, in dir: URL, wait: Double = 2.5, _ screen: @escaping () throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    /// Thread 649 as its screen draws it, ending with `answer`.
    private func thread(_ answer: [String: Any]) throws -> AnyView {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "components-render"))
        kept.removePersistentDomain(forName: "components-render")
        return AnyView(NavigationStack { ThreadView(threadId: 649) }
            .environment(try model(answer)).environment(TouchTiles(defaults: kept, key: "tiles")).lookScheme())
    }

    /// One post as a thread draws it, from `page` screens down (a long post doesn't fit one screen, and a window taller
    /// than the screen draws nothing).
    private func post(_ answer: [String: Any], page: Int) throws -> AnyView {
        let model = try model(answer)
        let m = try XCTUnwrap(model.threadCache[649]?.posts.last)
        return AnyView(GeometryReader { g in
            MessageRow(message: m, inThread: true)
                .fixedSize(horizontal: false, vertical: true)
                .frame(width: g.size.width)
                .offset(y: -CGFloat(page) * (g.size.height - 60))
        }
        .clipped()                                         // inside the safe area: under the status bar is the page above
        .background(Color(uiColor: .systemBackground))
        .environment(model).lookScheme())
    }

    func testRenderComponents() async throws {
        guard let dir = ProcessInfo.processInfo.environment["COMPONENTS_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("COMPONENTS_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let report = try PostFixture.typedPost(650, by: "shipwright", PostFixture.reportText, minute: 40, blocks: PostFixture.typedReport)
        try await shoot("components-report", in: dir) { try self.thread(report) }
        let every = try PostFixture.typedPost(650, by: "shipwright", "Every component, under its summary.", minute: 40,
                                              blocks: PostFixture.typedEvery)
        for page in 0..<3 {
            try await shoot("components-every-\(page + 1)", in: dir) { try self.post(every, page: page) }
        }
    }
}
