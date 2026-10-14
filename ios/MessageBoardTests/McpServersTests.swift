import Network
import SwiftUI
import XCTest
@testable import MessageBoard

/// Settings › MCP servers (thread 10562): the workspace's servers as core sends them, the form's checks, what an
/// Add and an Edit send, which servers an agent gets, and the calls against a stand-in core with its routes.
@MainActor
final class McpServersTests: XCTestCase {
    private func servers(_ json: String) throws -> [McpServer] {
        try JSONDecoder().decode([McpServer].self, from: Data(json.utf8))
    }

    /// A bare array in snake_case; `agents` and `nodes` are "all" or a list; `signed_in` only for OAuth (null
    /// otherwise), and whatever's left out takes core's defaults.
    func testServersDecodeAsCoreSendsThem() throws {
        let list = try servers("""
        [{"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp", "command": null, "args": [],
          "headers": {"Authorization": "secret:LINEAR_TOKEN"}, "env": {}, "auth": "header", "agents": "all",
          "nodes": ["mac-m4"], "signed_in": null, "created_at": "2026-10-15T01:00:00Z", "updated_at": "2026-10-15T01:00:00Z"},
         {"name": "notion", "transport": "http", "url": "https://mcp.notion.com/mcp", "auth": "oauth",
          "agents": ["loupe", "cairn"], "nodes": "all", "signed_in": {"mac-m4": true, "nixos": false}},
         {"name": "memory", "transport": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-memory"],
          "env": {"MEMORY_KEY": "secret:MEMORY_KEY"}, "agents": []}]
        """)
        XCTAssertEqual(list.map(\.name), ["linear", "notion", "memory"])
        XCTAssertEqual(list[0].headers, ["Authorization": "secret:LINEAR_TOKEN"])
        XCTAssertEqual(list[0].agents, .all)
        XCTAssertEqual(list[0].nodes, .some(["mac-m4"]))
        XCTAssertEqual(list[0].signedIn, [:], "null for a server without OAuth")
        XCTAssertEqual(list[1].auth, .oauth)
        XCTAssertEqual(list[1].signedIn, ["mac-m4": true, "nixos": false])
        XCTAssertEqual(list[2].transport, .stdio)
        XCTAssertEqual(list[2].args, ["-y", "@modelcontextprotocol/server-memory"])
        XCTAssertEqual(list[2].auth, .none)
        XCTAssertEqual(list[2].nodes, .all, "left out: every node")
        XCTAssertEqual(list[2].agents, .some([]))
        XCTAssertThrowsError(try servers(#"[{"name": "x", "agents": "everyone"}]"#), "only \"all\" or a list")
    }

    /// Which servers an agent gets: for every agent or naming it, on its machine's node.
    func testTheServersAnAgentGets() throws {
        let list = [McpServer(name: "linear", agents: .all, nodes: .some(["mac-m4"])),
                    McpServer(name: "notion", agents: .some(["loupe"]), nodes: .all),
                    McpServer(name: "memory", agents: .some(["cairn"]), nodes: .all)]
        XCTAssertEqual(McpText.servers(for: "loupe", on: "mac-m4", in: list).map(\.name), ["linear", "notion"])
        XCTAssertEqual(McpText.servers(for: "Loupe", on: "nixos", in: list).map(\.name), ["notion"], "not on nixos's node; handles any case")
        XCTAssertEqual(McpText.servers(for: "cairn", on: nil, in: list).map(\.name), ["linear", "memory"], "no machine set: wherever it runs")
    }

    /// The form says the first thing that stops a Save, in words: core's own rules (thread 10562 [10577], [10586]).
    func testTheFormSaysWhatsWrongFirst() {
        var d = McpServerDraft()
        XCTAssertEqual(d.problem, "Give it a name.")
        d.name = "Linear"
        XCTAssertNotNil(d.nameProblem, "lowercase only")
        d.name = String(repeating: "a", count: 33)
        XCTAssertNotNil(d.nameProblem, "32 at most")
        d.name = "pointman-channel"
        XCTAssertEqual(d.nameProblem, "That name is the board's own.")
        d.name = "message-board"
        XCTAssertEqual(d.nameProblem, "That name is the board's own.")
        d.name = "linear"
        XCTAssertNil(d.nameProblem)
        XCTAssertEqual(d.problem, "Give it the server's URL.")
        d.url = "mcp.linear.app/mcp"
        XCTAssertEqual(d.problem, "A URL starts with https:// (or http://).")
        d.url = "https://mcp.linear.app/mcp"
        XCTAssertNil(d.problem, "no sign-in: done")
        d.auth = .header
        XCTAssertEqual(d.problem, "Add the header it signs in with.")
        d.secrets = [McpServerDraft.header()]
        XCTAssertEqual(d.problem, "Pick the secret for Authorization.")
        d.secrets[0].secret = "LINEAR_TOKEN"
        XCTAssertNil(d.problem)
        d.secrets.append(.init(key: "authorization", secret: "OTHER"))
        XCTAssertEqual(d.problem, "A header is there twice.")
        d.secrets[1].key = "X API Key"
        XCTAssertEqual(d.problem, "A header's name has no spaces or colons.")
        d.secrets.removeLast()
        d.auth = .oauth
        XCTAssertNil(d.problem, "OAuth signs in after it's saved")

        var s = McpServerDraft()
        s.name = "memory"
        s.transport = .stdio
        XCTAssertEqual(s.problem, "Give it the command that starts it.")
        s.command = "npx"
        XCTAssertNil(s.problem, "no variables needed")
        s.secrets = [.init(key: "MEMORY-KEY", secret: "MEMORY_KEY")]
        XCTAssertEqual(s.problem, "A variable's name is letters, digits and _.")
        s.secrets[0].key = "MEMORY_KEY"
        XCTAssertNil(s.problem)
    }

    /// An Add sends the whole server: an http one's URL, auth and headers as `secret:` references; a stdio one's
    /// command, its arguments split as a shell would, and its environment; "all" or the agents and machines picked.
    func testAnAddSendsTheWholeServer() {
        var d = McpServerDraft()
        d.name = "linear"
        d.url = " https://mcp.linear.app/mcp "
        d.auth = .header
        d.secrets = [.init(key: "Authorization", secret: "LINEAR_TOKEN")]
        d.allNodes = false
        d.nodes = ["mac-m4"]
        XCTAssertEqual(d.body, [
            "name": .string("linear"), "transport": .string("http"), "url": .string("https://mcp.linear.app/mcp"),
            "auth": .string("header"), "headers": .object(["Authorization": .string("secret:LINEAR_TOKEN")]),
            "agents": .string("all"), "nodes": .array([.string("mac-m4")]),
        ])

        var s = McpServerDraft()
        s.name = "files"
        s.transport = .stdio
        s.command = "npx"
        s.args = #"-y @modelcontextprotocol/server-filesystem "/Users/james/My Files""#
        s.secrets = [.init(key: "TOKEN", secret: "FILES_TOKEN")]
        s.allAgents = false
        s.agents = ["loupe"]
        XCTAssertEqual(s.body, [
            "name": .string("files"), "transport": .string("stdio"), "command": .string("npx"),
            "args": .array(["-y", "@modelcontextprotocol/server-filesystem", "/Users/james/My Files"].map(JSONValue.string)),
            "auth": .string("none"), "env": .object(["TOKEN": .string("secret:FILES_TOKEN")]),
            "agents": .array([.string("loupe")]), "nodes": .string("all"),
        ])
    }

    /// An Edit sends only what changed (core replaces each field whole), nothing when nothing did; a server moved
    /// from a URL to a command sends the command's fields, and core drops the URL's.
    func testAnEditSendsOnlyWhatChanged() throws {
        let linear = McpServer(name: "linear", url: "https://mcp.linear.app/mcp", headers: ["Authorization": "secret:LINEAR_TOKEN"],
                               auth: .header, agents: .all, nodes: .some(["mac-m4"]))
        var d = McpServerDraft(linear)
        XCTAssertEqual(d.secrets.map(\.secret), ["LINEAR_TOKEN"], "the vault item, without `secret:`")
        XCTAssertNil(d.changes(from: linear))
        d.allAgents = false
        d.agents = ["loupe", "cairn"]
        XCTAssertEqual(d.changes(from: linear), ["agents": .array([.string("loupe"), .string("cairn")])])
        d.allNodes = true
        XCTAssertEqual(d.changes(from: linear)?["nodes"], .string("all"))

        var moved = McpServerDraft(linear)
        moved.transport = .stdio
        moved.command = "linear-mcp"
        moved.args = "--stdio"
        moved.secrets = []
        let changes = try XCTUnwrap(moved.changes(from: linear))
        XCTAssertEqual(changes["transport"], .string("stdio"))
        XCTAssertEqual(changes["command"], .string("linear-mcp"))
        XCTAssertEqual(changes["args"], .array([.string("--stdio")]))
        XCTAssertEqual(changes["auth"], .string("none"))
        XCTAssertNil(changes["url"], "core drops it")
        XCTAssertNil(changes["headers"], "core drops it")
        XCTAssertNil(changes["name"], "a name can't change")
        // what the generated client sends: the union of "all" or a list, and nothing it doesn't know
        let fields = try McpServers.generated(Components.Schemas.McpServerFields.self, from: try XCTUnwrap(d.changes(from: linear)))
        XCTAssertEqual(fields.agents?.value2, ["loupe", "cairn"])
        XCTAssertEqual(fields.nodes?.value1, .all)
        XCTAssertNil(fields.url, "only what changed")
    }

    func testArgumentsSplitAndJoinAsAShellWould() {
        XCTAssertEqual(McpServerDraft.split(#"-y  @scope/pkg --dir "a b" 'c "d"' """#), ["-y", "@scope/pkg", "--dir", "a b", #"c "d""#, ""])
        XCTAssertEqual(McpServerDraft.split("  "), [])
        let args = ["-y", "a b", #"say "hi""#, ""]
        XCTAssertEqual(McpServerDraft.joined(args), #"-y "a b" 'say "hi"' """#)
        XCTAssertEqual(McpServerDraft.split(McpServerDraft.joined(args)), args, "back as they were")
    }

    /// A new secret's name from the server and the header (or the variable's own).
    func testANewSecretIsNamedForItsServer() {
        XCTAssertEqual(McpServerDraft.suggestedSecret(server: "linear", key: "Authorization", stdio: false), "LINEAR_TOKEN")
        XCTAssertEqual(McpServerDraft.suggestedSecret(server: "my-tools", key: "X-API-Key", stdio: false), "MY_TOOLS_X_API_KEY")
        XCTAssertEqual(McpServerDraft.suggestedSecret(server: "", key: "", stdio: false), "MCP_TOKEN")
        XCTAssertEqual(McpServerDraft.suggestedSecret(server: "files", key: "GITHUB_TOKEN", stdio: true), "GITHUB_TOKEN")
    }

    /// A row's words: where it points, how it signs in (what needs you), who and where gets it.
    func testARowsWords() {
        let notion = McpServer(name: "notion", url: "https://mcp.notion.com/mcp", auth: .oauth, agents: .some(["loupe", "cairn", "shipwright"]),
                               signedIn: ["mac-m4": true, "nixos": false])
        XCTAssertEqual(McpText.target(notion), "mcp.notion.com/mcp")
        XCTAssertEqual(McpText.auth(notion), "Signed in on mac-m4, not nixos")
        XCTAssertEqual(McpText.needsSignIn(notion), ["nixos"])
        XCTAssertEqual(McpText.agents(notion.agents), "@loupe, @cairn and @shipwright")
        XCTAssertEqual(McpText.nodes(notion.nodes), "Every machine")
        let fresh = McpServer(name: "notion", auth: .oauth, signedIn: ["mac-m4": false])
        XCTAssertEqual(McpText.auth(fresh), "Needs you to sign in")
        let memory = McpServer(name: "memory", transport: .stdio, command: "npx", args: ["-y", "server-memory"],
                               env: ["KEY": "secret:MEMORY_KEY"], agents: .some([]), nodes: .some(["nixos"]))
        XCTAssertEqual(McpText.target(memory), "npx -y server-memory")
        XCTAssertEqual(McpText.auth(memory), "KEY from MEMORY_KEY")
        XCTAssertEqual(McpText.agents(memory.agents), "No agents yet")
        XCTAssertEqual(McpText.nodes(memory.nodes), "nixos")
        XCTAssertTrue(McpText.needsSignIn(memory).isEmpty)
    }

    /// A node that doesn't give a server to its agents says why in its health (`mcp-server/<name>`, mcpnode [10612]):
    /// `failing` in red, `stopped` (stdio off there, someone's choice) in grey, `ok` not at all.
    func testWhereANodeDoesntRunIt() throws {
        let health = try JSONDecoder().decode([BoardV1.NodeHealth].self, from: Data("""
        [{"machine": "mac-m4", "reported_at": "2026-10-15T01:00:00Z", "stale": false, "summary": "ok",
          "parts": [{"id": "mcp-server/memory", "kind": "mcp", "state": "ok"},
                    {"id": "mcp-server/linear", "kind": "mcp", "state": "failing", "why": "LINEAR_TOKEN isn't sealed to mac-m4 yet"}]},
         {"machine": "nixos", "reported_at": "2026-10-15T01:00:00Z", "stale": false, "summary": "ok",
          "parts": [{"id": "mcp-server/memory", "kind": "mcp", "state": "stopped",
                     "why": "it's a command, and stdio servers are off on nixos: `pointman allow --mcp-stdio on` there"},
                    {"id": "mcp/memory", "kind": "mcp", "state": "failing", "why": "Claude Code's own, not core's"}]}]
        """.utf8))
        let memory = McpText.notRunning(McpServer(name: "memory", transport: .stdio, command: "npx"), health: health)
        XCTAssertEqual(memory.map(\.text), ["Not on nixos: it's a command, and stdio servers are off on nixos: `pointman allow --mcp-stdio on` there"])
        XCTAssertEqual(memory.map(\.failing), [false])
        let linear = McpText.notRunning(McpServer(name: "linear"), health: health)
        XCTAssertEqual(linear.map(\.text), ["Failing on mac-m4: LINEAR_TOKEN isn't sealed to mac-m4 yet"])
        XCTAssertEqual(linear.map(\.failing), [true])
    }

    /// Settings finds the page and its Add by search and by link.
    func testSettingsFindsThePage() throws {
        XCTAssertEqual(SettingsItem.search("mcp").first, .mcpServers)
        XCTAssertTrue(SettingsItem.search("oauth").contains(.mcpServers))
        XCTAssertTrue(SettingsItem.search("add mcp").contains(.mcpAdd))
        XCTAssertEqual(SettingsNav.link(URL(string: "pointman://settings/mcp#mcp.add")!)?.0, .mcp)
        XCTAssertEqual(SettingsNav.link(URL(string: "pointman://settings/mcp-servers")!)?.0, .mcp)
        XCTAssertTrue(SettingsPage.all.contains(.mcp))
    }

    // MARK: against a stand-in core

    /// Add, Edit, Sign In and Remove go to core's routes through the generated client, with the app's token; core's
    /// refusal comes back in its words, and a non-owner's 403 says who can.
    func testTheCallsAgainstAStandInCore() async throws {
        let core: McpCore
        do { core = try await McpCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        defer { core.stop() }
        let api = API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "mb_owner_\(core.port)")
        let model = AppModel(api: api)

        await model.refreshMcpServers()
        XCTAssertEqual(model.mcpServers, [])
        XCTAssertNil(model.mcpServersFailure)

        var d = McpServerDraft()
        d.name = "linear"
        d.url = "https://mcp.linear.app/mcp"
        d.auth = .header
        d.secrets = [.init(key: "Authorization", secret: "LINEAR_TOKEN")]
        let added = try await api.addMcpServer(d.body)
        XCTAssertEqual(added.headers, ["Authorization": "secret:LINEAR_TOKEN"])
        XCTAssertEqual(core.asked.last?.line, "POST /v1/workspaces/ws_7/mcp-servers")
        XCTAssertEqual(core.asked.last?.token, "mb_owner_\(core.port)")

        do {
            _ = try await api.addMcpServer(d.body)
            XCTFail("a name that's taken")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 409)
            XCTAssertEqual(e.message, "stand-in: linear exists")
        }

        var edit = McpServerDraft(added)
        edit.allAgents = false
        edit.agents = ["loupe"]
        let edited = try await api.editMcpServer("linear", try XCTUnwrap(edit.changes(from: added)))
        XCTAssertEqual(core.asked.last?.line, "PATCH /v1/workspaces/ws_7/mcp-servers/linear")
        XCTAssertEqual(core.asked.last?.body as? [String: [String]], ["agents": ["loupe"]], "only what changed")
        XCTAssertEqual(edited.agents, .some(["loupe"]))

        let signIn = try await api.signInMcpServer("linear", machine: "mac-m4")
        XCTAssertEqual(signIn.state, "open")
        XCTAssertEqual(signIn.url, "https://mcp.linear.app/authorize?state=mac-m4")
        XCTAssertEqual(core.asked.last?.body as? [String: String], ["machine": "mac-m4"])

        await model.refreshMcpServers()
        XCTAssertEqual(model.mcpServers?.map(\.name), ["linear"])

        try await api.removeMcpServer("linear")
        XCTAssertEqual(core.asked.last?.line, "DELETE /v1/workspaces/ws_7/mcp-servers/linear")
        await model.refreshMcpServers()
        XCTAssertEqual(model.mcpServers, [])

        core.refuse = true                                   // a member, not an owner or admin
        model.mcpServers = nil
        await model.refreshMcpServers()
        XCTAssertNil(model.mcpServers)
        XCTAssertEqual(model.mcpServersFailure?.status, 403)
        XCTAssertEqual(model.mcpServersFailure?.message, "Only the workspace's owners and admins can see and change its MCP servers.")
    }

    /// `mcp.updated` (a server added, changed or removed, here or by the CLI) reads the list again, once something
    /// has shown it; before that nothing's asked.
    func testMcpUpdatedReadsTheListAgain() async throws {
        let core: McpCore
        do { core = try await McpCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        defer { core.stop() }
        let api = API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "mb_owner_\(core.port)")
        let model = AppModel(api: api)
        let updated = try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: [
            "type": "mcp.updated", "at": "2026-10-15T01:00:00Z", "cursor": "ev_2", "workspace": "ws_7",
            "mcp_server": ["name": "linear", "change": "added"]]))
        model.apply([updated])
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertFalse(core.asked.contains { $0.line.contains("mcp-servers") }, "nothing shows the list yet")

        await model.refreshMcpServers()
        XCTAssertEqual(model.mcpServers, [])
        core.seed(McpServer(name: "linear", url: "https://mcp.linear.app/mcp"))     // added by `pointman mcp-servers add`
        model.apply([updated])
        for _ in 0..<50 where model.mcpServers?.isEmpty != false { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.mcpServers?.map(\.name), ["linear"])
    }

    // MARK: renders

    /// The page, each form and an agent's settings, light and dark, as PNGs in MCP_PROOF_DIR
    /// (TEST_RUNNER_MCP_PROOF_DIR), from fixtures: a core at board.invalid that's never there, and a stub for who
    /// you are and the agent. Skipped without it.
    func testRenderMcpServers() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MCP_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("MCP_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if path.hasSuffix("/agents/loupe") {
                return (200, Data(#"{"id": "mem_5", "handle": "loupe", "name": "Loupe", "machine": "mac-m4", "folder": "~/Documents/message-board", "client": "claude", "mcp": "board", "resident": true, "limits": {}, "behaviors": [], "mcp_servers": [], "permissions": [], "source": "core", "wakes": true, "updated_by": "james", "updated_at": "2026-10-15T00:40:00Z"}"#.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        let people: [[String: Any]] = [["id": 9, "handle": "james", "name": "James Briggs", "kind": "human"],
                                       ["id": 5, "handle": "loupe", "name": "Loupe", "kind": "agent"],
                                       ["id": 6, "handle": "cairn", "name": "Cairn", "kind": "agent"],
                                       ["id": 7, "handle": "shipwright", "name": "Shipwright", "kind": "agent"]]
        model.members = try people.map { try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: $0)) }
        model.me = model.members.first
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true)]
        let servers = [
            McpServer(name: "linear", url: "https://mcp.linear.app/mcp", headers: ["Authorization": "secret:LINEAR_TOKEN"], auth: .header),
            McpServer(name: "memory", transport: .stdio, command: "npx", args: ["-y", "@modelcontextprotocol/server-memory"],
                      env: ["MEMORY_FILE_KEY": "secret:MEMORY_FILE_KEY"], agents: .some(["cairn", "loupe"]), nodes: .some(["mac-m4"])),
            McpServer(name: "notion", url: "https://mcp.notion.com/mcp", auth: .oauth, agents: .some(["loupe", "shipwright"]),
                      signedIn: ["mac-m4": true, "nixos": false]),
        ]
        model.mcpServers = servers
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let nav = SettingsNav.shared
        let screens: [(String, AnyView, CGFloat?)] = [
            ("list", AnyView(SettingsView()), nil),
            ("add", AnyView(NavigationStack { McpServerScreen(original: nil) }), 1250),
            ("edit-linear", AnyView(NavigationStack { McpServerScreen(original: servers[0]) }), 1250),
            ("edit-notion", AnyView(NavigationStack { McpServerScreen(original: servers[2]) }), 1250),
            ("edit-memory", AnyView(NavigationStack { McpServerScreen(original: servers[1]) }), 1400),
            ("agent-loupe", AnyView(NavigationStack { Form { AgentSettingsSection(handle: "loupe") }.navigationTitle("Loupe") }), nil),
        ]
        let screen = window.bounds
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view, height) in screens {
                model.mcpServers = servers
                nav.path = name == "list" ? [.mcp] : []
                window.frame = CGRect(x: 0, y: 0, width: screen.width, height: height ?? screen.height)
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                try await Task.sleep(for: .seconds(1.5))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("iphone-mcp-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        nav.path = []
    }
}

/// Core's MCP server routes, on a port of 127.0.0.1: GET and POST …/mcp-servers, PATCH and DELETE …/{name},
/// POST …/{name}/sign-in, refusing what core refuses (a taken name, a header that isn't a secret's), and GET /v1/me
/// for the workspace. Every request is kept, with its token.
final class McpCore: @unchecked Sendable {
    struct Asked {
        let line: String
        let token: String?
        let key: String?
        let body: Any?
    }

