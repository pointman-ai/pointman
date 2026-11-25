import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// Link to Task… on a post (MB-536): the three calls LinkPost, UnlinkPost and SuggestTasks as they're sent and answered,
/// the answered post in the channel cache and the open channel's events, core's refusals in its words, which tasks Unlink
/// offers (not one the words name), the picker's rows, and its finder (debounced search, "Finding tasks…" after 400 ms).
@MainActor
final class LinkTaskTests: XCTestCase {
    // MARK: the calls

    func testLinkPostSendsThePostAndTaskAndAnswersThePostWithItsTasks() async throws {
        let (model, core) = try await board("link")
        let post = try XCTUnwrap(model.channelCache[900]?.posts.first)
        XCTAssertEqual(post.tasks.map(\.ref), [])
        await model.link(post, to: PostTask(id: "item_3", ref: "MB-3", title: "Relay logs", state: "Todo", category: "todo"))
        XCTAssertEqual(core.sent(), [#"POST \#(Typed.path("/posts/post_5:link")) {"post":{"id":"post_5"},"task":{"name":"MB-3"}}"#])
        XCTAssertEqual(model.notice, "Linked to MB-3")
        XCTAssertEqual(model.channelCache[900]?.posts.first?.tasks.map(\.ref), ["MB-3"])     // its chip shows at once
        XCTAssertEqual(model.edited[900]?.first?.tasks.map(\.ref), ["MB-3"])                // and in the open channel
    }

    func testUnlinkPostAnswersThePostWithoutIt() async throws {
        let (model, core) = try await board("unlink", given: ["MB-3"])
        let post = try XCTUnwrap(model.channelCache[900]?.posts.first)
        XCTAssertEqual(post.tasks.map(\.ref), ["MB-3"])
        await model.unlink(post, from: try XCTUnwrap(post.tasks.first))
        XCTAssertEqual(core.sent(), [#"POST \#(Typed.path("/posts/post_5:unlink")) {"post":{"id":"post_5"},"task":{"name":"MB-3"}}"#])
        XCTAssertEqual(model.notice, "Unlinked MB-3")
        XCTAssertEqual(model.channelCache[900]?.posts.first?.tasks.map(\.ref), [])
    }

    /// A task the words name is core's 409: its words are the notice, the post as it was.
    func testARefusalShowsInCoresWordsWhereItHappened() async throws {
        let (model, _) = try await board("refused", words: "see MB-2", given: [])
        let post = try XCTUnwrap(model.channelCache[900]?.posts.first)
        await model.unlink(post, from: PostTask(id: "item_2", ref: "MB-2", title: "Watch the relay", state: "Todo", category: "todo"))
        XCTAssertEqual(model.notice, "Couldn't unlink MB-2: its words name it: edit the post instead")
        XCTAssertEqual(model.channelCache[900]?.posts.first?.tasks.map(\.ref), ["MB-2"])
    }

    func testSuggestTasksAnswersTheTasksWithWhy() async throws {
        let (model, core) = try await board("suggest")
        let api = try XCTUnwrap(model.api)
        let got = try await BoardV1(api).suggestTasks("post_5", limit: 5, in: "ws_1")
        XCTAssertEqual(core.sent(), [#"POST \#(Typed.path("/tasks:suggest")) {"limit":5,"post":{"id":"post_5"}}"#])
        XCTAssertEqual(got.map(\.task.ref), ["MB-1", "MB-3"])
        XCTAssertEqual(got.map(\.why), ["names the relay", "same channel"])
        XCTAssertEqual(got.first?.task.id, "item_1")
    }

    /// The picker's search is the board's: its tasks, as they come.
    func testTheTaskSearchGivesTheTasks() async throws {
        let (model, _) = try await board("search")
        let found = try await BoardV1(try XCTUnwrap(model.api)).search("relay", in: "ws_1", limit: 12)
        XCTAssertEqual(found.tasks?.map(\.ref), ["MB-3"])
    }

    /// Core's answer to link has no activity: the cached post keeps its reactions and what its words name.
    func testLinkKeepsWhatTheAnswerDoesNotCarry() async throws {
        let (model, _) = try await board("keeps")
        var post = try XCTUnwrap(model.channelCache[900]?.posts.first)
        post.named = ["MB-9"]
        post.reactions = [Reaction(emoji: "\u{1F44D}", count: 1, handles: ["james"], mine: false)]
        model.channelCache[900] = ChannelDetail(channel: try XCTUnwrap(model.channelCache[900]).channel, posts: [post])
        await model.link(post, to: PostTask(id: "item_3", ref: "MB-3", title: "Relay logs", state: "Todo", category: "todo"))
        let after = try XCTUnwrap(model.channelCache[900]?.posts.first)
        XCTAssertEqual(after.tasks.map(\.ref), ["MB-3"])
        XCTAssertEqual(after.named, ["MB-9"])
        XCTAssertEqual(after.reactions.count, 1)
        XCTAssertEqual(model.edited[900]?.first?.named, ["MB-9"])
    }

    /// A channel's first post has no threadId (its channel is its own id): its chip shows at once too.
    func testLinkOnAChannelsFirstPostShowsItsChipAtOnce() async throws {
        let (model, _) = try await board("first")
        let posted = try XCTUnwrap(model.channelCache[900]?.posts.first)
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(posted)) as? [String: Any])
        json.removeValue(forKey: "threadId")
        json["id"] = 900        // a channel's first post is its channel's own id
        let first = try JSONDecoder().decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertNil(first.channelId)
        model.channelCache[900] = ChannelDetail(channel: try XCTUnwrap(model.channelCache[900]).channel, posts: [first])
        var answered = first
        answered.items = [PostTask(id: "item_3", ref: "MB-3", title: "Relay logs", state: "Todo", category: "todo")]
        model.put(answered, was: first)
        XCTAssertEqual(model.channelCache[900]?.posts.first?.tasks.map(\.ref), ["MB-3"])
        XCTAssertEqual(model.edited[900]?.first?.tasks.map(\.ref), ["MB-3"])
    }

    /// Unlink MB-12 for each task it was given, none for one its words name.
    func testUnlinkOffersOnlyTheTasksItWasGiven() async throws {
        let (model, _) = try await board("offers", words: "see MB-2", given: ["MB-2", "MB-3"])
        let post = try XCTUnwrap(model.channelCache[900]?.posts.first)
        XCTAssertEqual(model.unlinkable(post).map(\.ref), ["MB-3"])
    }

    /// A ref in a later text block, or after a heading that comes first, is written too (core reads every text block):
    /// the menu leaves Unlink out for it. Its refs come with the post's activity, not from the first block's words.
    func testUnlinkIsLeftOutForATaskNamedInALaterBlock() async throws {
        let (model, _) = try await board("later", words: "Done.", given: ["MB-3"])
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(LinkCore(words: "x", given: []).linked)))
        func post(_ blocks: [[String: Any]], block: Int) throws -> Message {
            let typed = try BoardV1.decode(Components.Schemas.Post.self, from: Typed.json(
                Typed.post(6, text: nil, blocks: blocks, extra: ["tasks": [["id": "task_3"]]])))
            let activity = try BoardV1.decode(Components.Schemas.PostActivity.self, from: Typed.json(
                ["post": ["id": "post_6"], "refs": [["block": ["id": "block_\(block)"], "start": 0, "end": 4, "written": "MB-3",
                                                      "object": ["task": ["id": "task_3"]], "state": "STATE_OPEN"]]] as [String: Any]))
            return try XCTUnwrap(V1Models.message(typed, activity: activity, linked: linked, oldChannel: 3))
        }
        let second = try post([Typed.text("Done.", block: 601), Typed.text("MB-3 is live", block: 602)], block: 602)
        XCTAssertEqual(second.body, "Done.")
        XCTAssertEqual(model.unlinkable(second).map(\.ref), [])
        let heading: [String: Any] = ["id": "block_601", "text": ["markdown": "Status", "heading": ["level": 2]]]
        let afterHeading = try post([heading, Typed.text("MB-3 is blocked", block: 602)], block: 602)
        XCTAssertEqual(afterHeading.body, "")
        XCTAssertEqual(model.unlinkable(afterHeading).map(\.ref), [])
        // a task only given, written nowhere, keeps its Unlink
        let given = try XCTUnwrap(model.channelCache[900]?.posts.first)
        XCTAssertEqual(model.unlinkable(given).map(\.ref), ["MB-3"])
    }

    // MARK: the picker's rows

    private let one = PostTask(id: "item_1", ref: "MB-1", title: "Ship the relay", state: "In progress", category: "active")
    private let two = PostTask(id: "item_2", ref: "VOICE-2", title: "Call transcripts", state: "Todo", category: "todo")
    private let three = PostTask(id: "item_3", ref: "MB-3", title: "Relay logs", state: "Todo", category: "todo")

    func testSuggestionsShowTheirRefTitleWhyAndProjectKey() {
        let rows = LinkTaskPicker.rows(suggestions: [.init(task: one, score: 1, why: "names the relay")], found: [], query: "", linked: [])
        XCTAssertEqual(rows.count, 1)
        XCTAssertEqual(rows[0].title, "MB-1 · Ship the relay")
        XCTAssertEqual(rows[0].detail, "names the relay")
        XCTAssertEqual(rows[0].mark, .key("MB"))
        XCTAssertEqual(rows[0].id, "item_1")
        XCTAssertEqual(rows[0].link, URL(string: "pointman://item/MB-1"))
    }

    /// Typed: the suggestions that match, then the search, each task once; a found task shows its state.
    func testTypingKeepsMatchingSuggestionsThenTheSearchDeduped() {
        let suggestions = [TaskSuggestion(task: one, score: 1, why: "a"), .init(task: two, score: 0.5, why: "b")]
        let rows = LinkTaskPicker.rows(suggestions: suggestions, found: [one, three], query: "relay", linked: [])
        XCTAssertEqual(rows.map(\.id), ["item_1", "item_3"])               // two doesn't match; one isn't there twice
        XCTAssertEqual(rows.map(\.detail), ["a", "Todo"])
        let all = LinkTaskPicker.rows(suggestions: suggestions, found: [], query: "  ", linked: [])
        XCTAssertEqual(all.map(\.id), ["item_1", "item_2"])                // spaces alone are nothing typed
    }

    func testATaskThePostHasAlreadyCantBePicked() {
        let rows = LinkTaskPicker.rows(suggestions: [.init(task: one, score: 1, why: "a")], found: [three], query: "relay", linked: ["item_3"])
        XCTAssertNil(rows[0].unavailable)
        XCTAssertEqual(rows[1].unavailable, "Already linked")
    }

    // MARK: the finder

    private func finder(suggest: @escaping () async throws -> [TaskSuggestion] = { [] },
                        search: @escaping (String) async throws -> [PostTask] = { _ in [] }) -> LinkTaskFinder {
        LinkTaskFinder(debounce: .milliseconds(30), slowAfter: .milliseconds(120), suggest: suggest, search: search)
    }

    /// Fast typing searches once, for what ended up typed.
    func testTypingIsDebouncedToOneSearch() async throws {
        let asked = Locked<[String]>([])
        let f = finder(search: { q in asked.withLock { $0.append(q) }; return [self.three] })
        for q in ["r", "re", "rel"] { f.type(q); try await Task.sleep(for: .milliseconds(5)) }
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(asked.withLock { $0 }, ["rel"])
        XCTAssertEqual(f.found.map(\.ref), ["MB-3"])
        XCTAssertFalse(f.busy)
        f.type("")
        XCTAssertTrue(f.found.isEmpty)                                         // nothing typed: the suggestions again
    }

    /// "Finding tasks…" only once a call has taken its 400 ms (here 120).
    func testFindingShowsOnlyAfterTheDelay() async throws {
        let f = finder(suggest: { try await Task.sleep(for: .milliseconds(300)); return [] })
        let loading = Task { await f.load() }
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertTrue(f.busy)
        XCTAssertFalse(f.slow)
        try await Task.sleep(for: .milliseconds(120))
        XCTAssertTrue(f.slow)
        await loading.value
        XCTAssertFalse(f.busy)
        XCTAssertFalse(f.slow)
    }

    /// An error has its words and Retry asks again; none of it is a debug chain.
    func testAFailureHasRetry() async throws {
        let fails = Locked(true)
        let f = finder(suggest: { if fails.withLock({ $0 }) { throw BoardV1.Failure(status: 500, code: "internal", message: "Core is busy") }; return [TaskSuggestion(task: self.one, score: 1, why: "a")] })
        await f.load()
        XCTAssertEqual(f.failure, "Core is busy")
        fails.withLock { $0 = false }
        f.retry()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertNil(f.failure)
        XCTAssertEqual(f.suggestions.count, 1)

        let g = finder(search: { _ in throw BoardV1.Failure(status: 503, code: "unavailable", message: "Search is down") })
        g.type("relay")
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(g.failure, "Search is down")
        XCTAssertTrue(g.rows().isEmpty)
    }

    // MARK: renders

    /// The iPhone's sheet, light and dark: the suggestions, then "relay" typed. PNGs in LINKTASK_RENDER_DIR
    /// (TEST_RUNNER_LINKTASK_RENDER_DIR); each path printed.
    func testRenderThePicker() async throws {
        guard let dir = ProcessInfo.processInfo.environment["LINKTASK_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("LINKTASK_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let (model, _) = try await board("render", wide: true)
        let post = try XCTUnwrap(model.channelCache[900]?.posts.first)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (name, typed) in [("suggestions", ""), ("searching", "relay")] {
            for style in [UIUserInterfaceStyle.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                let ask = LinkTaskAsk(message: post)
                window.rootViewController = UIHostingController(rootView: AnyView(
                    NavigationStack { Color.clear }
                        .sheet(isPresented: .constant(true)) { LinkTaskPicker(ask: ask, startWith: typed).environment(model).lookScheme() }
                        .environment(model).lookScheme()))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(3))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.rootViewController?.dismiss(animated: false)
                window.isHidden = true
                let url = dir.appendingPathComponent("linktask-iphone-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }

    // MARK: the stand-in core

    private func board(_ name: String, words: String = "the relay", given: [String] = [], wide: Bool = false) async throws -> (AppModel, LinkCore) {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_linktask_\(name)")
        let core = LinkCore(words: words, given: given, wide: wide)
        BoardV1.answer(api, with: LinkTransport(core: core))
        let model = AppModel(api: api)
        _ = try await model.workspaceID(BoardV1(api))
        let post = try XCTUnwrap(V1Models.message(try BoardV1.decode(Components.Schemas.Post.self, from: Typed.json(core.post())),
                                                  activity: nil, linked: Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(core.linked))),
                                                  oldChannel: 3))
        let channel = try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 900, "channel_id": 3, "title": "UI/UX", "author": ["id": 1, "handle": "james", "name": "James", "kind": "human"],
            "created_at": 1.0, "kind": "channel", "last_post_at": 2.0, "reply_count": 1, "unread": 0, "mentions": 0, "preview": "",
            "attachments": [], "attachment_count": 0] as [String: Any]))
        model.channelCache[900] = ChannelDetail(channel: channel, posts: [post])
        return (model, core)
    }
}

/// The stand-in core's post 5 in channel 900 (MB-1 to MB-3 its tasks), the calls sent, and what link, unlink, suggest and search answer.
final class LinkCore: @unchecked Sendable {
    private let state = Locked<(given: [String], sent: [String])>(([], []))
    let words: String
    /// the search also finds MB-801 and SR-44 (the renders', as the Mac's)
    let wide: Bool

