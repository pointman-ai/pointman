import CryptoKit
import SwiftUI
import Vision
import XCTest
@testable import MessageBoard
#if canImport(OpenAPIRuntime)
import OpenAPIRuntime
#endif

/// Renders of the screens James uses most (channel, Inbox, Needs you) at the default and the largest
/// accessibility text size, light and dark, for checking against docs/design/ui-rules.md. Each PNG's
/// path is printed ("render: …"): the simulator's tmp folder, readable from the Mac.
@MainActor
final class RenderTests: XCTestCase {
    private let now = Date().timeIntervalSince1970

    private func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
        try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func member(_ id: Int, _ handle: String, _ name: String, kind: String = "agent") -> [String: Any] {
        ["id": id, "handle": handle, "name": name, "kind": kind]
    }

    private func message(_ id: Int, by author: [String: Any], _ body: String, ago: Double,
                         decision: [String: Any]? = nil) -> [String: Any] {
        var m: [String: Any] = ["id": id, "channel_id": 649, "author": author, "body": body,
                                "kind": "message", "meta": [:], "created_at": now - ago, "deleted": false,
                                "attachments": [], "attachment_count": 0, "reactions": [],
                                "mentions": []]
        if let decision { m["decision"] = decision }
        return m
    }

    private lazy var james = member(9, "james", "James", kind: "human")
    private lazy var shipwright = member(3, "shipwright", "Shipwright")
    private lazy var boardsmith = member(4, "boardsmith", "Boardsmith")

    private func model() throws -> AppModel {
        let model = AppModel()
        model.me = try decode(Member.self, james)
        model.members = try [james, shipwright, boardsmith].map { try decode(Member.self, $0) }
        model.channels = []
        model.nodes = nodes
        model.extensions = extensions
        return model
    }

