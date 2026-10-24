import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The Project pane (MB-377): core's projects list, the extensions' boards that open projects, what
/// their `targets` command answers, keys, and the layout's `project` kind.
final class ProjectPaneTests: XCTestCase {
    private func json(_ text: String) -> JSONValue {
        try! JSONDecoder().decode(JSONValue.self, from: Data(text.utf8))
    }

    func testCoreListsNativeAndExtensionProjects() throws {
        let list = json("""
        [{"key": "MB", "name": "Message Board", "source": "native"},
         {"key": "ALA", "name": "Alai Studios", "source": {"extension": "linear", "open": "board", "target": {"team": "ALA"}}},
         {"name": "no key"}]
        """)
        guard case .array(let rows) = list else { return XCTFail() }
        let projects = rows.compactMap(ConnectedProject.init)
        XCTAssertEqual(projects.map(\.key), ["MB", "ALA"])
        XCTAssertEqual(projects[0].source, .native)
        XCTAssertNil(projects[0].request)
        XCTAssertEqual(projects[1].ext, "linear")
        XCTAssertEqual(projects[1].request, PaneRequest(ext: "linear", open: "board", target: .object(["team": .string("ALA")])))
        // and back as core takes it
        XCTAssertEqual(projects[1].source.json, .object(["extension": .string("linear"), "open": .string("board"),
                                                         "target": .object(["team": .string("ALA")])]))
        XCTAssertEqual(ConnectedProject.Source.native.json, .string("native"))
    }

    /// The workspace's extensions as ListExtensions answers them: a board pane with targets, on a node that runs it.
    func testBoardsWithTargetsOnARunningNodeAreOffered() throws {
        let json = """
        {"extensions": [
          {"id": {"value": "linear"}, "name": "Linear", "nodes": [{"node": {"value": "n1"}, "machine": {"value": "mac-m4"}, "state": "running"}],
           "panes": [{"id": "board", "title": "Board", "format": "FORMAT_BOARD", "opens": ["OPENS_COMMAND"], "targets": "linear.teams"},
                     {"id": "issue", "title": "Issue", "format": "FORMAT_BLOCKS", "opens": ["OPENS_LINK"], "targets": "linear.issues"}]},
          {"id": {"value": "jira"}, "name": "Jira", "nodes": [{"node": {"value": "n2"}, "machine": {"value": "nixos"}, "state": "off"}],
           "panes": [{"id": "board", "title": "Board", "format": "FORMAT_BOARD", "targets": "jira.projects"}]},
          {"id": {"value": "github"}, "name": "GitHub", "nodes": [{"node": {"value": "n1"}, "machine": {"value": "mac-m4"}, "state": "running"}],
           "panes": [{"id": "view", "title": "View", "format": "FORMAT_BLOCKS", "opens": ["OPENS_LINK"]}]}]}
        """
        let extensions = BoardV1.Extension.listed(try BoardV1.decode(Components.Schemas.ListExtensionsResponse.self, from: Data(json.utf8)))
        let offers = ProjectOffer.offers(in: extensions)
        XCTAssertEqual(offers, [ProjectOffer(ext: "linear", title: "Linear", pane: "board", command: "linear.teams",
                                             machines: ["mac-m4"])])
        XCTAssertEqual(ProjectOffer.offers(in: []), [])
    }

    func testATargetsAnswerListsWhatItOpens() {
        let answer = json("""
        {"targets": [{"target": {"team": "ALA"}, "name": "Alai Studios", "key": "ALA", "kind": "team"},
                     {"target": {"team": "OPS"}, "name": "Ops"},
                     {"name": "no target"}],
         "text": "2 teams"}
        """)
        let targets = ProjectTarget.list(answer)
        XCTAssertEqual(targets.map(\.name), ["Alai Studios", "Ops"])
        XCTAssertEqual(targets.map(\.key), ["ALA", nil])
        XCTAssertEqual(targets.map(\.kind), ["team", nil])          // what it is in its tool, when it says
        XCTAssertNotEqual(targets[0].id, targets[1].id)
        XCTAssertEqual(ProjectTarget.list(json("[]")), [])
    }

