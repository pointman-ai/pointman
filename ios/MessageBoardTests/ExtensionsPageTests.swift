import ImageIO
import SwiftUI
import UniformTypeIdentifiers
import XCTest
@testable import MessageBoard

/// The extensions manager as VS Code's (EXT-89; James, channel 9921 [21896]: "without searching I think it should only
/// display what you currently have installed, then you search for more"): with nothing searched, only what's installed,
/// each with its card's icon (its monogram where there's none), version, machines and update, and no marketplace list
/// asked for; words, a filter or Browse give the marketplace's results in its place; clearing the search brings the
/// installed list back. Installed ones' cards come from their publishers', matched by id. Shared with the Mac.
@MainActor
final class ExtensionsPageTests: XCTestCase {
    override func setUp() async throws {
        ExtensionsPageIndex.reset()
        URLProtocol.registerClass(ExtensionsPageIndex.self)
    }

    override func tearDown() async throws {
        URLProtocol.unregisterClass(ExtensionsPageIndex.self)
        ExtensionsProbe.on = false
        ExtensionsProbe.seen = nil
        HarnessBadgeCatalogue.shared = HarnessBadgeCatalogue()
        HarnessBadgeImages.shared = HarnessBadgeImages()
    }

    // MARK: harness avatar badges (MB-706, MB-742)

