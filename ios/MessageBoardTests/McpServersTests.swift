import Network
import SwiftUI
import XCTest
@testable import MessageBoard

/// MCP servers as extensions (thread 10562 [10780]): the servers among the workspace's extensions as core sends
/// them, the form's checks, what a Save sends (the whole server, then grants), which servers an agent gets, an
/// agent's extensions, an install to every machine, and the calls against a stand-in core with its routes.
@MainActor
final class McpServersTests: XCTestCase {
    private func extensions(_ json: String) throws -> [BoardV1.Extension] {
        try JSONDecoder().decode([BoardV1.Extension].self, from: Data(json.utf8))
    }

    /// The list's `kind: "mcp"` entries are servers: `scope` is "all" or machines, `oauth` a bool, headers and env
    /// secret references, `agents` handles and `signed_in` the nodes with your token (shipwright, [10804]). Other
    /// kinds aren't.
    func testServersComeFromTheExtensionsList() throws {
        let list = try extensions("""
        [{"id": "linear", "name": "linear", "version": "1", "settings": {}, "kind": "mcp", "url": "https://mcp.linear.app/mcp",
          "oauth": false, "headers": {"Authorization": "secret:LINEAR_TOKEN"}, "env": {}, "scope": ["mac-m4"], "agents": ["loupe"],
          "signed_in": [], "nodes": [{"node": "mac-m4", "machine": "mac-m4", "state": "running"}]},
         {"id": "notion", "name": "notion", "version": "1", "settings": {}, "kind": "mcp", "url": "https://mcp.notion.com/mcp",
          "oauth": true, "scope": "all", "agents": ["loupe", "cairn"], "signed_in": ["mac-m4"]},
         {"id": "memory", "name": "memory", "version": "1", "settings": {}, "kind": "mcp", "command": "npx",
          "args": ["-y", "@modelcontextprotocol/server-memory"], "env": {"MEMORY_KEY": "secret:MEMORY_KEY"}, "scope": "all"},
         {"id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "settings": {}, "kind": "extension", "adds": ["mcp", "links"],
          "scope": "all", "sign_in": {"per": "person", "signed_in": true, "machines": ["mac-m4"]}},
         {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "settings": {}, "kind": "behaviour", "adds": ["guidance"], "agents": ["loupe"]}]
        """)
        let servers = list.compactMap(McpServer.init)
        XCTAssertEqual(servers.map(\.name), ["linear", "notion", "memory"], "only kind mcp")
        XCTAssertEqual(servers[0].headers, ["Authorization": "secret:LINEAR_TOKEN"])
        XCTAssertEqual(servers[0].auth, .header, "headers, no OAuth")
        XCTAssertEqual(servers[0].nodes, .some(["mac-m4"]), "scope, not the nodes' states")
        XCTAssertEqual(servers[0].agents, ["loupe"])
        XCTAssertEqual(servers[1].auth, .oauth)
        XCTAssertEqual(servers[1].nodes, .all)
        XCTAssertEqual(servers[1].signedIn, ["mac-m4"])
        XCTAssertEqual(servers[2].transport, .stdio, "a command")
        XCTAssertEqual(servers[2].args, ["-y", "@modelcontextprotocol/server-memory"])
        XCTAssertEqual(servers[2].auth, .none)
        XCTAssertEqual(servers[2].agents, [], "none granted yet")
        XCTAssertNil(McpServer(list[3]), "a packaged extension with an MCP server isn't one to edit")
    }