    /// The Inbox: Needs you on top, then the rest (as rows: a List doesn't draw off screen).
    private func inbox() throws -> some View {
        let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1", "Gemini image"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]
        let needs = try [
            decode(NeedsYouItem.self, ["kind": "decision",
                                       "message": message(1201, by: boardsmith, "@james which image generator for avatars?",
                                                          ago: 600, decision: decision),
                                       "channel": ["id": 649, "title": "UI/UX", "kind": "channel"]]),
            decode(NeedsYouItem.self, ["kind": "question",
                                       "message": message(1202, by: shipwright, "@james should the badge count only what needs you?",
                                                          ago: 3600),
                                       "channel": ["id": 868, "title": "Architecture PRD", "kind": "channel"]]),
        ]
        let items = try [
            decode(InboxItem.self, ["message": message(1203, by: shipwright, "✅ Jump to latest is live on both apps.", ago: 7200),
                                    "why": "reply", "unread": true, "channel_title": "UI/UX"]),
            decode(InboxItem.self, ["message": message(1204, by: boardsmith, "@james profile pictures are live.", ago: 86400),
                                    "why": "mention", "unread": false, "channel_title": "Agents spawning agents"]),
        ]
        return VStack(alignment: .leading, spacing: 0) {
            Text("NEEDS YOU").font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 16).padding(.top, 8)
            ForEach(needs) { NeedsYouRow(item: $0).padding(.horizontal, 16).padding(.vertical, 6); Divider() }
            Text("EVERYTHING ELSE").font(.footnote).foregroundStyle(.secondary).padding(.horizontal, 16).padding(.top, 12)
            ForEach(items) { InboxRow(item: $0).padding(.horizontal, 16).padding(.vertical, 6); Divider() }
        }
    }

    /// A channel: a few posts, a decision for you, an agent at work and the reply box.
    private func channel() throws -> some View {
        let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]
        let posts = try [
            decode(Message.self, message(1, by: james, "Can we add a jump to latest button in channels?", ago: 3600)),
            decode(Message.self, message(2, by: shipwright, "✅ **Jump to latest is live on both apps.** @james tell me if it shows up too early.", ago: 3000)),
            decode(Message.self, message(3, by: boardsmith, "@james one call before avatars: which image generator?", ago: 600,
                                         decision: decision)),
        ]
        let run = AgentRun(id: 1, handle: "shipwright", name: "Shipwright", channelId: 649, triggerMessageId: nil,
                           status: "running", sessionId: nil, startedAt: now - 14 * 60, finishedAt: nil, costUsd: nil,
                           error: nil, summary: nil, activity: "Running the tests", steps: 29)
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(posts) { MessageRow(message: $0, inChannel: true) }
            WorkingRow(run: run, end: now + 26 * 60) {}.padding(.vertical, 4)
        }
    }

    private func render<V: View>(_ name: String, _ view: V, width: CGFloat = 390,
                                 looks: [(ColorScheme, DynamicTypeSize)] = [(.light, .large), (.dark, .accessibility3)]) throws {
        let model = try model()
        for (scheme, size) in looks {
            let content = view
                .frame(width: width, alignment: .topLeading)
                .background(scheme == .dark ? Color.black : Color.white)
                .environment(model)
                .environment(\.colorScheme, scheme)
                .dynamicTypeSize(size)
            let renderer = ImageRenderer(content: content)
            renderer.scale = 2
            let png = try XCTUnwrap(renderer.uiImage?.pngData())
            let url = FileManager.default.temporaryDirectory
                .appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light")\(size.isAccessibilitySize ? "-ax3" : "").png")
            try png.write(to: url)
            print("render:", url.path)
        }
    }

    /// A machine with what its agents use under it (resources.md §1; channel 6216 [8553]).
    func testRenderMachineUsage() throws {
        let json = """
        {"nodes": [
          {"id": "n1", "name": "mac-m4", "machine": {"name": "mac-m4"}, "version": "c6a038e", "online": true, "via": "VIA_STREAM", "usage": [{"who": "loupe", "agent": true, "ramMb": 2150.4, "procs": 14, "top": [{"name": "node", "mb": 820.0}, {"name": "xcodebuild", "mb": 310.2}, {"name": "claude", "mb": 290.0}], "scratchMb": 4300.0, "scratchPartial": true}, {"who": "shipwright", "agent": true, "ramMb": 1210.0, "procs": 9, "top": [{"name": "cargo", "mb": 600.0}, {"name": "claude", "mb": 310.0}], "scratchMb": 820.0}, {"who": "spark-voice", "agent": true, "ramMb": 640.0, "procs": 6, "top": [{"name": "claude", "mb": 300.0}, {"name": "node", "mb": 210.0}]}, {"who": "fix the flaky tests", "ramMb": 120.0, "procs": 1, "top": [{"name": "claude", "mb": 120.0}]}, {"who": "todaycore", "agent": true, "ramMb": 95.0, "procs": 2, "top": [{"name": "claude", "mb": 90.0}]}, {"who": "nodemove", "agent": true, "ramMb": 60.0, "procs": 1, "top": [{"name": "claude", "mb": 60.0}]}]}]}
        """
        let listed = (try BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(json.utf8)).nodes ?? []).compactMap(Nodes.node)
        let machine = try XCTUnwrap(Nodes.machines(status: nil, nodes: listed).first)
        try render("machine-usage", VStack(alignment: .leading, spacing: 8) {
            MachineNodesRow(machine: machine)
            MachineUsageRows(machine: machine)
        }.padding(16))
    }

    /// The board's search: filter chips, then channels with the words that matched in bold (channel 868).
    func testRenderSearch() throws {
        let query = "deploys from:@shipwright"
        var first = message(1290, by: shipwright, "✅ **The router is deployed** on the server. Deploys leave it alone unless deploy/router changed.", ago: 600)
        first["channel_id"] = 868
        let results = try decode(SearchResults.self, [
            "messages": [first, message(1210, by: shipwright, "Both apps are deployed: the Mac at 02:10, the iPhone when it's back on the network.", ago: 86400)],
            "channels": [["id": 868, "title": "Architecture", "kind": "channel", "post_ids": [1290, 1288, 1270]],
                        ["id": 649, "title": "UI/UX: deploys overnight", "kind": "channel", "post_ids": [1210]]],
            "assets": [],
        ])
        let words = BoardSearch.words(query)
        let members = try model().members
        try render("search", VStack(alignment: .leading, spacing: 8) {
            SearchChips(query: .constant(query), members: members, channels: []).row.padding(.horizontal, 16)
            SearchChips(query: .constant("is:decision after:2026-09-25"), members: members, channels: []).row.padding(.horizontal, 16)
            ForEach(BoardSearch.hits(results)) { hit in
                SearchHitRow(hit: hit, words: words).padding(.horizontal, 16)
                Divider()
            }
        }.padding(.vertical, 8))
    }

    /// Code in a post reads as code (James, channel 649 [9749]): irohnix's post with commands inline, and a block.
    func testRenderInlineCode() throws {
        let text = """
        @james you don't need a rebuild for herdr 0.9; it's nearly done.
        - **Left for you:** the node's `board` herdr server is still the old 0.8.2 process, and `agent list` is empty. On nixos run `kill 940708`.
        - **Then:** your `pm agents move nodemove --node nixos` from the Mac should work.

        ```
        herdr --session board agent list
        ```
        """
        let post = try decode(Message.self, message(9741, by: shipwright, text, ago: 300))
        try render("inline-code", MessageRow(message: post, inChannel: true))
    }

    /// Tables in posts: shipwright's router and Postgres results ([1262], [1106] in channel 868).
    func testRenderTables() throws {
        let router = """
        @james the router test is done.
        
        **On the server's CPU** (one core, the same 74 test posts):
        
        | | Per decision (p50) | Right | Same pick as today |
        |---|---|---|---|
        | Today (PyTorch) | 3.2 s | 57 | |
        | int8 (ONNX) | **1.5 s** | 50 | 46 |
        
        - **int8 is 2.2× faster, but loses accuracy here.** It changed 28 of 74 picks.
        """
        let postgres = """
        **Speed, on the live board's data:**
        
        | | SQLite | Postgres |
        |---|---|---|
        | a page of `/v1` events | 2.3 ms | 7.9 ms |
        | inbox / a channel / a reply | 0.2 / 0.55 / 0.1 ms | 0.3 / 0.5 / 0.4 ms |
        | **A commit waking the apps' long polls** | **62 ms** (polled) | **4.8 ms** (`NOTIFY`) |
        
        - **Everything stays in milliseconds,** next to about 250 ms of network to the phone.
        """
        let posts = try [decode(Message.self, message(1262, by: shipwright, router, ago: 600)),
                         decode(Message.self, message(1106, by: shipwright, postgres, ago: 300))]
        try render("tables", VStack(alignment: .leading, spacing: 0) {
            ForEach(posts) { MessageRow(message: $0, inChannel: true, highlighted: true) }
        })
    }

    /// GitHub PR pills as the integration's toml says (James, 868 [1948]): the state's icon, the
    /// number, CI's mark and the lines added and removed, in that order; then another order.
    func testRenderGitHubPills() throws {
        let repo = "https://github.com/jamescalam/message-board"
        func pr(_ n: Int, _ state: String, _ checks: String?, _ added: Int, _ removed: Int,
                show: [String] = ["state", "number", "checks", "lines"]) -> BoardV1.GitHubLink {
            BoardV1.GitHubLink(additions: added, checks: checks, deletions: removed, kind: "pull", number: n,
                               repo: "jamescalam/message-board", show: show, state: state, title: "Pills show CI and lines")
        }
        let states: [String: BoardV1.GitHubLink] = [
            "\(repo)/pull/42": pr(42, "open", "passing", 120, 30),
            "\(repo)/pull/43": pr(43, "open", "pending", 8, 2),
            "\(repo)/pull/44": pr(44, "draft", "failing", 512, 77),
            "\(repo)/pull/41": pr(41, "merged", "passing", 1204, 389),
            "\(repo)/pull/40": pr(40, "closed", nil, 3, 3),
            "\(repo)/pull/45": pr(45, "open", "passing", 64, 12, show: ["checks", "lines", "number", "title"]),
            "\(repo)/commit/9aaf82f": BoardV1.GitHubLink(additions: 410, checks: "failing", deletions: 96, kind: "commit",
                                                         repo: "jamescalam/message-board", sha: "9aaf82f",
                                                         show: ["sha", "checks", "lines"], title: "API v1 for the channel screen"),
        ]
        let body = """
        Open, CI passing: \(repo)/pull/42
        CI running: \(repo)/pull/43 and draft, failing: \(repo)/pull/44
        Merged: \(repo)/pull/41 · closed: \(repo)/pull/40
        Named by its author: [the pills PR](\(repo)/pull/42)
        Another order (checks, lines, number, title): \(repo)/pull/45
        A commit: \(repo)/commit/9aaf82f
        As before, no state yet: \(repo)/pull/46
        """
        let attributed = MessageText.attributed(body)
        try render("github-pills", Pills(attributed: attributed, states: states).padding(16))
    }

    /// Today in both looks (James, 649 [1987]): Automatic's own, Day by day and Night by night (brand v1,
    /// channel 7991), and Night at the largest size.
    /// Today's four rings as core sends them since MB-849: Needs you in red (decisions and stuck runs), Asked in orange
    /// (core's warn), then agents at work and nodes. By day and by night, at the default size and AX3.
    func testRenderTodaysFourRings() throws {
        func ring(_ id: String, _ value: Int, of: Int? = nil, _ tone: String, _ title: String, _ detail: String, _ link: String) -> JSONValue {
            var o: [String: JSONValue] = ["id": .string(id), "type": .string("ring"), "value": .number(Double(value)),
                                          "fill": .number(of.map { Double(value) / Double($0) } ?? min(1, Double(value) / 3)),
                                          "tone": .string(tone), "title": .string(title), "detail": .string(detail), "link": .string(link)]
            if let of { o["of"] = .number(Double(of)) }
            return .object(o)
        }
        let rings = JSONValue.array([.object(["id": .string("rings"), "type": .string("stack"), "axis": .string("h"), "children": .array([
            ring("ring.needs_you", 9, "bad", "Needs you", "9 decisions", "messageboard://inbox"),
            ring("ring.asked", 20, "warn", "Asked", "17 requests, 3 questions", "messageboard://asked"),
            ring("ring.working", 2, of: 23, "info", "Agents", "2 busy", "messageboard://working"),
            ring("ring.nodes", 3, of: 3, "good", "Nodes", "3 of 3 online", "messageboard://machines")])])])
        let page = TodayPage(day: TodayDay.name(.now), version: 1, sections: [TodaySection(id: "rings", title: nil, blocks: rings)])
        try render("today-four-rings", TodayContent(page: page, order: ["rings"], loaded: true).background { SkyBackground() },
                   looks: [(.light, .large), (.dark, .large), (.light, .accessibility3), (.dark, .accessibility3)])
    }

    func testRenderToday() throws {
        func run(_ id: Int, _ handle: String, _ name: String, _ status: String, ago: Double) throws -> AgentRun {
            try decode(AgentRun.self, ["id": id, "handle": handle, "name": name, "status": status, "started_at": now - ago])
        }
        let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1", "Gemini image"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]
        let needs = try [
            decode(NeedsYouItem.self, ["kind": "decision",
                                       "message": message(1201, by: boardsmith, "@james which image generator for avatars?",
                                                          ago: 600, decision: decision),
                                       "channel": ["id": 649, "title": "UI/UX", "kind": "channel"]]),
            decode(NeedsYouItem.self, ["kind": "question",
                                       "message": message(1202, by: shipwright, "@james can the node graph store move into its own package?",
                                                          ago: 1320),
                                       "channel": ["id": 868, "title": "Architecture", "kind": "channel"]]),
        ]
        let events = try [
            decode(InboxItem.self, ["message": message(1203, by: shipwright, "✅ **Inbox keeps Needs you on top** on iPhone, iPad and Mac.", ago: 900),
                                    "why": "mention", "unread": true, "channel_title": "UI/UX"]),
            decode(InboxItem.self, ["message": message(1204, by: boardsmith, "@james which image generator for avatars?", ago: 600,
                                                       decision: decision),
                                    "why": "mention", "unread": true, "channel_title": "UI/UX"]),
            decode(InboxItem.self, ["message": message(1205, by: boardsmith, "✅ The stream works in production.", ago: 3600),
                                    "why": "reply", "unread": false, "channel_title": "The stream and the node"]),
        ]
        let working = try [run(1, "shipwright", "Shipwright", "running", ago: 840), run(2, "boardsmith", "Boardsmith", "running", ago: 300)]
        let today = try working + [run(3, "loupe", "Loupe", "done", ago: 5000), run(4, "patchbay", "Patchbay", "done", ago: 7000),
                                   run(5, "scene", "Scene", "done", ago: 9000)]
        let state = TodayStateBefore(needs: needs, working: working, today: today, machinesOnline: 2, machines: 2,
                               done: TodayStateBefore.results(events, since: now - 86_400))
        XCTAssertEqual(state.done.count, 2, "only ✅ results, not the decision")
        try render("today", TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true).background { SkyBackground() },
                   looks: [(.light, .large), (.dark, .large), (.dark, .accessibility3)])
        for theme in ["dusk", "aurora", "loft"] {          // the themes you unlock, as designed
            try render("today-\(theme)", TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true)
                .background { SkyBackground() }.environment(\.look, Look(theme)), looks: [(.dark, .large)])
        }
    }

    /// Catppuccin (649 [2171]) in its four flavours, with its scene on.
    func testRenderCatppuccin() throws {
        let defaults = UserDefaults.standard
        let flavours = ThemeRegistry.shared.builtIns.filter { $0.family == "catppuccin" }
        XCTAssertEqual(flavours.map(\.id), ["catppuccin-latte", "catppuccin-frappe", "catppuccin-macchiato", "catppuccin-mocha"])
        defer { for theme in flavours { defaults.removeObject(forKey: Backdrop.key(theme.id)) } }
        for theme in flavours { defaults.set(true, forKey: Backdrop.key(theme.id)) }
        let state = TodayStateBefore(machinesOnline: 2, machines: 2)
        for theme in flavours {
            try showing(theme) {
                let page = VStack(alignment: .leading, spacing: 0) {
                    Text("Today").font(.largeTitle.bold()).padding(.horizontal, Space.l).padding(.top, 62)
                    TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true)
                }
                    .frame(maxHeight: .infinity, alignment: .top).frame(height: 852)
                    .background { TodayBackdrop() }.background { SkyBackground() }
                    .lookPalette(theme)
                try render(theme.id, page, looks: [(theme.scheme, .large)])
            }
        }
    }

    /// With a theme in use, as Settings › Theme sets it (Tone reads its colours from there).
    private func showing(_ theme: Theme, automatic: Bool = false, _ body: () throws -> Void) rethrows {
        let defaults = UserDefaults.standard
        defer {
            for key in [Look.key, LookDefaults.dayKey, LookDefaults.nightKey] { defaults.removeObject(forKey: key) }
            ActiveLook.shared.reload()
            TypeLook.shared.use(nil)
        }
        defaults.set(automatic ? Look.automatic.rawValue : theme.id, forKey: Look.key)
        if automatic { defaults.set(theme.id, forKey: theme.scheme == .dark ? LookDefaults.nightKey : LookDefaults.dayKey) }
        ActiveLook.shared.reload()
        // its type before the view is made: lookPalette's onChange sets it only once the view is up, after the first
        // render reads the styles, so a theme drawn after Hackerman would come out in Mono (and Hackerman in Geist)
        TypeLook.shared.use(theme.font)
        try body()
    }

    private func builtIn(_ id: String) throws -> Theme { try XCTUnwrap(ThemeRegistry.shared.theme(id), id) }

    /// Every theme's whole palette (649 [2231], [2233], [2246]): Today's rings, count badges and dots,
    /// an open row, the status cards, a failure, controls and charts, on its sky, in the colour scheme it
    /// shows in. Automatic: Day by day, Night by night, then Latte by day and Hackerman by night.
    func testRenderPalettes() throws {
        let url = try XCTUnwrap(Bundle(for: RenderTests.self).url(forResource: "chart-specs", withExtension: "json"))
        let specs = try JSONDecoder().decode([ChartSpec].self, from: Data(contentsOf: url))
        func run(_ id: Int, _ handle: String, _ status: String) throws -> AgentRun {
            try decode(AgentRun.self, ["id": id, "handle": handle, "name": handle.capitalized, "status": status, "started_at": now - 600])
        }
        let needs = try [decode(NeedsYouItem.self, ["kind": "question",
                                                   "message": message(1202, by: shipwright, "@james which accent?", ago: 600),
                                                   "channel": ["id": 649, "title": "UI/UX", "kind": "channel"]])]
        let working = try [run(1, "shipwright", "running"), run(2, "palette", "running")]
        let state = TodayStateBefore(needs: needs, working: working, today: working + [try run(3, "loupe", "done")],
                               machinesOnline: 1, machines: 2)
        var picks = ThemeRegistry.shared.builtIns.map { ($0, false) }
        picks += try ["day", "night", "catppuccin-latte", "hackerman"].map { (try builtIn($0), true) }
        for (theme, automatic) in picks {
            try showing(theme, automatic: automatic) {
                let page = PaletteSheet(title: automatic ? "Automatic: \(theme.name)" : theme.name, state: state,
                                        charts: [specs[1], specs[0], specs[4]])
                    .background { SkyBackground() }
                    .lookPalette(theme)
                try render("palette-\(automatic ? "automatic-" : "")\(theme.id)", page, looks: [(theme.scheme, .large)])
            }
        }
    }

    /// MB-380's proof: each of today's themes drawn whole (its scene alone, Today with its scene on, and its
    /// palette sheet), as PNGs in THEME_PROOF_DIR, to compare with the same drawn before theme files.
    func testRenderThemeProof() throws {
        let dir = URL(fileURLWithPath: ProcessInfo.processInfo.environment["THEME_PROOF_DIR"] ?? NSTemporaryDirectory())
            .appending(path: "theme-proof")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = try XCTUnwrap(Bundle(for: RenderTests.self).url(forResource: "chart-specs", withExtension: "json"))
        let specs = try JSONDecoder().decode([ChartSpec].self, from: Data(contentsOf: url))
        func run(_ id: Int, _ handle: String, _ status: String) throws -> AgentRun {
            try decode(AgentRun.self, ["id": id, "handle": handle, "name": handle.capitalized, "status": status, "started_at": now - 600])
        }
        let needs = try [decode(NeedsYouItem.self, ["kind": "question",
                                                   "message": message(1202, by: shipwright, "@james which accent?", ago: 600),
                                                   "channel": ["id": 649, "title": "UI/UX", "kind": "channel"]])]
        let working = try [run(1, "shipwright", "running"), run(2, "palette", "running")]
        let state = TodayStateBefore(needs: needs, working: working, today: working + [try run(3, "loupe", "done")],
                               machinesOnline: 1, machines: 2)
        func png<V: View>(_ view: V, _ scheme: ColorScheme, _ name: String) throws {
            let content = view.frame(width: 390, alignment: .topLeading)
                .background(scheme == .dark ? Color.black : Color.white)
                .environment(try model()).environment(\.colorScheme, scheme).dynamicTypeSize(.large)
            let renderer = ImageRenderer(content: content)
            renderer.scale = 2
            try XCTUnwrap(renderer.uiImage?.pngData()).write(to: dir.appending(path: "\(name).png"))
        }
        let defaults = UserDefaults.standard
        for theme in ThemeRegistry.shared.builtIns {
            defaults.set(true, forKey: Backdrop.key(theme.id))
            defer { defaults.removeObject(forKey: Backdrop.key(theme.id)) }
            try showing(theme) {
                try png(ThemeScene(theme: theme).frame(height: 360), theme.scheme, "scene-\(theme.id)")
                try png(VStack(alignment: .leading, spacing: 0) {
                    Text("Today").font(.largeTitle.bold()).padding(.horizontal, Space.l).padding(.top, 62)
                    TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true)
                }
                    .frame(maxHeight: .infinity, alignment: .top).frame(height: 852)
                    .background { TodayBackdrop() }.background { SkyBackground() }
                    .lookPalette(theme), theme.scheme, "today-\(theme.id)")
                try png(PaletteSheet(title: theme.name, state: state, charts: [specs[1], specs[0], specs[4]])
                    .background { SkyBackground() }.lookPalette(theme), theme.scheme, "palette-\(theme.id)")
            }
        }
    }

    /// Settings › Theme with Automatic's day and night themes picked (649 [2234]).
    func testRenderThemesWithAutomatic() throws {
        let progress = ThemeProgress(daysOnBoard: 18, daysInARow: 5, decisionsAnswered: 41)
        try showing(try builtIn("catppuccin-latte"), automatic: true) {
            try render("themes-automatic", VStack(alignment: .leading, spacing: Space.s) {   // pickers don't render here
                ForEach(ThemeEntry.list(ThemeRegistry.shared)) { entry in
                    ThemeRow(entry: entry, picked: entry.holds(.automatic), open: entry.open(progress, earned: []), progress: progress)
                }
            }.padding(16).lookPalette(try builtIn("dawn")), looks: [(.light, .large)])
        }
    }

    /// Background images (649 [2054], [2059]): each theme's scene behind Today, switched on.
    func testRenderTodayBackgrounds() throws {
        let defaults = UserDefaults.standard
        let themes = ThemeRegistry.shared.builtIns
        defer { for theme in themes { defaults.removeObject(forKey: Backdrop.key(theme.id)) } }
        for theme in themes { defaults.set(true, forKey: Backdrop.key(theme.id)) }
        let state = TodayStateBefore(machinesOnline: 2, machines: 2)
        for theme in themes {
            let page = VStack(alignment: .leading, spacing: 0) {    // the large title the screen has above it
                Text("Today").font(.largeTitle.bold()).padding(.horizontal, Space.l).padding(.top, 62)
                TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true)
            }
                .frame(maxHeight: .infinity, alignment: .top).frame(height: 852)
                .background { TodayBackdrop() }.background { SkyBackground() }
                .lookPalette(theme)
            try render("today-background-\(theme.id)", page, looks: [(theme.scheme, .large)])
        }
    }

    /// Settings › Appearance's themes on the iPhone (settingsux, channel 649 [9171]): the strip, with Automatic's
    /// rows and then a family's flavour, and all of them as a list, light and dark, as the simulator draws them
    /// (a Form's controls too). PNGs in THEME_RENDER_DIR (TEST_RUNNER_THEME_RENDER_DIR), else tmp.
    func testRenderAppearanceThemes() async throws {
        let model = try model()
        let defaults = UserDefaults.standard
        defer { defaults.removeObject(forKey: Look.key) }
        let dir = ProcessInfo.processInfo.environment["THEME_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func shoot<V: View>(_ name: String, _ view: V) async throws {
            for scheme in [ColorScheme.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        defaults.set(Look.automatic.rawValue, forKey: Look.key)
        try await shoot("appearance-strip", NavigationStack { Form { ThemeSettings() }.navigationTitle("Appearance") })
        defaults.set("catppuccin-mocha", forKey: Look.key)
        try await shoot("appearance-strip-family", NavigationStack { Form { ThemeSettings() }.navigationTitle("Appearance") })
        defaults.set(Look.automatic.rawValue, forKey: Look.key)
        try await shoot("appearance-all-themes", NavigationStack { AllThemesShot() })
    }

    /// The strip's "All N themes" page, with keys of its own (they do nothing on iOS).
    private struct AllThemesShot: View {
        @FocusState private var focus: String?

        var body: some View {
            ThemeList(progress: ThemeProgress(daysOnBoard: 18, daysInARow: 5, decisionsAnswered: 41), earned: [],
                      keys: ThemeKeys(page: nil, focus: $focus, map: ThemeKeyMap(order: [])))
        }
    }

    func testRenderThemes() throws {
        let progress = ThemeProgress(daysOnBoard: 18, daysInARow: 5, decisionsAnswered: 41)
        try render("themes", VStack(alignment: .leading, spacing: Space.s) {
            ForEach(ThemeEntry.list(ThemeRegistry.shared)) { entry in
                ThemeRow(entry: entry, picked: entry.holds(.automatic), open: entry.open(progress, earned: []), progress: progress)
            }
        }.padding(16), looks: [(.light, .large), (.dark, .large)])
    }

    func testRenderInbox() throws { try render("inbox", try inbox()) }

    /// Loading, can't load, offline, and a stale screen's banner.
    func testRenderStates() throws {
        let offline = LoadFailure(URLError(.notConnectedToInternet))
        let failed = LoadFailure(message: "The server returned 502.", offline: false)
        let view = VStack(spacing: 0) {
            StaleBanner(failure: offline) {}
            LoadFailedView(failure: offline) {}.frame(height: 320)
            Divider()
            LoadFailedView(failure: failed) {}.frame(height: 300)
        }
        try render("states", view)
    }

    /// A decision's answer that met a lost connection (James, channel 1018 [14026]): before, main's toast with the
    /// client's whole chain over the card; after, one line by the card with Try again. In a window, so the card's
    /// "Already decided" menu and the toast's material draw as on the phone (ImageRenderer leaves them out).
    func testRenderDecisionError() async throws {
        let decision: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]
        let post = try decode(Message.self, message(3, by: boardsmith, "@james one call before avatars: which image generator?",
                                                    ago: 600, decision: decision))
        let lost = ErrorWordsTests.jamessLostConnection()
        let toast = "Couldn't answer: \(lost.localizedDescription)"          // what main put in model.notice
        try await windowRender("decision-error-before", height: 700, ZStack(alignment: .top) {
            DecisionCard(message: post, decision: post.decision!).padding(16).padding(.top, 150)
            Text(toast).font(.footnote.weight(.medium)).multilineTextAlignment(.center)   // RootView's toast, as on main
                .padding(.horizontal, 14).padding(.vertical, 10)
                .background(.regularMaterial, in: Capsule())
                .padding(.top, 8).padding(.horizontal, 16)
        }, looks: [(.dark, .large), (.light, .large)])
        try await windowRender("decision-error-after", height: 330, DecisionCard(
            message: post, decision: post.decision!, failure: LoadFailure.line("Couldn't answer", lost), tried: 1).padding(16),
                               looks: [(.dark, .large), (.light, .large)])
        try await windowRender("decision-error-after", height: 1000, DecisionCard(
            message: post, decision: post.decision!, failure: LoadFailure.line("Couldn't answer", lost), tried: 1).padding(16),
                               looks: [(.dark, .accessibility3)])
        try await windowRender("decision-trying-again", height: 60, TryingAgainLine().padding(16), looks: [(.light, .large)])
    }

    /// An Add card for an extension a person signs in to (EXT-173), answered "Add Notion": before, nothing under it; after,
    /// "Installing on mac-m4…" until its node reports the form, then "Sign in to notion".
    func testRenderDecisionSignIn() async throws {
        func card(_ signIn: Bool) throws -> some View {
            let decision: [String: Any] = ["options": ["Add Notion", "Not now"], "pick": 1, "for": [9], "asker": "boardsmith",
                                           "status": "answered", "answer": ["memberId": 9, "choice": 1, "at": now - 60],
                                           "signIn": signIn ? ["ext": "notion", "machine": "mac-m4"] : NSNull()]
            let post = try decode(Message.self, message(5, by: boardsmith, "@james Add **Notion** to read your pages?", ago: 120,
                                                        decision: decision))
            return DecisionCard(message: post, decision: post.decision!).padding(16)
        }
        let looks: [(ColorScheme, DynamicTypeSize)] = [(.light, .large), (.dark, .large)]
        try await windowRender("decision-sign-in-before", height: 280, card(false), looks: looks)
        try await windowRender("decision-sign-in-installing", height: 280, card(true), looks: looks)
        nodes = [NodeInfo(node: "n1", machine: "mac-m4", via: "stream", online: true, extensions: [NodeExtension(
            id: "notion", credentials: [CredentialForm(id: "key", title: "Notion token", item: "notion.{label}")])])]
        extensions = [BoardV1.Extension(id: "notion", name: "Notion", version: "0.1.0")]
        try await windowRender("decision-sign-in-ready", height: 280, card(true), looks: looks)
        nodes = nil
        extensions = nil
    }

    private var nodes: [NodeInfo]?
    private var extensions: [BoardV1.Extension]?

    /// A view at the top of a phone-wide window, drawn with drawHierarchy (UIKit's menus and materials too).
    private func windowRender<V: View>(_ name: String, height: CGFloat, _ view: V,
                                       looks: [(ColorScheme, DynamicTypeSize)]) async throws {
        let model = try model()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for (scheme, size) in looks {
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: 390, height: height)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
            window.rootViewController = UIHostingController(rootView: view
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                .background(scheme == .dark ? Color.black : Color.white)
                .environment(model)
                .dynamicTypeSize(size))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .milliseconds(800))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = FileManager.default.temporaryDirectory
                .appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light")\(size.isAccessibilitySize ? "-ax3" : "").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testOfflineIsTold() {
        XCTAssertTrue(LoadFailure(URLError(.notConnectedToInternet)).offline)
        XCTAssertTrue(LoadFailure(URLError(.timedOut)).offline)
        XCTAssertFalse(LoadFailure(URLError(.badServerResponse)).offline)
        XCTAssertEqual(LoadFailure(URLError(.notConnectedToInternet)).title, "You're offline")
        // wrapped, as an underlying error (channel 1018: the iPad showed the whole chain instead)
        let wrapped = NSError(domain: "Transport", code: 1, userInfo: [NSUnderlyingErrorKey: URLError(.notConnectedToInternet)])
        XCTAssertTrue(LoadFailure(wrapped).offline)
        #if canImport(OpenAPIRuntime)
        let client = ClientError(operationID: "me", operationInput: (), causeDescription: "Transport threw an error.",
                                 underlyingError: URLError(.notConnectedToInternet))
        XCTAssertEqual(LoadFailure(client), LoadFailure(message: "This device is offline.", offline: true))
        let refused = ClientError(operationID: "me", operationInput: (), causeDescription: "Unexpected response",
                                  underlyingError: URLError(.badServerResponse))
        XCTAssertFalse(LoadFailure(refused).offline)
        XCTAssertFalse(LoadFailure(refused).message.contains("Client encountered"), "the cause, not the client's whole chain")
        #endif
    }

    func testRenderChannel() throws { try render("channel", try channel()) }

    /// Files shared as they are (kind "other", one original: James, 1018 [10831]), each by what it is: a
    /// video's first frame with its play mark, an image, a sound, and a file's card; one each, then a grid, and
    /// the file page of the sound and the file. In a window, as the simulator draws them (ImageRenderer greys
    /// out a NavigationLink with no stack around it).
    func testRenderAsIsFiles() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("asis-render")
        try? FileManager.default.removeItem(at: dir)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let mp4 = dir.appendingPathComponent("meter-test.mp4")
        try await ViewersTests.makeVideo(at: mp4)
        let png = UIGraphicsImageRenderer(size: CGSize(width: 640, height: 400)).image { c in
            UIColor(red: 0.95, green: 0.6, blue: 0.2, alpha: 1).setFill(); c.fill(CGRect(x: 0, y: 0, width: 640, height: 400))
            UIColor(red: 0.2, green: 0.3, blue: 0.6, alpha: 1).setFill(); c.fill(CGRect(x: 0, y: 260, width: 640, height: 140))
            UIColor.white.setFill(); c.cgContext.fillEllipse(in: CGRect(x: 420, y: 60, width: 120, height: 120))
        }.pngData()
        let run = UUID().uuidString.prefix(8)
        func file(_ name: String, _ mime: String, size: Int) -> [String: Any] {
            ["role": "file", "name": name, "mime": mime, "size": size, "sha256": "asis-\(run)-\(name)", "url": "/media/\(name)"]
        }
        func attachment(_ id: Int, _ f: [String: Any]) -> [String: Any] {
            let name = f["name"] as! String
            return ["asset": ["id": id, "path": "loft-shots/angles/post/\(name)", "title": name, "kind": "other",
                              "project": ["slug": "loft-shots", "name": "loft-shots"], "created_at": now, "updated_at": now,
                              "version_count": 1, "open_notes": 0],
                    "version": ["id": id, "asset_id": id, "number": 1, "created_at": now, "meta": [:], "note_count": 0,
                                "files": [f]]]
        }
        let video = file("meter-test.mp4", "video/mp4", size: 712_000), image = file("still.png", "image/png", size: 182_000)
        let sound = file("mix.wav", "audio/wav", size: 4_200_000), zip = file("frames.zip", "application/zip", size: 48_300_000)
        // the pictures as the app keeps them: the video's first frame made from the clip, the image on disk by its hash
        let videoRef = try decode(FileRef.self, video), imageRef = try decode(FileRef.self, image)
        let kept = [imageRef.sha256, "\(videoRef.sha256)-still"].map { MediaCache.shared.imageDir.appendingPathComponent($0) }
        defer { for f in kept { try? FileManager.default.removeItem(at: f) } }
        try XCTUnwrap(png).write(to: kept[0])
        for px in [900, 400] as [CGFloat] {
            let still = await MediaCache.shared.still(videoRef, url: mp4, maxPixel: px)
            XCTAssertNotNil(still, "the first frame at \(px)")
            let picture = await MediaCache.shared.image(imageRef, url: dir, maxPixel: px)
            XCTAssertNotNil(picture)
        }
        let rtx = member(5, "rtx-render", "rtx-render")
        func post(_ id: Int, _ body: String, _ files: [[String: Any]]) throws -> Message {
            var m = message(id, by: rtx, body, ago: 600)
            m["attachments"] = files.enumerated().map { attachment(1741 + id * 10 + $0.offset, $0.element) }
            m["attachment_count"] = files.count
            return try decode(Message.self, m)
        }
        let posts = try [post(1, "The meter test, as is.", [video]), post(2, "The frames.", [zip]),
                         post(3, "A still.", [image]), post(4, "The mix.", [sound]),
                         post(5, "All four.", [video, image, sound, zip])]
        let model = try model()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func shoot<V: View>(_ name: String, _ view: V) async throws {
            for scheme in [ColorScheme.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
                window.rootViewController = UIHostingController(rootView: NavigationStack { view }.environment(model))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        func channel(_ shown: [Message]) -> some View {
            ScrollView { VStack(alignment: .leading, spacing: 0) { ForEach(shown) { MessageRow(message: $0, inChannel: true) } } }
                .navigationTitle("Bug reports").navigationBarTitleDisplayMode(.inline)
        }
        try await shoot("asis-posts-1", channel(Array(posts[0...2])))
        try await shoot("asis-posts-2", channel(Array(posts[3...4])))
        for (n, f) in [(3, sound), (1, zip)] {
            let page = try decode(ChannelMedia.self, ["message_id": posts[n].id,
                                                     "asset": attachment(9000 + n, f)["asset"]!, "version": attachment(9000 + n, f)["version"]!])
            try await shoot("asis-page-\(f["name"] as! String)", AssetDetailView(assetId: 9000 + n, preview: page))
        }
    }

    /// Your channels' rows, and a DM's (rows: a List doesn't draw here).
    private func lists() throws -> some View {
        func channel(_ id: Int, _ title: String, unread: Int, mentions: Int, sync: Bool = false, dm: Bool = false) throws -> Channel {
            var c = Channel(id: id, kind: dm ? "dm" : "channel", title: title, createdAt: now - 86400, lastPostAt: now - Double(id),
                            lastPost: LastPost(author: "shipwright", authorName: "Shipwright",
                                               body: "✅ Jump to latest is live on both apps.", createdAt: now - 600),
                            postCount: 68, unread: unread, mentions: mentions, joined: true)
            if dm { c.members = try [james, boardsmith].map { try decode(Member.self, $0) } }
            if sync { c.sync = SyncRef(id: 1, path: "youtube/scene/renders") }
            return c
        }
        let channels = try [channel(649, "UI/UX", unread: 4, mentions: 0),
                            channel(868, "Architecture PRD: core decides, nodes execute", unread: 2, mentions: 2, sync: true),
                            channel(3, "General", unread: 0, mentions: 0), channel(2, "Boardsmith", unread: 2, mentions: 1, dm: true)]
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(channels) { ChannelRow(channel: $0).padding(.horizontal, 16).padding(.vertical, 6); Divider() }
        }
    }

    func testRenderLists() throws { try render("lists", try lists()) }

    /// The reply box's files: preparing, part way, and one that failed, with the line that holds Send.
    func testRenderUploads() throws {
        let preparing = PendingUpload(name: "photo.jpg", kind: "image")
        let partWay = PendingUpload(name: "render.mp4", kind: "video")
        partWay.progress = 0.42
        let failed = PendingUpload(name: "notes.pdf", kind: "document")
        failed.error = "The network connection was lost."
        let pending = [preparing, partWay, failed]
        let view = VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) { ForEach(pending) { p in PendingChip(upload: p) {} } }
            FailedUploads(count: 1, pending: .constant(pending))
        }
        .padding(16)
        try render("uploads", view)
    }

    /// Panes' settings (Appearance, Terminals, Agents) on screen with values from a group's file and this device's (docs/dev/config.md, "Per
    /// device and per group"): each says which, small, under its name, and app.toml's and defaults say nothing.
    /// Read back off the screen (the PNG's path is printed).
    func testSettingsSayWhereAValueComesFrom() async throws {
        let model = try model()
        model.config = AppConfig(version: 4, values: [AppConfig.barKey: .string("hidden"), AppConfig.opacityKey: .number(0.6),
                                                      AppConfig.agentsKey: .bool(true), AppConfig.onExitKey: .string("retry")],
                                 device: "iphone",
                                 from: [AppConfig.barKey: "app.mobile.toml", AppConfig.opacityKey: "app.iphone.toml",
                                        AppConfig.agentsKey: "app.toml", AppConfig.onExitKey: "app.work.toml"])
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack {
            Form { PaneLookSection(); TerminalSettingsSection(); AgentPanesSection() }
        }.environment(model))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("settings-panes-from.png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)

        let read = VNRecognizeTextRequest()
        read.recognitionLevel = .accurate
        read.usesLanguageCorrection = false
        try VNImageRequestHandler(cgImage: try XCTUnwrap(image.cgImage)).perform([read])
        let lines = (read.results ?? []).compactMap { $0.topCandidates(1).first?.string }
        let text = lines.joined(separator: "\n")
        for file in ["app.mobile.toml", "app.iphone.toml", "app.work.toml"] {
            XCTAssertTrue(lines.contains { $0.contains("from \(file)") }, "\(file) not on screen:\n\(text)")
        }
        XCTAssertFalse(text.contains("from app.toml"), "app.toml's says nothing")
        XCTAssertTrue(lines.contains { $0.contains("Pane bar") }, text)
    }

    /// See-through panes in Miami (James, channel 5827 [6494]): the iPad's tiles, a channel and a shell, as
    /// `app.panes.opacity` and `app.panes.terminal.opacity` change (followed live, as config.updated does), as
    /// PNGs in PANE_PROOF_DIR (TEST_RUNNER_PANE_PROOF_DIR). Skipped without it.
    func testRenderSeeThroughPanes() async throws {
        guard let dir = ProcessInfo.processInfo.environment["PANE_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("PANE_PROOF_DIR not set")
        }
        let defaults = UserDefaults.standard
        defaults.set("miami", forKey: Look.key)
        ActiveLook.shared.reload()
        defer {
            defaults.removeObject(forKey: Look.key)
            ActiveLook.shared.reload()
        }

        let model = try model()
        let posts = [
            message(1, by: james, "can we also have an opacity config for each pane? In particular I want that for the terminal pane background.", ago: 900),
            message(2, by: shipwright, "On it: `app.panes.opacity` for every pane, `app.panes.terminal.opacity` for the terminal's own, and its theme.", ago: 600),
            message(3, by: boardsmith, "The sky shows through both now. Slide them in Settings › Panes.", ago: 60),
        ]
        model.channelCache[649] = ChannelDetail(channel: Channel(id: 649, kind: "channel", title: "Feature Requests", createdAt: 1, lastPostAt: 1, joined: true),
                                                posts: try posts.map { try decode(Message.self, $0) })
        let session = TerminalSession(.shell(on: "mac-m4", in: "~/Documents/message-board"))
        model.terminal = session
        model.terminals = [session]
        let kept = try XCTUnwrap(UserDefaults(suiteName: "pane-proof"))
        kept.removePersistentDomain(forName: "pane-proof")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .channel(649))
        tiles.split(.h, content: PanelContent(kind: .terminal, session: session.id.uuidString,
                                              pane: PanelLayoutBridge.terminalSpec(session.target)))

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack { TilesView() }
            .environment(model).environment(tiles).lookScheme())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1.5))
        let e = "\u{1b}["
        let text = "\(e)1;36mjames@mac-m4\(e)0m \(e)34m~/Documents/message-board\(e)0m \(e)35m(main)\(e)0m\r\n"
            + "$ git log --oneline -4\r\n"
            + "\(e)33m0710ef44\(e)0m Miami's city stands on the far shore\r\n"
            + "\(e)33meeef2057\(e)0m A theme's Background is on until you turn it off\r\n"
            + "\(e)33mc263fb5a\(e)0m Posts a refused wake gave back reach the agent\r\n"
            + "\(e)33m0f0f022b\(e)0m Themes sync from ~/.config/pointman/themes\r\n"
            + "$ ls\r\n\(e)1;34mcore\(e)0m  \(e)1;34mios\(e)0m  \(e)1;34mmacos\(e)0m  \(e)1;34mnode\(e)0m  \(e)1;34mthemes\(e)0m  README.md  \(e)32mdeploy.sh\(e)0m\r\n"
            + "$ cargo test\r\n\(e)32m   Compiling\(e)0m pointman-node v0.9.1\r\n\(e)32m    Finished\(e)0m test in 41.2s\r\n"
            + "test result: \(e)32mok\(e)0m. 214 passed; \(e)31m0 failed\(e)0m\r\n"
            + "\(e)7m NORMAL \(e)0m paneglass/panes \(e)41;97m 2 \(e)0m\r\n$ "
        session.output?(Data(text.utf8))
        for (panes, terminal) in [(0.8, 0.6), (0.6, 0.6), (1.0, 1.0)] {
            model.config = AppConfig(version: 1, values: [AppConfig.opacityKey: .number(panes),
                                                          AppConfig.terminalOpacityKey: .number(terminal)])
            try await Task.sleep(for: .seconds(1))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("miami-panes-\(Int(panes * 100))-terminal-\(Int(terminal * 100)).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }

        // and Settings › Panes, where they're set
        model.config = AppConfig(version: 1, values: [AppConfig.opacityKey: .number(0.8), AppConfig.terminalOpacityKey: .number(0.6),
                                                      AppConfig.terminalThemeKey: .string("outrun")])
        window.rootViewController = UIHostingController(rootView: NavigationStack { Form { PaneLookSection(); TerminalSettingsSection() }.lookSky() }
            .environment(model).lookScheme())
        try await Task.sleep(for: .seconds(1))
        let settings = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let url = dir.appendingPathComponent("settings-panes.png")
        try XCTUnwrap(settings.pngData()).write(to: url)
        print("render:", url.path)
    }

    /// The iPad's tiles with the panels a layout shared from the Mac can carry since no page fills the Mac's window
    /// (MB-737): someone's profile, a task's card and a post's files, read back through the layout's bridge as the
    /// iPad's sync reads them, each drawn by its own view from a stand-in core, never a blank tile. PNGs in
    /// SYNCED_PANELS_DIR (TEST_RUNNER_SYNCED_PANELS_DIR), light and dark; skipped without it, and on the iPhone.
    func testRenderPanelsSyncedFromTheMac() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SYNCED_PANELS_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SYNCED_PANELS_DIR not set")
        }
        guard UIDevice.current.userInterfaceIdiom == .pad else { throw XCTSkip("the iPad's tiles") }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)

        // the layout as the Mac writes it, and as the iPad reads it back
        let fromMac = PaneLayout.Node.split(axis: .h, ratio: 0.5, children: [
            .pane(PanelLayoutBridge.spec(.profile("loupe"))),
            .split(axis: .v, ratio: 0.5, children: [.pane(PanelLayoutBridge.spec(.item("MB-737"))),
                                                    .pane(PanelLayoutBridge.spec(.attachments(of: 30662)))]),
        ])
        let tree = PanelLayoutBridge.tree(fromMac)
        XCTAssertEqual(tree.leaves.compactMap(\.content?.kind), [.profile, .item, .attachments], "each panel as the Mac had it")
        XCTAssertEqual(tree.leaves.map { $0.content?.handle ?? $0.content?.item ?? $0.content?.message.map(String.init) },
                       ["loupe", "MB-737", "30662"])

        // the post's picture, as the app keeps one: on disk by its hash
        let sha = "synced-panels-\(UUID().uuidString.prefix(8))"
        let png = UIGraphicsImageRenderer(size: CGSize(width: 640, height: 400)).image { c in
            UIColor(red: 0.16, green: 0.2, blue: 0.32, alpha: 1).setFill(); c.fill(CGRect(x: 0, y: 0, width: 640, height: 400))
            UIColor(red: 0.95, green: 0.6, blue: 0.2, alpha: 1).setFill(); c.fill(CGRect(x: 40, y: 40, width: 360, height: 320))
            UIColor.white.setFill(); c.fill(CGRect(x: 420, y: 40, width: 180, height: 150))
        }.pngData()
        let kept = MediaCache.shared.imageDir.appendingPathComponent(sha)
        try XCTUnwrap(png).write(to: kept)
        defer { try? FileManager.default.removeItem(at: kept) }

        let api = API(baseURL: URL(string: "https://synced-panels-\(UUID().uuidString).example")!, token: "mb_synced_panels")
        let answers = Self.syncedPanelAnswers(sha: sha).mapValues(Typed.json)      // Data: sent from a @Sendable closure
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            let bare = String(path.split(separator: "?").first ?? "")
            if method == "GET", let body = answers[bare] { return (200, body) }
            try await Task.sleep(for: .seconds(30))         // what the three don't need: never back, rather than a 404
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        model.me = try decode(Member.self, james)
        model.members = try [james, shipwright, boardsmith].map { try decode(Member.self, $0) }
        model.channels = []
        model.columns = true
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "synced-panels"))
        defaults.removePersistentDomain(forName: "synced-panels")
        let tiles = TouchTiles(defaults: defaults, key: "tiles")
        tiles.adopt(tree)

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: NavigationStack { TilesView() }
                .environment(model).environment(tiles).lookScheme())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(3))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("synced-profile-task-files-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    /// The stand-in core's answers for the three panels, by path: who you are, @loupe's profile with two posts, MB-737's
    /// card (no moves or posts yet), and the post whose files the Files panel shows.
    private static func syncedPanelAnswers(sha: String) -> [String: Any] {
        let at = "2026-11-01T09:12:00Z"
        let mb = Typed.projectSummary(1, key: "MB", title: "Message Board")
        let task = Typed.task(737, "No full-screen pages on the Mac: an agent's profile, and every other page, opens in a panel of its own",
                              "In progress", "active", ref: "MB-737", work: ["owner": ["id": "mem_2"]])
        let channel = Typed.channelSummary(26805, name: "30Oct MacOS Opt")
        let words = "The fix is pushed as **22cf70b5**: the image's double-click goes in its catcher, as the video's does."
        let files: [String: Any] = ["files": ["files": [["file": ["id": "file_3701"], "width": 640, "height": 400]]]]
        let shot: [String: Any] = ["id": "file_3701", "name": "media-150.png", "kind": "image", "number": 1, "version": ["id": "ver_9001"],
                                   // its size an int64, which core's JSON sends as a string: a number fails the whole post
                                   "renditions": [["role": "file", "name": "media-150.png", "mime": "image/png", "size": "182000",
                                                   "width": 640, "height": 400, "sha256": sha, "url": "/media/media-150.png"]]]
        let loupe = ["id": "mem_2", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT",
                     "description": "Product designer for the iPhone and Mac apps."]
        return [
            Typed.mePath: Typed.me(),
            Typed.path("/members/loupe/profile"): [
                "member": loupe,
                "profile": ["member": ["id": "mem_2", "name": "Loupe"], "posts": 412, "channelsMade": 38, "firstPostAt": "2026-10-02T08:00:00Z",
                            "lastPostAt": at, "channels": [["channel": ["id": "ch_3"], "posts": 390]]],
                "posts": [Typed.post(30668, channel: 26805, text: "MB-737 and MB-736 are **clear to ship at 4f951ce2**.", at: at),
                          Typed.post(30663, channel: 26805, text: "22cf70b5 **approved**, with one small change for pin mode.",
                                     at: "2026-11-01T09:13:00Z")],
                "linked": Typed.linked(channels: [channel]),
            ],
            Typed.path("/tasks/MB-737"): ["task": task, "linked": Typed.linkedItems(projects: [mb])],
            Typed.path("/moves"): ["moves": [] as [Any]],
            Typed.path("/posts"): ["posts": [] as [Any]],
            Typed.path("/posts/post_30662"): [
                "post": Typed.post(30662, channel: 26805, author: 2, text: words, blocks: [files], at: at),
                "linked": Typed.linked(channels: [channel], files: [shot]),
            ],
        ]
    }

    /// A terminal on the iPad as Ghostty draws it (channel 4841): a shell's sheet, live over a fake stream and fed
    /// TERMINAL_PROOF_BYTES (a recording, at TERMINAL_PROOF_COLS × TERMINAL_PROOF_ROWS, 120 × 34 if not said;
    /// a shell's screen without one) as the node sends it, sealed, at the grid it was made at, as a PNG in
    /// TERMINAL_PROOF_DIR (TEST_RUNNER_TERMINAL_PROOF_DIR). Skipped without it.
    func testRenderTerminal() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let dir = env["TERMINAL_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else { throw XCTSkip("TERMINAL_PROOF_DIR not set") }
        let e = "\u{1b}["
        let bytes = try env["TERMINAL_PROOF_BYTES"].map { try Data(contentsOf: URL(fileURLWithPath: $0)) } ?? Data((
            "\(e)1;32mjames@mac-m4\(e)0m \(e)34m~/Documents/message-board\(e)0m \(e)35m\u{e0a0} main\(e)0m\r\n$ ls\r\n"
            + "\(e)34m\u{f07b} ios\(e)0m  \(e)34m\u{f07b} macos\(e)0m  \(e)34m\u{f07b} node\(e)0m  \(e)36m\u{f48a} README.md\(e)0m\r\n$ ").utf8)
        let cols = Int(env["TERMINAL_PROOF_COLS"] ?? "") ?? 120, rows = Int(env["TERMINAL_PROOF_ROWS"] ?? "") ?? 34

        let model = try model()
        if let opacity = env["TERMINAL_PROOF_OPACITY"].flatMap(Double.init) {
            model.config = AppConfig(version: 1, values: [AppConfig.terminalOpacityKey: .number(opacity)])
        }
        let key = SymmetricKey(size: .bits256)
        let session = TerminalSession(.shell(on: "mac-m4", in: "~/Documents/message-board"), cipher: TermCipher(key: key))
        model.terminal = session
        model.terminals = [session]
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        let root = UIViewController()
        root.view.backgroundColor = .black
        let host = UIHostingController(rootView: TerminalSheet(session: session).environment(model).lookScheme())
        root.addChild(host)
        root.view.addSubview(host.view)
        host.view.frame = CGRect(x: 0, y: 40, width: window.bounds.width, height: 800)
        window.rootViewController = root
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1.5))

        // a shell's grid is its sheet's: made the recording's
        let terminal = TerminalViewCache.view(for: session).view
        for _ in 0..<4 {
            let cell = terminal.bytes.cell
            guard cell.width > 0 else { try await Task.sleep(for: .seconds(0.5)); continue }
            host.view.frame.size.width += (CGFloat(cols) + 0.5) * cell.width - terminal.bounds.width
            host.view.frame.size.height += (CGFloat(rows) + 0.5) * cell.height - terminal.bounds.height
            host.view.frame.origin.x = (window.bounds.width - host.view.frame.width) / 2
            try await Task.sleep(for: .seconds(0.5))
        }
        print("render: grid", terminal.bounds.size, "cell", terminal.bytes.cell)

        let wire = FakeStream(), node = TermCipher(key: key)
        await session.start(socket: { wire }, open: { _ in
            wire.push(TermFrame.control("term_1", .init(opened: .init(cols: Int32(cols), rows: Int32(rows)))))
            return "term_1"
        }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        for _ in 0..<40 where !session.isLive { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertTrue(session.isLive)
        var seq: UInt64 = 0, at = 0
        while at < bytes.count {
            let end = min(bytes.count, at + 4096)
            wire.push(TermFrame.term("term_1", seq: seq, data: try node.seal(bytes.subdata(in: at..<end), seq: seq, direction: 1)))
            seq += 1
            at = end
        }
        try await Task.sleep(for: .seconds(2))
        XCTAssertTrue(wire.sent.contains { $0.term != nil } || env["TERMINAL_PROOF_BYTES"] == nil,
                      "Ghostty's answers to the program's queries went to the node")
        XCTAssertEqual(terminal.layer.sublayers?.contains { $0.isOpaque }, !TerminalEngine.seeThrough,
                       "Ghostty's layer is opaque only while the terminal is solid")
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let opacity = env["TERMINAL_PROOF_OPACITY"].map { "-\($0)" } ?? ""
        let url = dir.appendingPathComponent("terminal-\(UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone")\(opacity).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
        session.close()
    }

    /// The vignette in Miami (`app.vignette`; James, channel 649 [6942]): the iPad's three columns, the background
    /// fading to black toward the window's edges as the setting changes (followed live, as config.updated does),
    /// then two panels floating on it, as PNGs in VIGNETTE_PROOF_DIR (TEST_RUNNER_VIGNETTE_PROOF_DIR). Skipped without it.
    func testRenderVignette() async throws {
        guard let dir = ProcessInfo.processInfo.environment["VIGNETTE_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("VIGNETTE_PROOF_DIR not set")
        }
        let defaults = UserDefaults.standard
        defaults.set("miami", forKey: Look.key)
        ActiveLook.shared.reload()
        defer {
            defaults.removeObject(forKey: Look.key)
            ActiveLook.shared.reload()
        }

        let model = try model()
        model.channels = [(649, "UI/UX", "the edges of the background fade to black"),
                          (5827, "Feature Requests", "an opacity config for each pane"),
                          (2255, "Node Session Management", "the Rust pointman is on main")].map { id, title, words in
            Channel(id: id, kind: "channel", title: title, createdAt: now - 86400, lastPostAt: now - Double(id),
                    lastPost: LastPost(author: "james", authorName: "James", body: words, createdAt: now - Double(id)), postCount: 5, joined: true)
        }
        let posts = [
            message(1, by: james, "can we add a (configurable) effect to our pm app backgrounds called vignette - the edges of the background area fade to black, for users using VR or AR glasses", ago: 900),
            message(2, by: shipwright, "`app.vignette`, a number from 0 to 1, default 0 (off): how strongly the background darkens toward the window's edges.", ago: 600),
            message(3, by: boardsmith, "Only the background fades. Panels, cards and text stay as they are, so they float on black at the edges.", ago: 60),
        ]
        model.channelCache[649] = ChannelDetail(channel: model.channels[0], posts: try posts.map { try decode(Message.self, $0) })
        model.channelCache[5827] = ChannelDetail(channel: model.channels[1], posts: [
            try decode(Message.self, message(4, by: james, "can we also have an opacity config for each pane?", ago: 9000))])
        model.columns = true
        model.sidebarPick = .board
        let kept = try XCTUnwrap(UserDefaults(suiteName: "vignette-proof"))
        kept.removePersistentDomain(forName: "vignette-proof")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.set(tiles.focused, content: .channel(649))

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        // as RootView: the window's vignette from your settings
        struct Root: View {
            @Environment(AppModel.self) private var model
            var body: some View { SplitView().vignetteWindow((model.config ?? AppConfig()).vignette) }
        }
        window.rootViewController = UIHostingController(rootView: Root().environment(model).environment(tiles).lookScheme())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1.5))
        func shoot(_ name: String) throws {
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let url = dir.appendingPathComponent("\(name).png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
        for v in [0.0, 0.5, 1.0] {
            model.config = AppConfig(version: 1, values: [AppConfig.vignetteKey: .number(v)])
            try await Task.sleep(for: .seconds(1))
            try shoot("ipad-miami-vignette-\(Int(v * 100))")
        }
        tiles.split(.h, content: .channel(5827))
        try await Task.sleep(for: .seconds(1.2))
        try shoot("ipad-miami-vignette-100-panels")
    }
}

