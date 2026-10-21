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

    private func author(_ handle: String, _ name: String, kind: String = "agent") -> String {
        #"{"id": "mem_\#(handle.count)", "handle": "\#(handle)", "name": "\#(name)", "kind": "\#(kind)"}"#
    }
    private var james: String { author("james", "James", kind: "person") }
    private var loupe: String { author("loupe", "Loupe") }
    private var replycore: String { author("replycore", "Replycore") }

    private func post(_ id: Int, _ by: String, _ text: String, minute: Int, _ extra: String = "", thread: Int = 649, channel: Int = 3) -> String {
        #"{"id": "post_\#(id)", "thread": "thr_\#(thread)", "channel": "ch_\#(channel)", "author": \#(by), "text": "\#(text)", "created_at": "2026-10-18T04:\#(String(format: "%02d", minute)):00Z"\#(extra)}"#
    }

    private func quote(_ id: Int, _ by: String, _ text: String) -> String {
        #", "reply_to": "post_\#(id)", "reply_quote": {"id": "post_\#(id)", "author": \#(by), "text": "\#(text)"}"#
    }

    /// the thread's main stream: a question with a side thread under it, a quoted answer, and one shown from the side thread
    private var stream: [String] {
        [post(649, james, "Busy threads lose track: can we get reply threads?", minute: 2),
         post(901, loupe, "Three ways to do it, from the research. My pick is a reply link on every post plus optional side threads.", minute: 10,
              #", "side": {"count": 3, "last_at": "2026-10-18T04:38:00Z", "last_id": "post_907", "people": ["replycore", "james"], "unread": 1}"#),
         post(902, james, "Go with the recommended structure.", minute: 21, quote(901, loupe, "Three ways to do it, from the research. My pick is a reply link on every post plus optional side threads.")),
         post(908, replycore, "Core's half is pushed: reply_to, side_of and the follows.", minute: 40,
              #", "side_of": "post_901", "also_in_thread": true"# + quote(901, loupe, "Three ways to do it, from the research.")),
        ]
    }

    /// the side thread under post 901: its root, then its replies, one answering another
    private var side: [String] {
        [post(901, loupe, "Three ways to do it, from the research. My pick is a reply link on every post plus optional side threads.", minute: 10),
         post(905, replycore, "Taking your schema names as they are.", minute: 30, #", "side_of": "post_901""# + quote(901, loupe, "Three ways")),
         post(906, james, "Keep docs in Spacesheep please.", minute: 33, #", "side_of": "post_901""#),
         post(907, loupe, "Done: the spec is a page of the same site.", minute: 38,
              #", "side_of": "post_901""# + quote(906, james, "Keep docs in Spacesheep please.")),
        ]
    }

    private var threadOut: String {
        #"{"id": "thr_649", "channel": "ch_3", "title": "UI/UX", "created_at": "2026-10-18T04:02:00Z", "replies": 3, "last_post_at": "\#(at)""#
    }

    private func inboxItem(_ why: String, _ p: String, unread: Bool, title: String = "UI/UX") -> String {
        #"{"post": \#(p), "why": "\#(why)", "unread": \#(unread), "thread_title": "\#(title)"}"#
    }

    /// A model on a stand-in core that answers the spec's routes; `unread`: the thread's posts you haven't read.
    private func model(unread: Int = 0) throws -> AppModel {
        let api = API(baseURL: URL(string: "https://replies-render-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"id": "mem_5", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
        let thread = threadOut + #", "unread": \#(unread), "posts": [\#(stream.joined(separator: ", "))]}"#
        let sidePage = #"{"items": [\#(side.joined(separator: ", "))]}"#
        let follows = "[" + [
            #"{"root": \#(post(901, loupe, "Three ways to do it, from the research.", minute: 10)), "thread": \#(threadOut)}, "latest": \#(post(907, loupe, "Done: the spec is a page of the same site.", minute: 38, #", "side_of": "post_901""#)), "unread": 2, "done": false, "reason": "replied", "followed_at": "\#(at)"}"#,
            #"{"root": \#(post(870, replycore, "Should agents' answers default to the side thread that woke them?", minute: 1)), "thread": \#(threadOut)}, "latest": \#(post(871, james, "Yes, unless they say otherwise.", minute: 5, #", "side_of": "post_870""#)), "unread": 0, "done": true, "reason": "started", "followed_at": "\#(at)"}"#,
        ].joined(separator: ", ") + "]"
        let inbox = #"{"unread": 2, "items": ["# + [
            inboxItem("reply", post(902, loupe, "Building the recommended structure, phase 1.", minute: 22, quote(649, james, "Busy threads lose track")), unread: true),
            inboxItem("side", post(907, loupe, "Done: the spec is a page of the same site.", minute: 38, #", "side_of": "post_901""#), unread: true),
            inboxItem("mention", post(910, replycore, "@james first cut is pushed.", minute: 41), unread: false),
            inboxItem("needs", post(911, loupe, "@james a key clash: which way?", minute: 44), unread: false),
            inboxItem("dm", post(912, replycore, "Tests and docs come next.", minute: 45, thread: 912, channel: 9), unread: false,
                      title: "Core's tests"),                       // a DM's: its own channel and thread
        ].joined(separator: ", ") + "]}"
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/threads/thr_649/posts"), path.contains("side_of=") { return (200, Data(sidePage.utf8)) }
            if method == "GET", path.contains("/threads/thr_649") { return (200, Data(thread.utf8)) }
            if method == "GET", path.contains("/follows") { return (200, Data(follows.utf8)) }
            if method == "GET", path.contains("/inbox") { return (200, Data(inbox.utf8)) }
            if method == "GET", path.contains("/needs-you") { return (200, Data("[]".utf8)) }
            if method == "POST" { return (204, Data()) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("loupe", "Loupe", "agent"), ("replycore", "Replycore", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        let head = try JSONDecoder().decode(BoardV1.Thread.self, from: Data(thread.utf8))
        model.threadCache[649] = V1Models.detail(head, posts: head.posts ?? [], pins: [])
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
        let me = #"{"id": "mem_5", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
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
        let named = [post(886, loupe, "PFE-12 is next: the relay in Singapore, then its costs.", minute: 20),
                     post(861, autoproj, "Terminals over PFE-12's relay feel local from Bali.", minute: 3, thread: 850)]
        let found = #"{"posts": [\#(named.joined(separator: ", "))], "threads": [\#(threadOut)}, {"id": "thr_850", "channel": "ch_3", "title": "Terminals away from home", "created_at": "2026-10-19T13:00:00Z", "replies": 12}], "items": [\#(tasks.joined(separator: ", "))]}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/search") { return (200, Data(found.utf8)) }
            if method == "GET", path.contains("/threads/thr_880") { return (200, Data(thread.utf8)) }
            if method == "GET", path.contains("/items/item_12/posts") { return (200, Data(#"{"items": [\#(elsewhere.joined(separator: ", "))]}"#.utf8)) }
            if method == "GET", path.contains("/items/PFE-12/evidence") || path.contains("/items/item_12/evidence") { return (200, Data("[]".utf8)) }
            if method == "GET", path.contains("/items/PFE-12") || path.contains("/items/item_12") { return (200, Data(card.utf8)) }
            if method == "GET", path.contains("/items") { return (200, Data(#"{"items": [\#(project)]}"#.utf8)) }
            if method == "GET", path.contains("/follows") { return (200, Data("[]".utf8)) }
            if method == "POST" { return (204, Data()) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("loupe", "Loupe", "agent"), ("autoproj", "Autoproj", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        let head = try JSONDecoder().decode(BoardV1.Thread.self, from: Data(thread.utf8))
        model.threadCache[880] = V1Models.detail(head, posts: head.posts ?? [], pins: [])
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
    /// A day `offset` days from today, so the Roadmap has bars to draw.
    nonisolated private static func day(_ offset: Int) -> String {
        let f = DateFormatter()
        f.dateFormat = "yyyy-MM-dd"
        return f.string(from: Date(timeIntervalSinceNow: Double(offset) * 86_400))
    }

    nonisolated private static func item(_ n: Int, _ title: String, _ state: String, _ category: String, rank: String,
                                         level: String = "task", parent: Int? = nil, from: Int = 0, to: Int = 14) -> String {
        let under = parent.map { #""parent": "item_\#($0)", "# } ?? ""
        return #"{"id": "item_\#(n)", "ref": "PFE-\#(n)", "level": "\#(level)", "kind": "feature", "project": "PFE", \#(under)"start": "\#(day(from))", "target": "\#(day(to))", "title": "\#(title)", "state": "\#(state)", "category": "\#(category)", "rank": "\#(rank)", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
    }

    /// A model on a stand-in core: one project and its cards, the board held back while `hold` says so.
    private func model(hold: Locked<Bool>) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://project-tiles-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"id": "mem_5", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
        let project = #"{"id": "item_1", "ref": "PFE", "level": "project", "kind": "project", "title": "Pointman for Editors", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
        let cards = [Self.item(12, "Ship the Singapore relay", "In progress", "active", rank: "a", parent: 21, from: -10, to: 6),
                     Self.item(13, "Relay costs on the dashboard", "Todo", "todo", rank: "b", parent: 21, from: 4, to: 18),
                     Self.item(14, "Cost guard for stuck streams", "Todo", "todo", rank: "c", parent: 22, from: 12, to: 30),
                     Self.item(15, "Relay registry picks by latency", "In review", "review", rank: "d", parent: 21, from: -6, to: 2),
                     Self.item(11, "Relays for the editors' Macs", "Done", "done", rank: "e", parent: 22, from: -24, to: -9),
                     Self.item(21, "Relays near every editor", "In progress", "active", rank: "f", level: "epic", from: -14, to: 24),
                     Self.item(22, "Costs we can see", "Todo", "todo", rank: "g", level: "epic", from: -24, to: 40)]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/items"), path.contains("level=project") { return (200, Data(#"{"items": [\#(project)]}"#.utf8)) }
            if method == "GET", path.contains("/items"), path.contains("project=PFE") {
                while hold.withLock({ $0 }) { try await Task.sleep(for: .milliseconds(100)) }
                return (200, Data(#"{"items": [\#(cards.joined(separator: ", "))]}"#.utf8))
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
    private func model(_ answer: String) throws -> AppModel {
        let api = API(baseURL: URL(string: "https://components-render-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let me = #"{"id": "mem_5", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
        let ask = PostFixture.post(649, by: PostFixture.author("james", "James", kind: "person"), "@shipwright where's release 18?", minute: 31)
        let thread = String(PostFixture.thread.dropLast()) + #", "posts": [\#(ask), \#(answer)]}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/threads/thr_649/posts") { return (200, Data(#"{"items": []}"#.utf8)) }
            if method == "GET", path.contains("/threads/thr_649") { return (200, Data(thread.utf8)) }
            if method == "GET", path.contains("/follows") { return (200, Data("[]".utf8)) }
            if method == "POST" { return (204, Data()) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("shipwright", "Shipwright", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        let head = try JSONDecoder().decode(BoardV1.Thread.self, from: Data(thread.utf8))
        model.threadCache[649] = V1Models.detail(head, posts: head.posts ?? [], pins: [])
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
    private func thread(_ answer: String) throws -> AnyView {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "components-render"))
        kept.removePersistentDomain(forName: "components-render")
        return AnyView(NavigationStack { ThreadView(threadId: 649) }
            .environment(try model(answer)).environment(TouchTiles(defaults: kept, key: "tiles")).lookScheme())
    }

    /// One post as a thread draws it, from `page` screens down (a long post doesn't fit one screen, and a window taller
    /// than the screen draws nothing).
    private func post(_ answer: String, page: Int) throws -> AnyView {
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
        let shipwright = PostFixture.author("shipwright", "Shipwright")
        let report = PostFixture.post(650, by: shipwright, PostFixture.reportText, minute: 40, blocks: PostFixture.report)
        try await shoot("components-report", in: dir) { try self.thread(report) }
        let every = PostFixture.post(650, by: shipwright, "Every component, under its summary.", minute: 40, blocks: PostFixture.every)
        for page in 0..<3 {
            try await shoot("components-every-\(page + 1)", in: dir) { try self.post(every, page: page) }
        }
    }
}