    func testKeys() {
        XCTAssertEqual(ProjectKeys.suggested("Alai Studios"), "AS")
        XCTAssertEqual(ProjectKeys.suggested("spark"), "SPA")
        XCTAssertEqual(ProjectKeys.suggested("Message Board v2"), "MBV")
        XCTAssertEqual(ProjectKeys.suggested("Ops"), "OPS")
        XCTAssertTrue(ProjectKeys.valid("MB") && ProjectKeys.valid("ALA2"))
        XCTAssertFalse(ProjectKeys.valid("M") || ProjectKeys.valid("mb") || ProjectKeys.valid("TOOLONGKEY1") || ProjectKeys.valid("M-B"))
    }

    func testAProjectPanelIsInTheLayoutByItsKey() {
        let panel = PanelContent(kind: .project, project: "ALA")
        let spec = PanelLayoutBridge.spec(panel)
        XCTAssertEqual(spec.raw, ["kind": .string("project"), "project": .string("ALA")])
        XCTAssertEqual(PanelLayoutBridge.content(spec), panel)
        // still asking which: no key
        let asking = PanelContent(kind: .project)
        XCTAssertEqual(PanelLayoutBridge.spec(asking).raw, ["kind": .string("project")])
        XCTAssertEqual(PanelLayoutBridge.content(.project(nil)), asking)
        // the Roadmap (2141 [16126]): a project pane with `roadmap`, which core takes as it is
        XCTAssertEqual(PanelLayoutBridge.spec(.roadmap).raw, ["kind": .string("project"), "roadmap": .bool(true)])
        XCTAssertEqual(PanelLayoutBridge.content(PanelLayoutBridge.spec(.roadmap)), .roadmap)
    }
}

/// Archiving a board (MB-537; James, thread 2141 [16315], [16335]): `archived_at` read, and the apps' calls against a
/// stand-in core: archive, the archived list, restore, an agent's refusal in core's words, and an older core, which
/// leaves Archive out of the menus.
@MainActor
final class ProjectArchiveTests: XCTestCase {
    private func json(_ text: String) -> JSONValue {
        try! JSONDecoder().decode(JSONValue.self, from: Data(text.utf8))
    }