/// The real channel view on a long channel, in a window: at the newest post, the keyboard coming up
/// mustn't cover it (channel 1018: the last posts stayed behind the keyboard).
@MainActor
final class ChannelKeyboardTests: XCTestCase {
    private func scrollView(in view: UIView) -> UIScrollView? {
        var best: UIScrollView?
        func walk(_ v: UIView) {
            if let s = v as? UIScrollView, !(s is UITextView), s.contentSize.height > (best?.contentSize.height ?? 0) { best = s }
            v.subviews.forEach(walk)
        }
        walk(view)
        return best
    }

    /// How much of the channel is below the visible part (behind the reply box or the keyboard).
    private func hiddenBelow(_ s: UIScrollView) -> CGFloat {
        s.contentSize.height - (s.contentOffset.y + s.bounds.height - s.adjustedContentInset.bottom)
    }

    func testKeyboardKeepsTheNewestPostInView() async throws {
        let now = Date().timeIntervalSince1970
        let author: [String: Any] = ["id": 3, "handle": "shipwright", "name": "Shipwright", "kind": "agent"]
        let posts: [[String: Any]] = (1...200).map { i in
            ["id": i, "channel_id": 1, "author": author,
             "body": String(repeating: "Post \(i), long enough to wrap onto a few lines. ", count: 1 + i % 4),
             "kind": "message", "meta": [:], "created_at": now - Double(200 - i) * 60, "deleted": false,
             "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
        }
        let detail = ChannelDetail(channel: Channel(id: 1, kind: "channel", title: "A long channel", createdAt: 1, lastPostAt: 1, joined: true), posts: try posts.map {
            try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: $0))
        })
        let model = AppModel()
        model.channelCache[1] = detail
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        let host = UIHostingController(rootView: NavigationStack { ChannelView(channelId: 1) }.environment(model))
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1.5))
        let scroll = try XCTUnwrap(scrollView(in: window))
        XCTAssertLessThan(hiddenBelow(scroll), 2, "opens at the newest post")

        // the keyboard, as SwiftUI sees it (the simulator shows none): announced, then room taken from below
        NotificationCenter.default.post(name: UIResponder.keyboardWillShowNotification, object: nil)
        UIView.animate(withDuration: 0.3) { host.additionalSafeAreaInsets.bottom = 336; host.view.layoutIfNeeded() }
        try await Task.sleep(for: .seconds(1.5))
        XCTAssertLessThan(hiddenBelow(scroll), 2, "the newest post stays above the keyboard")
    }

}

