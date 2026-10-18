import SwiftUI
import XCTest
@testable import MessageBoard

/// Agent profiles in the apps (MB-403, AP5; thread 7431): a profile among the workspace's extensions (kind `profile`,
/// its `[agent]` table in `detail.agent`), the agents spawned from it, the profile an agent is from, the marketplace's
/// card for an installed one, and /spawn offering profiles after the name with their descriptions.
@MainActor
final class AgentProfilesTests: XCTestCase {
    static let list = """
    [{"id": "loupe", "name": "Loupe", "version": "0.3.0", "settings": {}, "kind": "profile", "runs_in": "node",
      "adds": ["agent"], "state": "ready", "agents": ["loupe", "ux2"], "summary": "A designer and UI/UX engineer with taste.",
      "source": {"repo": "pointman-ai/pointman-loupe", "tag": "v0.3.0"},
      "nodes": [{"node": "mac-m4", "machine": "mac-m4", "via": "stream", "state": "installed", "version": "0.3.0"}],
      "detail": {"agent": {"description": "Designer and UI/UX engineer for the apps.", "clients": ["claude", "codex"],
                           "client": "claude", "model": "opus"}}},
     {"id": "cairn", "name": "Cairn", "version": "0.1.0", "settings": {}, "kind": "profile", "runs_in": "node",
      "adds": ["agent"], "state": "available", "agents": [], "summary": "Keeps a project moving.",
      "detail": {"agent": {"description": "Project manager: shapes epics and tasks.", "clients": ["claude"]}}},
     {"id": "shipwright", "name": "Shipwright", "version": "0.1.0", "settings": {}, "kind": "profile", "runs_in": "node",
      "adds": ["agent"], "state": "available"},
     {"id": "karpathy", "name": "Karpathy", "version": "0.1.0", "settings": {}, "kind": "behaviour", "adds": ["guidance"],
      "agents": ["loupe"]},
     {"id": "linear", "name": "linear", "version": "1", "settings": {}, "kind": "mcp", "url": "https://mcp.linear.app/mcp",
      "oauth": false, "scope": "all", "agents": ["ux2"]}]
    """

    private func extensions(_ json: String = list) throws -> [BoardV1.Extension] {
        try JSONDecoder().decode([BoardV1.Extension].self, from: Data(json.utf8))
    }

    /// /spawn as core lists it: its type's choices are the clients, then the workspace's profiles, then models.
    static let spawn = BoardCommand(
        name: "spawn", usage: "/spawn <name> <claude|codex|gemini|profile> [machine] [~/folder]",
        summary: "Start a new agent in this thread",
        args: [.init(name: "name", hint: "a new handle", choices: nil, optional: nil, rest: nil, prefixes: nil, choicesBy: nil),
               .init(name: "type", hint: nil, choices: ["claude", "codex", "gemini", "cairn", "loupe", "shipwright", "claude:opus"],
                     optional: nil, rest: nil, prefixes: nil, choicesBy: nil),
               .init(name: "machine", hint: nil, choices: ["mac-m4", "nixos"], optional: true, rest: true, prefixes: nil, choicesBy: nil),
               .init(name: "folder", hint: "where it works", choices: [], optional: true, rest: nil, prefixes: ["~", "/"], choicesBy: nil)])

    func testAProfileIsAKindOfItsOwnWithItsAgentTable() throws {
        let list = try extensions()
        XCTAssertEqual(list.filter(ExtensionList.isProfile).map(\.id), ["loupe", "cairn", "shipwright"])
        XCTAssertTrue(list.allSatisfy(ExtensionList.isKnown), "a profile is a kind this app knows")
        let loupe = try XCTUnwrap(ExtensionList.profile(list[0]))
        XCTAssertEqual(loupe.description, "Designer and UI/UX engineer for the apps.")
        XCTAssertEqual(loupe.clients, ["claude", "codex"])
        XCTAssertEqual(loupe.defaultClient, "claude")
        XCTAssertEqual(loupe.otherTypes, ["loupe:codex"], "/spawn's word for its other client")
        XCTAssertEqual(ExtensionList.runsIn(loupe), "Claude Code (opus), or Codex")
        let cairn = try XCTUnwrap(ExtensionList.profile(list[1]))
        XCTAssertEqual(cairn.defaultClient, "claude", "no client named: the first of its clients")
        XCTAssertEqual(cairn.otherTypes, [])
        XCTAssertEqual(ExtensionList.runsIn(cairn), "Claude Code")
        XCTAssertNil(ExtensionList.profile(list[3]), "a behaviour isn't a profile")
        XCTAssertEqual(ExtensionList.profiles(list).map(\.id), ["cairn", "loupe", "shipwright"])
    }