    /// The chain a post's face follows (MB-742), from core's answer to the logo's bytes, with a stand-in marketplace:
    /// the author's harness from its member in `linked` → the workspace's harness extension → its publisher's card → the
    /// card's icon → the image.
    func testHarnessBadgeChainFromAPostsAuthorToItsLogo() async throws {
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Typed.linked(members: [
            Typed.james, Typed.member(5, "patchgpt").merging(["harness": ["id": "codex"]]) { $1 }]))))
        let post = try BoardV1.decode(Components.Schemas.Post.self, from: Typed.json(Typed.post(901, author: 5)))
        let author = try XCTUnwrap(V1Models.messages([post], activity: nil, linked: linked).first?.author)
        let harness = try XCTUnwrap(HarnessBadge.harness(author), "core's harness is the author's harness")
        XCTAssertEqual(harness, "codex")

        let model = try await workspaceModel()
        XCTAssertEqual(model.extensions?.first { $0.id == harness }?.kind, "harness")
        let catalogue = HarnessBadgeCatalogue(cards: MarketplaceStore(client: ExtensionsPageIndex.client))
        await catalogue.load(model)
        XCTAssertTrue(ExtensionsPageIndex.publishers().contains("/v1/marketplace/publishers/pointman-ai"), "the harnesses' publisher is asked")
        let url = try XCTUnwrap(HarnessBadge.url(catalogue.icon(for: harness, in: model.extensions)))
        XCTAssertEqual(url.path, "/v1/marketplace/icons/pointman-ai/codex.png")

        let fetched = await Self.standInImages().data(url)
        let data = try XCTUnwrap(fetched)
        XCTAssertNotNil(UIImage(data: data), "the logo decodes")
    }

    /// On screen, an agent's face with a harness asks for its catalogue and then its logo by itself (MB-742: the logo's
    /// task sat on a Group that was empty until the logo loaded, and SwiftUI never runs a task on an empty Group, so no
    /// face ever asked and every agent kept the star).
    func testAnAgentsFaceOnScreenLoadsItsHarnessesLogo() async throws {
        let version = UUID().uuidString        // a logo no other test has drawn (HarnessBadge keeps those drawn)
        HarnessBadgeCatalogue.shared = HarnessBadgeCatalogue(cards: Self.harnessesMarketplace(["codex"], version: version))
        HarnessBadgeImages.shared = Self.standInImages()
        let model = try await workspaceModel()
        ExtensionsPageIndex.reset()
        let agent = Member(id: 5, handle: "patchgpt", name: "PatchGPT", kind: "agent", description: nil, lastSeen: nil, wake: nil,
                           harness: "codex")
        let shown = try host(Avatar(member: agent, size: 36), model: model, size: CGSize(width: 60, height: 60))
        defer { shown.close() }
        let logo = "/v1/marketplace/icons/pointman-ai/codex.png?v=\(version)"
        try await waitFor({ ExtensionsPageIndex.lock.withLock { ExtensionsPageIndex.asked.contains(logo) } }, seconds: 10)

        // and once it has it, the logo stays: never the star
        let star = StarSeen()
        let badge = try host(HarnessBadge(harness: "codex", size: 36) { star.view }, model: model, size: CGSize(width: 60, height: 60))
        defer { badge.close() }
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertFalse(star.seen, "a logo that loads takes the star's place for good")
    }

    /// A logo that can't be had shows the star, not an empty circle for good (loupe, channel 649 [28183]): a harness the
    /// marketplace has no card for, and a card whose logo isn't there (404).
    func testAFaceWhoseLogoCantBeHadShowsTheStar() async throws {
        let model = try await workspaceModel()
        for (cards, why) in [(Self.harnessesMarketplace([]), "no card"), (Self.harnessesMarketplace(["codex"], type: "gif"), "the logo 404s")] {
            HarnessBadgeCatalogue.shared = HarnessBadgeCatalogue(cards: cards)
            HarnessBadgeImages.shared = Self.standInImages()
            let star = StarSeen()
            let shown = try host(HarnessBadge(harness: "codex", size: 36) { star.view }, model: model, size: CGSize(width: 60, height: 60))
            try await waitFor({ star.seen }, seconds: 10)
            XCTAssertTrue(star.seen, why)
            shown.close()
        }
    }

    /// The badge's star, saying when it's drawn.
    @MainActor private final class StarSeen {
        var seen = false
        var view: some View { Color.red.frame(width: 8, height: 8).onAppear { self.seen = true } }
    }

    // MARK: renders (TEST_RUNNER_CLIENTLOGO_RENDER_DIR=<dir>, and TEST_RUNNER_CLIENTLOGO_ICONS_DIR=<dir> with the
    // marketplace's own <harness>.png for real logos): a channel's posts by agents on Claude, Codex and OpenCode, one on
    // no harness, and a person, by day and by night

    func testRenderAChannelOfAgentsOnTheirHarnesses() async throws {
        guard let dir = ProcessInfo.processInfo.environment["CLIENTLOGO_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("CLIENTLOGO_RENDER_DIR not set")
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (look, style) in [("light", UIUserInterfaceStyle.light), ("dark", .dark)] {
            HarnessBadgeCatalogue.shared = HarnessBadgeCatalogue(cards: Self.harnessesMarketplace(["claude", "codex", "opencode"]))
            HarnessBadgeImages.shared = Self.standInImages()
            let model = try Self.renderModel()
            let kept = try XCTUnwrap(UserDefaults(suiteName: "touch-clientlogo"))
            kept.removePersistentDomain(forName: "touch-clientlogo")
            let tiles = TouchTiles(defaults: kept, key: "tiles")
            tiles.connect(model)
            model.tab = .board
            model.paths[.board] = [.channel(649)]
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(3))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
            let url = dir.appendingPathComponent("\(device)-clientlogo-thread-\(look).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    /// Channel 649 with posts by James, @loupe (Claude), @patchgpt (Codex), @opencoder (OpenCode) and @scene (no harness),
    /// the workspace's three harnesses installed; no core.
    private static func renderModel() throws -> AppModel {
        let model = AppModel()
        let now = Date().timeIntervalSince1970
        func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
            try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let james: [String: Any] = ["id": 9, "handle": "james", "name": "James", "kind": "human"]
        func agent(_ id: Int, _ handle: String, _ name: String, _ harness: String?) -> [String: Any] {
            var a: [String: Any] = ["id": id, "handle": handle, "name": name, "kind": "agent"]
            if let harness { a["harness"] = harness }
            return a
        }
        let loupe = agent(4, "loupe", "Loupe", "claude"), patch = agent(5, "patchgpt", "PatchGPT", "codex")
        let open = agent(6, "opencoder", "OpenCoder", "opencode"), scene = agent(7, "scene", "Scene", nil)
        model.me = try decode(Member.self, james)
        model.members = try [james, loupe, patch, open, scene].map { try decode(Member.self, $0) }
        Directory.shared.learn(members: model.members)
        model.extensions = try Typed.extensions("""
        {"extensions": [
          {"id": "claude", "name": "Claude Code", "version": "0.3.1", "source": {"repo": "pointman-ai/pointman-claude"}, "kind": "KIND_HARNESS", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "state": "installed"}]},
          {"id": "codex", "name": "Codex CLI", "version": "0.2.1", "source": {"repo": "pointman-ai/pointman-codex"}, "kind": "KIND_HARNESS", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "state": "installed"}]},
          {"id": "opencode", "name": "OpenCode", "version": "0.1.1", "source": {"repo": "pointman-ai/pointman-opencode"}, "kind": "KIND_HARNESS", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "state": "installed"}]}]}
        """)
        model.channels = [Channel(id: 649, kind: "channel", title: "UI/UX", createdAt: 1, lastPostAt: 1, joined: true)]
        func post(_ id: Int, _ who: [String: Any], _ body: String, ago: Double) throws -> Message {
            let m: [String: Any] = ["id": id, "channel_id": 649, "author": who, "body": body, "kind": "message", "meta": [:],
                                    "created_at": now - ago, "deleted": false, "attachments": [], "attachment_count": 0,
                                    "reactions": [], "mentions": []]
            return try decode(Message.self, m)
        }
        model.channelCache[649] = ChannelDetail(channel: model.channels[0], posts: [
            try post(28150, james, "i want the client logos appearing on agent profile images, in place of the current star icon", ago: 7200),
            try post(28157, loupe, "On it: each agent's client logo takes the star's place.", ago: 3600),
            try post(28160, patch, "Codex here: my face should show Codex's mark.", ago: 1800),
            try post(28161, open, "And OpenCode's on mine.", ago: 900),
            try post(28162, scene, "No client on me, so I keep the star.", ago: 60),
        ])
        return model
    }

    /// A marketplace whose pointman-ai publisher has `harnesses`' cards, each icon at the stand-in index (`version`: a
    /// logo URL of its own).
    /// (`type`: the icon's; the stand-in index answers 404 for any but png)
    private static func harnessesMarketplace(_ harnesses: [String], version: String = UUID().uuidString,
                                           type: String = "png") -> MarketplaceStore {
        let cards = harnesses.map { id -> [String: Any] in
            ["id": id, "publisher": "pointman-ai", "name": id, "repo": "pointman-ai/pointman-\(id)", "kind": "harness", "kinds": ["harness"],
             "icon": "\(ExtensionsPageIndex.base.absoluteString)/v1/marketplace/icons/pointman-ai/\(id).\(type)?v=\(version)"]
        }
        let body = Typed.json(["publisher": "pointman-ai", "extensions": cards])
        return MarketplaceStore(client: Marketplace.Client(base: ExtensionsPageIndex.base) { request in
            (body, HTTPURLResponse(url: request.url ?? ExtensionsPageIndex.base, statusCode: 200, httpVersion: nil, headerFields: nil)!)
        })
    }

    /// The logos' cache, fetching from the stand-in index.
    private static func standInImages() -> HarnessBadgeImages {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ExtensionsPageIndex.self]
        return HarnessBadgeImages(session: URLSession(configuration: config))
    }

    // MARK: panes' icons (EXT-272)

    private static let sheep = ExtensionLinks.Rule(ext: "spacesheep", name: "Spacesheep", kind: "page",
                                                   match: "https://spacesheep.dev/@{owner}/{space}", show: ["title"])

    func testAPanesExtensionIsItsOwnOrItsPagesService() {
        for (url, ext) in [("https://github.com/pointman-ai/pointman/pull/9", "github"), ("https://www.github.com/", "github"),
                           ("https://spacesheep.dev/settings", "spacesheep"), ("https://notgithub.com/a", nil),
                           ("https://github.com.example.com/", nil), ("https://example.com/github.com", nil)] {
            XCTAssertEqual(ExtensionLinks.ext(on: url, rules: [Self.sheep]), ext, url)
        }
        XCTAssertEqual(PanelContent(kind: .pane, pane: .ext("github", open: "pr", target: .object([:]))).ext, "github")
        XCTAssertEqual(PanelContent(kind: .page, url: "https://github.com/pointman-ai").ext, "github")
        for own in [PanelContent.channel(1), .list(.inbox), .project("MB"), PanelContent(kind: .pane, pane: .channel(nil))] {
            XCTAssertNil(own.ext, own.label)
        }
    }

    /// The logo of an installed extension, by its card; none for a harness of that id, or one that isn't installed.
    /// With CLIENTLOGO_RENDER_DIR (and CLIENTLOGO_ICONS_DIR for real logos), the edge, its list and the phone's pills too.
    func testAPanesIconIsItsExtensionsLogo() async throws {
        let ids = ["github", "spacesheep", "screen", "browser"]
        HarnessBadgeCatalogue.shared = HarnessBadgeCatalogue(cards: Self.harnessesMarketplace(ids + ["claude", "linear"]))
        HarnessBadgeImages.shared = Self.standInImages()
        let model = try Self.renderModel()
        model.extensions = (model.extensions ?? []) + (try Typed.extensions("{\"extensions\": [" + ids.map {
            """
            {"id": "\($0)", "name": "\($0)", "version": "0.3.1", "source": {"repo": "pointman-ai/pointman-\($0)"}, "kind": "KIND_EXTENSION", "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "state": "installed"}]}
            """
        }.joined(separator: ",") + "]}"))
        for id in ids + ["claude", "linear"] { await HarnessBadgeCatalogue.shared.loadLogo(id, model) }
        XCTAssertEqual(Set(HarnessBadgeCatalogue.shared.logos.keys), Set(ids))

        guard let dir = ProcessInfo.processInfo.environment["CLIENTLOGO_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else { return }
        let rules = ExtensionLinks.rules
        ExtensionLinks.rules = [Self.sheep]
        defer { ExtensionLinks.rules = rules; UserDefaults.standard.removeObject(forKey: RailState.key) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let kept = try XCTUnwrap(UserDefaults(suiteName: "touch-panelogo"))
        kept.removePersistentDomain(forName: "touch-panelogo")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.connect(model)
        tiles.set(tiles.tree.leaves[0].id, content: PanelContent(kind: .page, url: "https://spacesheep.dev/@james/plan"))
        for id in ["github", "screen", "browser"] { tiles.newPane(PanelContent(kind: .pane, pane: .ext(id, open: "live", target: .object([:])))) }
        tiles.newPane(.list(.inbox))
        let all = tiles.tree.leaves.map(\.id)
        var rail = RailState()
        rail.reconcile(all)
        rail.pick(all[0], focused: nil)
        rail.below(all[1])
        tiles.focus(all[0])
        for (look, style) in [("light", UIUserInterfaceStyle.light), ("dark", .dark)] {
            let views: [(String, CGSize?, AnyView)] = [
                ("edge", CGSize(width: 951, height: 669), AnyView(NavigationStack { OneRailView(state: rail) })),
                ("list", CGSize(width: 340, height: 420), AnyView(OpenPanes(rail: .constant(rail)))),
                ("app", nil, AnyView(MainTabs()))]
            for (name, size, view) in views {
                let window = UIWindow(windowScene: scene)
                if let size { window.frame = CGRect(origin: .zero, size: size) }
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: view.environment(model).environment(tiles))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                try XCTUnwrap(image.pngData()).write(to: dir.appendingPathComponent("panelogo-\(name)-\(look).png"))
            }
        }
    }

    func testHarnessBadgesUseExtensionIdsOnlyForAgents() {
        for harness in ["claude", "codex", "gemini", "grok", "zcode", "custom-harness"] {
            func member(_ kind: String) -> Member {
                Member(id: 12, handle: "helper", name: "Helper", kind: kind, description: nil,
                       lastSeen: nil, wake: nil, harness: harness)
            }
            XCTAssertEqual(HarnessBadge.harness(member("agent")), harness)
            XCTAssertNil(HarnessBadge.harness(member("person")))
            XCTAssertNil(HarnessBadge.harness(member("robot")))
        }
        XCTAssertNil(HarnessBadge.harness(nil))
        let missing = Member(id: 12, handle: "helper", name: "Helper", kind: "agent", description: nil,
                             lastSeen: nil, wake: nil)
        XCTAssertNil(HarnessBadge.harness(missing))
    }

    func testHarnessBadgeURLsKeepTheCatalogueContentVersion() {
        let icon = "https://example.com/icon.png?v=blob-sha"
        XCTAssertEqual(HarnessBadge.url(icon)?.absoluteString, icon)
        for invalid in ["", "/icon.png", "file:///icon.png", "data:image/png;base64,eA==", "https:"] {
            XCTAssertNil(HarnessBadge.url(invalid))
        }
    }

    func testHarnessBadgeUsesTheInstalledHarnessesMarketplaceIcon() async throws {
        let model = try await workspaceModel()
        let store = MarketplaceStore(client: ExtensionsPageIndex.client)
        let catalogue = HarnessBadgeCatalogue(cards: store)
        await catalogue.load(model)
        XCTAssertEqual(catalogue.icon(for: "codex", in: model.extensions),
                       ExtensionsPageIndex.base.absoluteString + "/v1/marketplace/icons/pointman-ai/codex.png")
        XCTAssertNil(catalogue.icon(for: "missing", in: model.extensions))
        // An MCP server with the same id must never acquire a harness's mark.
        let server = BoardV1.Extension(id: "codex", name: "Server", version: "", kind: "mcp")
        XCTAssertNil(catalogue.icon(for: "codex", in: [server]))
    }

    func testHarnessBadgeCacheCoalescesFacesAndSeparatesVersions() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ExtensionsPageIndex.self]
        let cache = HarnessBadgeImages(session: URLSession(configuration: config))
        let first = ExtensionsPageIndex.base.appendingPathComponent("badge.png").appending(queryItems: [.init(name: "v", value: "one")])
        let next = ExtensionsPageIndex.base.appendingPathComponent("badge.png").appending(queryItems: [.init(name: "v", value: "two")])
        async let a = cache.data(first)
        async let b = cache.data(first)
        let (one, two) = await (a, b)
        XCTAssertFalse(try XCTUnwrap(one).isEmpty)
        XCTAssertEqual(one, two)
        // counted before the next ask: NSCache may let the bytes go at any time (it does under memory pressure, as on a
        // test machine mid-build), and then the next ask fetches them again, rightly
        XCTAssertEqual(ExtensionsPageIndex.lock.withLock { ExtensionsPageIndex.asked.filter { $0 == "/badge.png?v=one" }.count }, 1,
                       "two faces at once: one fetch")
        let again = await cache.data(first)
        XCTAssertEqual(again, one)
        let changed = await cache.data(next)
        XCTAssertNotNil(changed)
        XCTAssertEqual(ExtensionsPageIndex.lock.withLock { ExtensionsPageIndex.asked.filter { $0 == "/badge.png?v=two" }.count }, 1)
        let missing = ExtensionsPageIndex.base.appendingPathComponent("absent")
        let failed = await cache.data(missing)
        XCTAssertNil(failed)
    }

    // MARK: the store

    /// Nothing searched: no list, and nothing asked of the index. Words, a filter or Browse each ask; clearing forgets
    /// what was found and asks nothing.
    func testWithNothingSearchedTheIndexIsntAsked() async throws {
        let store = MarketplaceStore(client: ExtensionsPageIndex.client)
        XCTAssertFalse(store.isSearching)
        store.search()
        store.refresh()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(ExtensionsPageIndex.lists(), [], "the installed list: no marketplace list")
        XCTAssertNil(store.answered)

        store.query.q = "pane"
        XCTAssertTrue(store.isSearching)
        store.search()
        try await waitFor { store.answered != nil }
        XCTAssertEqual(store.cards.map(\.id), ["cam", "rota", "screen", "kanji"])

        store.clear()
        XCTAssertFalse(store.isSearching)
        XCTAssertEqual(store.query, Marketplace.Query())
        XCTAssertTrue(store.cards.isEmpty, "the next search doesn't show these first")
        XCTAssertNil(store.answered)

        store.browse()
        XCTAssertTrue(store.isSearching)
        try await waitFor { store.answered == Marketplace.Query() }
        XCTAssertEqual(store.cards.count, ExtensionsPageIndex.cards.count, "Browse: every card, no words")

        store.clear()
        store.query.tiers = [.community]
        XCTAssertTrue(store.isSearching, "a filter asks for the marketplace")
        store.search()
        try await waitFor { store.answered?.tiers == [.community] }
        XCTAssertEqual(store.cards.map(\.id), ["kanji", "pomodoro"])
        store.query.tiers = []
        store.query.kind = "harness"
        XCTAssertTrue(store.isSearching)
        store.query.kind = nil
        XCTAssertFalse(store.isSearching)

        XCTAssertEqual(ExtensionsPageIndex.lists(), ["/v1/marketplace/extensions?q=pane", "/v1/marketplace/extensions",
                                                     "/v1/marketplace/extensions?tier=community"])
    }

    /// Installed ones' cards come from their publishers', once each until a refresh: by id, a harness's too, never an MCP
    /// server made here that shares a card's id; one the index has no icon for draws its monogram.
    func testInstalledOnesCardsComeFromTheirPublishers() async throws {
        let list = try Typed.extensions(Self.workspace)
        let store = MarketplaceStore(client: ExtensionsPageIndex.client)
        await store.loadOwned(list)
        XCTAssertEqual(ExtensionsPageIndex.publishers().sorted(), ["/v1/marketplace/publishers/lumen-dev",
                                                                   "/v1/marketplace/publishers/pointman-ai"])
        func named(_ id: String) throws -> BoardV1.Extension { try XCTUnwrap(list.first { $0.id == id }) }
        XCTAssertEqual(store.card(for: try named("cam"))?.icon, "https://extpage.invalid/v1/marketplace/icons/pointman-ai/cam.png")
        XCTAssertEqual(store.card(for: try named("darksky"))?.path, "lumen-dev/darksky")
        XCTAssertEqual(store.card(for: try named("codex"))?.kind, "harness", "a harness's card, by id")
        XCTAssertNil(store.card(for: try named("linear")), "an MCP server made here isn't the marketplace's Linear")
        let resolve = try XCTUnwrap(store.card(for: try named("resolve")))
        XCTAssertNil(resolve.icon, "the index has none: its monogram")
        XCTAssertEqual(Marketplace.monogram(try named("resolve").name, id: "resolve"), "DR")
        XCTAssertEqual(Marketplace.monogram("linear", id: "linear"), "L")
        let rota = try XCTUnwrap(store.card(for: try named("rota")))
        XCTAssertEqual(Marketplace.standing(rota, in: list), .update(from: "0.12.0", to: "0.13.0"), "an update waits")
        XCTAssertEqual(store.card("pointman-ai/rota")?.version, "0.13.0", "U on an installed row finds its card")

        await store.loadOwned(list)
        XCTAssertEqual(ExtensionsPageIndex.publishers().count, 2, "asked once each")
        store.refresh()
        await store.loadOwned(list)
        XCTAssertEqual(ExtensionsPageIndex.publishers().count, 4, "a refresh asks again")
        XCTAssertEqual(ExtensionsPageIndex.lists(), [], "and no marketplace list, nothing searched")

        XCTAssertEqual(list.compactMap(Marketplace.publisher(of:)).sorted(),
                       ["jdoe", "lumen-dev", "pointman-ai", "pointman-ai", "pointman-ai", "pointman-ai"], "none for the MCP server")
    }

    // MARK: the page

    /// On screen: the installed list (no marketplace list asked), each row's icon; typing gives the results in its place,
    /// each Installed, Update or Install; clearing brings the installed list back; Browse lists the marketplace.
    func testTheListIsWhatsInstalledUntilYouSearch() async throws {
        let model = try await workspaceModel()
        let store = MarketplaceStore(client: ExtensionsPageIndex.client)
        ExtensionsProbe.on = true
        let shown = try host(ExtensionsManager(focusWhen: false, store: store), model: model, size: CGSize(width: 420, height: 760))
        defer { shown.close() }
        func seen() -> ExtensionsProbe.Seen? { ExtensionsProbe.seen }

        // as Settings orders them: by name, capitals first
        let installed = ["installed:cam", "installed:codex", "installed:resolve", "installed:darksky", "installed:rota", "installed:linear"]
        // each its card's icon, once its publisher's cards come (wide, the page beside has Camera's sooner)
        let icons = ["cam": "https://extpage.invalid/v1/marketplace/icons/pointman-ai/cam.png",
                     "darksky": "https://extpage.invalid/v1/marketplace/icons/lumen-dev/darksky.png",
                     "resolve": "", "rota": "https://extpage.invalid/v1/marketplace/icons/pointman-ai/rota.png",
                     "codex": "https://extpage.invalid/v1/marketplace/icons/pointman-ai/codex.png", "linear": ""]
        try await waitFor({ seen()?.rows == installed && seen()?.icons == icons }, seconds: 5)
        XCTAssertEqual(seen()?.searching, false)
        XCTAssertEqual(seen()?.icons, icons)
        XCTAssertEqual(ExtensionsPageIndex.lists(), [], "nothing searched: no marketplace list")

        store.query.q = "pane"
        try await waitFor({ seen()?.rows.first == "market:pointman-ai/cam" }, seconds: 5)
        XCTAssertEqual(seen()?.rows, ["market:pointman-ai/cam", "market:pointman-ai/rota", "market:pointman-ai/screen", "market:kat-codes/kanji"],
                       "the results in the list's place, not under it")
        XCTAssertEqual(seen()?.searching, true)
        let states = store.cards.map { Marketplace.standing($0, in: model.extensions) }
        XCTAssertEqual(states, [.installed("0.2.0"), .update(from: "0.12.0", to: "0.13.0"), .available, .available])

        store.clear()
        try await waitFor({ seen()?.rows == installed }, seconds: 3)
        XCTAssertEqual(seen()?.searching, false)

        store.browse()
        try await waitFor({ seen()?.rows.count == ExtensionsPageIndex.cards.count }, seconds: 5)
        XCTAssertEqual(seen()?.browsing, true)
        XCTAssertEqual(ExtensionsPageIndex.lists().last, "/v1/marketplace/extensions", "Browse: no words")
        store.clear()
        try await waitFor({ seen()?.rows == installed }, seconds: 3)
    }

    // MARK: renders

    /// The installed list and a search, by day and by night, on this device (iPhone, iPad or the Mac, wide: a page beside
    /// the list), as PNGs in MARKET_PROOF_DIR (TEST_RUNNER_MARKET_PROOF_DIR on iOS). Skipped without it.
    func testRenderTheInstalledListAndASearch() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MARKET_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("MARKET_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = try await workspaceModel()
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone", size = CGSize.zero     // the screen's
        for dark in [false, true] {
            for search in ["", "pane"] {
                let store = MarketplaceStore(client: Marketplace.Client(base: ExtensionsPageIndex.base))
                store.query.q = search
                let view = NavigationStack {
                    ExtensionsManager(focusWhen: false, store: store).navigationTitle("Extensions")
                        .navigationBarTitleDisplayMode(.inline)
                }
                let shown = try host(view, model: model, size: size, dark: dark)
                try await Task.sleep(for: .seconds(4))                     // the list, the cards, a page and the icons
                let name = "\(device)-extpage-\(search.isEmpty ? "installed" : "search")-\(dark ? "night" : "day").png"
                try shown.png().write(to: dir.appendingPathComponent(name))
                print("render:", dir.appendingPathComponent(name).path)
                shown.close()
            }
        }
    }

    // MARK: the workspace

    /// Camera and Rota on both machines (Rota a release behind on one), Dark Sky from another publisher, DaVinci Resolve
    /// (no icon in the index), Codex CLI (a harness), an MCP server named like the marketplace's Linear, and Pomodoro only
    /// in the catalogue (not installed).
    static let workspace = """
    {"extensions": [
      {"id": "cam", "name": "Camera", "version": "0.2.0", "source": {"repo": "pointman-ai/pointman-cam"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "version": "0.2.0", "state": "running"}, {"node": {"id": "nixos"}, "machine": {"name": "nixos"}, "via": "VIA_STREAM", "version": "0.2.0", "state": "running"}]},
      {"id": "rota", "name": "Rota", "version": "0.13.0", "source": {"repo": "pointman-ai/pointman-rota"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "version": "0.12.0", "state": "running"}, {"node": {"id": "nixos"}, "machine": {"name": "nixos"}, "via": "VIA_STREAM", "version": "0.13.0", "state": "running"}]},
      {"id": "darksky", "name": "Dark Sky", "version": "1.2.0", "source": {"repo": "lumen-dev/pointman-darksky"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "version": "1.2.0", "state": "running"}]},
      {"id": "resolve", "name": "DaVinci Resolve", "version": "0.10.0", "source": {"repo": "pointman-ai/pointman-resolve"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac-m4"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "version": "0.10.0", "state": "running"}]},
      {"id": "codex", "name": "Codex CLI", "version": "0.2.0", "kind": "KIND_HARNESS", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "nixos"}, "machine": {"name": "nixos"}, "via": "VIA_STREAM", "version": "0.2.0", "state": "installed"}]},
      {"id": "linear", "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "mcpServer": {"name": {"id": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}},
      {"id": "pomodoro", "name": "Pomodoro", "version": "0.3.0", "source": {"repo": "jdoe/pointman-pomodoro"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"}]}
    """

    /// A model whose core answers the workspace above, its two machines online.
    private func workspaceModel() async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_extpage_\(UUID().uuidString)")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/extensions") { return (200, Data(Self.workspace.utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true)]
        await model.refreshExtensions()
        XCTAssertEqual(model.extensions?.count, 7)
        return model
    }

    // MARK: helpers

    /// A view on screen in a window of its own, by day or by night, until `close()`.
    private struct Shown {
        let window: UIWindow
        func png() throws -> Data {
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            return try XCTUnwrap(image.pngData())
        }
        func close() { window.isHidden = true }
    }

    /// By day or by night in Pointman's own Day and Night themes, whatever look this device keeps (the Mac's tests run
    /// in an app with its person's settings).
    private func host(_ view: some View, model: AppModel, size: CGSize, dark: Bool = false) throws -> Shown {
        let theme = try XCTUnwrap(ThemeRegistry.shared.theme(dark ? LookDefaults.night : LookDefaults.day))
        let root = view.environment(model).lookPalette(theme).environment(\.colorScheme, theme.scheme)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = dark ? .dark : .light
        window.rootViewController = UIHostingController(rootView: root)
        window.makeKeyAndVisible()
        return Shown(window: window)
    }

    private func waitFor(_ ok: @escaping () -> Bool, seconds: Double = 3) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !ok() {
            guard Date() < end else { return XCTFail("timed out") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}

/// The stand-in index, in this process (URLSession's protocols, so AsyncImage's icons load too) at
/// https://extpage.invalid: its cards searched by words in the id, name and summary, by tier and kind; publishers'
/// cards; a page; and a square of colour for each icon. Every request it's asked, kept.
final class ExtensionsPageIndex: URLProtocol {
    static let base = URL(string: "https://extpage.invalid")!
    static var client: Marketplace.Client { Marketplace.Client(base: base) }
    nonisolated(unsafe) static var asked: [String] = []
    static let lock = NSLock()

    static func reset() { lock.withLock { asked = [] } }
    /// the lists asked for, path and query
    static func lists() -> [String] { lock.withLock { asked.filter { $0.hasPrefix("/v1/marketplace/extensions") && $0.split(separator: "/").count == 3 } } }
    static func publishers() -> [String] { lock.withLock { asked.filter { $0.hasPrefix("/v1/marketplace/publishers/") } } }

    /// (publisher, id, name, version, tier, kind, icon?, summary)
    static let cards: [[String: Any]] = [
        card("pointman-ai", "cam", "Camera", "0.2.0", "official", "process", true, "Stills, clips and a live pane from any camera this machine can see."),
        card("pointman-ai", "rota", "Rota", "0.13.0", "official", "process", true, "Claude accounts taken in turns, with a pane of who's resting."),
        card("pointman-ai", "resolve", "DaVinci Resolve", "0.10.0", "official", "process", false, "Edits in Resolve's timeline, planned and undoable."),
        card("pointman-ai", "screen", "Screen", "0.4.0", "official", "process", true, "Screenshots and a live pane of this machine's screen."),
        card("pointman-ai", "codex", "Codex CLI", "0.2.0", "official", "harness", true, "OpenAI's coding agent, for agents to run on."),
        card("pointman-ai", "linear", "Linear", "0.5.0", "official", "process", true, "Linear's issues as boards, and their links as pills."),
        card("lumen-dev", "darksky", "Dark Sky", "1.2.0", "verified", "process", true, "Tonight's sky where your machines are."),
        card("kat-codes", "kanji", "Kanji", "0.1.1", "community", "process", true, "A kanji a day, in a pane by your channel."),
        card("jdoe", "pomodoro", "Pomodoro", "0.3.0", "community", "process", false, "Work in 25 minutes, then rest."),
    ]

    private static func card(_ publisher: String, _ id: String, _ name: String, _ version: String, _ tier: String, _ kind: String,
                             _ icon: Bool, _ summary: String) -> [String: Any] {
        ["id": id, "publisher": publisher, "name": name, "repo": "\(publisher)/pointman-\(id)", "summary": summary, "version": version,
         "tier": tier, "kind": kind, "kinds": [kind], "platforms": ["macos-arm64", "linux-x86_64"], "stars": id.count,
         "icon": icon ? "\(base.absoluteString)/v1/marketplace/icons/\(publisher)/\(id).png" : NSNull(),
         "publisher_name": publisher == "pointman-ai" ? "Pointman" : publisher, "updated_at": "2026-10-20T06:20:00Z",
         "install": "pointman add \(publisher)/pointman-\(id)"]
    }

    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == base.host }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        Self.lock.withLock { Self.asked.append(url.path + (url.query.map { "?" + $0 } ?? "")) }
        let parts = url.path.split(separator: "/").map(String.init)
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        func value(_ name: String) -> String { items.first { $0.name == name }?.value ?? "" }
        var status = 404, data = Data(#"{"message": "No such extension."}"#.utf8), type = "application/json"
        func json(_ object: Any) { (status, data) = (200, (try? JSONSerialization.data(withJSONObject: object)) ?? Data()) }
        if url.path.hasSuffix(".png") {
            // the marketplace's own logo, for renders, when CLIENTLOGO_ICONS_DIR has it; else a square of colour
            let real = ProcessInfo.processInfo.environment["CLIENTLOGO_ICONS_DIR"]
                .flatMap { try? Data(contentsOf: URL(fileURLWithPath: $0).appendingPathComponent(url.lastPathComponent)) }
            (status, data, type) = (200, real ?? Self.square(url.path), "image/png")
        } else if parts == ["v1", "marketplace", "extensions"] {
            let words = value("q").lowercased(), tiers = Set(value("tier").split(separator: ",").map(String.init)), kind = value("kind")
            json(["items": Self.cards.filter { c in
                (words.isEmpty || "\(c["id"]!) \(c["name"]!) \(c["summary"]!)".lowercased().contains(words))
                    && (tiers.isEmpty || tiers.contains(c["tier"] as! String)) && (kind.isEmpty || c["kind"] as! String == kind)
            }, "next": NSNull()])
        } else if parts.count == 4, parts[2] == "publishers" {
            json(["publisher": parts[3], "extensions": Self.cards.filter { $0["publisher"] as? String == parts[3] }])
        } else if parts.count == 5, parts[2] == "extensions",
                  let c = Self.cards.first(where: { $0["publisher"] as? String == parts[3] && $0["id"] as? String == parts[4] }) {
            json(c.merging(["readme": "# \(c["name"]!)\n\n\(c["summary"]!)",
                            "versions": [["version": c["version"]!, "tag": "v\(c["version"]!)", "released_at": "2026-10-20T06:20:00Z",
                                          "notes": "What's new."]], "license": "MIT"]) { $1 })
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": type])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    /// A 128-point square in a colour of the path's own, with a lighter square inside: an icon to see.
    private static func square(_ path: String) -> Data {
        let hue = CGFloat(path.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) % 360 }) / 360
        let side = 128
        guard let ctx = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return Data() }
        let color = UIColor(hue: hue, saturation: 0.55, brightness: 0.85, alpha: 1).cgColor
        ctx.setFillColor(color)
        ctx.fill(CGRect(x: 0, y: 0, width: side, height: side))
        ctx.setFillColor(CGColor(gray: 1, alpha: 0.4))
        ctx.fill(CGRect(x: 32, y: 32, width: 64, height: 64))
        let out = NSMutableData()
        guard let image = ctx.makeImage(), let dest = CGImageDestinationCreateWithData(out, UTType.png.identifier as CFString, 1, nil) else { return Data() }
        CGImageDestinationAddImage(dest, image, nil)
        CGImageDestinationFinalize(dest)
        return out as Data
    }
}