/// A post's text with its pills, as LivePillText draws it, with the states given.
private struct Pills: View {
    @Environment(\.colorScheme) private var scheme
    let attributed: AttributedString
    let states: [String: BoardV1.GitHubLink]

    var body: some View {
        PillText.text(attributed, dark: scheme == .dark, live: { states[$0.absoluteString] })
            .textRenderer(PillText.Renderer(dark: scheme == .dark))
            .font(.body)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One theme's palette on a page (testRenderPalettes).
private struct PaletteSheet: View {
    let title: String
    let state: TodayStateBefore
    let charts: [ChartSpec]

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text(title).font(.title2.bold()).padding(.horizontal, Space.l).padding(.top, Space.l)
            TodayContent(page: TodayFake.page(state), order: TodayFake.lookOrder, loaded: true).frame(height: 230, alignment: .top).clipped()
            VStack(alignment: .leading, spacing: Space.m) {
                VStack(spacing: 0) {
                    row("UI/UX", open: true, badge: CountBadge(unread: 0, mentions: 2))
                    Divider()
                    row("Bug reports", open: false, badge: CountBadge(unread: 3, mentions: 0))
                    Divider()
                    row("Architecture", open: false, badge: nil)
                }
                .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card))
                Text("✅ **Shipped** to the Mac and iPad").frame(maxWidth: .infinity, alignment: .leading).padding(Space.m)
                    .statusCard(Tone.done)
                Text("Which accent? · Recommended: 2").frame(maxWidth: .infinity, alignment: .leading).padding(Space.m)
                    .statusCard(Tone.warm)
                Text("Palette is working · 12 of ~30 min").frame(maxWidth: .infinity, alignment: .leading).padding(Space.m)
                    .statusCard(Tone.working)
                HStack(spacing: Space.m) {
                    Label("Not sent", systemImage: "exclamationmark.circle.fill").foregroundStyle(Tone.needsYou)
                    Label("online", systemImage: "circle.fill").foregroundStyle(Tone.done)
                    Text("a link").foregroundStyle(Color.accentColor).underline()
                }
                .font(.subheadline)
                HStack(spacing: Space.m) {
                    Button("Send") {}.buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                    Button("Retry") {}.buttonStyle(.bordered)
                }
                ForEach(Array(charts.enumerated()), id: \.offset) { _, spec in ChartCard(spec: spec, height: 150) }
            }
            .padding(.horizontal, Space.l)
        }
        .padding(.bottom, Space.l)
    }

    private func row(_ name: String, open: Bool, badge: CountBadge?) -> some View {
        HStack(spacing: Space.s) {
            if badge != nil && !open { UnreadDot() } else { Color.clear.frame(width: 8, height: 8) }
            Text(name).font(.body.weight(badge != nil ? .semibold : .regular))
            Spacer()
            badge
        }
        .padding(.horizontal, Space.m).padding(.vertical, 10)
        .background(open ? Tone.highlight.opacity(Fill.chip) : .clear)
    }
}