    init(words: String, given: [String], wide: Bool = false) {
        self.words = words
        self.wide = wide
        state.withLock { $0.given = given }
    }

    func sent() -> [String] { state.withLock { $0.sent } }

    private static let titles = ["MB-1": "Ship the relay", "MB-2": "Watch the relay", "MB-3": "Relay logs"]

    /// every task it's about: given, then those its words name, once each
    private var tasks: [String] {
        let named = TaskRefs.refs(in: words, keys: ["MB"])
        let given = state.withLock { $0.given }
        return given + named.filter { !given.contains($0) }
    }

    func post() -> [String: Any] {
        Typed.post(5, text: words, extra: ["tasks": tasks.map { ["id": "task_\($0.dropFirst(3))"] }])
    }

    var linked: [String: Any] {
        Typed.linked(tasks: Self.titles.map { ref, title in Typed.taskSummary(Int(ref.dropFirst(3)) ?? 0, title, ref: ref) }
            + (wide ? [Typed.taskSummary(801, "Relay logs in the node", ref: "MB-801"),
                       Typed.taskSummary(44, "Relay timeouts", "In progress", "active", ref: "SR-44")] : []))
    }

    func answer(_ method: String, _ path: String, body: String) -> (Int, Any) {
        let o = (try? JSONSerialization.jsonObject(with: Data(body.utf8))) as? [String: Any] ?? [:]
        func task() -> String? { (o["task"] as? [String: Any])?["name"] as? String }
        switch path {
        case Typed.path("/posts/post_5:link"):
            state.withLock { $0.sent.append("POST \(path) \(body)") }
            if let t = task() { state.withLock { if !$0.given.contains(t) { $0.given.append(t) } } }
            return (200, ["post": post(), "linked": linked])
        case Typed.path("/posts/post_5:unlink"):
            state.withLock { $0.sent.append("POST \(path) \(body)") }
            if let t = task() {
                if TaskRefs.refs(in: words, keys: ["MB"]).contains(t) {
                    return (409, ["error": ["code": "conflict", "message": "its words name it: edit the post instead"]])
                }
                state.withLock { $0.given.removeAll { $0 == t } }
            }
            return (200, ["post": post(), "linked": linked])
        case Typed.path("/tasks:suggest"):
            state.withLock { $0.sent.append("POST \(path) \(body)") }
            return (200, ["suggestions": [["task": ["id": "task_1"], "score": 0.9, "why": "names the relay"],
                                          ["task": ["id": "task_3"], "score": 0.4, "why": "same channel"]], "linked": linked])
        case Typed.path("/posts:search"):
            return (200, ["posts": [Any](), "items": [["id": "task_3"]] + (wide ? [["id": "task_801"], ["id": "task_44"]] : []), "linked": linked])
        default:
            return (404, ["error": ["code": "not_found", "message": "Not Found"]])
        }
    }
}

private struct LinkTransport: ClientTransport {
    let core: LinkCore

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body {
            let data = try await Data(collecting: body, upTo: 1 << 20)
            if let value = try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed) {
                sent = String(decoding: try JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed]), as: UTF8.self)
            }
        }
        let base = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty ? "" : baseURL.path
        let full = base + (request.path ?? "")
        let path = full.components(separatedBy: "?").first ?? full
        if request.method.rawValue == "GET", path == Typed.mePath { return (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]), HTTPBody(Typed.json(Typed.me(role: "owner")))) }
        let (status, answer) = core.answer(request.method.rawValue, path, body: sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Typed.json(answer)))
    }
}
