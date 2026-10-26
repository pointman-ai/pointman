import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// The extensions marketplace in the apps (James, thread 9921 [12540]; docs/dev/marketplace.md): decoding the spec's
/// JSON, Browse's query, the deep link, where a card stands in the workspace, and Install, Update and Remove through
/// core's routes. marketplace-fixture.json is the stand-in's index (ios/Tools/marketplace/stand-in.py serves it).
@MainActor
final class MarketplaceTests: XCTestCase {
    // MARK: decoding

    /// The spec's own example card, as written there.
    static let specCard = """
    {"items": [{
       "id": "cam", "publisher": "pointman-ai", "name": "Camera", "repo": "pointman-ai/pointman-cam",
       "summary": "Stills, clips and a live pane from any camera this machine can see.",
       "version": "0.1.1", "tier": "official", "kind": "process", "kinds": ["process", "pane", "video", "commands"],
       "publisher_name": "Pointman", "publisher_avatar": "https://avatars.githubusercontent.com/u/1",
       "platforms": ["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"],
       "icon": "https://api.pointman.ai/v1/marketplace/icons/pointman-ai/cam.png",
       "stars": 12, "updated_at": "2026-10-17T06:20:00Z",
       "install": "pm add pointman-ai/pointman-cam"}],
     "next": "MzA="}
    """

    func testTheSpecsCardDecodes() throws {
        let page = try JSONDecoder().decode(Marketplace.Page.self, from: Data(Self.specCard.utf8))
        XCTAssertEqual(page.next, "MzA=")
        let c = try XCTUnwrap(page.items.first)
        XCTAssertEqual(c.id, "cam")
        XCTAssertEqual(c.path, "pointman-ai/cam")
        XCTAssertEqual(c.repo, "pointman-ai/pointman-cam")
        XCTAssertEqual(c.tier, .official)
        XCTAssertEqual(c.tier?.badge, "Official")
        XCTAssertEqual(c.kinds, ["process", "pane", "video", "commands"])
        XCTAssertEqual(c.by, "Pointman")
        XCTAssertEqual(c.platforms.count, 4)
        XCTAssertEqual(c.stars, 12)
        XCTAssertEqual(c.icon, "https://api.pointman.ai/v1/marketplace/icons/pointman-ai/cam.png")
        XCTAssertEqual(c.updated, Marketplace.date("2026-10-17T06:20:00Z"))
        XCTAssertEqual(c.install, "pm add pointman-ai/pointman-cam")
        XCTAssertEqual(c.monogram, "C")
    }

    /// A card with no icon (a monogram), no publisher name (its account), an empty last page, and a tier this app
    /// doesn't know (no badge, and Install asks first, as for a community one).
    func testWhatACardMayLeaveOut() throws {
        let json = """
        {"items": [{"id": "dark-sky", "publisher": "lumen-dev", "name": "Dark Sky", "repo": "lumen-dev/pointman-dark-sky",
                    "summary": "", "version": "1.0.0", "tier": "partner", "kind": "process", "kinds": [], "publisher_name": null,
                    "publisher_avatar": null, "platforms": [], "icon": null, "stars": 0, "updated_at": "2026-10-17T06:20:00.123Z",
                    "install": "pointman add lumen-dev/pointman-dark-sky"}], "next": null}
        """
        let page = try JSONDecoder().decode(Marketplace.Page.self, from: Data(json.utf8))
        let c = try XCTUnwrap(page.items.first)
        XCTAssertNil(page.next)
        XCTAssertNil(c.icon)
        XCTAssertEqual(c.monogram, "DS")
        XCTAssertEqual(c.by, "lumen-dev")
        XCTAssertNil(c.tier)
        XCTAssertTrue(Marketplace.unverified(c))
        XCTAssertNotNil(c.updated, "fractional seconds too")
    }

    private func fixture() throws -> [Marketplace.Detail] {
        let url = try XCTUnwrap(Bundle(for: MarketplaceTests.self).url(forResource: "marketplace-fixture", withExtension: "json"))
        struct File: Decodable { let extensions: [Marketplace.Detail] }
        return try JSONDecoder().decode(File.self, from: Data(contentsOf: url)).extensions
    }

