import SwiftUI
import XCTest
@testable import MessageBoard

/// Every reference on a task opens its object (MB-610; James, thread 2141 [18715]): each kind's link is the one the app
/// opens, a task's references come in its card's order with where each stands, a done or missing one still opens and
/// says so, and the status chip names what it opens. Renders of the iPhone's card and a board's cards go to
/// REFCARDS_RENDER_DIR (TEST_RUNNER_REFCARDS_RENDER_DIR); without it, skipped.
@MainActor
final class RefCardsTests: XCTestCase {
    // MARK: links

    func testEachRefGivesTheLinkTheAppOpens() {
        XCTAssertEqual(Ref.item("MB-12").absoluteString, "pointman://item/MB-12")
        XCTAssertEqual(AppModel.route(for: Ref.item("MB-12")), .item("MB-12"))
        XCTAssertEqual(AppModel.route(for: Ref.item("item_40")), .item("item_40"))          // a parent, by its id
        XCTAssertEqual(Ref.member("@Shipwright").absoluteString, "pointman://member/shipwright")
        XCTAssertEqual(AppModel.route(for: Ref.member("shipwright")), .profile("shipwright"))
        XCTAssertEqual(Ref.post(1170, thread: 40).absoluteString, "pointman://thread/40?post=1170")
        XCTAssertEqual(AppModel.route(for: Ref.post(1170, thread: 40)), .thread(40, focus: 1170))
        XCTAssertEqual(AppModel.route(for: Ref.thread(40)), .thread(40, focus: nil))
        XCTAssertEqual(AppModel.route(for: Ref.asset(12)), .asset(12, seek: nil, version: nil))
        // an id that isn't one path segment stays one, so it still opens what it names
        XCTAssertEqual(AppModel.route(for: Ref.item("A B/C")), .item("A B/C"))
    }

    // MARK: a task's references

    func testATasksReferencesComeInItsCardsOrderEachWithItsLink() throws {
        let epic = try Self.decode(Self.item("item_40", ref: "VOICE-1", title: "Voice calls with agents", level: "epic"))
        let agc = try Self.decode(Self.item("item_69", ref: "AGC-69", title: "Live clients", project: "AGC"))
        let card = try Self.decode(Self.item("item_6", ref: "VOICE-6", title: "Live agent sessions", needs: ["AGC-69", "MB-999"],
                                             parent: "item_40", owner: "boardsmith", doers: ["boardsmith"], reviewers: ["shipwright", "boardsmith"],
                                             body: "Only clients flagged live (AGC-69) can join. Moved from MB-563.",
                                             links: ["https://github.com/pointman-ai/pointman/pull/42"]))
        let known = [epic, agc]
        let refs = TaskReferences.of(card, find: { r in known.first { $0.id == r || $0.ref == r } }, missing: ["MB-999"],
                                     name: { $0 == "shipwright" ? "Shipwright" : nil }, keys: ["VOICE", "AGC", "MB"])
        XCTAssertEqual(refs.map { "\($0.role) \($0.name)" }, [
            "Needs AGC-69", "Needs MB-999", "Under VOICE-1", "In its words MB-563",    // AGC-69 in its words is a Need already
            "Owner @boardsmith", "Reviewer @shipwright", "Link pointman #42",           // the owner once, though doing and reviewing it
        ])
        XCTAssertEqual(refs.map(\.url.absoluteString), [
            "pointman://item/AGC-69", "pointman://item/MB-999", "pointman://item/VOICE-1", "pointman://item/MB-563",
            "pointman://member/boardsmith", "pointman://member/shipwright", "https://github.com/pointman-ai/pointman/pull/42",
        ])
        XCTAssertEqual(refs.map(\.standing), [.open, .missing, .open, .unknown, .open, .open, .open])
        XCTAssertEqual(refs[0].note, "Live clients · Todo")
        XCTAssertEqual(refs[5].title, "Shipwright")
    }

