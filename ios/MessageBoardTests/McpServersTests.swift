import Network
import SwiftUI
import XCTest
@testable import MessageBoard

/// MCP servers as extensions (channel 10562 [10780]): the servers among the workspace's extensions as core sends
/// them, the form's checks, what a Save sends (the whole server, then grants), which servers an agent gets, an
/// agent's extensions, an install to every machine, and the calls against a stand-in core with its routes.
@MainActor
final class McpServersTests: XCTestCase {
    /// /v1's list (as a fixture's written) as typed /v1 answers it, read as the app keeps it.
    private func extensions(_ json: String) throws -> [BoardV1.Extension] { try AgentProfilesTests.extensions(json) }

    /// The list's `kind: "mcp"` entries are servers: `scope` is "all" or machines, `oauth` a bool, headers and env
    /// secret references, `agents` handles and `signed_in` the nodes with your token (shipwright, [10804]). Other
    /// kinds aren't.
    func testServersComeFromTheExtensionsList() throws {
        let list = try extensions("""
        {"extensions": [
          {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"machines": [{"name": "mac-m4"}]}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}], "agents": [{"id": "mem_16"}], "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "secret:LINEAR_TOKEN"}, "scope": {"machines": [{"name": "mac-m4"}]}, "agents": [{"id": "mem_16"}]}},
          {"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "agents": [{"id": "mem_16"}, {"id": "mem_15"}], "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": true, "agents": [{"id": "mem_16"}, {"id": "mem_15"}], "signedIn": [{"name": "mac-m4"}]}},
          {"id": "memory", "name": "memory", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "memory"}, "transport": "TRANSPORT_STDIO", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-memory"], "env": {"MEMORY_KEY": "secret:MEMORY_KEY"}}},
          {"id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_MCP", "ADDS_LINKS"], "state": "STATE_AVAILABLE", "signIn": {"per": "PER_PERSON", "signedIn": true, "machines": [{"name": "mac-m4"}]}},
          {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "kind": "KIND_BEHAVIOUR", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_GUIDANCE"], "state": "STATE_AVAILABLE", "agents": [{"id": "mem_16"}]}],
         "linked": {"members": [{"id": "mem_15", "handle": "cairn", "name": "Cairn", "kind": "KIND_AGENT"}, {"id": "mem_16", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"}]}}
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

    /// The form says the first thing that stops a Save, in words: core's own rules (channel 10562 [10577], [10586]).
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

    /// A Save sends the whole server, as pm-cli's (channel 10562 [10795]): an http one's transport, URL, `oauth` and
    /// headers as `secret:` references; a stdio one's command, its arguments split as a shell would, and its
    /// environment; no machines (every node) or the machines picked. Never its agents: they're grants of their own.
    func testThePutSendsTheWholeServer() throws {
        var d = McpServerDraft()
        d.name = "linear"
        d.url = " https://mcp.linear.app/mcp "
        d.auth = .header
        d.secrets = [.init(key: "Authorization", secret: "LINEAR_TOKEN")]
        d.allNodes = false
        d.nodes = ["mac-m4"]
        d.agents = ["loupe"]
        XCTAssertEqual(d.server, Components.Schemas.McpServer(
            headers: .init(additionalProperties: ["Authorization": "secret:LINEAR_TOKEN"]), oauth: false,
            scope: .init(machines: [.init("mac-m4")]), transport: "TRANSPORT_HTTP", url: "https://mcp.linear.app/mcp"))
        XCTAssertNil(d.server.agents, "never its agents")
        d.auth = .oauth
        XCTAssertEqual(d.server.oauth, true)
        XCTAssertEqual(d.server.headers?.additionalProperties, [:], "OAuth has no headers")

        var s = McpServerDraft()
        s.name = "files"
        s.transport = .stdio
        s.command = "npx"
        s.args = #"-y @modelcontextprotocol/server-filesystem "/Users/james/My Files""#
        s.secrets = [.init(key: "TOKEN", secret: "FILES_TOKEN")]
        XCTAssertEqual(s.server, Components.Schemas.McpServer(
            args: ["-y", "@modelcontextprotocol/server-filesystem", "/Users/james/My Files"], command: "npx",
            env: .init(additionalProperties: ["TOKEN": "secret:FILES_TOKEN"]), scope: .init(all: true), transport: "TRANSPORT_STDIO"))
        // what the generated client sends: `all` for every node, and nothing of the other transport
        let sent = try XCTUnwrap(try JSONSerialization.jsonObject(with: JSONEncoder().encode(s.server)) as? [String: Any])
        XCTAssertEqual(sent["scope"] as? [String: Bool], ["all": true])
        XCTAssertEqual(sent["env"] as? [String: String], ["TOKEN": "secret:FILES_TOKEN"])
        XCTAssertNil(sent["url"])
        XCTAssertEqual(Set(sent.keys), ["args", "command", "env", "scope", "transport"])

        // unticking every machine is on no machine, not every node (a list alone can't say none: 92e1df2a)
        s.allNodes = false
        s.nodes = []
        let none = try XCTUnwrap(try JSONSerialization.jsonObject(with: JSONEncoder().encode(s.server)) as? [String: Any])
        XCTAssertEqual((none["scope"] as? [String: Any])?.count, 0, "an empty scope")
        XCTAssertEqual(McpScope(s.server.scope), .some([]))
        XCTAssertEqual(McpScope(nil), .all, "unset when made: every node")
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
        XCTAssertEqual(d.server, McpServerDraft(linear).server, "the agents aren't in the server")
        d = McpServerDraft(linear)
        d.allNodes = true
        XCTAssertTrue(d.differs(from: linear))
        XCTAssertEqual(d.server.scope, .init(all: true), "every node")

        var moved = McpServerDraft(linear)
        moved.transport = .stdio
        moved.command = "linear-mcp"
        moved.args = "--stdio"
        moved.secrets = []
        XCTAssertEqual(moved.server.command, "linear-mcp")
        XCTAssertNil(moved.server.url, "a command's server has no URL")
        XCTAssertNil(moved.server.headers)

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

    /// ⌫ on a header's or variable's rows asks first, in the words Pointman Next asks with.
    func testRemovingAHeaderAsksFirst() {
        XCTAssertEqual(McpText.removeSecretTitle(key: "Authorization", http: true), "Remove the header Authorization?")
        XCTAssertEqual(McpText.removeSecretTitle(key: " ", http: true), "Remove this header?")
        XCTAssertEqual(McpText.removeSecretTitle(key: "API_KEY", http: false), "Remove the variable API_KEY?")
        XCTAssertEqual(McpText.removeSecretWhy, "It comes off this server's form, and nothing changes until you save. Its secret stays in the vault.")
    }

    /// A node that doesn't give a server to its agents says why in its health (`mcp-server/<name>`, mcpnode [10612]):
    /// `failing` in red, `stopped` (stdio off there, someone's choice) in grey, `ok` not at all.
    func testWhereANodeDoesntRunIt() throws {
        let health = try PendingProfileTests.machines("""
        {"health": [
          {"machine": {"name": "mac-m4"}, "reportedAt": "2026-10-15T01:00:00Z", "parts": [{"id": "mcp-server/memory", "kind": "mcp", "state": "STATE_OK"}, {"id": "mcp-server/linear", "kind": "mcp", "state": "STATE_FAILING", "why": "LINEAR_TOKEN isn't sealed to mac-m4 yet"}], "summary": "ok"},
          {"machine": {"name": "nixos"}, "reportedAt": "2026-10-15T01:00:00Z", "parts": [{"id": "mcp-server/memory", "kind": "mcp", "state": "STATE_STOPPED", "why": "it's a command, and stdio servers are off on nixos: `pointman allow --mcp-stdio on` there"}, {"id": "mcp/memory", "kind": "mcp", "state": "STATE_FAILING", "why": "Claude Code's own, not core's"}], "summary": "ok"}]}
        """)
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
        {"extensions": [
          {"id": "rota", "name": "Rota", "version": "0.11.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"id": "n1"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}, {"node": {"id": "n2"}, "machine": {"name": "nixos"}, "via": "VIA_STREAM", "state": "starting"}]}]}
        """)
        let rota = list[0]
        XCTAssertFalse(ExtensionList.done(.add(.all), rota, machines: ["mac-m4", "nixos"]), "not running on nixos yet")
        XCTAssertTrue(ExtensionList.done(.add(.some(["mac-m4"])), rota, machines: ["mac-m4", "nixos"]))
        XCTAssertFalse(ExtensionList.done(.remove(.all), rota, machines: ["mac-m4", "nixos"]), "still running on mac-m4")
        XCTAssertTrue(ExtensionList.done(.remove(.some(["nixos"])), rota, machines: ["mac-m4", "nixos"]))
        XCTAssertEqual(ExtensionRow.machines(.all), "every machine")
        XCTAssertEqual(ExtensionRow.machines(.some(["mac-m4", "nixos"])), "mac-m4 and nixos")
    }

