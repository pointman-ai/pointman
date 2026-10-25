import SwiftUI
import XCTest
@testable import MessageBoard

/// Workflows on the iPad and the iPhone (FLOW-4, MB-596's mock): the tab and the sidebar's row, its tile and card
/// (FLOW-6). The iPhone's pages, read and approve only, are WorkflowGraphTests'.
@MainActor
final class WorkflowsTouchTests: XCTestCase {
    /// Workflows is a tab on the iPhone, and a row on the iPad that opens its tile, as Pinned's does (FLOW-6: "workflows
    /// should exist as a panel type", 21252 [21273]), not a list in the middle column.
    func testItsATabAndARowThatOpensItsTile() {
        XCTAssertEqual(Tab(SidebarLayout.Item.workflows), .workflows)
        XCTAssertEqual(Tab.workflows.name, "Workflows")
        XCTAssertEqual(Tab.workflows.symbol, "arrow.triangle.branch")
        XCTAssertNil(SidebarPick(Tab.workflows), "no pick: its row opens a tile")
        XCTAssertNil(BoardSidebar.pick(for: .workflows))
        XCTAssertEqual(AppModel().badge(.workflows), 0)
        XCTAssertEqual(AppModel.noPaths[.workflows], [], "a stack of its own")
        XCTAssertEqual(PanelList.workflows.title, "Workflows")
        XCTAssertEqual(PanelList.workflows.symbol, Tab.workflows.symbol, "the tile's mark is the tab's")
    }

    /// The iPad's sidebar row, a ring or a key: its tile, in front, or the one there is brought forward; the middle
    /// column keeps what it had. As the layout keeps it, an inbox pane's list, which an agent's open_pane(list=) opens.
    func testTheIPadOpensItsTile() throws {
        let model = AppModel()
        let kept = try XCTUnwrap(UserDefaults(suiteName: "workflows-tile"))
        kept.removePersistentDomain(forName: "workflows-tile")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.connect(model)
        model.useColumns(true)
        model.sidebarPick = .channel(3)
        tiles.show(thread: 40)                      // a thread in the tiles, as a thread picked in the list goes
        let before = tiles.count
        model.openTile?(.workflows)
        XCTAssertEqual(tiles.focusedPanel?.content, .list(.workflows), "a Workflows tile, in front")
        XCTAssertEqual(tiles.focusedPanel?.content?.label, "Workflows", "its tile's title")
        XCTAssertEqual(tiles.count, before + 1, "beside the thread")
        XCTAssertTrue(tiles.tree.leaves.contains { $0.content?.isThread(40) == true }, "the thread where it was")
        XCTAssertEqual(model.sidebarPick, .channel(3), "the middle column keeps the channel")
        model.openTile?(.inbox)
        model.openTile?(.workflows)
        XCTAssertEqual(tiles.focusedPanel?.content?.shownList, .workflows)
        XCTAssertEqual(tiles.count, before + 2, "the one there is, brought forward: no new one")
        XCTAssertEqual(PanelLayoutBridge.spec(.list(.workflows)).raw, ["kind": .string("inbox"), "list": .string("workflows")])
        let opened = PaneLayout.Spec(["kind": .string("inbox"), "list": .string("workflows"), "opened_by": .string("loupe")])
        XCTAssertEqual(PanelLayoutBridge.content(opened)?.shownList, .workflows, "an agent's, as it opened it")
        kept.removePersistentDomain(forName: "workflows-tile")
    }

    /// Past five, iOS's More holds it: it's in the tabs where your sidebar has it.
    func testItsATabWhereYourSidebarHasIt() {
        let model = AppModel()
        model.useColumns(false)
        model.config = AppConfig(values: [SidebarLayout.itemsKey: .array(["today", "needs_you", "extensions", "board", "projects", "workflows"].map(JSONValue.string))])
        XCTAssertEqual(model.tabs, [.today, .needsYou, .extensions, .board, .projects, .workflows])
        model.showList(.workflows)
        XCTAssertEqual(model.tab, .workflows)
        XCTAssertNil(model.listSheet)
    }
}