    /// A core from before `detail.agent`: still a profile, by its id and name, with nothing made up.
    func testAProfileWithoutItsAgentTableShowsWhatItHas() throws {
        let shipwright = try XCTUnwrap(ExtensionList.profile(try extensions()[2]))
        XCTAssertNil(shipwright.description)
        XCTAssertEqual(shipwright.clients, [])
        XCTAssertNil(shipwright.defaultClient)
        XCTAssertNil(ExtensionList.runsIn(shipwright))
        XCTAssertEqual(shipwright.otherTypes, [])
    }

    /// Its row: what it adds, where it's installed (a spawn needs it there) and the agents spawned from it.
    func testItsRowSaysWhereItIsAndWhoIsFromIt() throws {
        let list = try extensions()
        XCTAssertNil(ExtensionList.adds(list[0]), "its section says what it is")
        XCTAssertEqual(ExtensionList.place(list[0]), "On mac-m4 · @loupe and @ux2 are from it")
        XCTAssertEqual(ExtensionList.place(list[1]), "Not on a machine yet · no agent from it yet")
        XCTAssertEqual(ExtensionList.icon(list[0]), "person.text.rectangle")
        XCTAssertTrue(Marketplace.isInstalled(list[0]))
        XCTAssertFalse(Marketplace.isInstalled(list[1]), "in the catalogue, on no machine, nobody from it")
    }

    /// A profile's `agents` are those spawned from it, not grants: an agent's Extensions leave it out (its profile shows
    /// under How it runs), and none is offered as an extension to give an agent.
    func testAProfileIsntAnExtensionGrantedToAnAgent() throws {
        let list = try extensions()
        XCTAssertEqual(AgentExtensions.granted(to: "loupe", in: list).map(\.id), ["karpathy"])
        XCTAssertEqual(AgentExtensions.granted(to: "ux2", in: list).map(\.id), ["linear"])
        XCTAssertEqual(AgentExtensions.offered(to: "cairn", in: list).map(\.id), ["linear", "karpathy"])
    }

    /// The marketplace's card (kind `profile`) finds the workspace's record, so Installed and Update show, and an
    /// installed profile opens its page from its repo's owner.
    func testTheMarketplaceKnowsAnInstalledProfile() throws {
        let list = try extensions()
        func card(_ id: String, _ version: String) throws -> Marketplace.Card {
            try JSONDecoder().decode(Marketplace.Card.self, from: Data("""
                {"id": "\(id)", "publisher": "pointman-ai", "name": "\(id)", "version": "\(version)", "tier": "official",
                 "kind": "profile", "kinds": []}
                """.utf8))
        }
        XCTAssertEqual(Marketplace.standing(try card("loupe", "0.3.0"), in: list), .installed("0.3.0"))
        XCTAssertEqual(Marketplace.standing(try card("loupe", "0.4.0"), in: list), .update(from: "0.3.0", to: "0.4.0"))
        XCTAssertEqual(Marketplace.standing(try card("cairn", "0.1.0"), in: list), .available)
        XCTAssertEqual(Marketplace.path(of: list[0]), "pointman-ai/loupe")
    }