    /// Which servers an agent gets: those granted it, on its machine's node.
    func testTheServersAnAgentGets() throws {
        let list = [McpServer(name: "linear", agents: ["loupe", "cairn"], nodes: .some(["mac-m4"])),
                    McpServer(name: "notion", agents: ["loupe"], nodes: .all),
                    McpServer(name: "memory", agents: ["cairn"], nodes: .all)]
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

    /// A Save's PUT is the whole server, as pm-cli's (thread 10562 [10795]): `kind: "mcp"`, an http one's URL,
    /// `oauth` and headers as `secret:` references; a stdio one's command, its arguments split as a shell would,
    /// and its environment; "all" or the machines picked. Never its agents: they're grants of their own.
    func testThePutSendsTheWholeServer() throws {
        var d = McpServerDraft()
        d.name = "linear"
        d.url = " https://mcp.linear.app/mcp "
        d.auth = .header
        d.secrets = [.init(key: "Authorization", secret: "LINEAR_TOKEN")]
        d.allNodes = false
        d.nodes = ["mac-m4"]
        d.agents = ["loupe"]
        XCTAssertEqual(d.body, [
            "kind": .string("mcp"), "url": .string("https://mcp.linear.app/mcp"), "oauth": .bool(false),
            "headers": .object(["Authorization": .string("secret:LINEAR_TOKEN")]), "nodes": .array([.string("mac-m4")]),
        ])
        d.auth = .oauth
        XCTAssertEqual(d.body["oauth"], .bool(true))
        XCTAssertEqual(d.body["headers"], .object([:]), "OAuth has no headers")

        var s = McpServerDraft()
        s.name = "files"
        s.transport = .stdio
        s.command = "npx"
        s.args = #"-y @modelcontextprotocol/server-filesystem "/Users/james/My Files""#
        s.secrets = [.init(key: "TOKEN", secret: "FILES_TOKEN")]
        XCTAssertEqual(s.body, [
            "kind": .string("mcp"), "command": .string("npx"),
            "args": .array(["-y", "@modelcontextprotocol/server-filesystem", "/Users/james/My Files"].map(JSONValue.string)),
            "env": .object(["TOKEN": .string("secret:FILES_TOKEN")]), "nodes": .string("all"),
        ])
        // what the generated client sends: the union of "all" or a list, and nothing it doesn't know
        let input = try McpServers.generated(OldComponents.Schemas.McpExtensionIn.self, from: s.body)
        XCTAssertEqual(input.nodes?.value1, .all)
        XCTAssertEqual(input.env?.additionalProperties, ["TOKEN": "secret:FILES_TOKEN"])
        XCTAssertNil(input.url)
    }

    /// An Edit can be saved once the server or its agents differ; the agents picked are granted it and those
    /// unpicked revoked, each on its own. A new server has none, so every agent picked is a grant.
    func testAnEditSavesWhatsDifferentAndGrantsTheAgents() {
        let linear = McpServer(name: "linear", url: "https://mcp.linear.app/mcp", headers: ["Authorization": "secret:LINEAR_TOKEN"],
                               auth: .header, agents: ["cairn", "loupe"], nodes: .some(["mac-m4"]))
        var d = McpServerDraft(linear)
        XCTAssertEqual(d.secrets.map(\.secret), ["LINEAR_TOKEN"], "the vault item, without `secret:`")
        XCTAssertFalse(d.differs(from: linear))
        d.agents = ["loupe", "shipwright"]
        XCTAssertTrue(d.differs(from: linear))
        XCTAssertEqual(d.grants(from: linear).add, ["shipwright"])
        XCTAssertEqual(d.grants(from: linear).remove, ["cairn"])
        XCTAssertEqual(d.body, McpServerDraft(linear).body, "the agents aren't in the server's body")
        d = McpServerDraft(linear)
        d.allNodes = true
        XCTAssertTrue(d.differs(from: linear))
        XCTAssertEqual(d.body["nodes"], .string("all"))

        var moved = McpServerDraft(linear)
        moved.transport = .stdio
        moved.command = "linear-mcp"
        moved.args = "--stdio"
        moved.secrets = []
        XCTAssertEqual(moved.body["command"], .string("linear-mcp"))
        XCTAssertNil(moved.body["url"], "a command's server has no URL")
        XCTAssertNil(moved.body["headers"])

        var fresh = McpServerDraft()
        fresh.agents = ["loupe", "cairn"]
        XCTAssertEqual(fresh.grants(from: nil).add, ["cairn", "loupe"])
        XCTAssertEqual(fresh.grants(from: nil).remove, [])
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

    /// A row's words: where it points, how it signs in (what needs you: one Sign In, for every node), who and where
    /// gets it.
    func testARowsWords() {
        let machines = ["mac-m4", "nixos"]
        let notion = McpServer(name: "notion", url: "https://mcp.notion.com/mcp", auth: .oauth, agents: ["loupe", "cairn", "shipwright"],
                               signedIn: ["mac-m4"])
        XCTAssertEqual(McpText.target(notion), "mcp.notion.com/mcp")
        XCTAssertEqual(McpText.auth(notion, machines: machines), "Signed in on mac-m4, not nixos")
        XCTAssertEqual(McpText.notSignedIn(notion, machines: machines), ["nixos"])
        XCTAssertTrue(McpText.needsSignIn(notion, machines: machines), "a machine it's on hasn't your token")
        XCTAssertEqual(McpText.agents(notion.agents), "@cairn, @loupe and @shipwright")
        XCTAssertEqual(McpText.nodes(notion.nodes), "Every machine")
        var everywhere = notion
        everywhere.signedIn = ["mac-m4", "nixos"]
        XCTAssertEqual(McpText.auth(everywhere, machines: machines), "Signed in on mac-m4 and nixos")
        XCTAssertFalse(McpText.needsSignIn(everywhere, machines: machines))
        let onOne = McpServer(name: "notion", auth: .oauth, nodes: .some(["mac-m4"]), signedIn: ["mac-m4"])
        XCTAssertFalse(McpText.needsSignIn(onOne, machines: machines), "it's only meant to be on mac-m4")
        let fresh = McpServer(name: "notion", auth: .oauth)
        XCTAssertEqual(McpText.auth(fresh, machines: machines), "Needs you to sign in")
        XCTAssertTrue(McpText.needsSignIn(fresh, machines: []), "with no machines known yet, too")
        let memory = McpServer(name: "memory", transport: .stdio, command: "npx", args: ["-y", "server-memory"],
                               env: ["KEY": "secret:MEMORY_KEY"], nodes: .some(["nixos"]))
        XCTAssertEqual(McpText.target(memory), "npx -y server-memory")
        XCTAssertEqual(McpText.auth(memory), "KEY from MEMORY_KEY")
        XCTAssertEqual(McpText.agents(memory.agents), "No agents yet")
        XCTAssertEqual(McpText.nodes(memory.nodes), "nixos")
        XCTAssertFalse(McpText.needsSignIn(memory, machines: machines))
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

    /// Settings finds the servers and Add MCP Server among the extensions, on Agents & Extensions; the page of
    /// their own is gone, with no link to it.
    func testSettingsFindsThemAmongTheExtensions() throws {
        XCTAssertTrue(SettingsItem.search("mcp").contains(.extensions))
        XCTAssertTrue(SettingsItem.search("oauth").contains(.extensions))
        XCTAssertEqual(SettingsItem.search("add mcp").first, .addMcpServer)
        XCTAssertEqual(SettingsItem.addMcpServer.page, .agents)
        XCTAssertEqual(SettingsNav.link(URL(string: "pointman://settings/agents#agents.mcp-add")!)?.0, .agents)
        XCTAssertNil(SettingsNav.link(URL(string: "pointman://settings/mcp")!), "no alias for the old page")
        XCTAssertNil(SettingsPage(rawValue: "mcp"))
    }

    /// Add goes to every machine unless one's picked, and Remove from every one; the list shows either through
    /// once the nodes say so.
    func testAnInstallGoesToEveryMachine() throws {
        let list = try extensions("""
        [{"id": "rota", "name": "Rota", "version": "0.11.0", "settings": {}, "kind": "extension",
          "nodes": [{"node": "n1", "machine": "mac-m4", "state": "running"}, {"node": "n2", "machine": "nixos", "state": "starting"}]}]
        """)
        let rota = list[0]
        XCTAssertFalse(ExtensionList.done(.add(.all), rota, machines: ["mac-m4", "nixos"]), "not running on nixos yet")
        XCTAssertTrue(ExtensionList.done(.add(.some(["mac-m4"])), rota, machines: ["mac-m4", "nixos"]))
        XCTAssertFalse(ExtensionList.done(.remove(.all), rota, machines: ["mac-m4", "nixos"]), "still running on mac-m4")
        XCTAssertTrue(ExtensionList.done(.remove(.some(["nixos"])), rota, machines: ["mac-m4", "nixos"]))
        XCTAssertEqual(ExtensionRow.machines(.all), "every machine")
        XCTAssertEqual(ExtensionRow.machines(.some(["mac-m4", "nixos"])), "mac-m4 and nixos")
    }

    /// An agent's page lists what's granted it, MCP servers first, and offers the rest, not GitHub (in core).
    func testAnAgentsExtensions() throws {
        let list = try extensions("""
        [{"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "settings": {}, "kind": "behaviour", "agents": ["loupe"]},
         {"id": "linear", "name": "linear", "version": "1", "settings": {}, "kind": "mcp", "url": "https://mcp.linear.app/mcp", "agents": ["Loupe"]},
         {"id": "notion", "name": "notion", "version": "1", "settings": {}, "kind": "mcp", "url": "https://mcp.notion.com/mcp", "agents": []},
         {"id": "github", "name": "GitHub", "version": "1", "settings": {}, "kind": "extension", "runs_in": "core"},
         {"id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "settings": {}, "kind": "extension"}]
        """)
        XCTAssertEqual(AgentExtensions.granted(to: "loupe", in: list).map(\.id), ["linear", "karpathy"])
        XCTAssertEqual(AgentExtensions.offered(to: "loupe", in: list).map(\.id), ["notion", "spacesheep"])
        XCTAssertEqual(list.map(AgentExtensions.kind), ["Behaviour", "MCP server", "MCP server", "Extension", "Extension"])
    }

    // MARK: against a stand-in core

    /// Add (PUT), grants, Sign In, an install and Remove go to core's routes through the generated client, with the
    /// app's token; core's refusals come back in its words.
    func testTheCallsAgainstAStandInCore() async throws {
        let core: McpCore
        do { core = try await McpCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        defer { core.stop() }
        let api = API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "mb_owner_\(core.port)")
        let model = AppModel(api: api)

        await model.refreshExtensions()
        XCTAssertEqual(model.extensions?.map(\.id), ["spacesheep"])
        XCTAssertEqual(model.mcpServers, [], "a packaged one isn't a server to edit")
        XCTAssertNil(model.extensionsFailure)

        var d = McpServerDraft()
        d.name = "linear"
        d.url = "https://mcp.linear.app/mcp"
        d.auth = .header
        d.secrets = [.init(key: "Authorization", secret: "LINEAR_TOKEN")]
        let added = try await api.putMcpServer("linear", d.body)
        XCTAssertEqual(added.kind, "mcp")
        XCTAssertEqual(added.headers?.additionalProperties, ["Authorization": "secret:LINEAR_TOKEN"])
        XCTAssertEqual(core.asked.last?.line, "PUT /v1/workspaces/ws_7/extensions/linear")
        XCTAssertEqual(core.asked.last?.token, "mb_owner_\(core.port)")
        XCTAssertNil((core.asked.last?.body as? [String: Any])?["agents"], "never its agents")

        do {
            _ = try await api.putMcpServer("spacesheep", d.body)
            XCTFail("a packaged extension's name")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 409)
            XCTAssertEqual(e.message, "stand-in: spacesheep is a packaged extension")
        }

        try await api.grant("linear", to: "loupe")
        XCTAssertEqual(core.asked.last?.line, "PUT /v1/workspaces/ws_7/extensions/linear/agents/loupe")
        try await api.grant("claude.ai Gmail", to: "loupe")
        XCTAssertEqual(core.asked.last?.line, "PUT /v1/workspaces/ws_7/extensions/claude.ai%20Gmail/agents/loupe", "a connector by its name")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers.first?.agents, ["loupe"])
        try await api.revoke("linear", from: "loupe")
        XCTAssertEqual(core.asked.last?.line, "DELETE /v1/workspaces/ws_7/extensions/linear/agents/loupe")

        // a PUT on a name that's there replaces the server and keeps its grants
        try await api.grant("linear", to: "cairn")
        d.allNodes = false
        d.nodes = ["mac-m4"]
        _ = try await api.putMcpServer("linear", d.body)
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers.first?.nodes, .some(["mac-m4"]))
        XCTAssertEqual(model.mcpServers.first?.agents, ["cairn"])

        let signIn = try await api.startSignIn("linear")
        XCTAssertEqual(signIn.state, "open")
        XCTAssertEqual(signIn.url, "https://mcp.linear.app/authorize?state=all")
        XCTAssertEqual(core.asked.last?.body as? [String: String], ["nodes": "all"], "once, for every node: no machine")

        // an account's sign-in (`/rota add`'s form) names its one machine as its nodes
        let form = ExtensionForm(ext: "rota", machine: "mac-m4", form: CredentialForm(id: "account", title: "Add a Codex account", item: "rota.{label}"))
        let account = try await ExtensionSignIn.start(form, label: "work", api: api, ws: "ws_7")
        XCTAssertEqual(account.id, "sgn_12")
        XCTAssertEqual(core.asked.last?.line, "POST /v1/workspaces/ws_7/extensions/rota/sign-in")
        XCTAssertEqual((core.asked.last?.body as? [String: Any])?["nodes"] as? [String], ["mac-m4"])
        XCTAssertNil((core.asked.last?.body as? [String: Any])?["machine"], "no machine any more")

        let v1 = BoardV1(api)
        try await v1.install("spacesheep", in: "ws_7")
        XCTAssertEqual(core.asked.last?.line, "POST /v1/workspaces/ws_7/extensions/spacesheep/install")
        XCTAssertEqual(core.asked.last?.body as? [String: String], ["nodes": "all"], "every machine by default")
        try await v1.remove("spacesheep", from: .some(["nixos"]), in: "ws_7")
        XCTAssertEqual(core.asked.last?.body as? [String: [String]], ["nodes": ["nixos"]])

        try await api.removeExtension("linear")
        XCTAssertEqual(core.asked.last?.line, "DELETE /v1/workspaces/ws_7/extensions/linear")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers, [])