    /// A ref core hasn't for you is still a link to its card (which says it isn't there), and its row says so.
    func testAMissingRefStillOpensAndSaysSo() throws {
        let card = try Self.decode(Self.item("item_6", ref: "VOICE-6", title: "Live agent sessions", needs: ["MB-999"]))
        let ref = try XCTUnwrap(TaskReferences.of(card, missing: ["MB-999"]).first)
        XCTAssertEqual(ref.standing, .missing)
        XCTAssertEqual(AppModel.route(for: ref.url), .item("MB-999"))
        XCTAssertEqual(ref.note, "Not found: deleted, or not yours to see")
        let row = ReferencePicker.row(ref)
        XCTAssertEqual(row.title, "MB-999")
        XCTAssertEqual(row.detail, "Needs · not found")
        XCTAssertNil(row.unavailable, "it can still be picked, and opens")
    }

    func testADoneRefSaysItsDone() throws {
        let done = try Self.decode(Self.item("item_12", ref: "AGC-12", title: "Clients say what they are", category: "done", state: "Done"))
        let card = try Self.decode(Self.item("item_6", ref: "VOICE-6", title: "Live agent sessions", needs: ["AGC-12"]))
        let ref = try XCTUnwrap(TaskReferences.of(card, find: { $0 == "AGC-12" ? done : nil }).first)
        XCTAssertEqual(ref.standing, .done)
        XCTAssertEqual(ref.note, "Clients say what they are · Done")
        XCTAssertEqual(ref.url, Ref.item("AGC-12"))
    }

    /// Needs and the parent that aren't loaded are fetched once: one core has comes in, one it hasn't is missing.
    func testLookUpTakesWhatCoreHasAndMarksTheRestMissing() async throws {
        let asked = Locked<[String]>([])
        let model = try await Self.model(answer: { path in
            asked.withLock { $0.append(path) }
            if path.components(separatedBy: "?")[0].hasSuffix("/items/AGC-69") { return (200, Self.item("item_69", ref: "AGC-69", title: "Live clients", project: "AGC")) }
            return nil
        })
        guard let api = model.api else { return XCTFail("an API") }
        await model.projects.lookUp(["AGC-69", "MB-999", "AGC-69"], api: api, ws: "ws_1")
        XCTAssertEqual(model.projects.item("AGC-69")?.title, "Live clients")
        XCTAssertEqual(model.projects.missing, ["MB-999"])
        await model.projects.lookUp(["AGC-69", "MB-999"], api: api, ws: "ws_1")
        XCTAssertEqual(asked.withLock { $0 }.filter { $0.contains("/items/AGC-69") || $0.contains("/items/MB-999") }.count, 2,
                       "each looked up once")
    }

    // MARK: the status chip

    func testTheStatusChipOpensWhatItNames() throws {
        let blocked = try Self.decode(Self.item("item_6", ref: "VOICE-6", title: "t", needs: ["AGC-69"], attention: ["blocked"]))
        XCTAssertEqual(CardStatus.of(blocked, me: "james")?.text, "Needs AGC-69")
        XCTAssertEqual(CardStatus.of(blocked, me: "james")?.link, Ref.item("AGC-69"))
        let working = try Self.decode(Self.item("item_7", ref: "VOICE-7", title: "t", working: ["shipwright"]))
        XCTAssertEqual(CardStatus.of(working, me: "james")?.link, Ref.member("shipwright"))
        let waiting = try Self.decode(Self.item("item_8", ref: "VOICE-8", title: "t", reviewers: ["loupe"], attention: ["waiting"]))
        XCTAssertEqual(CardStatus.of(waiting, me: "james").map { StatusChip.named($0) }, "loupe's profile")
        let mine = try Self.decode(Self.item("item_9", ref: "VOICE-9", title: "t", reviewers: ["james"], category: "review"))
        XCTAssertNil(CardStatus.of(mine, me: "james")?.link, "Waiting on you names nothing else to open")
    }

    func testOpenAReferenceIsAskedForTheTaskAndListsItsReferences() async throws {
        let model = try await Self.model(answer: { _ in nil })
        model.projects.took(try Self.decode(Self.item("item_6", ref: "VOICE-6", title: "Live agent sessions", needs: ["AGC-69"],
                                                      owner: "boardsmith")))
        XCTAssertEqual(model.references(of: "VOICE-6").map(\.name), ["AGC-69", "@boardsmith"])
        model.askReferences("VOICE-6")
        XCTAssertEqual(model.taskAsked?.kind, .references)
        XCTAssertEqual(model.taskAsked?.item, "item_6")
        XCTAssertEqual(model.taskAsked.map(ReferencePicker.title), "VOICE-6 refers to…")
    }