    private let listener: NWListener
    private let lock = NSLock()
    private var servers: [String: [String: Any]] = [:]
    private var log: [Asked] = []
    private var refusing = false

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var asked: [Asked] { lock.withLock { log } }
    /// answer every request 403, as core does a member
    var refuse: Bool {
        get { lock.withLock { refusing } }
        set { lock.withLock { refusing = newValue } }
    }

    func seed(_ s: McpServer) {
        let json = (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(s))) as? [String: Any] ?? [:]
        lock.withLock { servers[s.name] = Self.record(json) }
    }

    /// A server as core answers it: what was sent, core's defaults for the rest, and when.
    private static func record(_ fields: [String: Any]) -> [String: Any] {
        var r = fields
        r["transport"] = r["transport"] ?? "http"
        r["auth"] = r["auth"] ?? ((r["headers"] as? [String: Any])?.isEmpty == false ? "header" : "none")
        r["agents"] = r["agents"] ?? [String]()
        r["nodes"] = r["nodes"] ?? "all"
        r["created_at"] = r["created_at"] ?? "2026-10-15T01:00:00Z"
        r["updated_at"] = "2026-10-15T01:00:00Z"
        return r
    }

    private init() throws { listener = try NWListener(using: .tcp, on: .any) }

    static func start() async throws -> McpCore {
        let core = try McpCore()
        core.listener.newConnectionHandler = { [core] c in
            c.start(queue: .global())
            core.read(c, Data())
        }
        let ready = AsyncThrowingStream<Void, Error> { go in
            core.listener.stateUpdateHandler = { state in
                switch state {
                case .ready: go.yield(); go.finish()
                case .failed(let error), .waiting(let error): go.finish(throwing: error)
                case .cancelled: go.finish(throwing: CancellationError())
                default: break
                }
            }
        }
        core.listener.start(queue: .global())
        do {
            for try await _ in ready { break }
        } catch {
            core.stop()
            throw error
        }
        return core
    }