    /// An agent's page lists what's granted it, MCP servers first, and offers the rest, not GitHub (in core). A grant is
    /// the agent's member id now, so its handle is the member's, whatever case the grant was made in.
    func testAnAgentsExtensions() throws {
        let list = try extensions("""
        {"extensions": [
          {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "kind": "KIND_BEHAVIOUR", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "agents": [{"id": "mem_16"}]},
          {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "agents": [{"id": "mem_16"}], "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}},
          {"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp"}},
          {"id": "github", "name": "GitHub", "version": "1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_AVAILABLE"},
          {"id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"}],
         "linked": {"members": [{"id": "mem_16", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"}]}}
        """)
        XCTAssertEqual(AgentExtensions.granted(to: "loupe", in: list).map(\.id), ["linear", "karpathy"])
        XCTAssertEqual(AgentExtensions.offered(to: "loupe", in: list).map(\.id), ["notion", "spacesheep"])
        XCTAssertEqual(list.map(AgentExtensions.kind), ["Behaviour", "MCP server", "MCP server", "Extension", "Extension"])
    }

    // MARK: against a stand-in core

    /// Add (CreateMcpServer), grants, Sign In, an install and Remove go to core's typed routes through the generated
    /// client, with the app's token; core's refusals come back in its words.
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
        let added = try await api.saveMcpServer(d, adding: true)
        XCTAssertEqual(added.transport, .http)
        XCTAssertEqual(added.headers, ["Authorization": "secret:LINEAR_TOKEN"])
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/mcp-servers"))")
        XCTAssertEqual(core.asked.last?.token, "mb_owner_\(core.port)")
        let made = try XCTUnwrap(core.asked.last?.body as? [String: Any])
        XCTAssertEqual(made["name"] as? String, "linear")
        XCTAssertNil((made["mcpServer"] as? [String: Any])?["agents"], "never its agents")

        do {
            _ = try await api.saveMcpServer(McpServerDraft(McpServer(name: "spacesheep", url: "https://x.example/mcp")), adding: true)
            XCTFail("a packaged extension's name")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 409)
            XCTAssertEqual(e.message, "stand-in: spacesheep is a packaged extension")
        }

        try await api.grant("linear", to: "loupe")
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/agents/loupe/extensions:grant"))")
        XCTAssertEqual((core.asked.last?.body as? [String: Any])?["name"] as? String, "linear")
        try await api.grant("claude.ai Gmail", to: "loupe")
        XCTAssertEqual((core.asked.last?.body as? [String: Any])?["name"] as? String, "claude.ai Gmail", "a connector by its name")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers.first?.agents, ["loupe"])
        try await api.revoke("linear", from: "loupe")
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/agents/loupe/extensions:revoke"))")

        // a change to one that's there sends the whole server, named in the mask, and keeps its grants
        try await api.grant("linear", to: "cairn")
        d.allNodes = false
        d.nodes = ["mac-m4"]
        _ = try await api.saveMcpServer(d, adding: false)
        XCTAssertEqual(core.asked.last?.line, "PATCH \(Typed.v1("/workspaces/ws_7/mcp-servers/linear"))")
        XCTAssertEqual((core.asked.last?.body as? [String: Any])?["updateMask"] as? String, "transport,url,command,args,oauth,headers,env,scope")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers.first?.nodes, .some(["mac-m4"]))
        XCTAssertEqual(model.mcpServers.first?.agents, ["cairn"])

        let signIn = try await api.startSignIn("linear")
        XCTAssertEqual(signIn.state, "open")
        XCTAssertEqual(signIn.url, "https://mcp.linear.app/authorize?state=all")
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/signIns"))")
        let started = try XCTUnwrap(core.asked.last?.body as? [String: Any])
        XCTAssertEqual(started["extension"] as? [String: String], ["id": "linear"])
        XCTAssertNil(started["nodes"], "once, for every node: no machine")

        // an account's sign-in (`/rota add`'s form) names its one machine as its nodes
        let form = ExtensionForm(ext: "rota", machine: "mac-m4", form: CredentialForm(id: "account", title: "Add a Codex account", item: "rota.{label}"))
        let account = try await ExtensionSignIn.start(form, label: "work", api: api, ws: "ws_7")
        XCTAssertEqual(account.id, "sgn_12")
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/signIns"))")
        let asked = try XCTUnwrap(core.asked.last?.body as? [String: Any])
        XCTAssertEqual(asked["nodes"] as? [[String: String]], [["name": "mac-m4"]])
        XCTAssertEqual(asked["form"] as? String, "account")
        XCTAssertEqual(asked["label"] as? String, "work")
        XCTAssertNil(asked["machine"], "no machine any more")

        let v1 = BoardV1(api)
        try await v1.install("spacesheep", in: "ws_7")
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/extensions/spacesheep:install"))")
        XCTAssertNil((core.asked.last?.body as? [String: Any])?["nodes"], "every machine by default")
        try await v1.remove("spacesheep", from: .some(["nixos"]), in: "ws_7")
        XCTAssertEqual(core.asked.last?.line, "POST \(Typed.v1("/workspaces/ws_7/extensions/spacesheep:uninstall"))")
        XCTAssertEqual((core.asked.last?.body as? [String: Any])?["nodes"] as? [[String: String]], [["name": "nixos"]])

        try await api.removeMcpServer("linear")
        XCTAssertEqual(core.asked.last?.line, "DELETE \(Typed.v1("/workspaces/ws_7/mcp-servers/linear"))")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers, [])

        core.refuse = true                                   // a member, not an owner or admin
        do {
            _ = try await api.saveMcpServer(d, adding: true)
            XCTFail("a member")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 403)
            XCTAssertEqual(e.message, "stand-in: owners and admins only")
        }
        XCTAssertTrue(core.asked.allSatisfy { $0.line.hasSuffix(" \(Typed.mePath)") || $0.line.contains(" \(Typed.v1("/workspaces/"))") },
                      "every call on the typed routes")
    }

    /// Against a real core (TEST_RUNNER_MCP_CORE, TEST_RUNNER_MCP_CORE_TOKEN: a throwaway one's owner token, with an
    /// agent @loupe): add a server, grant and revoke it, change it keeping its grant, refuse a packaged name, install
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
        let added = try await api.saveMcpServer(d, adding: true)
        XCTAssertEqual(added.transport, .http)
        XCTAssertEqual(added.nodes, .some(["mac-m4"]))
        XCTAssertEqual(added.agents, [])

        try await api.grant(name, to: "loupe")
        await model.refreshExtensions()
        XCTAssertNil(model.extensionsFailure)
        XCTAssertEqual(model.mcpServers.first { $0.name == name }?.agents, ["loupe"])
        XCTAssertEqual(AgentExtensions.granted(to: "loupe", in: model.extensions ?? []).map(\.id), [name])

        d.allNodes = true
        d.auth = .oauth
        _ = try await api.saveMcpServer(d, adding: false)
        await model.refreshExtensions()
        let replaced = try XCTUnwrap(model.mcpServers.first { $0.name == name })
        XCTAssertEqual(replaced.nodes, .all)
        XCTAssertEqual(replaced.auth, .oauth)
        XCTAssertEqual(replaced.agents, ["loupe"], "a change keeps its grants")
        // Sign In's request (every machine) is core's: with no node it says why, not 422
        do {
            _ = try await api.startSignIn(name)
        } catch let e as BoardV1.Failure {
            XCTAssertNotEqual(e.status, 422, e.message)
        }

        try await api.revoke(name, from: "loupe")
        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers.first { $0.name == name }?.agents, [])

        do {
            var github = d
            github.name = "github"
            _ = try await api.saveMcpServer(github, adding: true)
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
            XCTAssertEqual(model.extensions?.first { $0.id == packaged.id }?.scope, .all)
            try await v1.remove(packaged.id, in: ws)
        }

        try await api.removeMcpServer(name)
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
        let updated = try Typed.boardEvent(Typed.event("ev_2", "extension.updated", ["extension": ["id": "linear"]]))
        model.apply([updated])
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertFalse(core.asked.contains { $0.line.hasSuffix("/extensions") }, "nothing shows the list yet")

        await model.refreshExtensions()
        XCTAssertEqual(model.mcpServers, [])
        core.seed(["id": "linear", "name": "linear", "kind": "KIND_MCP",
                   "mcpServer": ["name": ["id": "linear"], "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"]])   // added by `pointman add`
        model.apply([updated])
        for _ in 0..<50 where model.mcpServers.isEmpty { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(model.mcpServers.map(\.name), ["linear"])
    }

    /// A node that moves ten extensions sends ten `extension.updated`: the list is read once, not ten times (MB-713: 68 reads
    /// of it in 70 minutes, in bursts of ten at 4 s each).
    func testAManyExtensionUpdatedEventsReadTheListOnce() async throws {
        let core: McpCore
        do { core = try await McpCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        defer { core.stop() }
        let api = API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "mb_owner_\(core.port)")
        let model = AppModel(api: api)
        await model.refreshExtensions()
        let reads = { core.asked.filter { $0.line.components(separatedBy: "?")[0].hasSuffix("/extensions") }.count }
        let before = reads()
        let updates = try (0..<10).map { try Typed.boardEvent(Typed.event("ev_\($0 + 2)", "extension.updated", ["extension": ["id": "ext\($0)"]])) }
        model.apply(updates)
        try await Task.sleep(for: .milliseconds(800))
        XCTAssertEqual(reads() - before, 1, "ten events in a burst, one read of the list")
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
        let fixtures = Data(McpCore.fixtures.utf8)
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.hasSuffix("/agents/loupe") {
                return (200, Data(#"{"agent": {"id": "mem_5", "handle": "loupe", "name": "Loupe", "machine": {"name": "mac-m4"}, "folder": "~/Documents/message-board", "harness": {"id": "claude"}, "tools": "TOOLS_BOARD", "resident": true, "mcpServers": ["claude.ai Gmail"], "voiceSpeed": 1.0, "source": "SOURCE_CORE", "wakes": true, "updatedAt": "2026-10-15T00:40:00Z", "updatedBy": {"id": "mem_9"}}, "linked": {"members": [{"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/extensions") { return (200, fixtures) }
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

/// Core's typed extension routes (/v1), on a port of 127.0.0.1: ListExtensions, Create, Update and DeleteMcpServer,
/// Grant and RevokeAgentExtension, CreateSignIn, and Install and UninstallExtension, refusing what core refuses (a
/// packaged extension's name, a header that isn't a secret's), and GetMe for the workspace. Every request is
/// kept, with its token.
final class McpCore: @unchecked Sendable {
    struct Asked {
        let line: String
        let token: String?
        let key: String?
        let body: Any?
    }

    /// The renders' list: servers of each kind among a packaged extension, a behaviour and GitHub (ListExtensions).
    static let fixtures = """
    {"extensions": [
      {"id": "github", "name": "GitHub", "version": "1", "summary": "Repos' issues, pull requests and releases in channels", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "adds": ["ADDS_LINKS"], "state": "STATE_READY"},
      {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_MCP"], "state": "STATE_READY", "agents": [{"id": "mem_6"}, {"id": "mem_5"}, {"id": "mem_7"}], "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "secret:LINEAR_TOKEN"}, "agents": [{"id": "mem_6"}, {"id": "mem_5"}, {"id": "mem_7"}]}},
      {"id": "memory", "name": "memory", "version": "1", "kind": "KIND_MCP", "scope": {"machines": [{"name": "mac-m4"}]}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_MCP"], "state": "STATE_READY", "agents": [{"id": "mem_6"}, {"id": "mem_5"}], "mcpServer": {"name": {"id": "memory"}, "transport": "TRANSPORT_STDIO", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-memory"], "env": {"MEMORY_FILE_KEY": "secret:MEMORY_FILE_KEY"}, "scope": {"machines": [{"name": "mac-m4"}]}, "agents": [{"id": "mem_6"}, {"id": "mem_5"}]}},
      {"id": "notion", "name": "notion", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_MCP"], "state": "STATE_NEEDS_SIGN_IN", "agents": [{"id": "mem_7"}], "mcpServer": {"name": {"id": "notion"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.notion.com/mcp", "oauth": true, "agents": [{"id": "mem_7"}]}},
      {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "summary": "Think before coding; simplicity first", "kind": "KIND_BEHAVIOUR", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_GUIDANCE"], "state": "STATE_READY", "agents": [{"id": "mem_5"}]},
      {"id": "rota", "name": "Rota", "version": "0.11.0", "summary": "Codex accounts, used in turn", "kind": "KIND_EXTENSION", "scope": {}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_COMMANDS", "ADDS_EVENTS"], "state": "STATE_AVAILABLE"},
      {"id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "summary": "Pages and sites at a URL", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_MCP", "ADDS_LINKS"], "state": "STATE_READY", "signIn": {"per": "PER_PERSON", "signedIn": true, "machines": [{"name": "mac-m4"}]}, "nodes": [{"node": {"id": "n1"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}]}],
     "linked": {"members": [{"id": "mem_6", "handle": "cairn", "name": "Cairn", "kind": "KIND_AGENT"}, {"id": "mem_5", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"}, {"id": "mem_7", "handle": "shipwright", "name": "Shipwright", "kind": "KIND_AGENT"}]}}
    """

    /// the agents a grant names, as members (`linked`)
    private static let members = ["loupe": 5, "cairn": 6, "shipwright": 7]

    private let listener: NWListener
    private let lock = NSLock()
    /// each extension as core lists it, but its agents: handles in `grants`
    private var extensions: [String: [String: Any]] = [
        "spacesheep": ["id": "spacesheep", "name": "Spacesheep", "version": "0.6.0", "kind": "KIND_EXTENSION", "adds": ["ADDS_MCP"]],
    ]
    private var grants: [String: Set<String>] = [:]
    private var log: [Asked] = []
    private var refusing = false

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var asked: [Asked] { lock.withLock { log } }
    /// answer every request but GetMe and the list 403, as core does a member's change
    var refuse: Bool {
        get { lock.withLock { refusing } }
        set { lock.withLock { refusing = newValue } }
    }

    /// An extension made elsewhere (`pointman add`), as core would list it.
    func seed(_ record: [String: Any]) {
        lock.withLock { extensions[record["id"] as? String ?? ""] = record }
    }

    /// An MCP server as core keeps it: what was sent, under its name, its machines as the extension's scope.
    private static func record(_ name: String, _ server: [String: Any]) -> [String: Any] {
        var s = server
        s["name"] = ["id": name]
        s["agents"] = nil
        return ["id": name, "name": name, "version": "1", "kind": "KIND_MCP", "adds": ["ADDS_MCP"],
                "scope": s["scope"] ?? ["all": true], "mcpServer": s]
    }

    /// The list as ListExtensions answers it: each one's agents as members, their summaries in `linked`.
    private func listed() -> [String: Any] {
        var named = Set<String>()
        let list = extensions.keys.sorted().map { id -> [String: Any] in
            var e = extensions[id]!
            let agents = (grants[id] ?? []).sorted()
            named.formUnion(agents)
            if !agents.isEmpty {
                let ids = agents.map { ["id": "mem_\(Self.members[$0] ?? 99)"] }
                e["agents"] = ids
                if var server = e["mcpServer"] as? [String: Any] {
                    server["agents"] = ids
                    e["mcpServer"] = server
                }
            }
            return e
        }
        let members = named.sorted().map { ["id": "mem_\(Self.members[$0] ?? 99)", "handle": $0, "name": $0, "kind": "KIND_AGENT"] }
        return ["extensions": list, "linked": ["members": members]]
    }

    private init() throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)    // MB-788
        listener = try NWListener(using: parameters)
    }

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
            let route = path.split(separator: "?").first.map(String.init) ?? path
            log.append(Asked(line: "\(method) \(route)", token: token, key: key, body: sent))
            func fail(_ status: Int, _ code: String, _ message: String) -> (Int, Any?) {
                (status, ["error": ["code": code, "message": "stand-in: \(message)"]])
            }
            if route == Typed.mePath {
                return (200, Typed.me(ws: 7))
            }
            // /v1/workspaces/ws_7/<collection>/… under BoardV1.typed, a custom verb after its last segment's colon
            let parts = route.dropFirst(BoardV1.typedPrefix.count).split(separator: "/").map { String($0).removingPercentEncoding ?? String($0) }
            guard route.hasPrefix(Typed.v1("/workspaces/")), parts.count >= 4 else {
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
            if refusing, method != "GET" { return fail(403, "forbidden", "owners and admins only") }
            let fields = sent as? [String: Any] ?? [:]
            let rest = Array(parts.dropFirst(4))
            func verb(_ segment: String) -> (String, String?) {
                guard let colon = segment.lastIndex(of: ":") else { return (segment, nil) }
                return (String(segment[..<colon]), String(segment[segment.index(after: colon)...]))
            }
            switch (method, parts[3], rest.count) {
            case ("GET", "extensions", 0):
                return (200, listed())
            case ("POST", "extensions", 1):
                let (name, action) = verb(rest[0])
                guard action == "install" || action == "uninstall" else { break }
                let nodes = fields["nodes"] as? [[String: String]] ?? []
                return (200, ["extension": ["id": name], "scope": nodes.isEmpty ? ["all": true] : ["machines": nodes],
                              "jobs": [["machine": ["name": "mac-m4"], "job": ["id": "job_4"]]]])
            case ("POST", "mcp-servers", 0):
                let name = fields["name"] as? String ?? ""
                if let old = extensions[name] {
                    return old["kind"] as? String == "KIND_MCP" ? fail(409, "conflict", "there's an MCP server \(name) already")
                        : fail(409, "conflict", "\(name) is a packaged extension")
                }
                let server = fields["mcpServer"] as? [String: Any] ?? [:]
                if let headers = server["headers"] as? [String: String], headers.values.contains(where: { !$0.hasPrefix("secret:") }) {
                    return fail(400, "invalid_request", "headers must name secrets")
                }
                extensions[name] = Self.record(name, server)
                return (201, ["mcpServer": extensions[name]!["mcpServer"]!, "linked": [String: Any]()])
            case ("PATCH", "mcp-servers", 1):
                let name = rest[0]
                guard let old = extensions[name], old["kind"] as? String == "KIND_MCP", var server = old["mcpServer"] as? [String: Any]
                else { return fail(404, "not_found", "no such MCP server") }
                let changes = fields["changes"] as? [String: Any] ?? [:]
                for field in (fields["updateMask"] as? String ?? "").split(separator: ",").map(String.init) { server[field] = changes[field] }
                extensions[name] = Self.record(name, server)
                return (200, ["mcpServer": extensions[name]!["mcpServer"]!, "linked": [String: Any]()])
            case ("DELETE", "mcp-servers", 1):
                guard extensions.removeValue(forKey: rest[0]) != nil else { return fail(404, "not_found", "no such MCP server") }
                return (200, [String: Any]())
            case ("POST", "agents", 2):
                let handle = rest[0], (_, action) = verb(rest[1]), name = fields["name"] as? String ?? ""
                guard action == "grant" || action == "revoke" else { break }
                if name.hasPrefix("claude.ai ") {                     // the agent's own connectors
                    return (200, ["extension": ["kind": "KIND_CONNECTOR", "name": name], "linked": [String: Any]()])
                }
                guard extensions[name] != nil else { return fail(404, "not_found", "no such extension") }
                if action == "grant" { grants[name, default: []].insert(handle) } else { grants[name]?.remove(handle) }
                return (200, ["extension": ["kind": "KIND_MCP_SERVER", "name": name], "linked": [String: Any]()])
            case ("POST", "signIns", 0) where fields["form"] != nil:
                guard (fields["nodes"] as? [Any])?.count == 1 else { return fail(400, "invalid_request", "an account signs in on one machine") }
                return (201, ["signIn": ["id": "sgn_12", "state": "STATE_STARTING"], "linked": [String: Any]()])
            case ("POST", "signIns", 0):
                let nodes = fields["nodes"] == nil ? "all" : "some"
                return (201, ["signIn": ["state": "STATE_OPEN", "url": "https://mcp.linear.app/authorize?state=\(nodes)", "job": ["id": "job_3"]],
                              "linked": [String: Any]()])
            default:
                break
            }
            return (404, ["error": ["code": "not_found", "message": "Not Found"]])
        }
    }
}

/// Harnesses as extensions, and kinds this app doesn't know (loupe, channel 10873 [11045]): `kind` is a plain string, so a
/// list with a made-up kind decodes and its other entries show; a harness says on each machine whether it's yours or
/// added, and Add and Remove change only Pointman's copy.
@MainActor
final class ExtensionKindsTests: XCTestCase {
    static let list = """
    {"extensions": [
      {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "agents": [{"id": "mem_16"}], "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "agents": [{"id": "mem_16"}]}},
      {"id": "warp", "name": "Warp Drive", "version": "2.0.0", "kind": "KIND_TELEPORTER", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_COMMANDS"], "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "beaming"}]},
      {"id": "codex", "name": "Codex CLI", "summary": "OpenAI's coding agent: agents spawned as codex run on it.", "kind": "KIND_HARNESS", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "installed", "how": "cask", "status": {"how": "cask"}}, {"node": {"id": "nixos"}, "machine": {"name": "nixos"}, "via": "VIA_STREAM", "version": "0.154.0", "state": "installed", "how": "pointman", "status": {"how": "pointman"}}]},
      {"id": "gemini", "name": "Gemini CLI", "kind": "KIND_HARNESS", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"},
      {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "kind": "KIND_BEHAVIOUR", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_GUIDANCE"], "state": "STATE_AVAILABLE", "agents": [{"id": "mem_16"}]}],
     "linked": {"members": [{"id": "mem_16", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"}]}}
    """

    private func extensions(_ json: String = list) throws -> [BoardV1.Extension] { try AgentProfilesTests.extensions(json) }

    /// A configuration (Ambient): only settings and a Settings page. A known kind, ranked and named beside behaviours.
    func testAConfigurationIsAKnownKind() throws {
        let list = try extensions("""
        {"extensions": [{"id": "ambient", "name": "Ambient", "version": "0.2.0", "kind": "KIND_CONFIGURATION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY"}]}
        """)
        XCTAssertEqual(list[0].kind, "configuration")
        XCTAssertTrue(ExtensionList.isKnown(list[0]))
        XCTAssertEqual(AgentExtensions.kind(list[0]), "Configuration")
        XCTAssertEqual(Marketplace.path(of: list[0]), "pointman-ai/ambient")
    }

    /// A configuration is offered to an agent only when it has guidance (Ambient's note); one that's only settings isn't.
    func testAConfigurationIsOfferedOnlyWithGuidance() throws {
        let list = try extensions("""
        {"extensions": [
          {"id": "ambient", "name": "Ambient", "version": "0.2.0", "kind": "KIND_CONFIGURATION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_GUIDANCE"], "state": "STATE_READY"},
          {"id": "theme", "name": "Theme", "version": "0.1.0", "kind": "KIND_CONFIGURATION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY"}]}
        """)
        XCTAssertEqual(AgentExtensions.offered(to: "loupe", in: list).map(\.id), ["ambient"])
    }

    func testAKindThisAppDoesntKnowDecodesAndTheRestShow() throws {
        let list = try extensions()
        XCTAssertEqual(list.map(\.id), ["linear", "warp", "codex", "gemini", "karpathy"], "every entry decodes")
        XCTAssertEqual(list[1].kind, "teleporter")
        XCTAssertEqual(list.filter { !ExtensionList.isKnown($0) }.map(\.id), ["warp"], "a plain row, for a newer app")
        XCTAssertEqual(list.compactMap(McpServer.init).map(\.name), ["linear"])
        XCTAssertEqual(list.filter(ExtensionList.isHarness).map(\.id), ["codex", "gemini"])
        // an agent isn't offered a harness (it's for whole machines) or a kind this app doesn't know
        XCTAssertEqual(AgentExtensions.offered(to: "cairn", in: list).map(\.id), ["linear", "karpathy"])
    }

    /// Through the model, as Settings › Extensions loads it: the whole list, no failure.
    func testTheModelLoadsAListWithAKindItDoesntKnow() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_kinds")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/extensions") { return (200, Data(Self.list.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        await model.refreshExtensions()
        XCTAssertNil(model.extensionsFailure)
        XCTAssertEqual(model.extensions?.map(\.id), ["linear", "warp", "codex", "gemini", "karpathy"])
        XCTAssertEqual(model.mcpServers.map(\.name), ["linear"])
    }

    /// A harness on each machine: yours (left alone) or added (`pm add`'s copy). Add goes where it isn't; Remove only
    /// where it was added; a harness installed there counts as done.
    func testAHarnessIsYoursOrAddedOnEachMachine() throws {
        let list = try extensions()
        let codex = list[2], gemini = list[3]
        XCTAssertEqual(ExtensionList.harnessOn(codex).map(ExtensionList.harnessLine),
                       ["mac-m4: yours (a Homebrew cask)", "nixos: added, 0.154.0"])
        XCTAssertEqual(ExtensionList.addedOn(codex), ["nixos"], "Remove only where Pointman added it")
        XCTAssertEqual(ExtensionList.addable(codex, machines: ["mac-m4", "nixos", "studio"]), ["studio"])
        XCTAssertEqual(ExtensionList.addable(gemini, machines: ["mac-m4", "nixos"]), ["mac-m4", "nixos"])
        XCTAssertEqual(ExtensionList.harnessOn(gemini), [])
        XCTAssertTrue(ExtensionList.done(.add(.some(["nixos"])), codex, machines: ["mac-m4", "nixos"]), "installed is there")
        XCTAssertFalse(ExtensionList.done(.remove(.some(["nixos"])), codex, machines: ["mac-m4", "nixos"]))
        XCTAssertEqual(ExtensionList.harnessLine(.init(machine: "studio", added: false, how: "other", version: nil)),
                       "studio: yours")
    }

    /// Settings › Extensions with a harness and a kind this app doesn't know, drawn (HARNESSES_PROOF_DIR, else skipped).
    func testRenderHarnessesAndUnknownKinds() async throws {
        guard let dir = ProcessInfo.processInfo.environment["HARNESSES_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("HARNESSES_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/extensions") { return (200, Data(Self.list.utf8)) }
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
            let url = dir.appendingPathComponent("iphone-extensions-harnesses-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}