    /// An app on the stand-in: its own token (core's workspace is kept per token), BoardV1's calls answered with you and
    /// the live boards (`live`), the archive's on ArchiveCore.
    private func app(_ token: String, live: Locked<[String]>) -> AppModel {
        let api = API(baseURL: URL(string: "https://archive.test")!, token: token)
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_1", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if method == "GET", path.contains("/items"), path.contains("level=project") {
                let rows = live.withLock { $0 }.map { #"{"id": "item_\#($0)", "ref": "\#($0)", "level": "project", "kind": "project", "title": "\#($0) board", "state": "Active", "category": "active", "rank": "a", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"# }
                return (200, Data(#"{"items": [\#(rows.joined(separator: ", "))]}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        model.connectedProjects.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [ArchiveCore.self] }
        return model
    }

    override func setUp() async throws { ArchiveCore.reset() }

    func testArchivedAtIsReadAndAnOlderCoresRowsHaveNone() {
        let at = ConnectedProject(json(#"{"key": "MB", "name": "Message Board", "source": "native", "archived_at": "2026-10-21T02:30:00Z"}"#))
        XCTAssertEqual(at?.archivedAt, Date(timeIntervalSince1970: 1_792_549_800))
        XCTAssertEqual(at?.archives, true)
        let live = ConnectedProject(json(#"{"key": "MB", "name": "Message Board", "source": "native", "archived_at": null}"#))
        XCTAssertNil(live?.archivedAt)
        XCTAssertEqual(live?.archives, true, "a null says core archives, and this one is live")
        let older = ConnectedProject(json(#"{"key": "MB", "name": "Message Board", "source": "native"}"#))
        XCTAssertNil(older?.archivedAt)
        XCTAssertEqual(older?.archives, false)
        let fractional = ConnectedProject(json(#"{"key": "PFE", "name": "Editors", "source": "native", "archived_at": "2026-10-20T09:00:00.123Z"}"#))
        XCTAssertNotNil(fractional?.archivedAt)
        XCTAssertEqual(ProjectArchive.ordered([fractional!, at!]).map(\.key), ["MB", "PFE"], "the latest archived first")
        XCTAssertTrue(ProjectArchive.archived(at!).hasPrefix("Archived "))
        XCTAssertEqual(ProjectArchive.archived(live!), "Archived")
    }

    func testArchiveListAndRestoreAgainstCore() async throws {
        let live = Locked(["MB", "PFE"])
        let model = app("archive-flow", live: live)
        let api = try XCTUnwrap(model.api)
        ArchiveCore.answer = { req, _ in
            switch (req.httpMethod, req.url?.path, req.url?.query) {
            case ("POST", "/v1/workspaces/ws_1/projects/PFE/archive", _):
                live.withLock { $0 = ["MB"] }
                return (200, ["key": "PFE", "name": "Pointman for Editors", "source": "native", "archived_at": "2026-10-21T02:30:00Z"])
            case ("POST", "/v1/workspaces/ws_1/projects/PFE/restore", _):
                live.withLock { $0 = ["MB", "PFE"] }
                return (200, ["key": "PFE", "name": "Pointman for Editors", "source": "native", "archived_at": NSNull()])
            case ("GET", "/v1/workspaces/ws_1/projects", "archived=true"):
                let shelf: [[String: Any]] = live.withLock { $0 }.contains("PFE") ? []
                    : [["key": "PFE", "name": "Pointman for Editors", "source": "native", "archived_at": "2026-10-21T02:30:00Z"]]
                return (200, shelf)
            default:
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
        }
        await model.reloadProjects()
        await model.connectedProjects.loadArchived(api)
        XCTAssertEqual(model.projects.projects.compactMap(\.ref), ["MB", "PFE"])
        XCTAssertEqual(model.connectedProjects.archived, [])
        XCTAssertTrue(model.canArchive("PFE"))
        XCTAssertFalse(model.canRestore("PFE"))

        model.askArchive("PFE")
        XCTAssertEqual(model.archiveAsked, ArchiveAsk(key: "PFE", name: "PFE board"), "one confirm, by its name")
        await model.archiveProject("PFE")
        XCTAssertEqual(model.projects.projects.compactMap(\.ref), ["MB"], "out of the list at once")
        XCTAssertEqual(model.connectedProjects.archived.map(\.key), ["PFE"])
        XCTAssertNotNil(model.connectedProjects.archivedProject("pfe")?.archivedAt, "found by its key, as a link has it")
        XCTAssertEqual(model.notice, "Archived PFE. Restore brings it back.")
        XCTAssertTrue(model.canRestore("PFE"))
        XCTAssertFalse(model.canArchive("PFE"))

        // the archived list as core has it, read again (another device archived it, or a launch)
        await model.connectedProjects.loadArchived(api)
        XCTAssertEqual(model.connectedProjects.archived.map(\.key), ["PFE"])

        await model.restoreProject("PFE")
        XCTAssertEqual(model.connectedProjects.archived, [])
        XCTAssertEqual(model.connectedProjects.project("PFE")?.archivedAt, nil)
        XCTAssertEqual(model.projects.projects.compactMap(\.ref), ["MB", "PFE"], "back in the list")
        XCTAssertEqual(model.notice, "Restored PFE")
        XCTAssertEqual(ArchiveCore.asked, ["GET /v1/workspaces/ws_1/projects?archived=true",
                                           "POST /v1/workspaces/ws_1/projects/PFE/archive",
                                           "GET /v1/workspaces/ws_1/projects?archived=true",
                                           "POST /v1/workspaces/ws_1/projects/PFE/restore"])
        XCTAssertTrue(ArchiveCore.authorized.allSatisfy { $0 == "Bearer archive-flow" })
    }

    /// An agent on a board it doesn't own: core's 403 in its own words, the board left where it was, Archive still offered.
    func testARefusalIsInCoresWords() async throws {
        let live = Locked(["MB"])
        let model = app("archive-refused", live: live)
        let refusal = "an agent can archive only a project it owns: MB's owner is @cairn"
        ArchiveCore.answer = { _, _ in (403, ["error": ["code": "forbidden", "message": refusal]]) }
        await model.reloadProjects()
        await model.archiveProject("MB")
        XCTAssertEqual(model.notice, "Couldn't archive MB: \(refusal)")
        XCTAssertEqual(model.projects.projects.compactMap(\.ref), ["MB"])
        XCTAssertEqual(model.connectedProjects.archived, [])
        XCTAssertTrue(model.connectedProjects.canArchive, "a refusal isn't an older core")
        ArchiveCore.answer = { _, _ in (409, ["error": ["code": "conflict", "message": "MB is archived already"]]) }
        await model.archiveProject("MB")
        XCTAssertEqual(model.notice, "Couldn't archive MB: MB is archived already")
        XCTAssertTrue(model.connectedProjects.canArchive)
    }

    /// An older core: its 404 "Not Found" (no such route) takes Archive out of the menus, and so does an `archived=true`
    /// it doesn't know, which lists the live boards with no `archived_at`.
    func testAnOlderCoreLeavesArchiveOut() async throws {
        let live = Locked(["MB"])
        let model = app("archive-older", live: live)
        let api = try XCTUnwrap(model.api)
        ArchiveCore.answer = { req, _ in
            if req.httpMethod == "GET" { return (200, [["key": "MB", "name": "Message Board", "source": "native"]]) }
            return (404, ["detail": "Not Found"])
        }
        await model.reloadProjects()
        XCTAssertTrue(model.canArchive("MB"))
        await model.connectedProjects.loadArchived(api)
        XCTAssertEqual(model.connectedProjects.archived, [], "live boards aren't archived ones")
        XCTAssertFalse(model.canArchive("MB"))
        model.askArchive("MB")
        XCTAssertNil(model.archiveAsked)
        XCTAssertEqual(model.notice, ProjectArchive.olderCore)

        let other = app("archive-older-404", live: live)
        ArchiveCore.answer = { _, _ in (404, ["error": ["code": "not_found", "message": "Not Found"]]) }
        await other.reloadProjects()
        XCTAssertTrue(other.canArchive("MB"))
        await other.archiveProject("MB")
        XCTAssertEqual(other.notice, ProjectArchive.olderCore)
        XCTAssertFalse(other.canArchive("MB"))
        XCTAssertEqual(other.projects.projects.compactMap(\.ref), ["MB"])
        // core's own 404 names the project: not an older core
        let third = app("archive-own-404", live: live)
        ArchiveCore.answer = { _, _ in (404, ["error": ["code": "not_found", "message": "no project ZZ in this workspace"]]) }
        await third.archiveProject("ZZ")
        XCTAssertEqual(third.notice, "Couldn't archive ZZ: no project ZZ in this workspace")
        XCTAssertTrue(third.connectedProjects.canArchive)
    }

    func testAForgottenBoardLeavesOnlyTheList() async {
        let live = Locked(["MB", "PFE"])
        let model = app("archive-forget", live: live)
        await model.reloadProjects()
        model.projects.forget(project: "PFE")
        XCTAssertEqual(model.projects.projects.compactMap(\.ref), ["MB"])
        model.projects.forget(project: "ZZ")
        XCTAssertEqual(model.projects.projects.compactMap(\.ref), ["MB"])
    }
}

/// Core's archive routes, answered in memory: each request's method, path and query kept, and its Authorization.
final class ArchiveCore: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) private static var log: [String] = []
    nonisolated(unsafe) private static var bearers: [String] = []
    nonisolated(unsafe) private static var handler: (URLRequest, Data) -> (Int, Any) = { _, _ in (404, [String: Any]()) }
    private static let lock = NSLock()

    static var asked: [String] { lock.withLock { log } }
    static var authorized: [String] { lock.withLock { bearers } }
    static var answer: (URLRequest, Data) -> (Int, Any) {
        get { lock.withLock { handler } }
        set { lock.withLock { handler = newValue } }
    }

    static func reset() {
        lock.withLock {
            log = []
            bearers = []
            handler = { _, _ in (404, [String: Any]()) }
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let query = request.url?.query.map { "?\($0)" } ?? ""
        let line = "\(request.httpMethod ?? "GET") \(request.url?.path ?? "")\(query)"
        Self.lock.withLock {
            Self.log.append(line)
            Self.bearers.append(request.value(forHTTPHeaderField: "Authorization") ?? "")
        }
        let (status, json) = Self.answer(request, request.httpBody ?? Data())
        let data = (try? JSONSerialization.data(withJSONObject: json)) ?? Data()
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1",
                                       headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

#if os(iOS)
/// Archived boards drawn on the iPhone (MB-537), by day and by night, as PNGs in ARCHIVE_RENDER_DIR
/// (TEST_RUNNER_ARCHIVE_RENDER_DIR): Projects with Archived open, an archived board opened by its key with its banner,
/// and the one confirm. Skipped without it.
@MainActor
final class ArchiveRenderTests: XCTestCase {
    private func model() async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://archive-renders.test")!, token: "archive-renders-\(UUID().uuidString)")
        func project(_ n: Int, _ key: String, _ title: String, _ open: [String: Int]) -> String {
            let progress = open.map { #""\#($0.key)": \#($0.value)"# }.joined(separator: ", ")
            return #"{"id": "item_\#(n)", "ref": "\#(key)", "level": "project", "kind": "project", "title": "\#(title)", "state": "Active", "category": "active", "rank": "\#(n)", "ready": true, "revision": 1, "owner": "james", "progress": {\#(progress)}, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z"}"#
        }
        func card(_ n: Int, _ title: String, _ state: String, _ category: String) -> String {
            #"{"id": "item_\#(n)", "ref": "OLD-\#(n)", "level": "task", "kind": "feature", "project": "OLD", "title": "\#(title)", "state": "\#(state)", "category": "\#(category)", "owner": "loupe", "rank": "\#(n)", "ready": true, "revision": 1, "created_at": "2026-09-01T14:00:00Z", "updated_at": "2026-09-20T14:00:00Z"}"#
        }
        let live = [project(1, "MB", "Message Board", ["todo": 12, "active": 4, "done": 30]),
                    project(2, "PFE", "Pointman for Editors", ["todo": 5, "active": 2, "done": 9])]
        let cards = [card(3, "Dailies upload from the iPad", "Todo", "todo"), card(4, "Review notes on frames", "In progress", "active"),
                     card(5, "Versions side by side", "Done", "done"), card(6, "Old sync settings", "Done", "done")]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_1", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if method == "GET", path.contains("/items"), path.contains("level=project") { return (200, Data(#"{"items": [\#(live.joined(separator: ", "))]}"#.utf8)) }
            if method == "GET", path.contains("/items"), path.contains("project=OLD") { return (200, Data(#"{"items": [\#(cards.joined(separator: ", "))]}"#.utf8)) }
            if method == "GET", path.contains("/sprints") || path.contains("/milestones") { return (200, Data("[]".utf8)) }
            if method == "GET", path.contains("/items") { return (200, Data(#"{"items": []}"#.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        ArchiveCore.reset()
        ArchiveCore.answer = { _, _ in
            (200, [["key": "OLD", "name": "Dailies v1", "source": "native", "archived_at": "2026-10-21T02:30:00.000Z"],
                   ["key": "SITE", "name": "pointman.ai, first site", "source": "native", "archived_at": "2026-10-02T09:00:00.000Z"]])
        }
        let model = AppModel(api: api)
        model.columns = false
        model.connectedProjects.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [ArchiveCore.self] }
        model.me = try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": 1, "handle": "james", "name": "James", "kind": "person"]))
        await model.reloadProjects()
        await model.connectedProjects.load(api)
        UserDefaults.standard.set(ProjectView.board.rawValue, forKey: "projectView")
        return model
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 2.5, _ screen: @escaping (AppModel) -> AnyView,
                       then: ((AppModel) -> Void)? = nil) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for style in [UIUserInterfaceStyle.light, .dark] {
            let model = try await model()
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: screen(model).environment(model).lookScheme())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            if let then {
                then(model)
                try await Task.sleep(for: .seconds(1.5))
            }
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.rootViewController?.presentedViewController?.dismiss(animated: false)
            window.isHidden = true
            let url = dir.appendingPathComponent("iphone-archive-\(name)-\(style == .dark ? "night" : "day").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderArchivedBoards() async throws {
        guard let dir = ProcessInfo.processInfo.environment["ARCHIVE_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("ARCHIVE_RENDER_DIR not set")
        }
        guard UIDevice.current.userInterfaceIdiom == .phone else { throw XCTSkip("the iPhone's screens") }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try await shoot("projects-folded", in: dir) { _ in AnyView(NavigationStack { ProjectsView() }) }
        try await shoot("projects-open", in: dir) { _ in AnyView(NavigationStack { ProjectsView(archivedOpen: true) }) }
        try await shoot("board", in: dir) { _ in AnyView(NavigationStack { ProjectScreen(key: "OLD", open: { _ in }) }) }
        try await shoot("confirm", in: dir, { _ in AnyView(NavigationStack { ProjectsView() }.modifier(ArchiveConfirm())) },
                        then: { $0.askArchive("PFE") })
    }
}
#endif