    /// Every page of the stand-in's index decodes, the manifest as mktindex sends it ([12569]): every key there,
    /// settings a JSON Schema, secrets as the manifest says them, clients the behaviour's and sessions' ones.
    /// What an extension may do with its machine's agents (thread 6914 [15602]): `agents` and `post` decode, either is
    /// something asked for, and a manifest from before them asks for neither.
    func testAgentsAndPostPermissions() throws {
        let sheep = try talkingSpacesheep()
        XCTAssertTrue(sheep.manifest.permissions.agents)
        XCTAssertTrue(sheep.manifest.permissions.post)
        let posts = try JSONDecoder().decode(Marketplace.Manifest.Permissions.self, from: Data(#"{"post": true}"#.utf8))
        XCTAssertTrue(posts.post && !posts.agents)
        XCTAssertFalse(posts.asksForNothing, "posting as the machine is asked for")
        XCTAssertFalse(try fixture().contains { $0.manifest.permissions.agents || $0.manifest.permissions.post })
    }

    func testEveryPageOfTheFixtureDecodes() throws {
        let all = try fixture()
        XCTAssertEqual(all.count, 35)
        XCTAssertEqual(Set(all.map(\.card.tierName)), ["official", "verified", "community"])
        let cam = try XCTUnwrap(all.first { $0.card.id == "cam" })
        XCTAssertEqual(cam.manifest.commands.map(\.title), ["Cameras", "Take a still", "Record a clip"])
        XCTAssertEqual(cam.manifest.panes, [.init(id: "live", title: "Camera", format: "video")])
        XCTAssertEqual(cam.manifest.settingTitles, ["Sound", "Camera", "Frames a second", "JPEG quality", "Width"], "titles, by key")
        XCTAssertTrue(cam.manifest.permissions.asksForNothing)
        XCTAssertEqual(cam.versions.first?.version, "0.1.1", "newest first")
        XCTAssertEqual(cam.license, "MIT")
        XCTAssertTrue(cam.readme.hasPrefix("# Camera"))
        let rota = try XCTUnwrap(all.first { $0.card.id == "rota" })
        XCTAssertEqual(rota.manifest.permissions.secrets, ["rota.*"])
        XCTAssertTrue(rota.manifest.permissions.network)
        XCTAssertEqual(rota.manifest.credentials.map(\.title), ["Claude account"])
        XCTAssertEqual(rota.manifest.clients, ["claude", "codex"])
        let spacesheep = try XCTUnwrap(all.first { $0.card.id == "spacesheep" })
        XCTAssertEqual(spacesheep.manifest.permissions.rules, ["Bash(spacesheep:*)", "Bash(npx -y spacesheep@latest:*)"])
        XCTAssertEqual(spacesheep.manifest.links.first?.kind, "page")
        let resolve = try XCTUnwrap(all.first { $0.card.id == "resolve" })
        XCTAssertEqual(resolve.manifest.permissions.drivesApps, ["DaVinci Resolve"])
        XCTAssertTrue(resolve.manifest.permissions.gpu)
        let codex = try XCTUnwrap(all.first { $0.card.id == "codex" })
        XCTAssertEqual(codex.manifest.clients, [], "a client's own id is the client")
        XCTAssertEqual(codex.manifest.settingTitles, [])
        XCTAssertEqual(rota.manifest.settingTitles, ["Check minutes", "Cooldown minutes", "Threshold"], "untitled: the key as words")
    }

    func testTheTrustCardsWords() {
        XCTAssertEqual(TrustWords.platforms(["macos-arm64", "macos-x86_64", "linux-x86_64", "linux-arm64"]),
                       "macOS (Apple silicon, Intel) · Linux (x86-64, Arm)")
        XCTAssertEqual(TrustWords.platforms([]), "Any machine")
        XCTAssertEqual(TrustWords.secret("cam.*"), "Every vault secret whose name starts cam.")
        XCTAssertEqual(TrustWords.secret("cam.key"), "The vault secret cam.key")
        XCTAssertEqual(TrustWords.client("codex"), "Codex CLI")
    }

    // MARK: asking

    func testTheQuerysParameters() {
        let routes = Marketplace.Routes(base: URL(string: "https://api.pointman.ai")!)
        XCTAssertEqual(routes.list(.init()).absoluteString, "https://api.pointman.ai/v1/marketplace/extensions",
                       "nothing asked: the index's defaults")
        var q = Marketplace.Query(q: "  dark sky ", tiers: [.verified, .official], kind: "pane", sort: .popular, cursor: "MzA=")
        XCTAssertEqual(q.items.map(\.name), ["q", "tier", "kind", "sort", "cursor"])
        XCTAssertEqual(routes.list(q).absoluteString,
                       "https://api.pointman.ai/v1/marketplace/extensions?q=dark%20sky&tier=official,verified&kind=pane&sort=popular&cursor=MzA%3D")
        XCTAssertEqual(q.first.cursor, nil)
        q = Marketplace.Query(q: "c++")
        XCTAssertEqual(routes.list(q).query, "q=c%2B%2B", "a + is a plus, not a space")
        XCTAssertEqual(Marketplace.Query(q: "cam").sorting, .relevance, "with words: relevance")
        XCTAssertEqual(Marketplace.Query().sorting, .updated, "without: updated")
        XCTAssertNil(Marketplace.Query().items.first { $0.name == "sort" }, "the default isn't sent")
        XCTAssertEqual(routes.detail("pointman-ai", "cam").absoluteString,
                       "https://api.pointman.ai/v1/marketplace/extensions/pointman-ai/cam")
        let staging = Marketplace.Routes(base: URL(string: "http://127.0.0.1:8765")!)
        XCTAssertEqual(staging.list(.init(kind: "mcp")).absoluteString, "http://127.0.0.1:8765/v1/marketplace/extensions?kind=mcp")
    }

    func testTheBaseIsASetting() {
        let defaults = UserDefaults.standard
        defer { defaults.removeObject(forKey: "MarketplaceURL") }
        defaults.removeObject(forKey: "MarketplaceURL")
        XCTAssertEqual(Marketplace.base.absoluteString, "https://api.pointman.ai")
        defaults.set("http://127.0.0.1:8765", forKey: "MarketplaceURL")
        XCTAssertEqual(Marketplace.base.absoluteString, "http://127.0.0.1:8765")
        defaults.set("javascript:alert(1)", forKey: "MarketplaceURL")
        XCTAssertEqual(Marketplace.base.absoluteString, "https://api.pointman.ai", "only a web address")
    }

    func testTheKeysCycleFilters() {
        XCTAssertEqual(MarketplaceFilters.nextTier([]), [.official])
        XCTAssertEqual(MarketplaceFilters.nextTier([.official]), [.verified])
        XCTAssertEqual(MarketplaceFilters.nextTier([.community]), [])
        XCTAssertEqual(MarketplaceFilters.nextTier([.official, .verified]), [], "several picked by hand: all again")
        XCTAssertEqual(MarketplaceFilters.nextKind(nil), "pane")
        XCTAssertNil(MarketplaceFilters.nextKind(Marketplace.kinds.last?.id))
        XCTAssertEqual(MarketplaceFilters.nextSort(.init()), .name, "updated (the default) then name")
        XCTAssertEqual(MarketplaceFilters.nextSort(.init(q: "x")), .popular, "relevance then popular")
        XCTAssertEqual(Marketplace.nextTarget(.all, machines: ["mac-m4", "nixos"]), .some(["mac-m4"]))
        XCTAssertEqual(Marketplace.nextTarget(.some(["mac-m4"]), machines: ["mac-m4", "nixos"]), .some(["nixos"]))
        XCTAssertEqual(Marketplace.nextTarget(.some(["nixos"]), machines: ["mac-m4", "nixos"]), .all)
        XCTAssertEqual(Marketplace.nextTarget(.all, machines: []), .all)
    }

    // MARK: links

    func testTheDeepLink() throws {
        XCTAssertEqual(Marketplace.Link(URL(string: "pointman://extensions/pointman-ai/cam")!)?.page, "pointman-ai/cam")
        XCTAssertEqual(Marketplace.Link(URL(string: "messageboard://extensions/lumen-dev/darksky")!)?.page, "lumen-dev/darksky")
        XCTAssertEqual(Marketplace.Link(URL(string: "pointman://extensions/Lumen-Dev/DarkSky")!)?.page, "Lumen-Dev/darksky",
                       "ids are lower case; a GitHub account as it's written")
        XCTAssertEqual(Marketplace.Link(URL(string: "pointman://extensions/pointman-ai/cam/")!)?.page, "pointman-ai/cam")
        let browse = try XCTUnwrap(Marketplace.Link(URL(string: "pointman://extensions")!))
        XCTAssertNil(browse.page, "the manager, on Browse")
        XCTAssertNotNil(Marketplace.Link(URL(string: "pointman://extensions/")!))
        for bad in ["pointman://extensions/pointman-ai", "pointman://extensions/a/b/c", "pointman://extensions/../cam",
                    "https://pointman.ai/extensions/pointman-ai/cam", "pointman://settings/extensions",
                    "pointman://thread/40", "spacesheep://extensions/a/b"] {
            XCTAssertNil(Marketplace.Link(URL(string: bad)!), bad)
        }
        // not a board route either, nor Settings' page of the same name
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://extensions/pointman-ai/cam")!))
        XCTAssertNil(SettingsNav.link(URL(string: "pointman://extensions/pointman-ai/cam")!))
    }

    /// An Extensions panel goes to core and back as its own kind, its page with it.
    func testAPanelOfItGoesToCoreAndBack() throws {
        let content = PanelContent(kind: .extensions, listing: "pointman-ai/cam")
        let spec = PanelLayoutBridge.spec(content)
        XCTAssertEqual(spec.raw["kind"], .string("extensions"))
        XCTAssertEqual(spec.raw["listing"], .string("pointman-ai/cam"))
        XCTAssertNil(spec.raw["id"], "core refuses a pane's id")
        XCTAssertEqual(PanelLayoutBridge.content(spec)?.listing, "pointman-ai/cam")
        XCTAssertEqual(PanelLayoutBridge.content(spec)?.kind, .extensions)
        let browse = PanelLayoutBridge.spec(PanelContent(kind: .extensions))
        XCTAssertEqual(browse.raw, ["kind": .string("extensions")])
        let odd = PaneLayout.Spec(["kind": .string("extensions"), "listing": .string("../x")])
        XCTAssertNil(PanelLayoutBridge.content(odd)?.listing, "not a page: Browse")
        XCTAssertTrue(TileChooser.kinds.contains(.extensions), "the + menu has it")
    }

    // MARK: in the workspace

    private func record(_ json: String) throws -> [BoardV1.Extension] { try AgentProfilesTests.extensions(json) }

    private func card(_ id: String = "cam", version: String = "0.1.1", tier: String = "official") throws -> Marketplace.Card {
        let json = """
        {"id": "\(id)", "publisher": "pointman-ai", "name": "Camera", "repo": "pointman-ai/pointman-\(id)", "summary": "",
         "version": "\(version)", "tier": "\(tier)", "kind": "process", "kinds": [], "platforms": [], "icon": null, "stars": 0}
        """
        return try JSONDecoder().decode(Marketplace.Card.self, from: Data(json.utf8))
    }

    func testWhereACardStands() throws {
        let cam = try card()
        XCTAssertEqual(Marketplace.standing(cam, in: nil), .available)
        XCTAssertEqual(Marketplace.standing(cam, in: []), .available)
        // in the catalogue, on no machine: still to install
        var list = try record(#"{"extensions": [{"id": {"value": "cam"}, "name": "Camera", "version": "0.1.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"}]}"#)
        XCTAssertEqual(Marketplace.standing(cam, in: list), .available)
        // on a machine at the index's version
        list = try record(#"{"extensions": [{"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.1.1", "state": "running"}]}]}"#)
        XCTAssertEqual(Marketplace.standing(cam, in: list), .installed("0.1.1"))
        // one machine behind: Update, from the oldest
        list = try record(#"{"extensions": [{"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.1.1", "state": "running"}, {"node": {"value": "nixos"}, "machine": {"value": "nixos"}, "via": "VIA_STREAM", "version": "0.0.9", "state": "running"}]}]}"#)
        XCTAssertEqual(Marketplace.standing(cam, in: list), .update(from: "0.0.9", to: "0.1.1"))
        // no node says its version: the catalogue's
        list = try record(#"{"extensions": [{"id": {"value": "cam"}, "name": "Camera", "version": "0.1.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}]}]}"#)
        XCTAssertEqual(Marketplace.standing(cam, in: list), .update(from: "0.1.0", to: "0.1.1"))
        // newer here than the index (a release it hasn't crawled yet): installed
        list = try record(#"{"extensions": [{"id": {"value": "cam"}, "name": "Camera", "version": "0.2.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.2.0", "state": "running"}]}]}"#)
        XCTAssertEqual(Marketplace.standing(cam, in: list), .installed("0.2.0"))
        // an MCP server made here that shares the name isn't the marketplace's extension
        let linear = try card("linear", version: "0.4.2")
        list = try record(#"{"extensions": [{"id": {"value": "linear"}, "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "mcpServer": {"name": {"value": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}]}"#)
        XCTAssertEqual(Marketplace.standing(linear, in: list), .available)
        // one in core is installed with no node
        let github = try card("github", version: "0.6.0")
        list = try record(#"{"extensions": [{"id": {"value": "github"}, "name": "GitHub", "version": "0.6.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_READY"}]}"#)
        XCTAssertEqual(Marketplace.standing(github, in: list), .installed("0.6.0"))
        XCTAssertFalse(Marketplace.removable(github, in: list), "core's: nothing to remove from a machine")
    }

    /// What the machines run, not the catalogue's newest (patchbay, thread 9921 [14484]): Dailies read "0.1.1 · Update to
    /// 0.1.1" with mac-m4 on 0.1.0, and GitHub 0.1.0 with the machines on 0.6.1. A page's header says what's installed and
    /// what's newer, and never offers an older release than the machines run (resolve: 0.4.1 in, the index at 0.4.0).
    func testTheVersionShownIsTheOneInstalled() throws {
        let list = try record("""
        {"extensions": [
          {"id": {"value": "dailies"}, "name": "Dailies", "version": "0.1.1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.1.0", "state": "running"}]},
          {"id": {"value": "github"}, "name": "GitHub", "version": "0.1.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.6.1", "state": "running"}, {"node": {"value": "nixos"}, "machine": {"value": "nixos"}, "via": "VIA_STREAM", "version": "0.6.1", "state": "running"}]},
          {"id": {"value": "resolve"}, "name": "DaVinci Resolve", "version": "0.4.1", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.4.1", "state": "running"}]},
          {"id": {"value": "cam"}, "name": "Camera", "version": "0.1.2", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}]},
          {"id": {"value": "linear"}, "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "mcpServer": {"name": {"value": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}]}
        """)
        XCTAssertEqual(list.map(Marketplace.lowest), ["0.1.0", "0.6.1", "0.4.1", "0.1.2", "1"], "no node says: the catalogue's")
        // the rows (here and Settings › Extensions) say the same, and nothing for core's own "1"
        XCTAssertEqual(list.map(ExtensionList.version), ["0.1.0", "0.6.1", "0.4.1", "0.1.2", nil])

        let dailies = try card("dailies", version: "0.1.1")
        XCTAssertEqual(Marketplace.standing(dailies, in: list), .update(from: "0.1.0", to: "0.1.1"))
        XCTAssertEqual(Marketplace.versions(dailies, Marketplace.standing(dailies, in: list)), ["0.1.0 installed", "0.1.1 available"])
        let github = try card("github", version: "0.6.1")
        XCTAssertEqual(Marketplace.versions(github, Marketplace.standing(github, in: list)), ["0.6.1 installed"])
        let behind = try card("resolve", version: "0.4.0")
        XCTAssertEqual(Marketplace.standing(behind, in: list), .installed("0.4.1"))
        XCTAssertEqual(Marketplace.versions(behind, Marketplace.standing(behind, in: list)), ["0.4.1 installed"])
        let ahead = try card("resolve", version: "0.4.2")
        XCTAssertEqual(Marketplace.versions(ahead, Marketplace.standing(ahead, in: list)), ["0.4.1 installed", "0.4.2 available"])
        // not installed: the index's newest, and nothing where it has none
        XCTAssertEqual(Marketplace.versions(ahead, .available), ["0.4.2"])
        XCTAssertEqual(Marketplace.versions(try card(version: ""), .available), [])
    }

    func testVersionsInOrder() {
        XCTAssertTrue(Marketplace.older("0.9.0", than: "0.10.0"))
        XCTAssertFalse(Marketplace.older("0.10.0", than: "0.9.0"))
        XCTAssertFalse(Marketplace.older("1.2.0", than: "1.2.0"))
        XCTAssertTrue(Marketplace.older("1.2", than: "1.2.1"))
        XCTAssertTrue(Marketplace.older("v1.0.0", than: "1.0.1"))
        XCTAssertTrue(Marketplace.older("1.0.0-rc1", than: "1.0.0"), "a prerelease before its release")
        XCTAssertFalse(Marketplace.older("1.0.0", than: "1.0.0-rc1"))
        XCTAssertFalse(Marketplace.older("", than: "1.0.0"), "not a version: never older")
        XCTAssertFalse(Marketplace.older("1", than: "nightly"))
    }

    /// Official and verified ones install in one step; a community one asks first (James, thread 9921 [12616]).
    func testCommunityOnesAskFirst() throws {
        XCTAssertFalse(Marketplace.unverified(try card(tier: "official")))
        XCTAssertFalse(Marketplace.unverified(try card(tier: "verified")))
        XCTAssertTrue(Marketplace.unverified(try card(tier: "community")))
        XCTAssertEqual(Marketplace.unverifiedNote, "Unverified publisher: Pointman hasn't checked it")
        XCTAssertTrue(Marketplace.warning(try card("pomodoro", tier: "community")).hasPrefix("pointman-ai on GitHub isn't a publisher Pointman has verified"))
        XCTAssertNil(Marketplace.Tier.community.badge)
        XCTAssertEqual(Marketplace.Tier.verified.badge, "✓ Verified")
    }

    func testAnInstalledOnesPage() throws {
        let list = try record("""
        {"extensions": [
          {"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1", "source": {"repo": "pointman-ai/pointman-cam", "tag": "v0.1.1"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}]},
          {"id": {"value": "darksky"}, "name": "Dark Sky", "version": "1.2.0", "source": {"repo": "lumen-dev/pointman-darksky"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}]},
          {"id": {"value": "resolve"}, "name": "DaVinci Resolve", "version": "0.2.0", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE"},
          {"id": {"value": "linear"}, "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "mcpServer": {"name": {"value": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp"}}]}
        """)
        XCTAssertEqual(list.map { Marketplace.path(of: $0) }, ["pointman-ai/cam", "lumen-dev/darksky", "pointman-ai/resolve", nil])
        XCTAssertEqual(list.filter(Marketplace.isInstalled).map(\.id), ["cam", "darksky"], "core's own, on no machine, isn't")
    }

    // MARK: the store, against a stand-in index

    /// Answers like the stand-in: the fixture's cards, two a page, filtered by tier; with `versions`, newer releases of
    /// some (by id), and with `down`, not at all.
    private func index(_ hits: Locked<[String]>, versions: Locked<[String: String]>? = nil, down: Locked<Bool>? = nil) throws -> Marketplace.Client {
        let file = try XCTUnwrap(Bundle(for: MarketplaceTests.self).url(forResource: "marketplace-fixture", withExtension: "json"))
        let fixture = try XCTUnwrap((try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])?["extensions"]
                                    as? [[String: Any]])
        return Marketplace.Client(base: URL(string: "https://market.invalid")!) { request in
            let url = request.url!
            hits.withLock { $0.append(url.path + (url.query.map { "?" + $0 } ?? "")) }
            if down?.withLock({ $0 }) == true { throw URLError(.notConnectedToInternet) }
            let newer = versions?.withLock { $0 } ?? [:]
            let raw = fixture.map { e in newer[e["id"] as? String ?? ""].map { v in e.merging(["version": v]) { $1 } } ?? e }
            let q = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            func value(_ n: String) -> String? { q.first { $0.name == n }?.value }
            let ok = HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!
            if url.path == "/v1/marketplace/extensions" {
                let tiers = value("tier").map { Set($0.split(separator: ",").map(String.init)) }
                let found = raw.filter { tiers?.contains($0["tier"] as! String) ?? true }
                let start = Int(value("cursor") ?? "0") ?? 0
                let page = Array(found.dropFirst(start).prefix(2))
                let body: [String: Any] = ["items": page, "next": start + 2 < found.count ? "\(start + 2)" as Any : NSNull()]
                return (try JSONSerialization.data(withJSONObject: body), ok)
            }
            let parts = url.path.split(separator: "/").map(String.init)
            if parts.count == 5, let d = raw.first(where: { $0["publisher"] as? String == parts[3] && $0["id"] as? String == parts[4] }) {
                return (try JSONSerialization.data(withJSONObject: d), ok)
            }
            if parts.count == 4, parts[2] == "publishers" {
                let cards = raw.filter { $0["publisher"] as? String == parts[3] }
                return (try JSONSerialization.data(withJSONObject: ["publisher": parts[3], "extensions": cards]), ok)
            }
            let missing = HTTPURLResponse(url: url, statusCode: 404, httpVersion: nil, headerFields: nil)!
            return (Data(#"{"message": "No such extension."}"#.utf8), missing)
        }
    }

    func testBrowsePagesAndPages() async throws {
        let hits = Locked<[String]>([])
        let store = MarketplaceStore(client: try index(hits))
        store.query.tiers = [.verified]
        store.search()
        try await waitFor { store.answered != nil }
        XCTAssertEqual(store.cards.map(\.id), ["darksky", "tickets"])
        XCTAssertEqual(store.next, "2")
        await store.more()
        XCTAssertEqual(store.cards.map(\.id), ["darksky", "tickets", "fieldnotes", "sentry"])
        XCTAssertNil(store.next)
        await store.more()                                     // the end: nothing asked
        XCTAssertEqual(hits.withLock { $0 }, ["/v1/marketplace/extensions?tier=verified",
                                              "/v1/marketplace/extensions?tier=verified&cursor=2"])
        await store.detail("lumen-dev/darksky")
        XCTAssertEqual(store.details["lumen-dev/darksky"]?.manifest.permissions.secrets, ["darksky.key"])
        await store.detail("nobody/nothing")
        XCTAssertEqual(store.detailFailures["nobody/nothing"], "No such extension.")
        // a new query starts again from its first page: Browse, no filter (with nothing asked, no list: EXT-89)
        store.query.tiers = []
        store.browse()
        try await waitFor { store.answered == Marketplace.Query() }
        XCTAssertEqual(store.cards.count, 2)
    }

    func testAnIndexThatIsntThereSaysSo() async throws {
        let store = MarketplaceStore(client: Marketplace.Client(base: URL(string: "https://market.invalid")!) { _ in
            throw URLError(.cannotFindHost)
        })
        store.browse()                                          // asked for: with nothing asked, no list (EXT-89)
        try await waitFor { store.answered != nil }
        XCTAssertEqual(store.failure, "The marketplace isn't reachable.")
        XCTAssertTrue(store.cards.isEmpty)
    }

    /// A refresh reads the list again, as far as it showed, and each page loaded when it next shows; with the index
    /// away, what's shown stays (James, thread 9921 [14478]: resolve 0.3.0 here with 0.4.1 out).
    func testARefreshReadsItAllAgain() async throws {
        let hits = Locked<[String]>([])
        let newer = Locked<[String: String]>([:])
        let down = Locked(false)
        let store = MarketplaceStore(client: try index(hits, versions: newer, down: down))
        store.query.tiers = [.verified]
        store.search()
        try await waitFor { store.answered != nil }
        await store.more()
        await store.detail("lumen-dev/darksky")
        XCTAssertEqual(store.details["lumen-dev/darksky"]?.card.version, "1.2.0")
        XCTAssertEqual(store.round, 0)

        newer.withLock { $0["darksky"] = "1.3.0" }
        hits.withLock { $0 = [] }
        store.refresh()
        try await waitFor { store.cards.first?.version == "1.3.0" }
        XCTAssertEqual(store.cards.map(\.id), ["darksky", "tickets", "fieldnotes", "sentry"], "as many as it showed")
        XCTAssertNil(store.next)
        XCTAssertEqual(store.round, 1)
        XCTAssertEqual(store.details["lumen-dev/darksky"]?.card.version, "1.2.0", "the page as it was, until it shows")
        await store.detail("lumen-dev/darksky")
        XCTAssertEqual(store.details["lumen-dev/darksky"]?.card.version, "1.3.0")
        await store.detail("lumen-dev/darksky")                        // once a refresh
        XCTAssertEqual(hits.withLock { $0 }, ["/v1/marketplace/extensions?tier=verified",
                                              "/v1/marketplace/extensions?tier=verified&cursor=2",
                                              "/v1/marketplace/extensions/lumen-dev/darksky"])

        // the index away: the list as it was, and nothing said
        down.withLock { $0 = true }
        hits.withLock { $0 = [] }
        store.refresh()
        try await waitFor { !hits.withLock { $0 }.isEmpty && !store.loading }
        XCTAssertEqual(store.cards.count, 4)
        XCTAssertNil(store.failure)
        // nothing shown yet: a refresh is a search, and says why not (Browse's: nothing asked is no list, EXT-89)
        let empty = MarketplaceStore(client: try index(hits, down: down))
        empty.browsing = true
        empty.refresh()
        try await waitFor { empty.answered != nil }
        XCTAssertNotNil(empty.failure)
    }

    /// The manager reads the cards of what's installed, its page and the workspace's extensions again each time it
    /// shows, and when the app comes back to the front with it open; closed, it reads nothing (James, thread 9921
    /// [14478]). Nothing searched, it asks for no marketplace list (EXT-89).
    func testTheManagerReadsAgainWhenItShowsAndWhenTheAppComesBack() async throws {
        let hits = Locked<[String]>([])
        let reads = Locked(0)                                           // core's list of the workspace's extensions
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_market_again")
        BoardV1.answer(api, with: BodyStub { method, path, _ in
            if path.hasSuffix("/me") {
                return (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
            }
            if method == "GET", path == Typed.path("/extensions") {
                reads.withLock { $0 += 1 }
                return (200, #"{"extensions": [{"id": {"value": "darksky"}, "name": "Dark Sky", "version": "1.2.0", "source": {"repo": "lumen-dev/pointman-darksky"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "1.2.0", "state": "running"}]}]}"#)
            }
            return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
        })
        let model = AppModel(api: api)
        let store = MarketplaceStore(client: try index(hits))
        func asked(_ path: String) -> Int { hits.withLock { $0.filter { $0 == path }.count } }
        // installed: its publisher's cards (each a release out since); nothing searched: never the list
        let owned = "/v1/marketplace/publishers/lumen-dev", page = "/v1/marketplace/extensions/lumen-dev/darksky"
        func lists() -> Int { hits.withLock { $0.filter { $0.hasPrefix("/v1/marketplace/extensions?") || $0 == "/v1/marketplace/extensions" }.count } }
        func core() -> Int { reads.withLock { $0 } }

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func manager() -> UIViewController {
            UIHostingController(rootView: NavigationStack { ExtensionsManager(start: "lumen-dev/darksky", store: store) }.environment(model))
        }

        window.rootViewController = manager()
        try await waitFor({ asked(owned) >= 1 && asked(page) >= 1 && core() == 1 }, seconds: 5)
        try await Task.sleep(for: .milliseconds(200))
        let pageReads = asked(page), ownedReads = asked(owned)
        NotificationCenter.default.post(name: AppActivity.becameActive, object: nil)     // back to the front
        try await waitFor({ asked(owned) > ownedReads && asked(page) == pageReads + 1 && core() == 2 }, seconds: 5)

        window.rootViewController = UIViewController()                  // closed, then shown again
        try await Task.sleep(for: .milliseconds(300))
        let shownReads = asked(owned)
        window.rootViewController = manager()
        try await waitFor({ asked(owned) > shownReads && core() == 3 }, seconds: 5)

        window.rootViewController = UIViewController()
        try await Task.sleep(for: .milliseconds(300))
        let before = (asked(owned), core())
        NotificationCenter.default.post(name: AppActivity.becameActive, object: nil)
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(asked(owned), before.0, "closed: the app coming back reads nothing")
        XCTAssertEqual(core(), before.1)
        XCTAssertEqual(lists(), 0, "nothing searched: no marketplace list")
    }

    // MARK: installing, through core

    /// Install: the repo into the catalogue, then onto every machine, then followed until the node runs it. Update:
    /// the catalogue again, then the machines it's on at the newest (`want: ""`). Remove: off every machine.
    func testInstallUpdateAndRemoveGoThroughCore() async throws {
        let calls = Locked<[String]>([])
        let state = Locked<String>("none")
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_market")
        BoardV1.answer(api, with: BodyStub { method, path, body in
            calls.withLock { $0.append("\(method) \(path)" + (body.isEmpty ? "" : " \(body)")) }
            if path.hasSuffix("/me") {
                return (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
            }
            switch (method, path) {
            case ("POST", Typed.path("/extensions")):
                return (201, #"{"extension": {"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1"}}"#)
            case ("POST", Typed.path("/extensions/cam:install")):
                state.withLock { $0 = $0 == "none" ? "running 0.1.0" : "running 0.1.1" }
                return (200, #"{"extension": {"value": "cam"}, "scope": {"all": true}, "jobs": [{"machine": {"value": "mac-m4"}, "job": {"value": "job_1"}}]}"#)
            case ("POST", Typed.path("/extensions/cam:uninstall")):
                state.withLock { $0 = "off" }
                return (200, #"{"extension": {"value": "cam"}, "scope": {"all": true}, "jobs": [{"machine": {"value": "mac-m4"}, "job": {"value": "job_1"}}]}"#)
            case ("GET", Typed.path("/extensions")):
                let now = state.withLock { $0 }
                if now == "none" { return (200, "{}") }
                let node = now == "off" ? "" : #"{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "state": "running", "version": "\#(now.dropFirst(8))"}"#
                return (200, #"{"extensions": [{"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1", "state": "STATE_READY", "nodes": [\#(node)]}]}"#)
            default:
                return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
            }
        })
        let model = AppModel(api: api)
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true)]
        await model.refreshExtensions()
        let store = MarketplaceStore(client: Marketplace.Client(base: URL(string: "https://market.invalid")!) { _ in throw URLError(.cancelled) })
        store.followEvery = .milliseconds(10)
        let cam = try card(version: "0.1.0")
        await store.install(cam, on: .all, model: model, machines: ["mac-m4"])
        XCTAssertEqual(store.outcome["cam"], .init(text: "Installed on every machine", failed: false))
        XCTAssertEqual(Marketplace.standing(cam, in: model.extensions), .installed("0.1.0"))
        let posts = calls.withLock { $0 }.filter { $0.hasPrefix("POST") }
        XCTAssertEqual(posts, [#"POST \#(Typed.path("/extensions")) {"repo":"pointman-ai\/pointman-cam"}"#,
                               #"POST \#(Typed.path("/extensions/cam:install")) {"extension":{"value":"cam"}}"#], "every machine: none named")

        let newer = try card(version: "0.1.1")
        XCTAssertEqual(Marketplace.standing(newer, in: model.extensions), .update(from: "0.1.0", to: "0.1.1"))
        await store.update(newer, model: model)
        XCTAssertEqual(store.outcome["cam"]?.text, "Updated to 0.1.1")
        XCTAssertEqual(Array(calls.withLock { $0 }.filter { $0.hasPrefix("POST") }.dropFirst(2)),
                       [#"POST \#(Typed.path("/extensions")) {"repo":"pointman-ai\/pointman-cam"}"#,
                        #"POST \#(Typed.path("/extensions/cam:install")) {"extension":{"value":"cam"},"nodes":[{"value":"mac-m4"}],"want":""}"#])

        await store.remove(newer, model: model, machines: ["mac-m4"])
        XCTAssertEqual(store.outcome["cam"]?.text, "Removed from every machine")
        XCTAssertEqual(calls.withLock { $0 }.filter { $0.hasPrefix("POST") }.last,
                       #"POST \#(Typed.path("/extensions/cam:uninstall")) {"extension":{"value":"cam"}}"#)
    }

    /// A community one asks before anything reaches core; confirmed, it goes with `allow_unverified`. One core says is
    /// unverified (409 `unverified_publisher`: the index's tier changed since Browse loaded) asks the same; an Update
    /// of a community one in the catalogue goes without it, as core takes other versions of it (mktcore [12672]).
    func testACommunityOneAsksFirst() async throws {
        let calls = Locked<[String]>([])
        let state = Locked<String>("none")
        let added = Locked(false)                                       // in the catalogue: core takes its versions
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_market_community")
        BoardV1.answer(api, with: BodyStub { method, path, body in
            calls.withLock { $0.append("\(method) \(path)" + (body.isEmpty ? "" : " \(body)")) }
            if path.hasSuffix("/me") {
                return (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
            }
            switch (method, path) {
            case ("POST", Typed.path("/extensions")):
                guard body.contains(#""allowUnverified":true"#) || added.withLock({ $0 }) else {
                    return (409, #"{"error": {"code": "unverified_publisher", "message": "jdoe isn't a verified publisher", "publisher": "jdoe", "repo": "jdoe/pointman-pomodoro", "tier": "community"}}"#)
                }
                added.withLock { $0 = true }
                return (201, #"{"extension": {"id": {"value": "pomodoro"}, "name": "Pomodoro", "version": "0.3.0"}}"#)
            case ("POST", Typed.path("/extensions/pomodoro:install")):
                state.withLock { $0 = "running" }
                return (200, #"{"extension": {"value": "pomodoro"}, "scope": {"all": true}, "jobs": [{"machine": {"value": "mac-m4"}, "job": {"value": "job_1"}}]}"#)
            case ("GET", Typed.path("/extensions")):
                if state.withLock({ $0 }) == "none" { return (200, "{}") }
                return (200, #"{"extensions": [{"id": {"value": "pomodoro"}, "name": "Pomodoro", "version": "0.3.0", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "state": "running", "version": "0.3.0"}]}]}"#)
            default:
                return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
            }
        })
        let model = AppModel(api: api)
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true)]
        await model.refreshExtensions()
        let store = MarketplaceStore(client: Marketplace.Client(base: URL(string: "https://market.invalid")!) { _ in throw URLError(.cancelled) })
        store.followEvery = .milliseconds(10)
        func posts() -> [String] { calls.withLock { $0 }.filter { $0.hasPrefix("POST") } }

        let pomodoro = try card("pomodoro", version: "0.3.0", tier: "community")
        await store.install(pomodoro, on: .some(["mac-m4"]), model: model, machines: ["mac-m4"])
        XCTAssertEqual(store.asking, .init(card: pomodoro, nodes: .some(["mac-m4"])))
        XCTAssertEqual(posts(), [], "nothing reaches core before the warning's confirmed")

        store.asking = nil
        await store.install(pomodoro, on: .some(["mac-m4"]), model: model, machines: ["mac-m4"], allowUnverified: true)
        XCTAssertNil(store.asking)
        XCTAssertEqual(store.outcome["pomodoro"], .init(text: "Installed on mac-m4", failed: false))
        XCTAssertEqual(posts(), [#"POST \#(Typed.path("/extensions")) {"allowUnverified":true,"repo":"pointman-ai\/pointman-pomodoro"}"#,
                                 #"POST \#(Typed.path("/extensions/pomodoro:install")) {"extension":{"value":"pomodoro"},"nodes":[{"value":"mac-m4"}]}"#])

        // the index said verified, core says community: the same warning, and nothing said as a failure
        let stale = try card("pomodoro", version: "0.3.0", tier: "verified")
        state.withLock { $0 = "none" }
        added.withLock { $0 = false }
        await model.refreshExtensions()
        await store.install(stale, on: .all, model: model, machines: ["mac-m4"])
        XCTAssertEqual(store.asking, .init(card: stale, nodes: .all))
        XCTAssertNil(store.outcome["pomodoro"])
        XCTAssertNil(store.working["pomodoro"])

        // installed, a newer release updates without asking again, and without allow_unverified
        store.asking = nil
        state.withLock { $0 = "running" }
        added.withLock { $0 = true }
        let before = posts().count
        await model.refreshExtensions()
        let newer = try card("pomodoro", version: "0.4.0", tier: "community")
        await store.update(newer, model: model)
        XCTAssertNil(store.asking)
        XCTAssertEqual(Array(posts().dropFirst(before)), [#"POST \#(Typed.path("/extensions")) {"repo":"pointman-ai\/pointman-pomodoro"}"#,
                                                          #"POST \#(Typed.path("/extensions/pomodoro:install")) {"extension":{"value":"pomodoro"},"nodes":[{"value":"mac-m4"}],"want":""}"#])
    }

    /// Core refusing (a repo outside the workspace's allowed owners): said, and nothing followed.
    func testARefusalIsSaid() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_market_no")
        BoardV1.answer(api, with: BodyStub { method, path, _ in
            if path.hasSuffix("/me") {
                return (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#)
            }
            if method == "POST" { return (403, #"{"error": {"code": "forbidden", "message": "Only pointman-ai's extensions install here."}}"#) }
            return (200, "{}")
        })
        let model = AppModel(api: api)
        let store = MarketplaceStore(client: Marketplace.Client(base: URL(string: "https://market.invalid")!) { _ in throw URLError(.cancelled) })
        await store.install(try card(tier: "verified"), on: .all, model: model, machines: ["mac-m4"])
        XCTAssertEqual(store.outcome["cam"]?.failed, true)
        XCTAssertTrue(store.outcome["cam"]?.text.contains("Only pointman-ai's extensions install here.") == true,
                      store.outcome["cam"]?.text ?? "")
        XCTAssertNil(store.working["cam"])
    }

    // MARK: the README

    func testTheReadmesBlocks() {
        let md = """
        <p align="center"><img src="https://x.test/logo.png" alt="Logo" width="120"></p>

        # Camera

        Stills and clips. ![inline](https://x.test/i.png) here.

        [![CI](https://x.test/ci.svg)](https://github.com/a/b/actions) ![Stars](https://x.test/stars.svg)

        ## Install

        - one
          * two
        - [ ] todo

        ```
        # not a heading
        ![not a picture](https://x.test/n.png)
        ```
        ---
        ![Shot](https://x.test/shot.png "A shot")
        """
        let blocks = ReadmeBlocks.split(md)
        XCTAssertEqual(blocks, [
            .image("Logo", URL(string: "https://x.test/logo.png")!),
            .heading(1, "Camera"),
            .text("Stills and clips. inline here."),
            .image("CI", URL(string: "https://x.test/ci.svg")!),
            .image("Stars", URL(string: "https://x.test/stars.svg")!),
            .heading(2, "Install"),
            .text("•  one\n  •  two\n☐  todo\n\n```\n# not a heading\n![not a picture](https://x.test/n.png)\n```"),
            .rule,
            .image("Shot", URL(string: "https://x.test/shot.png")!),
        ])
        XCTAssertNil(ReadmeBlocks.pictures("![x](javascript:alert(1))"), "only web pictures")
        XCTAssertEqual(ReadmeBlocks.heading("#hashtag")?.1, nil)
    }

    // MARK: renders

    /// Browse, a page and its trust card, light and dark, on whichever device this runs on (the iPhone's and the iPad's
    /// simulators), as PNGs in MARKET_PROOF_DIR (TEST_RUNNER_MARKET_PROOF_DIR), from the stand-in's fixture with its
    /// icons and pictures. Skipped without it.
    func testRenderTheMarketplace() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MARKET_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("MARKET_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        MarketIndex.fill(try fixtureText())
        URLProtocol.registerClass(MarketIndex.self)
        defer { URLProtocol.unregisterClass(MarketIndex.self) }

        // a workspace with Rota at an older version, Camera as the index has it, and an MCP server made here
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_market_renders")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/extensions") {
                return (200, Data("""
                {"extensions": [
                  {"id": {"value": "rota"}, "name": "Rota", "version": "0.12.0", "summary": "Claude accounts taken in turns.", "source": {"repo": "pointman-ai/pointman-rota"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.12.0", "state": "running"}, {"node": {"value": "nixos"}, "machine": {"value": "nixos"}, "via": "VIA_STREAM", "version": "0.12.0", "state": "running"}]},
                  {"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1", "source": {"repo": "pointman-ai/pointman-cam"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.1.1", "state": "running"}]},
                  {"id": {"value": "linear"}, "name": "linear", "version": "1", "kind": "KIND_MCP", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "agents": [{"value": "mem_16"}], "mcpServer": {"name": {"value": "linear"}, "transport": "TRANSPORT_HTTP", "url": "https://mcp.linear.app/mcp", "agents": [{"value": "mem_16"}]}}],
                 "linked": {"members": [{"id": {"value": "mem_16"}, "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"}]}}
                """.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true)]
        await model.refreshExtensions()
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func shoot(_ name: String, _ view: some View, scheme: UIUserInterfaceStyle) async throws {
            window.overrideUserInterfaceStyle = scheme
            window.rootViewController = UIHostingController(rootView: view.environment(model).lookScheme())
            for _ in 0..<40 {                                       // its list, page and pictures come in
                try await Task.sleep(for: .milliseconds(100))
            }
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("\(device)-\(name)-\(scheme == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
        let base = URL(string: "https://market.invalid")!
        for scheme in [UIUserInterfaceStyle.light, .dark] {
            let browse = MarketplaceStore(client: Marketplace.Client(base: base))
            browse.browsing = true                                  // asked for (EXT-89): else the installed list
            try await shoot("browse", NavigationStack { ExtensionsManager(store: browse).navigationTitle("Extensions")
                .navigationBarTitleDisplayMode(.inline) }, scheme: scheme)
            let page = MarketplaceStore(client: Marketplace.Client(base: base))
            try await shoot("page-rota", NavigationStack { ExtensionsManager(start: "pointman-ai/rota", store: page) }, scheme: scheme)
            let community = MarketplaceStore(client: Marketplace.Client(base: base))
            try await shoot("page-community", NavigationStack { ExtensionsManager(start: "jdoe/pomodoro", store: community) }, scheme: scheme)
            // the trust card on its own, for one that asks for a lot: Spacesheep's rules (and, as 0.3.0 asks, its
            // machine's agents and posting as it), Resolve's apps and GPU
            let all = try fixture()
            let cards = [try talkingSpacesheep()] + all.filter { $0.card.id == "resolve" }
            try await shoot("trust", ScrollView { VStack(spacing: Space.l) { ForEach(cards, id: \.card.id) { TrustCard(detail: $0) } }
                .padding(Space.l) }.background(Color(uiColor: .systemBackground)), scheme: scheme)
        }
    }

    /// The installed rows and a page's header, against a workspace whose machines run other versions than its catalogue
    /// says (thread 9921 [14484]): Camera's node a release behind, GitHub's ahead of the catalogue, Rota on an older
    /// version on one machine, Resolve newer than the index. iPhone, dark, as PNGs in MARKET_PROOF_DIR with `VERSIONS_TAG`
    /// in their names (before, after). Skipped without it.
    func testRenderInstalledVersions() async throws {
        guard let dir = ProcessInfo.processInfo.environment["MARKET_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("MARKET_PROOF_DIR not set")
        }
        let tag = ProcessInfo.processInfo.environment["VERSIONS_TAG"] ?? "after"
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        MarketIndex.fill(try fixtureText())
        URLProtocol.registerClass(MarketIndex.self)
        defer { URLProtocol.unregisterClass(MarketIndex.self) }
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_market_versions")
        BoardV1.answer(api, with: StubTransport { _, path, _ in
            if path.hasSuffix("/me") {
                return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
            }
            if path.components(separatedBy: "?")[0].hasSuffix("/extensions") {
                return (200, Data("""
                {"extensions": [
                  {"id": {"value": "cam"}, "name": "Camera", "version": "0.1.1", "source": {"repo": "pointman-ai/pointman-cam"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.1.0", "state": "running"}]},
                  {"id": {"value": "github"}, "name": "GitHub", "version": "0.1.0", "source": {"repo": "pointman-ai/pointman-github"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.6.0", "state": "running"}, {"node": {"value": "nixos"}, "machine": {"value": "nixos"}, "via": "VIA_STREAM", "version": "0.6.0", "state": "running"}]},
                  {"id": {"value": "resolve"}, "name": "DaVinci Resolve", "version": "0.4.1", "source": {"repo": "pointman-ai/pointman-resolve"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.4.1", "state": "running"}]},
                  {"id": {"value": "rota"}, "name": "Rota", "version": "0.13.0", "source": {"repo": "pointman-ai/pointman-rota"}, "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"value": "mac-m4"}, "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "version": "0.12.0", "state": "running"}, {"node": {"value": "nixos"}, "machine": {"value": "nixos"}, "via": "VIA_STREAM", "version": "0.13.0", "state": "running"}]}]}
                """.utf8))
            }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: true)]
        await model.refreshExtensions()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = .dark
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let base = URL(string: "https://market.invalid")!
        for (name, start) in [("installed", nil), ("page-rota", "pointman-ai/rota"), ("page-resolve", "pointman-ai/resolve")] as [(String, String?)] {
            let store = MarketplaceStore(client: Marketplace.Client(base: base))
            window.rootViewController = UIHostingController(rootView: NavigationStack {
                ExtensionsManager(start: start, store: store).navigationTitle("Extensions").navigationBarTitleDisplayMode(.inline)
            }.environment(model).lookScheme())
            for _ in 0..<40 { try await Task.sleep(for: .milliseconds(100)) }
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("iphone-\(name)-\(tag).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    /// Spacesheep as 0.3.0 asks for it (thread 6914 [15602]): its node's agents and their sessions, and posting as its
    /// machine, on top of what the fixture's version asks.
    private func talkingSpacesheep() throws -> Marketplace.Detail {
        let file = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(try fixtureText().utf8)) as? [String: Any])
        var sheep = try XCTUnwrap((file["extensions"] as? [[String: Any]])?.first { $0["id"] as? String == "spacesheep" })
        var manifest = try XCTUnwrap(sheep["manifest"] as? [String: Any])
        var permissions = try XCTUnwrap(manifest["permissions"] as? [String: Any])
        permissions["agents"] = true
        permissions["post"] = true
        manifest["permissions"] = permissions
        sheep["manifest"] = manifest
        return try JSONDecoder().decode(Marketplace.Detail.self, from: JSONSerialization.data(withJSONObject: sheep))
    }

    private func fixtureText() throws -> String {
        let url = try XCTUnwrap(Bundle(for: MarketplaceTests.self).url(forResource: "marketplace-fixture", withExtension: "json"))
        return try String(contentsOf: url, encoding: .utf8)
    }

    // MARK: helpers

    private func waitFor(_ ok: @escaping () -> Bool, seconds: Double = 3) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !ok() {
            guard Date() < end else { return XCTFail("timed out") }
            try await Task.sleep(for: .milliseconds(10))
        }
    }
}

/// Core's answers from a closure, which sees each request's body too (StubTransport doesn't).
private struct BodyStub: ClientTransport {
    let answer: @Sendable (_ method: String, _ path: String, _ body: String) async throws -> (Int, String)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        // the body as one line, its keys in order and slashes as sent (`\/`), whatever the client's encoder did
        var sent = ""
        if let body {
            let data = try await Data(collecting: body, upTo: 1 << 20)
            if let value = try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed) {
                sent = String(decoding: try JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed]), as: UTF8.self)
            }
        }
        let path = (request.path ?? "").components(separatedBy: "?").first ?? ""
        let full = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty ? path : baseURL.path + path
        let (status, data) = try await answer(request.method.rawValue, full, sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

/// The stand-in index in this process (URLSession's protocols, so AsyncImage's pictures load too): the fixture at
/// https://market.invalid, its words, tiers and kinds searched as the stand-in does, and a square of colour for each
/// icon, avatar and README picture.
private final class MarketIndex: URLProtocol {
    nonisolated(unsafe) static var index: [[String: Any]] = []

    static func fill(_ text: String) {
        let json = try? JSONSerialization.jsonObject(with: Data(text.replacingOccurrences(of: "{base}", with: "https://market.invalid").utf8))
        index = (json as? [String: Any])?["extensions"] as? [[String: Any]] ?? []
    }

    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "market.invalid" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        let parts = url.path.split(separator: "/").map(String.init)
        var status = 404, data = Data(#"{"message": "No such extension."}"#.utf8), type = "application/json"
        if url.path.hasSuffix(".png") {
            let hue = Double(url.path.unicodeScalars.reduce(0) { ($0 &* 31 &+ Int($1.value)) % 360 }) / 360
            let side: CGFloat = parts.contains("icons") ? 128 : 640
            let size = CGSize(width: side, height: parts.contains("icons") ? side : side * 0.56)
            let image = UIGraphicsImageRenderer(size: size).image { ctx in
                UIColor(hue: hue, saturation: 0.55, brightness: 0.85, alpha: 1).setFill()
                ctx.fill(CGRect(origin: .zero, size: size))
                UIColor(white: 1, alpha: 0.35).setFill()
                ctx.fill(CGRect(x: size.width * 0.2, y: size.height * 0.25, width: size.width * 0.6, height: size.height * 0.5))
            }
            (status, data, type) = (200, image.pngData() ?? Data(), "image/png")
        } else if parts == ["v1", "marketplace", "extensions"] {
            let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
            let words = (items.first { $0.name == "q" }?.value ?? "").lowercased()
            let found = Self.index.filter { e in
                words.isEmpty || "\(e["id"] ?? "") \(e["name"] ?? "") \(e["summary"] ?? "")".lowercased().contains(words)
            }
            let cards = found.prefix(30).map { $0.filter { !["readme", "manifest", "versions", "license", "homepage", "keywords"].contains($0.key) } }
            (status, data) = (200, (try? JSONSerialization.data(withJSONObject: ["items": Array(cards), "next": NSNull()])) ?? Data())
        } else if parts.count == 5, let e = Self.index.first(where: { $0["publisher"] as? String == parts[3] && $0["id"] as? String == parts[4] }) {
            (status, data) = (200, (try? JSONSerialization.data(withJSONObject: e)) ?? Data())
        } else if parts.count == 4, parts[2] == "publishers" {
            let cards = Self.index.filter { $0["publisher"] as? String == parts[3] }
                .map { $0.filter { !["readme", "manifest", "versions", "license", "homepage", "keywords"].contains($0.key) } }
            (status, data) = (200, (try? JSONSerialization.data(withJSONObject: ["publisher": parts[3], "extensions": cards])) ?? Data())
        }
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": type])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}
