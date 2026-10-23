import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
import SwiftUI
import UIKit
#endif

/// A pane's instructions (FLOW-4; docs/dev/panes.md, "Pane state, both ways"): read from a layout's pane, kept through
/// the tiles and back into the layout the app saves, and dropped by Done so the next save leaves them out. New ones
/// from an agent show again; Hide only puts them away here.
@MainActor
final class PaneInstructionsTests: XCTestCase {
    /// what core's panel step writes (src/messageboard/server/workflow_runs.py), as GetPaneLayout answers it: a thread,
    /// a project, a page and an extension's pane, each with `instructions` and `opened_by: "board"`, and a terminal with
    /// an agent's
    static let json = #"""
    {"layout": {"version": 7, "windows": [{"tabs": [{"root": {"split": {"axis": "AXIS_H", "children": [
      {"pane": {"kind": "thread", "thread": "thr_18010", "opened_by": "board",
                "instructions": "Check what's waiting to ship.\nShip what's green; ask me about anything red."}},
      {"split": {"axis": "AXIS_V", "children": [
        {"pane": {"kind": "project", "project": "FLOW", "opened_by": "board", "instructions": "Move FLOW-4 on when it's in."}},
        {"pane": {"kind": "page", "url": "https://example.com/release", "opened_by": "board", "instructions": "**not bold** <https://example.com>"}},
        {"pane": {"extension": "linear", "open": "board", "target": {}, "opened_by": "board", "instructions": "The sprint."}},
        {"pane": {"kind": "terminal", "terminal": {"kind": "shell", "machine": "mac-m4", "folder": "~/Documents"},
                  "opened_by": "loupe", "instructions": "Run the release script."}},
        {"pane": {"kind": "thread", "thread": "thr_649"}}]}}]}}}]}]}}
    """#

    private var defaults: UserDefaults!
    private let suite = "PaneInstructionsTests"

    override func setUp() {
        super.setUp()
        UserDefaults().removePersistentDomain(forName: suite)
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() {
        UserDefaults().removePersistentDomain(forName: suite)
        super.tearDown()
    }

    private func layout(_ text: String = PaneInstructionsTests.json) throws -> PaneLayout {
        try PaneLayoutTests.read(text)
    }

    private func tiles(_ l: PaneLayout) -> TouchTiles {
        let t = TouchTiles(defaults: defaults, key: "tiles")
        t.adopt(PanelLayoutBridge.tree(l.front.root, reusing: t.tree))
        return t
    }

    /// what UpdatePaneLayout sends for the tiles
    private func saved(_ t: TouchTiles) throws -> [String: Any] {
        var l = PaneLayout()
        l.front.root = PanelLayoutBridge.node(t.tree)
        return try PaneLayoutTests.saved(l).body
    }

    /// every pane's dict in a saved layout, in reading order
    private func panes(_ saved: [String: Any]) -> [[String: Any]] {
        func walk(_ node: Any?) -> [[String: Any]] {
            guard let n = node as? [String: Any] else { return [] }
            if let p = n["pane"] as? [String: Any] { return [p] }
            return ((n["split"] as? [String: Any])?["children"] as? [Any] ?? []).flatMap(walk)
        }
        let windows = saved["windows"] as? [[String: Any]]
        let tabs = windows?.first?["tabs"] as? [[String: Any]]
        return walk(tabs?.first?["root"])
    }

    // MARK: decoding

    func testEachKindOfPaneHasItsInstructionsAndWhoOpenedIt() throws {
        let panels = PanelLayoutBridge.tree(try layout().front.root).leaves
        XCTAssertEqual(panels.map { $0.content?.kind }, [.thread, .project, .page, .pane, .terminal, .thread])
        let got = panels.map { $0.content?.instructions }
        XCTAssertEqual(got[0]?.text, "Check what's waiting to ship.\nShip what's green; ask me about anything red.", "as written, lines kept")
        XCTAssertEqual(got[0]?.by, "board")
        XCTAssertEqual(got[1]?.text, "Move FLOW-4 on when it's in.")
        XCTAssertEqual(got[2]?.text, "**not bold** <https://example.com>", "no Markdown run, no link made")
        XCTAssertEqual(got[3]?.text, "The sprint.", "an extension's pane")
        XCTAssertEqual(got[4]?.text, "Run the release script.")
        XCTAssertEqual(got[4]?.by, "loupe")
        XCTAssertNil(got[5], "a pane without any has none")
        XCTAssertEqual(panels[0].content?.thread, 18010, "the thread opens as ever")
        XCTAssertEqual(panels[1].content?.project, "FLOW")
        XCTAssertEqual(panels[2].content?.url, "https://example.com/release")
    }

    func testBlankIsNoneAndTooLongIsCut() {
        var s = PaneLayout.Spec.thread("thr_1")
        s.raw["instructions"] = .string("  \n\t ")
        XCTAssertNil(PaneInstructions(s), "nothing to read")
        s.raw["instructions"] = .number(3)
        XCTAssertNil(PaneInstructions(s), "not text")
        s.raw["instructions"] = .string(String(repeating: "é", count: 4_100))
        XCTAssertEqual(PaneInstructions(s)?.text.count, PaneInstructions.most)
        XCTAssertNil(PaneInstructions(s)?.by, "nobody named")
        XCTAssertNil(PaneInstructions(nil))
    }

    // MARK: the round trip

    func testTheTilesSaveThemBackAsTheyCame() throws {
        let l = try layout()
        let t = tiles(l)
        XCTAssertEqual(PanelLayoutBridge.node(t.tree).panes, l.front.root.panes, "what the tiles save is what core sent, each pane's extra keys too")
        let back = panes(try saved(t))
        XCTAssertEqual(back.map { $0["instructions"] as? String },
                       ["Check what's waiting to ship.\nShip what's green; ask me about anything red.", "Move FLOW-4 on when it's in.",
                        "**not bold** <https://example.com>", "The sprint.", "Run the release script.", nil])
        XCTAssertEqual(back.map { $0["opened_by"] as? String }, ["board", "board", "board", "board", "loupe", nil])
    }

    func testAReadBackLayoutKeepsThePanelsAndTheirInstructions() throws {
        let l = try layout()
        let t = tiles(l)
        let ids = t.tree.leaves.map(\.id)
        t.adopt(PanelLayoutBridge.tree(l.front.root, reusing: t.tree))
        XCTAssertEqual(t.tree.leaves.map(\.id), ids, "the same layout again: the same panels")
        XCTAssertEqual(t.tree.leaves.compactMap { $0.content?.instructions }.count, 5)
    }

    // MARK: Done

    func testDoneDropsThemFromTheNextSaveAndKeepsTheRest() throws {
        let t = tiles(try layout())
        var saves = 0
        t.changed = { saves += 1 }
        for p in t.tree.leaves {
            guard let c = p.content, c.instructions != nil else { continue }
            t.set(p.id, content: c.withoutInstructions)
        }
        XCTAssertEqual(saves, 5, "each Done is a change the layout saves")
        XCTAssertTrue(t.tree.leaves.allSatisfy { $0.content?.instructions == nil })
        let back = panes(try saved(t))
        XCTAssertTrue(back.allSatisfy { $0["instructions"] == nil }, "the save leaves them out")
        XCTAssertEqual(back.map { $0["opened_by"] as? String }, ["board", "board", "board", "board", "loupe", nil], "who opened it stays")
        XCTAssertEqual(back[0]["thread"] as? String, "thr_18010")
        XCTAssertEqual(back[1]["project"] as? String, "FLOW")
        XCTAssertEqual(back[2]["url"] as? String, "https://example.com/release")
        XCTAssertEqual(back[3]["extension"] as? String, "linear")
        XCTAssertEqual((back[4]["terminal"] as? [String: Any])?["machine"] as? String, "mac-m4")
    }

    func testDoneOnOnePaneLeavesTheOthers() throws {
        let t = tiles(try layout())
        let first = try XCTUnwrap(t.tree.leaves.first)
        t.set(first.id, content: try XCTUnwrap(first.content).withoutInstructions)
        XCTAssertNil(t.tree.panel(first.id)?.content?.instructions)
        XCTAssertEqual(t.tree.leaves.compactMap { $0.content?.instructions }.count, 4)
        XCTAssertEqual(t.tree.panel(first.id)?.content?.thread, 18010, "still the thread")
    }

    func testNewInstructionsShowAgain() throws {
        let t = tiles(try layout())
        let first = try XCTUnwrap(t.tree.leaves.first)
        t.set(first.id, content: try XCTUnwrap(first.content).withoutInstructions)
        // an agent's update puts new ones on the same pane; the layout comes back with them
        let again = try layout(Self.json.replacingOccurrences(of: "Check what's waiting to ship.", with: "Ship 1.43 too."))
        t.adopt(PanelLayoutBridge.tree(again.front.root, reusing: t.tree))
        XCTAssertEqual(t.tree.leaves.first?.content?.instructions?.text,
                       "Ship 1.43 too.\nShip what's green; ask me about anything red.")
        XCTAssertEqual(PanelLayoutBridge.node(t.tree).panes, again.front.root.panes)
    }

    /// Its thread picked (in the list, a link, the panel focused): the panel already on it, instructions and all; it was
    /// taken for another thread's, and a bare thread put in it dropped them
    func testPickingItsThreadKeepsThem() throws {
        let t = tiles(try layout())
        let first = try XCTUnwrap(t.tree.leaves.first)
        t.focus(t.tree.leaves[1].id)
        t.show(thread: 18010)
        XCTAssertEqual(t.focused, first.id)
        XCTAssertEqual(t.tree.panel(first.id)?.content?.instructions?.by, "board")
        XCTAssertEqual(t.tree.leaves.compactMap { $0.content?.instructions }.count, 5)
        XCTAssertTrue(try XCTUnwrap(first.content).isThread(18010))
        XCTAssertFalse(PanelContent.side(18010, root: 1).isThread(18010), "a side thread's isn't its thread's")
    }

    // MARK: Hide

    func testHideIsThisAppsUntilOthersCome() throws {
        let t = tiles(try layout())
        let p = try XCTUnwrap(t.tree.leaves.first)
        let i = try XCTUnwrap(p.content?.instructions)
        let hidden = PaneInstructionsHidden.shared
        defer { hidden.show(p.id) }
        XCTAssertEqual(hidden.shown(p), i)
        hidden.hide(p.id, i)
        XCTAssertNil(hidden.shown(p), "put away")
        XCTAssertEqual(p.content?.instructions, i, "still in the layout: Hide isn't Done")
        XCTAssertEqual(panes(try saved(t)).first?["instructions"] as? String, i.text)
        var other = try XCTUnwrap(p.content)
        other.pane?.raw["instructions"] = .string("Something else now.")
        XCTAssertEqual(hidden.shown(Panel(id: p.id, content: other))?.text, "Something else now.", "new ones show again")
        hidden.show(p.id)
        XCTAssertEqual(hidden.shown(p), i, "Instructions brings them back")
    }

    // MARK: the card

    func testTheTextNeverTakesMoreThanHalfThePane() {
        XCTAssertEqual(PaneInstructionsCard.cap(1_000), 360)
        XCTAssertEqual(PaneInstructionsCard.cap(500), 200)
        XCTAssertEqual(PaneInstructionsCard.cap(100), 66, "a few lines at least")
        for h in stride(from: CGFloat(300), through: 2_000, by: 100) { XCTAssertLessThan(PaneInstructionsCard.cap(h), h / 2) }
    }

    /// A text taller than its cap scrolls inside the card, its foot fading until it's scrolled to the end; one that
    /// fits doesn't fade.
    func testALongTextFadesUntilItsEnd() {
        XCTAssertTrue(PaneInstructionsCard.fades(textHeight: 1_400, cap: 360, atEnd: false))
        XCTAssertFalse(PaneInstructionsCard.fades(textHeight: 1_400, cap: 360, atEnd: true))
        XCTAssertFalse(PaneInstructionsCard.fades(textHeight: 120, cap: 360, atEnd: false))
        XCTAssertFalse(PaneInstructionsCard.fades(textHeight: 360.5, cap: 360, atEnd: false), "it fits, to the half point")
    }
}

#if os(iOS)
/// The card as the iPad's tiles and the iPhone's pane card draw it, by day and by night, into INSTRUCTIONS_RENDER_DIR
/// (TEST_RUNNER_INSTRUCTIONS_RENDER_DIR): a thread a workflow opened with its instructions, a 4,000-character text kept to
/// its cap, and the card put away. Without it, skipped.
@MainActor
final class PaneInstructionsRenderTests: XCTestCase {
    static let text = "Check what's waiting to ship. Ship what's green; ask me in the thread about anything red."
    static let long = String((0..<60).map { "Step \($0 + 1): check the build, its notes and its screenshots before it ships." }
        .joined(separator: "\n").prefix(PaneInstructions.most))

    /// a model drawing thread 649 from its cache, on a stand-in core that answers what the screens ask
    private func model() throws -> AppModel {
        let api = API(baseURL: URL(string: "https://instructions-render-\(UUID().uuidString).example")!, token: "mb_test")
        let model = AppModel(api: api)
        let loupe = #"{"id": "mem_6", "handle": "loupe", "name": "Loupe", "kind": "agent"}"#
        let thread = #"{"id": "thr_649", "channel": "ch_3", "title": "Releases", "created_at": "2026-10-22T08:00:00Z", "replies": 1, "#
            + #""last_post_at": "2026-10-22T08:58:00Z", "unread": 0, "posts": [{"id": "post_901", "thread": "thr_649", "channel": "ch_3", "#
            + #""author": \#(loupe), "text": "Build 412 is waiting for the App Store review.", "created_at": "2026-10-22T08:58:00Z"}]}"#
        let me = #"{"id": "mem_5", "handle": "james", "name": "James", "kind": "person", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"}]}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", path.contains("/threads/thr_649/posts") { return (200, Data(#"{"items": []}"#.utf8)) }
            if method == "GET", path.contains("/threads/thr_649") { return (200, Data(thread.utf8)) }
            if method == "GET", path.contains("/inbox") { return (200, Data(#"{"unread": 0, "items": []}"#.utf8)) }
            if method == "GET", path.contains("/follows") || path.contains("/needs-you") { return (200, Data("[]".utf8)) }
            if method == "POST" { return (204, Data()) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let people = [("james", "James", "person"), ("loupe", "Loupe", "agent"), ("board", "Board", "agent")]
        model.members = try people.enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)
        let head = try JSONDecoder().decode(BoardV1.Thread.self, from: Data(thread.utf8))
        model.threadCache[649] = V1Models.detail(head, posts: head.posts ?? [], pins: [])
        model.channels = [try API.decoder.decode(Channel.self, from: JSONSerialization.data(withJSONObject: [
            "id": 3, "name": "message-board", "kind": "channel", "created_at": 1, "unread": 0, "last_read": 0, "mentions": 0,
            "title": "message-board"]))]
        return model
    }

    /// tiles of their own, never the test host's, with the workflow's thread pane focused (beside an Inbox on the iPad)
    private func tiles(_ words: String, hidden: Bool = false) throws -> TouchTiles {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "instructions-render"))
        kept.removePersistentDomain(forName: "instructions-render")
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        let spec = PaneLayout.Spec(["kind": .string("thread"), "thread": .string("thr_649"), "opened_by": .string("board"),
                                    "instructions": .string(words)])
        if UIDevice.current.userInterfaceIdiom == .pad {
            tiles.set(tiles.focused, content: PanelContent(kind: .inbox))
            tiles.split(.h, content: PanelLayoutBridge.content(spec))
        } else {
            tiles.set(tiles.focused, content: PanelLayoutBridge.content(spec))
            tiles.stackShown = true
        }
        let p = try XCTUnwrap(tiles.focusedPanel)
        if hidden, let i = p.content?.instructions { PaneInstructionsHidden.shared.hide(p.id, i) } else { PaneInstructionsHidden.shared.show(p.id) }
        return tiles
    }

    private func screen(_ model: AppModel, _ tiles: TouchTiles) -> AnyView {
        if UIDevice.current.userInterfaceIdiom == .pad {
            model.columns = true
            return AnyView(NavigationStack { TilesView() }.environment(model).environment(tiles).lookScheme())
        }
        return AnyView(PaneDeck(tab: model.tab) { NavigationStack { InboxView() } }
            .overlay(alignment: .top) { PaneStrip() }
            .environment(model).environment(tiles).environment(PaneCards()).lookScheme())
    }

    private func shoot(_ name: String, in dir: URL, _ screen: @escaping () throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderTheCard() async throws {
        guard let dir = ProcessInfo.processInfo.environment["INSTRUCTIONS_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("INSTRUCTIONS_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try await shoot("instructions", in: dir) { self.screen(try self.model(), try self.tiles(Self.text)) }
        try await shoot("instructions-long", in: dir) { self.screen(try self.model(), try self.tiles(Self.long)) }
        try await shoot("instructions-hidden", in: dir) { self.screen(try self.model(), try self.tiles(Self.text, hidden: true)) }
    }
}
#endif