    // MARK: renders

    /// The iPhone's task card as in James's screenshot (thread 2141 [18715]), by day and by night: its Needs pill, its
    /// people, what it's under and each thing it needs as links, one done and one not found; its references' picker; and
    /// a board's cards with their faces and status chips.
    func testRenderTaskCard() async throws {
        guard let dir = ProcessInfo.processInfo.environment["REFCARDS_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("REFCARDS_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = try await Self.voiceBoard()
        try await shoot("card", in: dir, height: 1420) {         // the whole card, down to its Activity
            AnyView(NavigationStack { ProjectItemView(id: "VOICE-6") }.environment(model).environment(Self.tiles()).lookScheme())
        }
        try await shoot("card-references", in: dir, wait: 1.5) {
            let ask = TaskAsk(kind: .references, item: "item_6", ref: "VOICE-6", title: "Live agent sessions")
            return AnyView(ReferencePicker(ask: ask).environment(model).lookScheme())
        }
        for (scheme, name) in [(ColorScheme.light, "light"), (.dark, "dark")] {
            let cards = ["item_6", "item_7", "item_8"].compactMap { model.projects.items[$0] }
            let view = VStack(alignment: .leading, spacing: Space.s) { ForEach(cards, id: \.id) { ProjectCard(item: $0) } }
                .padding(Space.l)
                .frame(width: 330, alignment: .topLeading)
                .background(scheme == .dark ? Color.black : Color(white: 0.95))
                .environment(model)
                .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 3
            let url = dir.appendingPathComponent("iphone-board-cards-\(name).png")
            try XCTUnwrap(renderer.uiImage?.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 3, height: CGFloat? = nil,
                       _ screen: @escaping () async throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            if let height { window.frame = CGRect(x: 0, y: 0, width: window.frame.width, height: height) }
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

    private static func tiles() -> TouchTiles {
        let kept = UserDefaults(suiteName: "refcards-render") ?? .standard
        kept.removePersistentDomain(forName: "refcards-render")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    // MARK: a stand-in core

    /// VOICE's board as James's screenshot has it: VOICE-6 needs AGC-69 (open), AGC-12 (done) and MB-999 (gone), under
    /// VOICE-1, owned by boardsmith and reviewed by shipwright, moved to Todo by james; VOICE-7 shipwright's at work on;
    /// VOICE-8 waits on loupe's review.
    private static func voiceBoard() async throws -> AppModel {
        let card = item("item_6", ref: "VOICE-6", title: "Node: live agent sessions for the voice extension, shown as runs (\"in a call in #thread\")",
                        kind: "feature", project: "VOICE", needs: ["AGC-69", "AGC-12", "MB-999"], parent: "item_40", owner: "boardsmith",
                        reviewers: ["shipwright"],
                        body: "The node starts each agent's call session the way it starts every run: the same hooks, account, servers and identity, forked from its session. It's registered as a run, so it shows in the node's sessions and in Active Agents, and Stop ends it.\n\n**Done when:** a live session takes words mid-turn, streams text and stops on request, shows as a run, and is tested. Only clients flagged `live` (AGC-69) can join.\n\nMoved from MB-563.",
                        attention: ["blocked"], target: "2026-10-23", labels: ["voice", "node"], doneWhen: ["pr.merged", "deploy.succeeded"])
        let answers: [String: String] = [
            "item_6": card, "VOICE-6": card,
            "item_7": item("item_7", ref: "VOICE-7", title: "Calls show who's speaking", kind: "feature", project: "VOICE", owner: "boardsmith",
                           reviewers: ["shipwright"], working: ["shipwright"], category: "active", state: "In progress"),
            "item_8": item("item_8", ref: "VOICE-8", title: "The huddle's transcript in its thread", project: "VOICE", owner: "loupe",
                           reviewers: ["loupe"], attention: ["waiting"], category: "review", state: "In review"),
            "item_40": item("item_40", ref: "VOICE-1", title: "Voice calls with agents: a huddle where you talk naturally with one or more of them",
                            kind: "feature", level: "epic", project: "VOICE", category: "active", state: "In progress"),
            "AGC-69": item("item_69", ref: "AGC-69", title: "Clients flagged live can join a call", project: "AGC"),
            "AGC-12": item("item_12", ref: "AGC-12", title: "Clients say what they are", project: "AGC", category: "done", state: "Done"),
        ]
        let moves = #"[{"id": "move_1", "item": "item_6", "from_state": "Backlog", "to_state": "Todo", "from_category": "backlog", "to_category": "todo", "by": "james", "at": "\#(ISO8601DateFormatter().string(from: Date(timeIntervalSinceNow: -2 * 86_400)))"}]"#
        let model = try await model(answer: { path in
            let bare = path.components(separatedBy: "?").first ?? path
            if bare.hasSuffix("/evidence") { return (200, moves) }
            if bare.contains("/posts") { return (200, #"{"items": []}"#) }
            if bare.hasSuffix("/items") {
                return (200, #"{"items": [\#(["item_6", "item_7", "item_8", "item_40"].compactMap { answers[$0] }.joined(separator: ", "))]}"#)
            }
            guard let last = bare.split(separator: "/").last.map(String.init), let answer = answers[last] else { return nil }
            return (200, answer)
        })
        model.members = try [("james", "James", "person"), ("boardsmith", "Boardsmith", "agent"), ("shipwright", "Shipwright", "agent"),
                             ("loupe", "Loupe", "agent")].enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        model.columns = false
        guard let api = model.api else { throw XCTSkip("no API") }
        await model.projects.loadBoard("VOICE", api: api, ws: "ws_1")
        return model
    }

    /// A model on a stand-in core: you (james, an owner), the projects VOICE, AGC and MB, and `answer`'s answers (nil:
    /// 404). Nothing goes to a real board.
    private static func model(answer: @escaping @Sendable (String) -> (Int, String)?) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://refcards-\(UUID().uuidString).invalid")!, token: "mb_refcards")
        let me = #"{"id": "mem_1", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
        let projects = ["VOICE", "AGC", "MB"].enumerated().map { i, key in
            #"{"id": "item_p\#(i)", "ref": "\#(key)", "level": "project", "kind": "project", "title": "\#(key)", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
        }
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            let bare = path.components(separatedBy: "?").first ?? path
            if bare.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", bare.hasSuffix("/items"), path.contains("level=project") {
                return (200, Data(#"{"items": [\#(projects.joined(separator: ", "))]}"#.utf8))
            }
            if method == "GET", let (status, body) = answer(path) {
                return (status, Data(body.utf8))
            }
            if bare.contains("/follows") || bare.contains("/sprints") || bare.contains("/milestones") { return (200, Data("[]".utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        let ws = try await model.workspaceID(BoardV1(api))
        XCTAssertEqual(ws, "ws_1")
        await model.projects.loadProjects(api, ws: "ws_1")
        return model
    }

    nonisolated private static func item(_ id: String, ref: String, title: String, kind: String = "task", level: String = "task",
                                         project: String = "VOICE", needs: [String]? = nil, parent: String? = nil, owner: String? = nil,
                                         doers: [String]? = nil, reviewers: [String]? = nil, working: [String]? = nil, body: String? = nil,
                                         links: [String]? = nil, attention: [String]? = nil, target: String? = nil, labels: [String]? = nil,
                                         doneWhen: [String]? = nil, category: String = "todo", state: String = "Todo") -> String {
        var o: [String: Any] = ["id": id, "ref": ref, "level": level, "kind": kind, "project": project, "title": title, "state": state,
                                "category": category, "rank": "a", "ready": true, "revision": 1,
                                "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-21T14:00:00Z"]
        if let needs { o["needs"] = needs }
        if let parent { o["parent"] = parent }
        if let owner { o["owner"] = owner }
        if let doers { o["doers"] = doers }
        if let reviewers { o["reviewers"] = reviewers }
        if let working { o["working"] = working }
        if let body { o["body"] = body }
        if let links { o["links"] = links }
        if let attention { o["attention"] = attention }
        if let target { o["target"] = target }
        if let labels { o["labels"] = labels }
        if let doneWhen { o["done_when"] = doneWhen }
        let data = (try? JSONSerialization.data(withJSONObject: o, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }

    private static func decode(_ json: String) throws -> BoardV1.Item {
        try JSONDecoder().decode(BoardV1.Item.self, from: Data(json.utf8))
    }
}