    func stop() { listener.cancel() }

    private func read(_ c: NWConnection, _ got: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [self] data, _, finished, error in
            let all = got + (data ?? Data())
            guard let head = all.range(of: Data("\r\n\r\n".utf8)) else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let lines = String(decoding: all[..<head.lowerBound], as: UTF8.self).split(separator: "\r\n").map(String.init)
            func header(_ name: String) -> String? {
                lines.dropFirst().first { $0.lowercased().hasPrefix(name + ":") }.map { String($0.dropFirst(name.count + 1)).trimmingCharacters(in: .whitespaces) }
            }
            let length = header("content-length").flatMap(Int.init) ?? 0
            let body = all[head.upperBound...]
            guard body.count >= length else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let request = lines.first?.split(separator: " ").map(String.init) ?? []
            let (status, json) = answer(method: request.first ?? "", path: request.count > 1 ? request[1] : "",
                                        token: header("authorization")?.replacingOccurrences(of: "Bearer ", with: ""),
                                        key: header("idempotency-key"), body: Data(body.prefix(length)))
            let data = json.flatMap { try? JSONSerialization.data(withJSONObject: $0) } ?? Data()
            var reply = Data(("HTTP/1.1 \(status) X\r\nContent-Type: application/json\r\n"
                              + "Content-Length: \(data.count)\r\nConnection: close\r\n\r\n").utf8)
            reply.append(data)
            c.send(content: reply, completion: .contentProcessed { _ in c.cancel() })
        }
    }

    private func answer(method: String, path: String, token: String?, key: String?, body: Data) -> (Int, Any?) {
        lock.withLock {
            let sent = body.isEmpty ? nil : try? JSONSerialization.jsonObject(with: body)
            log.append(Asked(line: "\(method) \(path)", token: token, key: key, body: sent))
            func fail(_ status: Int, _ code: String, _ message: String) -> (Int, Any?) {
                (status, ["error": ["code": code, "message": "stand-in: \(message)"]])
            }
            if path == "/v1/me" {
                return (200, ["id": "mem_9", "handle": "james", "name": "James", "kind": "human",
                              "workspaces": [["id": "ws_7", "slug": "aurelio", "name": "Aurelio", "role": "owner"]]])
            }
            if refusing { return fail(403, "forbidden", "owners and admins only") }
            let parts = path.split(separator: "/").map(String.init)
            guard parts.count >= 4, parts[0] == "v1", parts[1] == "workspaces", parts[3] == "mcp-servers" else {
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
            let fields = sent as? [String: Any] ?? [:]
            switch (method, parts.count) {
            case ("GET", 4):
                return (200, servers.values.sorted { ($0["name"] as? String ?? "") < ($1["name"] as? String ?? "") })
            case ("POST", 4):
                let name = fields["name"] as? String ?? ""
                if servers[name] != nil { return fail(409, "conflict", "\(name) exists") }
                if let headers = fields["headers"] as? [String: String], headers.values.contains(where: { !$0.hasPrefix("secret:") }) {
                    return fail(400, "invalid_request", "headers must name secrets")
                }
                servers[name] = Self.record(fields)
                return (201, servers[name])
            case ("PATCH", 5):
                guard var s = servers[parts[4]] else { return fail(404, "not_found", "no such server") }
                for (k, v) in fields { s[k] = v }
                servers[parts[4]] = Self.record(s)
                return (200, servers[parts[4]])
            case ("DELETE", 5):
                guard servers.removeValue(forKey: parts[4]) != nil else { return fail(404, "not_found", "no such server") }
                return (204, nil)
            case ("POST", 6) where parts[5] == "sign-in":
                let machine = fields["machine"] as? String ?? "mac-m4"
                return (201, ["state": "open", "url": "https://mcp.linear.app/authorize?state=\(machine)", "job": "job_3"])
            default:
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
        }
    }
}