/// The Workflows screens on whichever device this runs on (the iPhone's and the iPad's simulators), light and dark, from
/// a stand-in core with six workflows, one with an agent's draft waiting and one with runs that failed: the list, the
/// editor (each iPhone page), a draft's diff and a run's log. PNGs in WORKFLOW_RENDER_DIR
/// (TEST_RUNNER_WORKFLOW_RENDER_DIR); skipped without it.
@MainActor
final class WorkflowsRenderTests: XCTestCase {
    nonisolated private static func iso(_ ago: TimeInterval) -> String {
        let f = ISO8601DateFormatter()
        return f.string(from: Date(timeIntervalSinceNow: -ago))
    }

    /// `s` as a JSON string, quoted and escaped
    nonisolated private static func json(_ s: String) -> String {
        String(data: try! JSONEncoder().encode(s), encoding: .utf8)!
    }

    nonisolated static let prReview = """
    name = "PR opened → review"
    on = true

    [trigger]
    kind = "webhook"
    verify = "github"
    where = [
      { field = "event.action", is = "opened" },
      { field = "event.pull_request.base.ref", is = "main" },
      { field = "event.pull_request.draft", is = false },
    ]

    [[step]]
    id = "say"
    post = { channel = "#message-board", thread = "PR {{ event.number }}: {{ event.pull_request.title }}", text = "Opened by {{ event.pull_request.user.login }}" }

    [[step]]
    id = "review"
    wake = { agent = "shipwright", thread = "{{ steps.say.post }}", instructions = "Review it: {{ event.pull_request.html_url }}, “{{ event.pull_request.title }}” by {{ event.pull_request.user.login }}." }
    """

    /// the revision that runs, then an agent's draft beside it: a reviewer of its own, and Needs you when it's big
    nonisolated static let taskLive = """
    name = "Task moved to Review"
    on = true

    [trigger]
    kind = "event"
    event = "item.moved"
    where = [{ field = "event.to", is = "Review" }]

    [[step]]
    id = "wake"
    wake = { agent = "loupe", instructions = "{{ event.ref }} is in Review: review it." }
    """

    nonisolated static let taskDraft = """
    name = "Task moved to Review"
    on = true

    [trigger]
    kind = "event"
    event = "item.moved"
    where = [{ field = "event.to", is = "Review" }]

    [[step]]
    id = "wake"
    wake = { agent = "shipwright", instructions = "{{ event.ref }} is in Review: review it, and say what you checked." }

    [[step]]
    id = "big"
    if = [{ field = "event.estimate", above = 3 }]
    needs_you = { person = "james", title = "{{ event.ref }} is big: look at it too" }
    """

    nonisolated static let pr = #"{"action": "opened", "number": 42, "pull_request": {"title": "Add the canary webhook", "draft": false, "user": {"login": "octocat"}, "base": {"ref": "main"}, "html_url": "https://github.com/acme/app/pull/42"}, "repository": {"full_name": "acme/app"}}"#