    /// After the name, /spawn offers the clients and models as chips and the profiles as rows (with their
    /// descriptions), each with its other clients' words; what's typed narrows both.
    func testSpawnOffersProfilesAfterTheName() throws {
        let profiles = ExtensionList.profiles(try extensions())
        let cmd = Self.spawn
        guard case .arg(_, let index, let partial, let earlier) = CommandInput.typing("/spawn ux2 ", commands: [cmd]) else {
            return XCTFail("the type is being typed")
        }
        XCTAssertEqual(index, 1)
        let except = CommandInput.profileWords(cmd, index: index, profiles)
        XCTAssertEqual(CommandInput.choices(for: cmd.args[index], partial: partial, earlier: earlier, except: except),
                       ["claude", "codex", "gemini", "claude:opus"], "profiles aren't chips too")
        XCTAssertEqual(CommandInput.profiles(cmd, index: index, partial: partial, in: profiles).map(\.id),
                       ["cairn", "loupe", "shipwright"])
        XCTAssertEqual(CommandInput.profiles(cmd, index: 1, partial: "lo", in: profiles).map(\.id), ["loupe"])
        XCTAssertEqual(CommandInput.profiles(cmd, index: 1, partial: "loupe:", in: profiles).map(\.id), ["loupe"],
                       "loupe:codex is still loupe's")
        XCTAssertEqual(CommandInput.profiles(cmd, index: 1, partial: "zz", in: profiles).map(\.id), [])
        XCTAssertEqual(CommandInput.profiles(cmd, index: 2, partial: "", in: profiles).map(\.id), [], "not for the machine")
        // a profile core doesn't offer there (another workspace's catalogue, or a core from before profiles) isn't a row
        let older = BoardCommand(name: cmd.name, usage: cmd.usage, summary: cmd.summary,
                                 args: [cmd.args[0], .init(name: "type", hint: nil, choices: ["claude", "codex", "gemini"],
                                                           optional: nil, rest: nil, prefixes: nil, choicesBy: nil)] + cmd.args.dropFirst(2))
        XCTAssertEqual(CommandInput.profiles(older, index: 1, partial: "", in: profiles).map(\.id), [])
        // another command's arguments are as they were
        let pin = BoardCommand(name: "pin", usage: "/pin <link>", summary: "",
                               args: [.init(name: "type", hint: nil, choices: ["loupe"], optional: nil, rest: nil, prefixes: nil, choicesBy: nil)])
        XCTAssertEqual(CommandInput.profiles(pin, index: 0, partial: "", in: profiles).map(\.id), [])
        XCTAssertEqual(CommandInput.profileWords(pin, index: 0, profiles), [])
    }

    /// Tab on the Mac: the first chip, else the first profile (or its other client's word, when that's what's typed).
    func testTabTakesTheFirstSuggestion() throws {
        let profiles = ExtensionList.profiles(try extensions())
        let cmds = [Self.spawn]
        XCTAssertEqual(CommandInput.takingFirst("/spawn ux2 ", commands: cmds, profiles: profiles), "/spawn ux2 claude ")
        XCTAssertEqual(CommandInput.takingFirst("/spawn ux2 lo", commands: cmds, profiles: profiles), "/spawn ux2 loupe ")
        XCTAssertEqual(CommandInput.takingFirst("/spawn ux2 loupe:c", commands: cmds, profiles: profiles), "/spawn ux2 loupe:codex ")
        XCTAssertEqual(CommandInput.takingFirst("/spawn ux2 loupe ", commands: cmds, profiles: profiles), "/spawn ux2 loupe mac-m4 ")
        XCTAssertNil(CommandInput.takingFirst("/spawn ux2 zz", commands: cmds, profiles: profiles), "nothing offered: Tab as ever")
        XCTAssertNil(CommandInput.takingFirst("/spawn ", commands: cmds, profiles: profiles), "a new name has no choices")
        XCTAssertNil(CommandInput.takingFirst("hello", commands: cmds, profiles: profiles))
    }