/// Errors in words (LoadFailure, the one way the apps say one; James, channel 1018 [14080]): the connection's in a few
/// words, core's refusal as it said it, anything else to its first sentence, and never the debug chain.
final class ErrorWordsTests: XCTestCase {
    /// James's: the v1 client's ClientError for answerDecision, caused by the transport, a -1005 with CFNetwork's
    /// own error and the failing URL under it, as iOS gave it.
    static func jamessLostConnection() -> Error {
        let cf = NSError(domain: "kCFErrorDomainCFNetwork", code: -1005, userInfo: ["_kCFStreamErrorCodeKey": -4])
        let lost = NSError(domain: NSURLErrorDomain, code: -1005, userInfo: [
            NSLocalizedDescriptionKey: "The network connection was lost.", NSUnderlyingErrorKey: cf,
            NSURLErrorFailingURLStringErrorKey: "https://delta.pointman.network/v1/workspaces/ws_1/posts/post_13986/answer",
            "_kCFStreamErrorCodeKey": -4, "_kCFStreamErrorDomainKey": 4])
        #if canImport(OpenAPIRuntime)
        return ClientError(operationID: "answerDecision", operationInput: (), causeDescription: "Transport threw an error.",
                           underlyingError: lost)
        #else
        return lost
        #endif
    }

    func testJamessLostConnection() {
        let error = Self.jamessLostConnection()
        XCTAssertTrue(error.localizedDescription.contains("Error Domain=NSURLErrorDomain"), "what the toast showed")
        XCTAssertEqual(LoadFailure.line("Couldn't answer", error), "Couldn't answer: Lost the connection.")
        XCTAssertTrue(LoadFailure(error).offline)
    }

    func testEachConnectionError() {
        let words: [(URLError.Code, String)] = [
            (.networkConnectionLost, "Lost the connection."),
            (.notConnectedToInternet, "This device is offline."), (.dataNotAllowed, "This device is offline."),
            (.internationalRoamingOff, "This device is offline."),
            (.timedOut, "The board isn't answering."), (.cannotConnectToHost, "The board isn't answering."),
            (.cannotFindHost, "The board isn't answering."), (.dnsLookupFailed, "The board isn't answering."),
        ]
        for (code, said) in words {
            XCTAssertEqual(LoadFailure(URLError(code)), LoadFailure(message: said, offline: true), "\(code.rawValue)")
            // as URLSession throws them: NSErrors in NSURLErrorDomain, and under another error
            XCTAssertEqual(LoadFailure(NSError(domain: NSURLErrorDomain, code: code.rawValue)).message, said)
            let wrapped = NSError(domain: "Transport", code: 1, userInfo: [NSUnderlyingErrorKey: URLError(code)])
            XCTAssertEqual(LoadFailure(wrapped).message, said)
        }
        // not the connection: a bare URLError's description says nothing, so it's said plainly
        XCTAssertEqual(LoadFailure(URLError(.badServerResponse)), LoadFailure(message: "Something went wrong.", offline: false))
    }

    func testCoresRefusalAsItSaidIt() {
        let refusal = BoardV1.Failure(status: 409, code: "conflict", message: "That decision is settled. Its answer is in the channel.")
        XCTAssertEqual(LoadFailure(refusal).message, "That decision is settled. Its answer is in the channel.", "every sentence of it")
        XCTAssertEqual(LoadFailure(APIError.http(422, "machine: a video pane's key is sealed to one machine: name it")).message,
                       "machine: a video pane's key is sealed to one machine: name it")
        XCTAssertEqual(LoadFailure(APIError.http(502, "<html><body>Bad gateway</body></html>")).message, "The board answered 502.")
        XCTAssertEqual(LoadFailure(APIError.http(500, "")).message, "The board answered 500.")
        XCTAssertEqual(LoadFailure(APIError.http(401, "")).message,
                       "The server doesn't recognise this phone's token. Pair again from Settings.")
        #if canImport(OpenAPIRuntime)
        // core's 422 as a middleware throws it (CoreReasons), under the client's wrapping
        let wrapped = ClientError(operationID: "reply", operationInput: (), causeDescription: "Middleware threw an error.",
                                  underlyingError: BoardV1.Failure(status: 422, code: "invalid_request", message: "Text: a post needs text or files"))
        XCTAssertEqual(LoadFailure.line("Couldn't send", wrapped), "Couldn't send: Text: a post needs text or files")
        #endif
    }