    nonisolated private static func row(_ name: String, _ title: String, _ trigger: String, on: Bool = true, revision: Int = 3,
                                        live: Int? = 3, run: String? = "done", ago: TimeInterval = 600) -> String {
        let last = run.map { #", "lastRun": "STATE_\#($0.uppercased())", "lastRunAt": "\#(iso(ago))""# } ?? ""
        let liveRevision = live.map { #", "liveRevision": \#($0)"# } ?? ""
        return #"{"name": "\#(name)", "title": \#(json(title)), "on": \#(on), "trigger": "WORKFLOW_TRIGGER_KIND_\#(trigger.uppercased())", "revision": \#(revision)\#(liveRevision), "updatedAt": "\#(iso(86_400))"\#(last)}"#
    }

    /// GetWorkflow's answer: the workflow, its file, and who saved it (`linked`).
    nonisolated private static func file(_ name: String, _ text: String, revision: Int, on: Bool = true, live: Int?, by: String = "james") -> String {
        let liveRevision = live.map { #", "liveRevision": \#($0)"# } ?? ""
        return #"{"workflow": {"name": "\#(name)", "on": \#(on), "revision": \#(revision)\#(liveRevision), "hasSecret": true}, "file": {"revision": \#(revision), "text": \#(json(text)), "savedBy": {"value": "mem_\#(by.count)"}}, "linked": {"members": [{"id": {"value": "mem_\#(by.count)"}, "handle": "\#(by)"}]}}"#
    }

    nonisolated private static func answer(_ method: String, _ path: String, schema: String) -> (Int, Data) {
        func ok(_ s: String) -> (Int, Data) { (200, Data(s.utf8)) }
        // the graph's workflows (FLOW-12): FLOW-8's fixtures, as a core with FLOW-9 answers them
        if !path.hasSuffix("/workflowSchema"), let a = WorkflowGraphStandIn.answer(method, path) { return a }
        if path.hasSuffix("/me") {
            return ok(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
        }
        if path.hasSuffix("/workflows") {
            return ok(#"{"workflows": ["# + [row("canary", "Canary token used", "canary", ago: 6 * 3600),
                             row("pr-review", "PR opened → review", "webhook", revision: 4, live: 4, ago: 14 * 60),
                             row("releases", "Releases at 09:00", "schedule", ago: 3 * 3600),
                             row("payment-failed", "Payment failed", "webhook", run: "failed", ago: 2 * 3600),
                             row("task-review", "Task moved to Review", "event", revision: 5, live: 4, ago: 86_400),
                             row("digest", "Weekly digest", "schedule", on: false, revision: 2, live: nil, run: nil),
                             row("alert-triage", "Alert triage", "webhook", ago: 40 * 60)].joined(separator: ", ") + "]}")
        }
        if path.hasSuffix("/workflowSchema") { return (200, WorkflowGraphStandIn.schema(schema)) }
        if path.contains("/secrets") { return ok(#"{"secrets": []}"#) }
        if path.contains("/workflows/pr-review/events") {
            let closed = pr.replacingOccurrences(of: #""opened""#, with: #""closed""#)
            return ok(#"{"events": [{"id": {"value": "flowevt_2"}, "at": "\#(iso(14 * 60))", "matched": true, "run": {"value": "flowrun_12"}, "event": \#(pr)}, {"id": {"value": "flowevt_1"}, "at": "\#(iso(40 * 60))", "event": \#(closed)}]}"#)
        }
        if path.contains("/workflows/task-review/events") {
            return ok(#"{"events": [{"id": {"value": "flowevt_3"}, "at": "\#(iso(86_400))", "matched": true, "run": {"value": "flowrun_4"}, "event": {"ref": "MB-596", "to": "Review", "from": "In progress", "estimate": 5}}]}"#)
        }
        if path.contains("/workflows/pr-review/runs") {
            let now = Date().timeIntervalSince1970
            func at(_ t: TimeInterval) -> String { BoardV1.fractional.string(from: Date(timeIntervalSince1970: t)) }
            func run(_ id: Int, _ state: String, ago: TimeInterval, _ log: String, error: String? = nil) -> String {
                let e = error.map { #", "error": \#(json($0))"# } ?? ""
                return #"{"id": {"value": "flowrun_\#(id)"}, "state": "STATE_\#(state.uppercased())", "step": 2, "revision": 4, "startedAt": "\#(iso(ago))", "updatedAt": "\#(iso(ago - 30))", "log": [\#(log)], "event": \#(pr)\#(e)}"#
            }
            // each run's steps at its own times: the post as it started, the wake a moment later (or three tries later)
            func said(_ ago: TimeInterval) -> String {
                #"{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "at": "\#(at(now - ago + 1))", "did": "Posted in #message-board › “PR 42: Add the canary webhook”"}"#
            }
            func woke(_ ago: TimeInterval) -> String {
                #"{"step": "review", "kind": "WORKFLOW_STEP_KIND_WAKE", "at": "\#(at(now - ago + 3))", "did": "Woke @shipwright in that thread"}"#
            }
            func busy(_ ago: TimeInterval) -> String {
                #"{"step": "review", "kind": "WORKFLOW_STEP_KIND_WAKE", "at": "\#(at(now - ago + 182))", "error": "@shipwright was busy in another session; tried 3 times, gave up"}"#
            }
            return ok(#"{"runs": ["# + [run(12, "done", ago: 14 * 60, said(14 * 60) + ", " + woke(14 * 60)),
                             run(11, "failed", ago: 3 * 3600, said(3 * 3600) + ", " + busy(3 * 3600),
                                 error: "review: @shipwright was busy in another session; tried 3 times, gave up"),
                             run(10, "done", ago: 26 * 3600, said(26 * 3600) + ", " + woke(26 * 3600))].joined(separator: ", ") + "]}")
        }
        if path.contains("/runs") || path.contains("/events") { return ok("{}") }
        // GetWorkflow, after its lists: …/workflows/pr-review, a kept revision with ?revision=
        if path.contains("/workflows/pr-review") { return ok(file("pr-review", prReview, revision: 4, live: 4)) }
        if path.contains("/workflows/task-review") {
            return path.contains("revision=4") ? ok(file("task-review", taskLive, revision: 4, live: 4))
                : ok(file("task-review", taskDraft, revision: 5, live: 4, by: "shipwright"))
        }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    }

    private func model(columns: Bool) -> AppModel {
        let api = API(baseURL: URL(string: "https://workflows-render-\(UUID().uuidString).example")!, token: "mb_workflows_renders")
        let schema = WorkflowsTests.schemaJSON
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            // the thread and its channel come from the app's cache: their refresh never comes back, rather than a 404
            // (but the vault the editor reads its webhook's address from: its load waits on it)
            if !path.hasSuffix("/me"), !path.contains("/workflow"), !path.contains("/secrets") { try await Task.sleep(for: .seconds(30)) }
            return Self.answer(method, path, schema: schema)
        })
        WorkflowCalls.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [WorkflowsRenderCore.self] }   // a dry run, a save
        let model = AppModel(api: api)
        // the Board's channels, so the iPad's sidebar has its rows rather than the stand-in's "can't load"
        model.channels = ["general", "security", "message-board"].enumerated().compactMap { i, name in
            try? API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
                "id": i + 1, "name": name, "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0, "title": name]))
        }
        model.config = AppConfig(values: [:])           // the default sidebar: Workflows before Board (FLOW-6)
        model.columns = columns
        return model
    }

    private var device: String { UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone" }

    static let threadID = 21258

    /// The thread the iPad's Workflows tile goes beside, in #message-board, from the app's cache.
    private static func thread(in model: AppModel) {
        let now = Date().timeIntervalSince1970
        func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) -> T? {
            try? API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let james: [String: Any] = ["id": 9, "handle": "james", "name": "James", "kind": "human"]
        let loupe: [String: Any] = ["id": 4, "handle": "loupe", "name": "Loupe", "kind": "agent"]
        model.me = decode(Member.self, james)
        model.members = [james, loupe].compactMap { decode(Member.self, $0) }
        Directory.shared.learn(members: model.members)
        func post(_ id: Int, _ who: [String: Any], _ body: String, ago: Double) -> Message? {
            var m: [String: Any] = ["id": id, "channel_id": 3, "thread_id": threadID, "author": who, "body": body, "kind": "message",
                                    "meta": [:], "created_at": now - ago, "deleted": false, "reply_count": 0, "attachments": [],
                                    "attachment_count": 0, "reactions": [], "mentions": []]
            if id == threadID { m["thread_id"] = nil }
            return decode(Message.self, m)
        }
        guard let thread = decode(ForumThread.self, ["id": threadID, "channel_id": 3, "title": "Workflow Builders", "author": james,
                                                     "created_at": now - 7200, "kind": "thread", "last_post_at": now - 60, "reply_count": 2,
                                                     "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
        else { return }
        model.channelCache[3] = [thread]
        model.threadCache[threadID] = ThreadDetail(thread: thread, posts: [
            post(threadID, james, "Development of the workflow builder interface", ago: 7200),
            post(21273, james, "workflows should exist as a panel type, and it be possible to add as a sidebar item", ago: 3600),
            post(21276, loupe, "Workflows opens beside the thread now: a panel on the Mac, a tile on the iPad, a card on the iPhone.", ago: 60),
        ].compactMap { $0 })
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 2.5, _ screen: @escaping () -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: screen())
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

    private func renderDir() throws -> URL {
        guard let dir = ProcessInfo.processInfo.environment["WORKFLOW_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("WORKFLOW_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    /// The iPhone, read and approve only (FLOW-12): the list in its tab, a workflow's graph, a for-each's run on its graph
    /// in the Log, an agent's draft with Accept and Reject, and a workflow from a core without graphs (its file).
    func testRenderTheIPhonesPages() async throws {
        let dir = try renderDir()
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's pages") }
        func pages(_ name: String, start: WorkflowPage) -> () -> AnyView {
            {
                let model = self.model(columns: false)
                return AnyView(NavigationStack { WorkflowPages(editor: WorkflowEditor(name: name), start: start, close: {}) }
                    .environment(model).lookScheme())
            }
        }
        try await shoot("list", in: dir) {
            let model = self.model(columns: false)
            return AnyView(NavigationStack { WorkflowsPage() }.environment(model).lookScheme())
        }
        try await shoot("graph-branch", in: dir, pages("alert-triage", start: .graph))
        try await shoot("log-foreach", in: dir, pages("stale-tasks", start: .log))
        try await shoot("draft", in: dir, pages("task-review", start: .graph))
        WorkflowGraphStandIn.rejected = []
        try await shoot("draft-graph", in: dir, wait: 3.0, pages(WorkflowGraphStandIn.draftName, start: .graph))
        try await shoot("file", in: dir, pages("pr-review", start: .graph))
        try await graphPanels(in: dir, beside: false)
    }

    /// The graph on its own, with a node's details: a branch's dry run, a for-each's second time through, and a loop
    /// core refuses, its problem marked.
    private func graphPanels(in dir: URL, beside: Bool) async throws {
        func panel(_ prefix: String, run: Bool, selected: String?, pass: Int? = nil) -> () -> AnyView {
            {
                let f = WorkflowGraphStandIn.fixture(prefix)!
                let state = WorkflowGraphState(selected: selected)
                state.details = selected != nil
                state.pass = pass
                return AnyView(ScrollView {
                    VStack(alignment: .leading, spacing: Space.s) {
                        Text(f.name).font(.headline)
                        WorkflowGraphPanel(graph: f.graph, kinds: WorkflowGraphStandIn.kinds, run: run ? f.dryRun : nil, problems: f.problems,
                                           state: state, beside: beside)
                    }
                    .padding(Space.l)
                }
                .background { SkyBackground().ignoresSafeArea() }
                .lookScheme())
            }
        }
        try await shoot("graph-branch-run", in: dir, wait: 1.5, panel("Branch", run: true, selected: "i"))
        try await shoot("graph-foreach-time2", in: dir, wait: 1.5, panel("Loop", run: true, selected: "n", pass: 2))
        try await shoot("graph-loop-refused", in: dir, wait: 1.5, panel("A loop back", run: false, selected: "f"))
    }

    /// The iPad: a thread in its tile with Workflows' tile beside it (FLOW-6), opened from the sidebar's row, then a
    /// workflow's sheet over them on Make, a draft's diff, and the Log.
    func testRenderTheIPadsTileAndSheet() async throws {
        let dir = try renderDir()
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's tiles") }
        /// `alone`: the tiles without the sidebar and the list, the room they have with the columns folded away
        func columns(sheet: (name: String, page: WorkflowEditor.Page)? = nil, alone: Bool = false) -> () -> AnyView {
            {
                let model = self.model(columns: true)
                model.sidebarPick = .channel(3)
                Self.thread(in: model)
                let kept = UserDefaults(suiteName: "workflow-tiles")!
                kept.removePersistentDomain(forName: "workflow-tiles")
                let tiles = TouchTiles(defaults: kept, key: "tiles")
                tiles.connect(model)
                tiles.show(thread: Self.threadID)
                model.openTile?(.workflows)
                let editor = sheet.map { s in
                    let e = WorkflowEditor(name: s.name)
                    e.page = s.page
                    return e
                }
                if alone {
                    return AnyView(TilesView().background { SkyBackground().ignoresSafeArea() }
                        .environment(model).environment(tiles).lookScheme())
                }
                return AnyView(SplitView()
                    .sheet(isPresented: .constant(editor != nil)) {
                        if let editor { WorkflowSheetShown(editor: editor, close: {}) }
                    }
                    .environment(model).environment(tiles).lookScheme())
            }
        }
        try await shoot("tile", in: dir, wait: 4.0, columns())
        try await shoot("tiles", in: dir, wait: 4.0, columns(alone: true))
        try await shoot("editor", in: dir, wait: 3.5, columns(sheet: ("pr-review", .make)))
        try await shoot("draft", in: dir, wait: 3.5, columns(sheet: ("task-review", .make)))
        try await shoot("log", in: dir, wait: 3.5, columns(sheet: ("pr-review", .log)))
        // the graph (FLOW-12): Make on a branch's graph, a for-each's dry run on Test, and its run on the Log
        try await shoot("editor-graph", in: dir, wait: 3.5, columns(sheet: ("alert-triage", .make)))
        try await shoot("test-graph", in: dir, wait: 4.0, columns(sheet: ("stale-tasks", .test)))
        try await shoot("log-graph", in: dir, wait: 3.5, columns(sheet: ("stale-tasks", .log)))
        WorkflowGraphStandIn.rejected = []
        try await shoot("editor-draft", in: dir, wait: 3.5, columns(sheet: (WorkflowGraphStandIn.draftName, .make)))
        try await graphPanels(in: dir, beside: true)
    }
}

/// The render stand-in's plain requests (WorkflowCalls: a dry run, a save), which go on their own wire: what each step
/// of the PR workflow would do, and a save that took.
final class WorkflowsRenderCore: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        var status = 404
        var body = #"{"error": {"code": "not_found", "message": "Not Found"}}"#
        if let (s, data) = WorkflowGraphStandIn.answer(request.httpMethod ?? "GET", url.path + (url.query.map { "?" + $0 } ?? "")) {
            status = s
            body = String(decoding: data, as: UTF8.self)
        } else if request.httpMethod == "POST", url.path.hasSuffix(":test") {
            status = 200
            body = #"{"event": {"action": "opened", "number": 42, "pull_request": {"title": "Add the canary webhook", "base": {"ref": "main"}, "draft": false, "user": {"login": "octocat"}}}, "steps": [{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "would": "post in #message-board › PR 42: Add the canary webhook: Opened by octocat"}, {"step": "review", "kind": "WORKFLOW_STEP_KIND_WAKE", "would": "wake @shipwright: Review it: https://github.com/acme/app/pull/42, “Add the canary webhook” by octocat."}]}"#
        } else if request.httpMethod == "POST", url.path.hasSuffix(":save") {
            status = 200
            body = #"{"workflow": {"name": "pr-review", "revision": 5, "on": true, "liveRevision": 5}, "saved": true}"#
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }
}