    /// Settings › Extensions with profiles, an agent from one, and /spawn's suggestions, drawn (PROFILES_PROOF_DIR, else
    /// skipped).
    func testRenderProfiles() async throws {
        guard let dir = ProcessInfo.processInfo.environment["PROFILES_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("PROFILES_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = try await Self.model()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let screens: [(String, AnyView, CGFloat)] = [
            ("extensions", AnyView(NavigationStack { List { ExtensionsSection() }.navigationTitle("Extensions") }), 1500),
            ("agent", AnyView(NavigationStack {
                List { AgentSettingsSection(handle: "ux2"); AgentExtensionsSection(handle: "ux2") }.navigationTitle("UX2")
            }), 1100),
            ("spawn", AnyView(Self.composer("/spawn ux2 ")), 520),
            ("spawn-lo", AnyView(Self.composer("/spawn ux2 lo")), 360),
            ("spawn-card", AnyView(VStack(alignment: .leading, spacing: 12) {
                SpawnCard(info: SpawnInfo(handle: "ux2", type: "loupe", machine: "studio", status: "setup", by: "james",
                                          note: "Waiting for its setup card.", setup: .init(approvals: ["apr_1"], who: ["@james"])))
                SpawnCard(info: SpawnInfo(handle: "ux3", type: "loupe", machine: "mac-m4", status: "ready", by: "james"))
                Spacer()
            }.padding().padding(.top, 60)), 260),
            ("setup-card", AnyView(ScrollView {
                ApprovalCard(approval: SetupCardTests.setup(expires: ApprovalsTests.expiry(23 * 3600), matching: true), showsRoutes: true)
                    .padding()
            }.background(Color(uiColor: .systemGroupedBackground))), 1150),
        ]
        let screen = window.bounds
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view, height) in screens {
                window.frame = CGRect(x: 0, y: 0, width: screen.width, height: height)
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                try await Task.sleep(for: .seconds(1.5))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("\(device)-profiles-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }

    /// The reply box's suggestions over an empty thread, as /spawn is typed.
    private static func composer(_ text: String) -> some View {
        VStack {
            Spacer()
            CommandSuggestions(text: .constant(text)).padding(.horizontal, 12)
            Text(text).font(.body).frame(maxWidth: .infinity, alignment: .leading).padding(12)
                .background(RoundedRectangle(cornerRadius: 18).stroke(.separator))
                .padding(.horizontal, 12).padding(.bottom, 12)
        }
        .background(Color(uiColor: .systemBackground))
    }

    /// A model with the list above, @ux2's registry row (from loupe) and /spawn's menu already loaded.
    static func model() async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"id": "mem_9", "handle": "james", "name": "James", "kind": "human", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#.utf8))
            }
            if path.hasSuffix("/agents/ux2") {
                return (200, Data(#"{"id": "mem_12", "handle": "ux2", "name": "UX2", "machine": "mac-m4", "folder": "~/agents/ux2", "client": "claude", "model": "opus", "mcp": "board", "resident": false, "limits": {}, "behaviors": [], "mcp_servers": [], "permissions": [], "profile": "loupe", "source": "node", "wakes": true}"#.utf8))
            }
            if path.hasSuffix("/extensions") { return (200, Data(Self.list.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        let people: [[String: Any]] = [["id": 9, "handle": "james", "name": "James Briggs", "kind": "human"],
                                       ["id": 12, "handle": "ux2", "name": "UX2", "kind": "agent"]]
        model.members = try people.map { try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: $0)) }
        model.me = model.members.first
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true)]
        model.commandMenu = [spawn]
        model.commandMenuAt = Date()
        await model.refreshExtensions()
        return model
    }
}

/// The setup card (AP4's shape: patchbay, thread 7431 [13370]; depcore [13387]): a /spawn from a profile that needs
/// something first. Its `setup` is signed with the rest, written as core writes it (a need's keys with no value left
/// out, `required` a JSON boolean), and its needs are said in words: where each stands on the machine and what Approve
/// does about it.
@MainActor
final class SetupCardTests: XCTestCase {
    /// core's canonical JSON for this card (Python's json.dumps, sort_keys, separators, ensure_ascii off) and its hash
    static let canonical = #"{"command":"/spawn ux2 loupe studio","expires_at":"2026-10-19T12:30:00Z","limit":3,"machine":"studio","routes":[{"method":"POST","path":"/v1/workspaces/ws_1/extensions"},{"method":"POST","path":"/v1/workspaces/ws_1/extensions/opendesign/install"},{"method":"PUT","path":"/v1/workspaces/ws_1/extensions/spacesheep/agents/ux2"}],"setup":{"agent":"ux2","capabilities":[],"machine":"studio","needs":[{"action":"add","id":"opendesign","kind":"node","name":"Open Design","required":true,"state":"not_in_catalogue","tier":"community","version":">=0.1,<1","why":"Makes the designs."},{"action":"grant","id":"spacesheep","kind":"mcp","required":false,"state":"missing","tier":"official","why":"Publishes pages."},{"id":"karpathy","kind":"node","required":false,"state":"ok"}],"profile":"loupe","rules":["Bash(xcodebuild:*)","Bash(xcrun simctl:*)"],"version":"0.3.0"}}"#
    static let sha = "cbd5299aed2d68a8449d4f015f9416b7e3fae93ff5d57a9ddb416a874dd97759"

    nonisolated static func setup(expires: String = "2026-10-19T12:30:00Z", matching: Bool = false) -> Approval {
        var a = Approval(id: "apr_40", person: "james", machine: "studio", askedBy: "james", command: "/spawn ux2 loupe studio",
                         summary: "Set up @ux2 from loupe 0.3.0 on studio: add opendesign, install opendesign",
                         routes: [.init(method: "POST", path: "/v1/workspaces/ws_1/extensions"),
                                  .init(method: "POST", path: "/v1/workspaces/ws_1/extensions/opendesign/install"),
                                  .init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/spacesheep/agents/ux2")],
                         limit: 3, requestSHA256: sha, state: "pending", createdAt: "2026-10-18T12:30:00Z", expiresAt: expires)
        a.kind = "setup"
        a.setup = .init(profile: "loupe", version: "0.3.0", agent: "ux2", machine: "studio",
                        needs: [.init(id: "opendesign", kind: "node", required: true, state: "not_in_catalogue", why: "Makes the designs.",
                                      version: ">=0.1,<1", tier: "community", action: "add", name: "Open Design"),
                                .init(id: "spacesheep", kind: "mcp", required: false, state: "missing", why: "Publishes pages.",
                                      tier: "official", action: "grant"),
                                .init(id: "karpathy", kind: "node", required: false, state: "ok")],
                        rules: ["Bash(xcodebuild:*)", "Bash(xcrun simctl:*)"], capabilities: [])
        if matching {                                                   // a card for now, its hash its own
            let card = a
            a = Approval(id: card.id, person: card.person, machine: card.machine, askedBy: card.askedBy, command: card.command,
                         summary: card.summary, routes: card.routes, limit: card.limit, requestSHA256: card.cardSHA256,
                         state: card.state, createdAt: card.createdAt, expiresAt: card.expiresAt, kind: card.kind, setup: card.setup)
        }
        return a
    }

    func testTheSetupIsSignedAsCoreWritesIt() {
        let a = Self.setup()
        XCTAssertTrue(a.isSetup)
        XCTAssertEqual(a.card.text, Self.canonical)
        XCTAssertEqual(a.cardSHA256, Self.sha)
        XCTAssertTrue(a.matchesCard)
        // a need changed after core hashed it is a card that can't be approved
        var changed = a
        changed.setup = Approval.Setup(profile: "loupe", version: "0.3.0", agent: "ux2", machine: "studio",
                                       needs: Array(a.setup!.needs.dropLast()), rules: a.setup!.rules, capabilities: [])
        XCTAssertFalse(changed.matchesCard)
        // a command's card keeps its five keys
        XCTAssertFalse(ApprovalsTests.approval().card.text.contains("setup"))
        XCTAssertFalse(ApprovalsTests.approval().isSetup)
    }

    func testEachNeedIsSaidInWords() throws {
        let setup = try XCTUnwrap(Self.setup().setup)
        XCTAssertEqual(setup.needs.map { SetupWords.state($0, in: setup) },
                       ["Not in the workspace's extensions · Approve adds it", "Not given to @ux2 yet · Approve gives it to @ux2",
                        "Ready on studio"])
        func need(_ state: String, _ action: String?, required: Bool = true, kind: String = "node") -> String {
            SetupWords.state(.init(id: "x", kind: kind, required: required, state: state, version: ">=0.2", action: action), in: setup)
        }
        XCTAssertEqual(need("missing", "install"), "Not on studio · Approve installs it on studio")
        XCTAssertEqual(need("outdated", "upgrade"), "Older than >=0.2 on studio · Approve upgrades it on studio")
        XCTAssertEqual(need("unsupported", nil), "Doesn't run on studio")
        XCTAssertEqual(need("unconnected", "connect", kind: "core"), "Not connected · Connect it in Settings › Extensions")
        XCTAssertEqual(need("missing", nil, required: false), "Not on studio · Skipped: @ux2 is told how to ask for it")
        XCTAssertEqual(SetupWords.symbol("mcp"), "server.rack")
        XCTAssertEqual(setup.needs.filter(SetupWords.unverified).map(\.id), ["opendesign"], "community: unverified")
        // a tier this app doesn't know is unverified too, so its row is badged Community, as the warning says
        XCTAssertTrue(SetupWords.unverified(.init(id: "x", kind: "node", required: true, state: "missing", tier: "gold")))
        XCTAssertFalse(SetupWords.unverified(.init(id: "x", kind: "node", required: true, state: "missing")), "no tier: not in the index")
        XCTAssertEqual(SetupWords.warning([setup.needs[0]]),
                       "Open Design is from a publisher Pointman hasn't verified, and nobody here has checked it. Approve only if you trust them.")
    }

    /// Core's own setup card, from depcore's test run (thread 7431 [13411]): its hash is what this app works out.
    func testCoresSampleCardMatches() {
        var a = Approval(id: "apr_1", person: "james", machine: "studio", askedBy: "james", command: "/spawn ux2 loupe studio ~/agents/ux2",
                         summary: "Set up @ux2 from loupe 0.3.0 on studio: install opendesign",
                         routes: [.init(method: "POST", path: "/v1/workspaces/ws_1/extensions/opendesign/install")], limit: 1,
                         requestSHA256: "297d059036cfe17196f520e74f1df83acbf9deec0e3f007425bd91c99ce94ddf", state: "pending",
                         createdAt: "2026-10-18T12:42:28.839Z", expiresAt: "2026-10-19T12:42:28.839Z")
        a.kind = "setup"
        a.setup = .init(profile: "loupe", version: "0.3.0", agent: "ux2", machine: "studio",
                        needs: [.init(id: "opendesign", kind: "node", required: true, state: "missing", why: "Makes the designs.",
                                      version: ">=0.1,<1", action: "install", name: "Open Design"),
                                .init(id: "karpathy", kind: "node", required: false, state: "not_in_catalogue", version: ">=0.3",
                                      action: "add")],
                        rules: ["Bash(xcodebuild:*)"], capabilities: [])
        XCTAssertTrue(a.matchesCard, a.card.text)
    }

    /// Through the generated client, as core serves it: depcore's sample from ap4/core's test run decodes to a setup
    /// card whose hash matches, so it can be approved.
    func testCoresSampleThroughTheClient() async throws {
        let sample = #"{"id": "apr_1", "person": "james", "machine": "studio", "asked_by": "james", "command": "/spawn ux2 loupe studio ~/agents/ux2", "summary": "Set up @ux2 from loupe 0.3.0 on studio: install opendesign", "routes": [{"method": "POST", "path": "/v1/workspaces/ws_1/extensions/opendesign/install"}], "limit": 1, "request_sha256": "297d059036cfe17196f520e74f1df83acbf9deec0e3f007425bd91c99ce94ddf", "state": "pending", "created_at": "2026-10-18T12:42:28.839Z", "expires_at": "2026-10-19T12:42:28.839Z", "approved_at": null, "ends_at": null, "decided_by_device": null, "calls": [], "kind": "setup", "setup": {"profile": "loupe", "version": "0.3.0", "agent": "ux2", "machine": "studio", "needs": [{"id": "opendesign", "kind": "node", "required": true, "why": "Makes the designs.", "version": ">=0.1,<1", "state": "missing", "action": "install", "name": "Open Design"}, {"id": "karpathy", "kind": "node", "required": false, "version": ">=0.3", "state": "not_in_catalogue", "action": "add"}], "rules": ["Bash(xcodebuild:*)"], "capabilities": []}}"#
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_setup_sample")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/approvals/apr_1") { return (200, Data(sample.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let a = try await BoardV1(api).approval("apr_1", in: "ws_1")
        XCTAssertTrue(a.isSetup)
        XCTAssertEqual(a.setup?.needs.map(\.id), ["opendesign", "karpathy"])
        XCTAssertEqual(a.setup?.needs.first?.required, true)
        XCTAssertTrue(a.matchesCard, a.card.text)
        // a command's card, from a core before setup cards: kind command, no setup
        var fields = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(sample.utf8)) as? [String: Any])
        fields["kind"] = nil
        fields["setup"] = nil
        let older = try JSONSerialization.data(withJSONObject: fields)
        BoardV1.answer(api, with: StubTransport { _, _, _ in (200, older) })
        let plain = try await BoardV1(api).approval("apr_1", in: "ws_1")
        XCTAssertEqual(plain.kind, "command")
        XCTAssertNil(plain.setup)
    }

    /// The spawn card while its setup card waits: `status: setup`, and whose devices decide.
    func testTheSpawnCardWaitsOnItsSetup() throws {
        let json = #"{"handle": "ux2", "type": "loupe", "machine": "studio", "status": "setup", "by": "loupe", "note": "Waiting for its setup card.", "setup": {"approvals": ["apr_1"], "for": ["@james"]}}"#
        let info = try JSONDecoder().decode(SpawnInfo.self, from: Data(json.utf8))
        XCTAssertEqual(info.setup?.approvals, ["apr_1"])
        XCTAssertEqual(info.setupWaiting, "Waiting on @james")
        let bare = try JSONDecoder().decode(SpawnInfo.self, from: Data(#"{"handle": "ux2", "status": "spawning"}"#.utf8))
        XCTAssertNil(bare.setup)
        XCTAssertEqual(bare.setupWaiting, "Waiting for its setup")
    }

    /// A day to decide, said in hours.
    func testADaysClock() {
        XCTAssertEqual(ApprovalCard.clock(86_399), "23:59:59")
        XCTAssertEqual(ApprovalCard.clock(599), "9:59")
    }
}