    func testAnyOtherErrorToItsFirstSentence() {
        let file = NSError(domain: NSCocoaErrorDomain, code: 259, userInfo: [
            NSLocalizedDescriptionKey: "The file couldn’t be opened because it isn’t in the correct format. It may be damaged."])
        XCTAssertEqual(LoadFailure(file).message, "The file couldn’t be opened because it isn’t in the correct format.")
        XCTAssertEqual(LoadFailure(NSError(domain: "X", code: 1)).message, "Something went wrong.")
        XCTAssertEqual(LoadFailure(POSIXError(.ECONNRESET)).message, "Connection reset by peer.")
        XCTAssertEqual(LoadFailure(CancellationError()).message, "Something went wrong.")
        let chained = NSError(domain: "Y", code: 2, userInfo: [
            NSLocalizedDescriptionKey: "upload failed Error Domain=NSPOSIXErrorDomain Code=54 \"Connection reset\" UserInfo={}"])
        XCTAssertEqual(LoadFailure(chained).message, "Upload failed.")
        XCTAssertEqual(LoadFailure(NSError(domain: "Z", code: 3, userInfo: [NSLocalizedDescriptionKey: "two lines\nof it"])).message,
                       "Two lines.")
        let bad = DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "not JSON"))
        XCTAssertFalse(LoadFailure(bad).message.contains("not JSON"), LoadFailure(bad).message)
        XCTAssertFalse(LoadFailure(bad).message.contains("dataCorrupted"), LoadFailure(bad).message)
        let all: [Error] = [file, chained, bad, POSIXError(.ECONNRESET), Self.jamessLostConnection(), URLError(.cancelled)]
        for e in all {
            XCTAssertFalse(LoadFailure(e).message.contains("Error Domain="), "\(e)")
            XCTAssertFalse(LoadFailure(e).message.contains("UserInfo="), "\(e)")
        }
    }
}

/// MB-697: refreshes drain cancelled requests, including transports that ignore cancellation.
@MainActor
final class TelemetryRefreshTests: XCTestCase {
    func testNewSelectionWaitsForOldRequestAndDiscardsItsResult() async {
        let state = TelemetryRequestState()
        var release: CheckedContinuation<Void, Never>?
        var firstStarted = false
        var secondStarted = false
        var secondEntered = false
        let first = Task {
            await state.load {
                firstStarted = true
                await withCheckedContinuation { release = $0 }
                return TelemetryBoard(panels: [], layout: [.init(panel: "old", size: "full")])
            }
        }
        while !firstStarted { await Task.yield() }
        let second = Task {
            secondEntered = true
            await state.load {
                secondStarted = true
                return TelemetryBoard(panels: [], layout: [.init(panel: "new", size: "full")])
            }
        }
        while !secondEntered { await Task.yield() }
        XCTAssertFalse(secondStarted)
        release?.resume()
        await first.value
        await second.value
        XCTAssertTrue(secondStarted)
        XCTAssertEqual(state.board?.layout?.first?.panel, "new")
        XCTAssertFalse(state.loading)
    }

    func testOffscreenCancellationDiscardsLateResponseAndKeepsExistingBoard() async {
        let state = TelemetryRequestState(board: TelemetryBoard(panels: [], layout: [.init(panel: "cached", size: "full")]))
        var release: CheckedContinuation<Void, Never>?
        let load = Task {
            await state.load {
                await withCheckedContinuation { release = $0 }
                return TelemetryBoard(panels: [], layout: [.init(panel: "late", size: "full")])
            }
        }
        while release == nil { await Task.yield() }
        state.cancel()
        XCTAssertFalse(state.loading)
        release?.resume()
        await load.value
        XCTAssertEqual(state.board?.layout?.first?.panel, "cached")
        XCTAssertNil(state.error)
    }

    func testParentCancellationDoesNotShowError() async {
        let state = TelemetryRequestState()
        var started = false
        let load = Task {
            await state.load {
                started = true
                try await Task.sleep(for: .seconds(60))
                return TelemetryBoard(panels: [])
            }
        }
        while !started { await Task.yield() }
        load.cancel()
        await load.value
        XCTAssertNil(state.board)
        XCTAssertNil(state.error)
        XCTAssertFalse(state.loading)
    }

    func testFailedRefreshRetainsBoardAndRetryClearsError() async {
        let state = TelemetryRequestState(board: TelemetryBoard(panels: []))
        await state.load { throw URLError(.notConnectedToInternet) }
        XCTAssertNotNil(state.board)
        XCTAssertNotNil(state.error)
        await state.load { TelemetryBoard(panels: []) }
        XCTAssertNil(state.error)
        XCTAssertFalse(state.loading)
    }
}

/// Render the production panel grid with six stacked series (top five plus Other).
@MainActor
final class TelemetryRenderTests: XCTestCase {
    func testRenderTelemetryBreakdown() throws {
        // Use the built-in palette so a person's monochrome/custom theme cannot mask missing bars.
        let defaults = UserDefaults.standard
        let previousLook = defaults.object(forKey: Look.key)
        defer {
            if let previousLook { defaults.set(previousLook, forKey: Look.key) }
            else { defaults.removeObject(forKey: Look.key) }
            ActiveLook.shared.reload()
        }
        let names = ["loupe", "shipwright", "boardsmith", "telemetry", "scene", "Other"]
        let rows: [[Any]] = (0..<3).flatMap { day in
            names.enumerated().map { index, name in
                ["2026-10-\(25 + day)", name, (index + 1) * (day + 1) * 12500] as [Any]
            }
        }
        let json: [String: Any] = [
            "type": "bar", "title": "Output tokens", "palette": "categorical", "annotations": [],
            "data": ["columns": ["day", "agent", "tokens"], "rows": rows],
            "encoding": ["x": ["field": "day", "type": "temporal"],
                         "y": ["field": "tokens", "type": "quantitative"],
                         "series": ["field": "agent", "type": "nominal"]],
            "options": ["stacked": true, "normalized": false, "grouped": false, "legend": true, "sort_direction": "asc"]
        ]
        let spec = try JSONDecoder().decode(ChartSpec.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertTrue(spec.options.stacked)
        XCTAssertEqual(ChartTheme.unique(rows.compactMap { $0[1] as? String }).count, 6)
        let board = TelemetryBoard(panels: [.init(panel: "output_tokens", size: "full", spec: spec, drill: nil)])
        for width in [CGFloat(390), 800] {
            for scheme in [ColorScheme.light, .dark] {
                let theme = try XCTUnwrap(ThemeRegistry.shared.theme(scheme == .dark ? "night" : "day"))
                defaults.set(theme.id, forKey: Look.key)
                ActiveLook.shared.reload()
                XCTAssertEqual(ActiveLook.shared.shown(scheme).id, theme.id)
                // Resolve the same six colours as the chart, including dynamic system colours.
                let expectedColors = try ChartTheme.scale(spec, names: names).range.map { color in
                    let swatch = ImageRenderer(content: Rectangle().fill(color).frame(width: 8, height: 8)
                        .environment(\.colorScheme, scheme))
                    let image = try XCTUnwrap(swatch.cgImage)
                    let pixels = try XCTUnwrap(Self.rgbaPixels(image))
                    let center = (image.height / 2 * image.width + image.width / 2) * 4
                    return Array(pixels[center..<(center + 3)])
                }
                for size in [DynamicTypeSize.large, .accessibility5] {
                    let content = TelemetryPanels(panels: board.panels, width: width - 32)
                        .padding(16)
                        .dynamicTypeSize(size)
                        .frame(width: width)
                        .fixedSize(horizontal: false, vertical: true)
                        .background { SkyBackground() }
                        .lookPalette(theme)
                        .environment(\.colorScheme, scheme)
                    let renderer = ImageRenderer(content: content)
                    renderer.scale = 2
                    let cgImage = try XCTUnwrap(renderer.cgImage)
                    let counts = Self.seriesPixelCounts(cgImage, colors: expectedColors)
                    XCTAssertEqual(counts.count, 6)
                    XCTAssertTrue(counts.allSatisfy { $0 >= 4 },
                                  "All six series must be visible (bar or legend): \(counts); \(width), \(scheme), \(size)")
                    let png = try XCTUnwrap(renderer.uiImage?.pngData())
                    let name = "telemetry-\(Int(width))-\(scheme)-\(size.isAccessibilitySize ? "ax5" : "default").png"
                    let url = FileManager.default.temporaryDirectory.appendingPathComponent(name)
                    try png.write(to: url)
                    print("telemetry render:", url.path)
                }
            }
        }
    }

    /// Read every pixel at native resolution: thin bars and small legend swatches must survive.
    private static func rgbaPixels(_ image: CGImage) -> [UInt8]? {
        var pixels = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let drawn = pixels.withUnsafeMutableBytes { bytes -> Bool in
            guard let context = CGContext(data: bytes.baseAddress, width: image.width, height: image.height,
                                          bitsPerComponent: 8, bytesPerRow: image.width * 4,
                                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                          bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue
                                              | CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            return true
        }
        return drawn ? pixels : nil
    }

    /// Match the chart's expected colours, not how much of the image the bars fill.
    /// Four interior pixels per series tolerate antialiasing but still reject blank/placeholder images.
    private static func seriesPixelCounts(_ image: CGImage, colors: [[UInt8]]) -> [Int] {
        guard let pixels = rgbaPixels(image) else { return [] }
        var counts = [Int](repeating: 0, count: colors.count)
        var remaining = colors.count
        for pixel in stride(from: 0, to: pixels.count, by: 4) where pixels[pixel + 3] >= 250 {
            for (index, color) in colors.enumerated() where counts[index] < 4 {
                if abs(Int(pixels[pixel]) - Int(color[0])) <= 8,
                   abs(Int(pixels[pixel + 1]) - Int(color[1])) <= 8,
                   abs(Int(pixels[pixel + 2]) - Int(color[2])) <= 8 {
                    counts[index] += 1
                    if counts[index] == 4 { remaining -= 1 }
                    if remaining == 0 { return counts }
                }
            }
        }
        return counts
    }

    private static let testColors: [[UInt8]] = [
        [0, 112, 143], [238, 92, 42], [10, 13, 20], [154, 82, 0], [85, 93, 112], [0, 199, 190]
    ]

    private static func containsSeriesPixels(_ image: CGImage) -> Bool {
        let counts = seriesPixelCounts(image, colors: testColors)
        return counts.count == 6 && counts.allSatisfy { $0 >= 4 }
    }

    func testImageCheckRejectsBackgroundOnlyRenders() throws {
        let context = try XCTUnwrap(CGContext(data: nil, width: 160, height: 120, bitsPerComponent: 8,
                                              bytesPerRow: 640, space: CGColorSpaceCreateDeviceRGB(),
                                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        for white in [CGFloat(0), 1] {
            context.setFillColor(CGColor(gray: white, alpha: 1))
            context.fill(CGRect(x: 0, y: 0, width: 160, height: 120))
            XCTAssertFalse(Self.containsSeriesPixels(try XCTUnwrap(context.makeImage())))
        }
        let gradient = try XCTUnwrap(CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(),
                                                colors: [CGColor(red: 0.02, green: 0.04, blue: 0.2, alpha: 1),
                                                         CGColor(red: 0.2, green: 0.4, blue: 0.8, alpha: 1)] as CFArray,
                                                locations: [0, 1]))
        context.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: 160, y: 120), options: [])
        XCTAssertFalse(Self.containsSeriesPixels(try XCTUnwrap(context.makeImage())))
        // An unsupported-view warning adds one hue, which must not count as a chart.
        context.setFillColor(CGColor(red: 1, green: 0.3, blue: 0, alpha: 1))
        context.fill(CGRect(x: 70, y: 45, width: 20, height: 30))
        XCTAssertFalse(Self.containsSeriesPixels(try XCTUnwrap(context.makeImage())))
    }

    func testImageCheckAcceptsThinSeriesAndRejectsMissingSeries() throws {
        let context = try XCTUnwrap(CGContext(data: nil, width: 1600, height: 600, bitsPerComponent: 8,
                                              bytesPerRow: 6400, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 1600, height: 600))
        for (index, color) in Self.testColors.enumerated() {
            context.setFillColor(try XCTUnwrap(CGColor(colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!,
                                                      components: color.map { CGFloat($0) / 255 } + [1])))
            context.fill(CGRect(x: index * 10, y: 20, width: 1, height: 8))
            let image = try XCTUnwrap(context.makeImage())
            if index < 5 { XCTAssertFalse(Self.containsSeriesPixels(image)) }
            else { XCTAssertTrue(Self.containsSeriesPixels(image)) }
        }
    }

}

// MB-1163 (James: "Threads scroll up too far when I open the keyboard while in full screen on the duo"): One Rail on
// iPhone Duo's open screen (951 × 669, regular both ways, a 21 pt home bar), a thread taller than its pane, the real
// keyboard brought up on its reply box. `DUO_STILLS_DIR` keeps a still of each before and after (`DUO_KEYS_LOOK`: light,
// dark or largest; at the largest text the open Duo shows the phone's stack, which `book` is).
extension RenderTests {
    func testAThreadInOneRailKeepsItsNewestReplyOverTheKeyboard() async throws {
        let model = try model()
        let channel = try decode(Channel.self, ["id": 650, "kind": "channel", "title": "duo-keys", "created_at": now - 86_400,
                                                "last_post_at": now, "post_count": 26, "unread": 0, "mentions": 0, "joined": true])
        model.channels = [channel]
        let author: [String: Any] = ["id": 3, "handle": "shipwright", "name": "Shipwright", "kind": "agent"]
        let thread: [[String: Any]] = (0...24).map { i in
            var post: [String: Any] = ["id": 1 + i, "channel_id": 650, "author": author, "kind": "message", "meta": [:],
                                       "deleted": false, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
            post["body"] = i == 0 ? "Where should the relay go?" : "Reply \(i) of 24: a line or two of words, so the thread is taller than its pane."
            post["created_at"] = now - Double(25 - i) * 60
            if i > 0 { post["in_thread"] = 1; post["reply_to"] = 1 }
            return post
        }
        let posts = try thread.map { try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: $0)) }
        model.channelCache[650] = ChannelDetail(channel: channel, posts: [posts[0]])
        model.hold(posts, channel: 650, root: 1)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let env = ProcessInfo.processInfo.environment
        let dir = env["DUO_STILLS_DIR"].map { URL(filePath: $0) }
        let look = env["DUO_KEYS_LOOK"] ?? "light"
        defer { UserDefaults.standard.removeObject(forKey: RailState.key) }
        // full: One Rail filling the window (the list put away), a thread beside its channel, a thread pane of its own,
        // two panes; book: the open book's list beside One Rail, as MainTabs lays it out
        for name in ["full", "full-pane", "full-two", "book"] {
            let tiles = TouchTiles(defaults: UserDefaults(suiteName: "mb1163-\(UUID())")!)
            tiles.show(channel: 650)
            if name == "full-pane" { tiles.set(tiles.tree.leaves[0].id, content: .thread(650, root: 1)) }
            else { tiles.openThread(ThreadRef(channel: 650, root: 1)) }
            if name == "full-two" { tiles.split(.v, content: .list(.inbox)) }
            let ids = tiles.tree.leaves.map(\.id)
            var rail = RailState()
            rail.reconcile(ids)
            for id in ids { rail.show(id) }
            if ids.count == 1 { rail.toggle(focused: ids[0]) }
            tiles.focus(ids[0])
            rail.save(.standard)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)
            let root = name == "book" ? AnyView(MainTabs().environment(model).environment(tiles))
                : AnyView(NavigationStack { OneRailView(state: rail) }.environment(model).environment(tiles))
            let host = UIHostingController(rootView: root)
            host.additionalSafeAreaInsets.bottom = 21                     // the home bar
            host.traitOverrides.horizontalSizeClass = .regular
            host.traitOverrides.verticalSizeClass = .regular
            if look == "largest" { host.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge }
            window.overrideUserInterfaceStyle = look == "dark" ? .dark : .light
            window.windowLevel = .alert + 1
            window.rootViewController = host
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            try await Task.sleep(for: .milliseconds(2500))
            func still(_ step: String) throws {
                guard let dir else { return }
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                try XCTUnwrap(image.pngData()).write(to: dir.appending(path: "keys-\(look)-\(name)-\(step).png"))
            }
            // the thread's posts: the tallest scroll view; its reply box: the text input under them
            var inputs: [UIView] = [], scrolls: [UIScrollView] = []
            func walk(_ v: UIView) {
                if v is UITextView || v is UITextField { inputs.append(v) }
                else if let s = v as? UIScrollView { scrolls.append(s) }
                v.subviews.forEach(walk)
            }
            walk(window)
            let scroll = try XCTUnwrap(scrolls.max { $0.contentSize.height < $1.contentSize.height })
            let at = { (v: UIView) in v.convert(v.bounds, to: nil) }
            let box = try XCTUnwrap(inputs.filter { at($0).minX < at(scroll).maxX && at($0).maxX > at(scroll).minX && at($0).minY > at(scroll).minY }
                .min { at($0).minY < at($1).minY }, name)
            let end = { scroll.convert(CGPoint(x: 0, y: scroll.contentSize.height), to: nil).y }   // the newest reply's foot
            let top = at(scroll).minY
            try still("1-opened")