        core.refuse = true                                   // a member, not an owner or admin
        do {
            _ = try await api.putMcpServer("linear", d.body)
            XCTFail("a member")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 403)
            XCTAssertEqual(e.message, "stand-in: owners and admins only")
        }
        XCTAssertFalse(core.asked.contains { $0.line.contains("mcp-servers") }, "the old routes are gone")
    }

    /// Against a real core (TEST_RUNNER_MCP_CORE, TEST_RUNNER_MCP_CORE_TOKEN: a throwaway one's owner token, with an
    /// agent @loupe): add a server, grant and revoke it, replace it keeping its grant, refuse a packaged name, install
    /// a packaged one on every node, and remove the server. Skipped without them.
    func testTheCallsAgainstARealCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MCP_CORE"].flatMap(URL.init(string:)), let token = env["MCP_CORE_TOKEN"] else {
            throw XCTSkip("MCP_CORE and MCP_CORE_TOKEN not set")
        }
        let api = API(baseURL: server, token: token)
        let model = AppModel(api: api)
        let v1 = BoardV1(api)
        let ws = try await v1.workspace().id
        let name = "extmcp-\(Int.random(in: 1000..<9999))"
        var d = McpServerDraft()
        d.name = name
        d.url = "https://mcp.example.com/mcp"
        d.allNodes = false
        d.nodes = ["mac-m4"]
        let added = try await api.putMcpServer(name, d.body)
        XCTAssertEqual(added.kind, "mcp")
        XCTAssertEqual(McpServer(added)?.nodes, .some(["mac-m4"]))
        XCTAssertEqual(McpServer(added)?.agents, [])

        try await api.grant(name, to: "loupe")
        await model.refreshExtensions()
        XCTAssertNil(model.extensionsFailure)
        XCTAssertEqual(model.mcpServers.first { $0.name == name }?.agents, ["loupe"])
        XCTAssertEqual(AgentExtensions.granted(to: "loupe", in: model.extensions ?? []).map(\.id), [name])

        d.allNodes = true
        d.auth = .oauth
        _ = try await api.putMcpServer(name, d.body)
        await model.refreshExtensions()
        let replaced = try XCTUnwrap(model.mcpServers.first { $0.name == name })
        XCTAssertEqual(replaced.nodes, .all)
        XCTAssertEqual(replaced.auth, .oauth)
        XCTAssertEqual(replaced.agents, ["loupe"], "a PUT keeps its grants")
        // Sign In's body (`nodes`, once for every machine) is core's: with no node it says why, not 422
        do {
            _ = try await api.startSignIn(name)
        } catch let e as BoardV1.Failure {
            XCTAssertNotEqual(e.status, 422, e.message)
        }

        try await api.revoke(name, from: "loupe")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers.first { $0.name == name }?.agents, [])

        do {
            _ = try await api.putMcpServer("github", d.body)
            XCTFail("a packaged extension's name")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 409, e.message)
        }
        do {
            try await api.grant(name, to: "nobody-\(name)")
            XCTFail("an unknown agent")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 404, e.message)
        }

        if let packaged = model.extensions?.first(where: { ($0.kind ?? "extension") == "extension" && !ExtensionList.runsInCore($0) }) {
            try await v1.install(packaged.id, in: ws)                 // every node: none online here, so no jobs yet
            await model.refreshExtensions()
            XCTAssertEqual(model.extensions?.first { $0.id == packaged.id }?.scope?.value1, .all)
            try await v1.remove(packaged.id, in: ws)
        }

        try await api.removeExtension(name)
        await model.refreshExtensions()
        XCTAssertNil(model.mcpServers.first { $0.name == name })
    }

    /// `extension.updated` (one added, changed, granted or removed, here or by the CLI) reads the list again, once
    /// something has shown it; before that nothing's asked.
    func testExtensionUpdatedReadsTheListAgain() async throws {
        let core: McpCore
        do { core = try await McpCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        defer { core.stop() }
        let api = API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "mb_owner_\(core.port)")
        let model = AppModel(api: api)
        let updated = try JSONDecoder().decode(BoardV1.Event.self, from: JSONSerialization.data(withJSONObject: [
            "type": "extension.updated", "at": "2026-10-15T01:00:00Z", "cursor": "ev_2", "workspace": "ws_7"]))
        model.apply([updated])
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertFalse(core.asked.contains { $0.line.hasSuffix("/extensions") }, "nothing shows the list yet")

        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers, [])
        core.seed(["id": "linear", "name": "linear", "kind": "mcp", "url": "https://mcp.linear.app/mcp"])   // added by `pointman add`
        model.apply([updated])
        for _ in 0..<50 where model.mcpServers.isEmpty { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.mcpServers.map(\.name), ["linear"])
    }

    // MARK: renders

    /// Settings › Agents & Extensions with servers among the extensions, each form, and an agent's page, light and
    /// dark, as PNGs in MCP_PROOF_DIR (TEST_RUNNER_MCP_PROOF_DIR), from fixtures: a core at board.invalid that's
    /// never there, and a stub for who you are and the agent. Skipped without it.
    func testRenderMcpServers() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MCP_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("MCP_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let fixtures = try JSONSerialization.data(withJSONObject: McpCore.fixtures)
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if path.hasSuffix("/agents/loupe") {
                return (200, Data(#"{"id": "mem_5", "handle": "loupe", "name": "Loupe", "machine": "mac-m4", "folder": "~/Documents/message-board", "client": "claude", "mcp": "board", "resident": true, "limits": {}, "behaviors": [], "mcp_servers": ["claude.ai Gmail"], "permissions": [], "source": "core", "wakes": true, "updated_by": "james", "updated_at": "2026-10-15T00:40:00Z"}"#.utf8))
            }
            if path.hasSuffix("/extensions") { return (200, fixtures) }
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
        await model.refreshExtensions()
        let servers = model.mcpServers
        XCTAssertEqual(servers.map(\.name), ["linear", "memory", "notion"])
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let nav = SettingsNav.shared
        let screens: [(String, AnyView, CGFloat?)] = [
            ("list", AnyView(SettingsView()), 1900),
            ("add", AnyView(NavigationStack { McpServerScreen(original: nil) }), 1250),
            ("edit-linear", AnyView(NavigationStack { McpServerScreen(original: servers[0]) }), 1250),
            ("edit-notion", AnyView(NavigationStack { McpServerScreen(original: servers[2]) }), 1250),
            ("edit-memory", AnyView(NavigationStack { McpServerScreen(original: servers[1]) }), 1400),
            ("agent-loupe", AnyView(NavigationStack { List { AgentSettingsSection(handle: "loupe"); AgentExtensionsSection(handle: "loupe") }.navigationTitle("Loupe") }), 1500),
        ]
        let screen = window.bounds
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view, height) in screens {
                nav.path = name == "list" ? [.agents] : []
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

/// Core's extension routes, on a port of 127.0.0.1: GET …/extensions, PUT and DELETE …/extensions/{name}, PUT and
/// DELETE …/{name}/agents/{handle}, POST …/{name}/sign-in, …/install and …/uninstall, refusing what core refuses (a
/// packaged extension's name, a header that isn't a secret's), and GET /v1/me for the workspace. Every request is
/// kept, with its token.
final class McpCore: @unchecked Sendable {
    struct Asked {
        let line: String
        let token: String?
        let key: String?
        let body: Any?
    }

    /// The renders' list: servers of each kind among a packaged extension, a behaviour and GitHub.
    static let fixtures: [[String: Any]] = [
        ["id": "github", "name": "GitHub", "version": "1", "settings": [:], "kind": "extension", "runs_in": "core", "adds": ["links"],
         "state": "ready", "summary": "Repos' issues, pull requests and releases in channels"],
        ["id": "linear", "name": "linear", "version": "1", "settings": [:], "kind": "mcp", "url": "https://mcp.linear.app/mcp",
         "oauth": false, "headers": ["Authorization": "secret:LINEAR_TOKEN"], "scope": "all", "agents": ["cairn", "loupe", "shipwright"],
         "state": "ready", "adds": ["mcp"]],
        ["id": "memory", "name": "memory", "version": "1", "settings": [:], "kind": "mcp", "command": "npx",
         "args": ["-y", "@modelcontextprotocol/server-memory"], "env": ["MEMORY_FILE_KEY": "secret:MEMORY_FILE_KEY"],
         "scope": ["mac-m4"], "agents": ["cairn", "loupe"], "state": "ready", "adds": ["mcp"]],
        ["id": "notion", "name": "notion", "version": "1", "settings": [:], "kind": "mcp", "url": "https://mcp.notion.com/mcp",
         "oauth": true, "scope": "all", "agents": ["shipwright"], "signed_in": [String](), "state": "needs_sign_in", "adds": ["mcp"]],
        ["id": "karpathy", "name": "Karpathy", "version": "0.1.0", "settings": [:], "kind": "behaviour", "adds": ["guidance"],
         "agents": ["loupe"], "state": "ready", "summary": "Think before coding; simplicity first"],
        ["id": "rota", "name": "Rota", "version": "0.11.0", "settings": [:], "kind": "extension", "adds": ["commands", "events"],
         "state": "available", "summary": "Codex accounts, used in turn", "scope": [String]()],
        ["id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "settings": [:], "kind": "extension", "adds": ["mcp", "links"],
         "state": "ready", "summary": "Pages and sites at a URL", "scope": "all",
         "nodes": [["node": "n1", "machine": "mac-m4", "state": "running"]],
         "sign_in": ["per": "person", "signed_in": true, "machines": ["mac-m4"]]],
    ]

    private let listener: NWListener
    private let lock = NSLock()
    private var extensions: [String: [String: Any]] = [
        "spacesheep": ["id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "settings": [:], "kind": "extension", "adds": ["mcp"]],
    ]
    private var log: [Asked] = []
    private var refusing = false

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var asked: [Asked] { lock.withLock { log } }
    /// answer every request but /v1/me 403, as core does a member's change
    var refuse: Bool {
        get { lock.withLock { refusing } }
        set { lock.withLock { refusing = newValue } }
    }

    /// An extension made elsewhere (`pointman add`), as core would list it.
    func seed(_ record: [String: Any]) {
        lock.withLock { extensions[record["id"] as? String ?? ""] = Self.record(record, keeping: nil) }
    }

    /// A server as core lists it: what was sent (`nodes` as its `scope`), its grants kept, core's own fields.
    private static func record(_ fields: [String: Any], keeping old: [String: Any]?) -> [String: Any] {
        var r = fields
        r["scope"] = r.removeValue(forKey: "nodes") ?? r["scope"] ?? "all"
        r["agents"] = old?["agents"] ?? r["agents"] ?? [String]()
        r["version"] = "1"
        r["settings"] = [String: Any]()
        r["signed_in"] = r["signed_in"] ?? [String]()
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
            let parts = path.split(separator: "/").map { String($0).removingPercentEncoding ?? String($0) }
            guard parts.count >= 4, parts[0] == "v1", parts[1] == "workspaces", parts[3] == "extensions" else {
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
            if refusing, method != "GET" { return fail(403, "forbidden", "owners and admins only") }
            let fields = sent as? [String: Any] ?? [:]
            let name = parts.count > 4 ? parts[4] : ""
            switch (method, parts.count) {
            case ("GET", 4):
                return (200, extensions.values.sorted { ($0["id"] as? String ?? "") < ($1["id"] as? String ?? "") })
            case ("PUT", 5):
                if let old = extensions[name], old["kind"] as? String != "mcp" { return fail(409, "conflict", "\(name) is a packaged extension") }
                if let headers = fields["headers"] as? [String: String], headers.values.contains(where: { !$0.hasPrefix("secret:") }) {
                    return fail(400, "invalid_request", "headers must name secrets")
                }
                var r = fields
                r["id"] = name
                r["name"] = name
                extensions[name] = Self.record(r, keeping: extensions[name])
                return (200, extensions[name])
            case ("DELETE", 5):
                guard extensions.removeValue(forKey: name) != nil else { return fail(404, "not_found", "no such extension") }
                return (204, nil)
            case ("PUT", 7) where parts[5] == "agents", ("DELETE", 7) where parts[5] == "agents":
                if name.hasPrefix("claude.ai ") { return (204, nil) }          // the agent's own connectors
                guard var e = extensions[name] else { return fail(404, "not_found", "no such extension") }
                var agents = Set(e["agents"] as? [String] ?? [])
                if method == "PUT" { agents.insert(parts[6]) } else { agents.remove(parts[6]) }
                e["agents"] = agents.sorted()
                extensions[name] = e
                return (204, nil)
            case ("POST", 6) where parts[5] == "sign-in" && fields["form"] != nil:
                guard (fields["nodes"] as? [String])?.count == 1 else { return fail(400, "invalid_request", "an account signs in on one machine") }
                return (201, ["id": "sgn_12", "state": "starting"])
            case ("POST", 6) where parts[5] == "sign-in":
                let nodes = fields["nodes"] as? String ?? "some"
                return (201, ["state": "open", "url": "https://mcp.linear.app/authorize?state=\(nodes)", "job": "job_3"])
            case ("POST", 6) where parts[5] == "install" || parts[5] == "uninstall":
                return (202, ["extension": name, "scope": fields["nodes"] ?? "all", "jobs": [["machine": "mac-m4", "job": "job_4"]]])
            default:
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
        }
    }
}

/// Clients as extensions, and kinds this app doesn't know (loupe, thread 10873 [11045]): `kind` is a plain string, so a
/// list with a made-up kind decodes and its other entries show; a client says on each machine whether it's yours or
/// added, and Add and Remove change only Pointman's copy.
@MainActor
final class ExtensionKindsTests: XCTestCase {
    static let list = """
    [{"id": "linear", "name": "linear", "version": "1", "settings": {}, "kind": "mcp", "url": "https://mcp.linear.app/mcp",
      "oauth": false, "scope": "all", "agents": ["loupe"]},
     {"id": "warp", "name": "Warp Drive", "version": "2.0.0", "settings": {}, "kind": "teleporter", "adds": ["commands"],
      "runs_in": "node", "state": "ready", "nodes": [{"node": "mac-m4", "machine": "mac-m4", "state": "beaming"}]},
     {"id": "codex", "name": "Codex CLI", "version": "", "settings": {}, "kind": "client", "runs_in": "node", "state": "ready",
      "summary": "OpenAI's coding agent: agents spawned as codex run on it.", "scope": "all",
      "nodes": [{"node": "mac-m4", "machine": "mac-m4", "via": "stream", "state": "installed", "status": {"how": "cask"}},
                {"node": "nixos", "machine": "nixos", "via": "stream", "state": "installed", "version": "0.154.0",
                 "status": {"how": "pointman"}}]},
     {"id": "gemini", "name": "Gemini CLI", "version": "", "settings": {}, "kind": "client", "runs_in": "node",
      "state": "available", "nodes": []},
     {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "settings": {}, "kind": "behaviour", "adds": ["guidance"],
      "agents": ["loupe"]}]
    """

    private func extensions(_ json: String = list) throws -> [BoardV1.Extension] {
        try JSONDecoder().decode([BoardV1.Extension].self, from: Data(json.utf8))
    }

    func testAKindThisAppDoesntKnowDecodesAndTheRestShow() throws {
        let list = try extensions()
        XCTAssertEqual(list.map(\.id), ["linear", "warp", "codex", "gemini", "karpathy"], "every entry decodes")
        XCTAssertEqual(list[1].kind, "teleporter")
        XCTAssertEqual(list.filter { !ExtensionList.isKnown($0) }.map(\.id), ["warp"], "a plain row, for a newer app")
        XCTAssertEqual(list.compactMap(McpServer.init).map(\.name), ["linear"])
        XCTAssertEqual(list.filter(ExtensionList.isClient).map(\.id), ["codex", "gemini"])
        // an agent isn't offered a client (it's for whole machines) or a kind this app doesn't know
        XCTAssertEqual(AgentExtensions.offered(to: "cairn", in: list).map(\.id), ["linear", "karpathy"])
    }

    /// Through the model, as Settings › Extensions loads it: the whole list, no failure.
    func testTheModelLoadsAListWithAKindItDoesntKnow() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_kinds")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if path.hasSuffix("/extensions") { return (200, Data(Self.list.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        await model.refreshExtensions()
        XCTAssertNil(model.extensionsFailure)
        XCTAssertEqual(model.extensions?.map(\.id), ["linear", "warp", "codex", "gemini", "karpathy"])
        XCTAssertEqual(model.mcpServers.map(\.name), ["linear"])
    }

    /// A client on each machine: yours (left alone) or added (`pm add`'s copy). Add goes where it isn't; Remove only
    /// where it was added; a client installed there counts as done.
    func testAClientIsYoursOrAddedOnEachMachine() throws {
        let list = try extensions()
        let codex = list[2], gemini = list[3]
        XCTAssertEqual(ExtensionList.clientOn(codex).map(ExtensionList.clientLine),
                       ["mac-m4: yours (a Homebrew cask)", "nixos: added, 0.154.0"])
        XCTAssertEqual(ExtensionList.addedOn(codex), ["nixos"], "Remove only where Pointman added it")
        XCTAssertEqual(ExtensionList.addable(codex, machines: ["mac-m4", "nixos", "studio"]), ["studio"])
        XCTAssertEqual(ExtensionList.addable(gemini, machines: ["mac-m4", "nixos"]), ["mac-m4", "nixos"])
        XCTAssertEqual(ExtensionList.clientOn(gemini), [])
        XCTAssertTrue(ExtensionList.done(.add(.some(["nixos"])), codex, machines: ["mac-m4", "nixos"]), "installed is there")
        XCTAssertFalse(ExtensionList.done(.remove(.some(["nixos"])), codex, machines: ["mac-m4", "nixos"]))
        XCTAssertEqual(ExtensionList.clientLine(.init(machine: "studio", added: false, how: "other", version: nil)),
                       "studio: yours")
    }

    /// Settings › Extensions with a client and a kind this app doesn't know, drawn (CLIENTS_PROOF_DIR, else skipped).
    func testRenderClientsAndUnknownKinds() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CLIENTS_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CLIENTS_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if path.hasSuffix("/extensions") { return (200, Data(Self.list.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        let people: [[String: Any]] = [["id": 9, "handle": "james", "name": "James Briggs", "kind": "human"],
                                       ["id": 5, "handle": "loupe", "name": "Loupe", "kind": "agent"]]
        model.members = try people.map { try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: $0)) }
        model.me = model.members.first
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true),
                       NodeInfo(node: "studio", machine: "studio", via: "stream", online: true)]
        await model.refreshExtensions()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let screen = window.bounds
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            window.frame = CGRect(x: 0, y: 0, width: screen.width, height: 1500)
            window.rootViewController = UIHostingController(rootView: NavigationStack {
                List { ExtensionsSection() }.navigationTitle("Extensions")
            }.environment(model))
            try await Task.sleep(for: .seconds(1.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("iphone-extensions-clients-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}