            var keyboard: CGRect?
            let seen = NotificationCenter.default.addObserver(forName: UIResponder.keyboardDidShowNotification, object: nil, queue: .main) {
                keyboard = $0.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
            }
            box.becomeFirstResponder()
            try await Task.sleep(for: .milliseconds(2500))
            NotificationCenter.default.removeObserver(seen)
            try still("2-keyboard")
            guard !(name == "book" && look == "largest") else { box.resignFirstResponder(); continue }   // the stack: a still only
            let keys = try XCTUnwrap(keyboard, "the keyboard came up (\(name))")
            print("keys:", look, name, "keyboard", keys.minY, "box", at(box), "end", end(), "posts", at(scroll))
            XCTAssertLessThanOrEqual(at(box).maxY, keys.minY + 1, "\(name): the reply box is above the keyboard")
            XCTAssertLessThanOrEqual(end(), at(box).minY + 1, "\(name): the newest reply isn't behind the reply box")
            // with only the Also show in channel row between (taller at the largest text)
            XCTAssertLessThan(at(box).minY - end(), at(box).height + 60, "\(name): the newest reply is right above the reply box")
            if name != "full-two" {                 // one pane: it reaches down to the keyboard
                XCTAssertLessThan(keys.minY - at(box).maxY, 24, "\(name): the reply box sits on the keyboard")
            }
            if name.hasPrefix("full"), name != "full-two" {   // the thread fills it: its posts start where they did
                XCTAssertEqual(at(scroll).minY, top, accuracy: 1, "\(name): the thread keeps its place under its header")
            }
            box.resignFirstResponder()
            try await Task.sleep(for: .milliseconds(800))
        }
    }
}

// MB-1187 (James: "The left side on duo should be channel and threads. When thread is open you click back to nav to
// channels, when clicking on a channel the channel thread opens in the same space on the left"): the open Duo's left
// page is the phone's stack for its list; a channel and its thread push there, and the system's Back steps out.
// `DUO_STILLS_DIR` keeps a still of each step (`DUO_LEFT_LOOK`: light, dark or largest; at the largest text the open
// Duo shows the phone's tabs, whose stack is the same one).
extension RenderTests {
    func testTheOpenDuosLeftPageStepsIntoAChannelAndItsThreadAndBack() async throws {
        let model = try model()
        let channel = try decode(Channel.self, ["id": 651, "kind": "channel", "title": "duo-left", "created_at": now - 86_400,
                                                "last_post_at": now, "post_count": 6, "unread": 0, "mentions": 0, "joined": true])
        model.channels = [channel]
        let author: [String: Any] = ["id": 3, "handle": "shipwright", "name": "Shipwright", "kind": "agent"]
        let posts = try (0...5).map { i in
            var post: [String: Any] = ["id": 1 + i, "channel_id": 651, "author": author, "kind": "message", "meta": [:],
                                       "deleted": false, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": [],
                                       "created_at": now - Double(6 - i) * 60]
            post["body"] = i == 0 ? "Where should the relay go?" : "Reply \(i): the left page keeps the channel under its thread."
            if i > 0 { post["in_thread"] = 1; post["reply_to"] = 1 }
            return try decode(Message.self, post)
        }
        model.channelCache[651] = ChannelDetail(channel: channel, posts: [posts[0]])
        model.hold(posts, channel: 651, root: 1)
        model.tab = .board
        model.sidebarPick = .board
        let env = ProcessInfo.processInfo.environment
        let dir = env["DUO_STILLS_DIR"].map { URL(filePath: $0) }
        let look = env["DUO_LEFT_LOOK"] ?? "light"
        let tiles = TouchTiles(defaults: UserDefaults(suiteName: "mb1187-\(UUID())")!)
        tiles.set(tiles.tree.leaves[0].id, content: .list(.inbox))       // a pane on the right: it stays as it is
        let panes = tiles.tree.leaves.map(\.content)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)
        let host = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
        host.safeAreaRegions = []
        host.additionalSafeAreaInsets.bottom = 21                     // the home bar
        host.traitOverrides.horizontalSizeClass = .regular
        host.traitOverrides.verticalSizeClass = .regular
        if look == "largest" { host.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge }
        window.overrideUserInterfaceStyle = look == "dark" ? .dark : .light
        window.windowLevel = .alert + 1
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(2500))
        XCTAssertEqual(model.columns, look != "largest", "the open book; the phone's tabs at the largest text")
        func still(_ step: String) throws {
            guard let dir else { return }
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            try XCTUnwrap(image.pngData()).write(to: dir.appending(path: "left-\(look)-\(step).png"))
        }
        // the left page's stack: the navigation controller showing the most
        func stack() -> UINavigationController? {
            var all: [UINavigationController] = []
            func walk(_ vc: UIViewController) {
                if let n = vc as? UINavigationController { all.append(n) }
                vc.children.forEach(walk)
            }
            walk(host)
            return all.max { $0.viewControllers.count < $1.viewControllers.count }
        }
        try still("1-list")
        model.open(.channel(651))                                     // a channel's row (RouteLink: AppModel.show)
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertEqual(model.paths[.board], [.channel(651)], "the channel, pushed on the left page")
        XCTAssertNil(model.detailRoot, "not a pane on the right")
        XCTAssertEqual(stack()?.viewControllers.count, 2)
        try still("2-channel")
        model.open(.thread(651, root: 1))                             // its line under the post (ChannelView.openThread)
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertEqual(model.paths[.board], [.channel(651), .thread(651, root: 1)], "its thread, over the channel")
        XCTAssertEqual(stack()?.viewControllers.count, 3)
        try still("3-thread")
        stack()?.popViewController(animated: true)                    // the system's Back
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertEqual(model.paths[.board], [.channel(651)], "Back: the channel")
        try still("4-back-channel")
        stack()?.popViewController(animated: true)
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertEqual(model.paths[.board], [], "Back again: the list")
        try still("5-back-list")
        XCTAssertEqual(tiles.tree.leaves.map(\.content), panes, "the panes on the right as they were")
    }
}

// MB-1222: on iPhone Duo's open screen (951 × 669, regular both ways) the black edge has one key, which lists every
// pane by name, thirteen panes too, with New Pane at its foot (MB-1188); the left page's + has no panes.
// `DUO_STILLS_DIR` keeps a still of each, the list closed and open (`DUO_PLUS_LOOK`: light or dark).
extension RenderTests {
    func testTheOpenDuosEdgeHasOneKeyThatListsEveryPane() async throws {
        let model = try model()
        model.channels = try ["UI/UX", "pointman-duo", "Releases"].enumerated().map { i, t in
            try decode(Channel.self, ["id": 649 + i, "kind": "channel", "title": t, "created_at": now - 86_400,
                                      "last_post_at": now - Double(i) * 600, "post_count": 10, "unread": 0, "mentions": 0, "joined": true])
        }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let env = ProcessInfo.processInfo.environment
        let dir = env["DUO_STILLS_DIR"].map { URL(filePath: $0) }
        let look = env["DUO_PLUS_LOOK"] ?? "light"
        let kinds = TileChooser.contents.filter { $0.kind != .channel }
        defer { UserDefaults.standard.removeObject(forKey: RailState.key) }
        // SwiftUI makes its accessibility elements only while something reads them: automation on, as in LinkTests
        typealias SetFlag = @convention(c) (Int32) -> Void
        typealias GetFlag = @convention(c) () -> Int32
        let ax = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW)
        let setAutomation = dlsym(ax, "_AXSSetAutomationEnabled").map { unsafeBitCast($0, to: SetFlag.self) }
        let was = dlsym(ax, "_AXSAutomationEnabled").map { unsafeBitCast($0, to: GetFlag.self)() } ?? 0
        setAutomation?(1)
        defer { setAutomation?(was) }
        func identifier(_ o: NSObject) -> String? {
            (o as? UIAccessibilityIdentification)?.accessibilityIdentifier
                ?? (o.responds(to: NSSelectorFromString("accessibilityIdentifier")) ? o.value(forKey: "accessibilityIdentifier") as? String : nil)
        }
        func element(_ id: String, in object: NSObject, depth: Int = 0) -> [NSObject] {
            guard depth < 80 else { return [] }
            var found = identifier(object) == id ? [object] : []
            var children = (object.accessibilityElements as? [NSObject]) ?? []
            let n = object.accessibilityElementCount()
            if children.isEmpty, n != NSNotFound, n > 0 { children = (0..<n).compactMap { object.accessibilityElement(at: $0) as? NSObject } }
            if let view = object as? UIView { children += view.subviews.filter { v in !children.contains { $0 === v } } }
            for c in children { found += element(id, in: c, depth: depth + 1) }
            return found
        }
        for name in ["one", "two", "thirteen-one", "thirteen-two"] {
            let tiles = TouchTiles(defaults: UserDefaults(suiteName: "mb1188-\(UUID())")!)
            tiles.show(channel: 649)
            let more = name.hasPrefix("thirteen") ? 12 : name == "one" ? 0 : 1
            for i in 0..<more { tiles.newPane(kinds[i % kinds.count]) }
            let ids = tiles.tree.leaves.map(\.id)
            var rail = RailState()
            rail.reconcile(ids)
            for id in ids.suffix(2) { rail.show(id) }
            if name == "one" || name == "thirteen-one" { rail.toggle(focused: ids.last) }
            tiles.focus(ids.last!)
            rail.save(.standard)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)
            let host = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            host.additionalSafeAreaInsets.bottom = 21                     // the home bar
            host.traitOverrides.horizontalSizeClass = .regular
            host.traitOverrides.verticalSizeClass = .regular
            window.overrideUserInterfaceStyle = look == "dark" ? .dark : .light
            window.windowLevel = .alert + 1
            window.rootViewController = host
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            try await Task.sleep(for: .milliseconds(500))
            model.sidebarPick = .board                                // the left page: the Board, with its +
            try await Task.sleep(for: .milliseconds(2000))
            func still(_ suffix: String = "") throws {
                guard let dir else { return }
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    for w in scene.windows.filter({ !$0.isHidden && $0.windowLevel >= window.windowLevel })
                        .sorted(by: { $0.windowLevel < $1.windowLevel }) {
                        w.drawHierarchy(in: w.frame, afterScreenUpdates: true)
                    }
                }
                try XCTUnwrap(image.pngData()).write(to: dir.appending(path: "plus-\(look)-\(name)\(suffix).png"))
            }
            try still()
            XCTAssertTrue(model.columns, "\(name): the open screen's columns")
            let key = try XCTUnwrap(element("rail-panes", in: window).first, "\(name): the edge's key")
            XCTAssertGreaterThanOrEqual(key.accessibilityFrame.minX, 951 - OneRailView.width, "\(name): the key is on the edge")
            XCTAssertLessThanOrEqual(key.accessibilityFrame.maxY, 669, "\(name): all of it")
            // the left page's +: New message, no panes
            let adds = element("board-add", in: window)
            XCTAssertFalse(adds.isEmpty, "\(name): the left page's +")
            for add in adds { XCTAssertFalse(add.accessibilityLabel?.contains("pane") ?? true, "\(name): \(add.accessibilityLabel ?? "")") }

            XCTAssertTrue(key.accessibilityActivate())
            try await Task.sleep(for: .milliseconds(1200))
            try still("-list")
            func listed(_ id: String) -> NSObject? { scene.windows.filter { !$0.isHidden }.lazy.compactMap { element(id, in: $0).first }.first }
            for i in 1...ids.count { XCTAssertNotNil(listed("pane-row-\(i)"), "\(name): pane \(i) by name") }
            XCTAssertNotNil(listed("rail-new-pane"), "\(name): New Pane")
            XCTAssertEqual(listed("one-rail-foot") != nil, !name.hasSuffix("one"), "\(name): Show one pane, with two on screen")
            XCTAssertEqual(listed("pane-below-1") != nil, ids.count > 1, "\(name): Show below, with another to put over it")
        }
    }
}

// MB-1249 (James: "add channels back as a pane"): the open Duo's New Pane has Channels: a channel picked opens in its
// place, the strip's back button brings the list back, and the left page stays put. `DUO_STILLS_DIR` keeps the stills.
extension RenderTests {
    func testTheOpenDuosChannelsPane() async throws {
        try XCTSkipUnless(OneRailView.applies, "the iPad's list is beside its tiles")
        let dir = ProcessInfo.processInfo.environment["DUO_STILLS_DIR"].map { URL(filePath: $0) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        typealias SetFlag = @convention(c) (Int32) -> Void
        typealias GetFlag = @convention(c) () -> Int32
        let ax = dlopen("/usr/lib/libAccessibility.dylib", RTLD_NOW)
        let setAutomation = dlsym(ax, "_AXSSetAutomationEnabled").map { unsafeBitCast($0, to: SetFlag.self) }
        let was = dlsym(ax, "_AXSAutomationEnabled").map { unsafeBitCast($0, to: GetFlag.self)() } ?? 0
        setAutomation?(1)
        defer { setAutomation?(was); UserDefaults.standard.removeObject(forKey: RailState.key) }
        func elements(_ id: String, in object: NSObject, depth: Int = 0) -> [NSObject] {
            guard depth < 80 else { return [] }
            let own = (object as? UIAccessibilityIdentification)?.accessibilityIdentifier
                ?? (object.responds(to: NSSelectorFromString("accessibilityIdentifier")) ? object.value(forKey: "accessibilityIdentifier") as? String : nil)
            var children = (object.accessibilityElements as? [NSObject]) ?? []
            let n = object.accessibilityElementCount()
            if children.isEmpty, n != NSNotFound, n > 0 { children = (0..<n).compactMap { object.accessibilityElement(at: $0) as? NSObject } }
            if let view = object as? UIView { children += view.subviews.filter { v in !children.contains { $0 === v } } }
            return (own == id ? [object] : []) + children.flatMap { elements(id, in: $0, depth: depth + 1) }
        }
        for look in ["light", "dark", "largest"] {
            let model = try model()
            model.channels = try ["UI/UX", "pointman-duo", "Releases", "Bug reports", "racing-game"].enumerated().map { i, t in
                try decode(Channel.self, ["id": 649 + i, "kind": "channel", "title": t, "created_at": now - 86_400, "last_post_at": now - Double(i) * 600,
                                          "post_count": 10, "unread": i == 1 ? 3 : 0, "mentions": 0, "joined": true])
            }
            let tiles = TouchTiles(defaults: UserDefaults(suiteName: "mb1249-\(UUID())")!)
            tiles.newPane(.list(.machines))
            tiles.newPane(PanelContent(kind: .channel))
            let pane = tiles.focused
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)
            let host = UIHostingController(rootView: MainTabs().environment(model).environment(tiles))
            host.additionalSafeAreaInsets.bottom = 21                     // the home bar
            host.traitOverrides.horizontalSizeClass = .regular
            host.traitOverrides.verticalSizeClass = .regular
            if look == "largest" { host.traitOverrides.preferredContentSizeCategory = .extraExtraExtraLarge }   // past it the app has one column
            window.overrideUserInterfaceStyle = look == "dark" ? .dark : .light
            window.windowLevel = .alert + 1
            window.rootViewController = host
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            try await Task.sleep(for: .milliseconds(2000))
            func still(_ step: String) throws {
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in window.drawHierarchy(in: window.bounds, afterScreenUpdates: true) }
                if let dir { try XCTUnwrap(image.pngData()).write(to: dir.appending(path: "channels-\(look)-\(step).png")) }
            }
            /// the one in the pane, right of the left page
            func inPane(_ id: String) -> NSObject? { elements(id, in: window).first { $0.accessibilityFrame.minX > 400 } }
            try still("1-list")
            XCTAssertEqual(model.sidebarPick, .board, "\(look): launched open, the left page is the channels")
            XCTAssertTrue(try XCTUnwrap(inPane("channel-650"), "\(look): a channel in the pane").accessibilityActivate())
            try await Task.sleep(for: .milliseconds(1200))
            try still("2-channel")
            XCTAssertEqual(tiles.tree.panel(pane)?.content, .channel(650), "\(look): it opens in the pane")
            XCTAssertEqual(model.paths[.board] ?? [], [], "\(look): not on the left page")
            let n = try XCTUnwrap(tiles.tree.leaves.firstIndex { $0.id == pane }) + 1
            XCTAssertTrue(try XCTUnwrap(inPane("tile-channels-\(n)"), "\(look): back to the list").accessibilityActivate())
            try await Task.sleep(for: .milliseconds(800))
            XCTAssertEqual(tiles.tree.panel(pane)?.content, PanelContent(kind: .channel), "\(look): the list again")
            tiles.channelsList = .threads
            try await Task.sleep(for: .milliseconds(800))
            try still("3-threads")
        }
    }
}

// MB-1197 (James: "top right empty area is very large when there is no connection"): the offline line's bar spread up
// over the list's large title and hid it, which left a tall empty band. `DUO_STILLS_DIR` keeps a still of each look.
extension RenderTests {
    func testTheOfflineLineLeavesTheListsLargeTitleShowing() async throws {
        let dir = ProcessInfo.processInfo.environment["DUO_STILLS_DIR"].map { URL(filePath: $0) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for look in ["light", "dark", "largest"] {
            let model = try model()
            model.channels = try (0..<12).map { i in
                try decode(Channel.self, ["id": 700 + i, "kind": "channel", "title": "duo-offline-\(i)", "created_at": now - 86_400,
                                          "last_post_at": now, "post_count": 6, "unread": 0, "mentions": 0, "joined": true])
            }
            model.tab = .board
            model.sidebarPick = .board
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)
            let host = UIHostingController(rootView: MainTabs().environment(model)
                .environment(TouchTiles(defaults: UserDefaults(suiteName: "mb1197-\(UUID())")!)))
            host.safeAreaRegions = []
            host.additionalSafeAreaInsets.bottom = 21                     // the home bar
            host.traitOverrides.horizontalSizeClass = .regular
            host.traitOverrides.verticalSizeClass = .regular
            if look == "largest" { host.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge }
            window.overrideUserInterfaceStyle = look == "dark" ? .dark : .light
            window.windowLevel = .alert + 1
            window.rootViewController = host
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            try await Task.sleep(for: .milliseconds(2000))
            model.boardError = LoadFailure(URLError(.notConnectedToInternet))
            try await Task.sleep(for: .milliseconds(1200))
            XCTAssertNotNil(model.boardError, "still offline")
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            let still = UIGraphicsImageRenderer(bounds: window.bounds, format: format).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            if let dir { try XCTUnwrap(still.pngData()).write(to: dir.appending(path: "offline-\(look).png")) }
            var titles: [UILabel] = []
            func walk(_ v: UIView) {
                if let label = v as? UILabel, label.text == "Home", label.font.pointSize > 28 { titles.append(label) }
                v.subviews.forEach(walk)
            }
            walk(window)
            let title = try XCTUnwrap(titles.first, "\(look): the large title")
            let frame = title.convert(title.bounds, to: nil)
            print("offline:", look, "title", frame, "contrast", contrast(still, in: frame))
            XCTAssertGreaterThan(contrast(still, in: frame), 0.6, "\(look): the title can be read, not lost behind the bar")
        }
    }

    /// The lightest pixel less the darkest in part of a 1x still, 0 to 1.
    private func contrast(_ still: UIImage, in rect: CGRect) -> Double {
        guard let part = still.cgImage?.cropping(to: rect.integral) else { return 0 }
        var bytes = [UInt8](repeating: 0, count: part.width * part.height)
        CGContext(data: &bytes, width: part.width, height: part.height, bitsPerComponent: 8, bytesPerRow: part.width,
                  space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)?
            .draw(part, in: CGRect(x: 0, y: 0, width: part.width, height: part.height))
        return Double((bytes.max() ?? 0) - (bytes.min() ?? 0)) / 255
    }
}

// The open Duo's left page on a channel with an agent at work in it (a spawn card, its dot pulsing).
extension RenderTests {
    private func duoChannel(_ id: Int) throws -> (AppModel, UIWindow) {
        let model = try model()
        let channel = try decode(Channel.self, ["id": id, "kind": "channel", "title": "duo-bar", "created_at": now - 86_400,
                                                "last_post_at": now, "post_count": 2, "unread": 0, "mentions": 0, "joined": true])
        model.channels = [channel]
        let post: [String: Any] = ["id": 1, "channel_id": id, "author": ["id": 3, "handle": "gtm", "name": "gtm", "kind": "agent"],
                                   "kind": "spawn", "body": "", "deleted": false, "attachments": [], "attachment_count": 0,
                                   "reactions": [], "mentions": [], "created_at": now - 60,
                                   "meta": ["spawn": ["handle": "duoleft", "type": "claude", "label": "Claude Code", "machine": "mac-m4",
                                                      "dir": "~/agents", "status": "ready", "by": "gtm", "task": "The left page", "live": "working"]]]
        model.channelCache[id] = ChannelDetail(channel: channel, posts: [try decode(Message.self, post)])
        model.tab = .board
        model.sidebarPick = .board
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)
        let host = UIHostingController(rootView: MainTabs().environment(model)
            .environment(TouchTiles(defaults: UserDefaults(suiteName: "duobar-\(UUID())")!)))
        host.additionalSafeAreaInsets.bottom = 21                     // the home bar
        host.traitOverrides.horizontalSizeClass = .regular
        host.traitOverrides.verticalSizeClass = .regular
        window.windowLevel = .alert + 1
        window.rootViewController = host
        window.makeKeyAndVisible()
        return (model, window)
    }

    private func still(_ window: UIWindow, _ name: String) throws {
        guard let dir = ProcessInfo.processInfo.environment["DUO_STILLS_DIR"] else { return }
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        try XCTUnwrap(image.pngData()).write(to: URL(filePath: dir).appending(path: "\(name).png"))
    }

    /// MB-1199: the dot of an agent at work pulses by itself, an animation of its opacity alone: it starts when the
    /// agent turns to work, and stops when it's done.
    func testTheSpawnDotPulsesOnlyWhileWorking() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: SpawnLiveBadge(look: SpawnLook(text: "Online", dot: .solid, color: Tone.done)))
        window.windowLevel = .alert + 1
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        func faintest() async throws -> Float {
            try await Task.sleep(for: .milliseconds(500))
            var least: Float = 1
            func walk(_ l: CALayer) {
                let shown = l.presentation() ?? l
                if !l.isHidden, abs(shown.bounds.width - 8) < 0.5 { least = min(least, shown.opacity) }
                l.sublayers?.forEach(walk)
            }
            for _ in 0..<25 { walk(window.layer); try await Task.sleep(for: .milliseconds(80)) }
            return least
        }
        let online = try await faintest()
        host.rootView = SpawnLiveBadge(look: SpawnLook(text: "Working", dot: .pulse, color: Tone.working))
        let working = try await faintest()
        host.rootView = SpawnLiveBadge(look: SpawnLook(text: "Online", dot: .solid, color: Tone.done))
        let after = try await faintest()
        print("dot:", online, working, after)
        XCTAssertEqual(online, 1)
        XCTAssertLessThan(working, 0.5, "it pulses")
        XCTAssertEqual(after, 1, "and stops")
    }

    /// MB-1198 (James: "the minimize keyboard button covers the add files button"): one hide key, beside the +, not over it.
    func testTheHideKeyboardKeySitsBesideTheReplyBoxsPlus() async throws {
        let (model, window) = try duoChannel(653)
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(2000))
        model.open(.channel(653))
        try await Task.sleep(for: .milliseconds(2000))
        var inputs: [UITextView] = []
        func walk(_ v: UIView) {
            if let t = v as? UITextView, t.isEditable { inputs.append(t) }
            v.subviews.forEach(walk)
        }
        walk(window)
        let box = try XCTUnwrap(inputs.first, "the reply box")
        let before = box.convert(box.bounds, to: nil)
        box.becomeFirstResponder()
        try await Task.sleep(for: .milliseconds(2000))
        try still(window, "hide-key")
        let after = box.convert(box.bounds, to: nil)
        print("hide key: box", before, "→", after)
        XCTAssertEqual(HideKeyboardKey.Boxes.shared.typing.count, 1, "the floating key is away")
        XCTAssertEqual(after.minX - before.minX, 48, accuracy: 1, "the key has its own place between the + and the box")
        box.resignFirstResponder()
        try await Task.sleep(for: .milliseconds(800))
        XCTAssertTrue(HideKeyboardKey.Boxes.shared.typing.isEmpty, "put away, a search field gets the floating key again")
        XCTAssertEqual(box.convert(box.bounds, to: nil).minX, before.minX, accuracy: 1)
    }
}
