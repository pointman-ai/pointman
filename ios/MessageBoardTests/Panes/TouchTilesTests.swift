import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The iPad's tiles and the iPhone's stack (MB-290, MB-342): the tree's changes, core's layout adopted
/// keeping panels' ids, kept between launches, the stack's order, and the badge rule for a pane an agent
/// opened (docs/dev/panes.md, "Agents drive panes").
@MainActor
final class TouchTilesTests: XCTestCase {
    private var defaults: UserDefaults!
    private let suite = "TouchTilesTests"

    override func setUp() {
        super.setUp()
        UserDefaults().removePersistentDomain(forName: suite)
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() {
        UserDefaults().removePersistentDomain(forName: suite)
        super.tearDown()
    }

    private func tiles() -> TouchTiles { TouchTiles(defaults: defaults, key: "tiles") }

    private func agentPane(_ ext: String, by: String) -> PaneLayout.Spec {
        var s = PaneLayout.Spec.ext(ext, open: "board", target: .object([:]))
        s.raw["opened_by"] = .string(by)
        return s
    }

    /// core's layout as the bridge turns it into tiles, keeping the panels it can match
    private func adopt(_ t: TouchTiles, _ node: PaneLayout.Node) {
        t.adopt(PanelLayoutBridge.tree(node, reusing: t.tree))
    }

    // MARK: the tree

    func testSplitFocusesTheNewPanelAndCloseGivesTheRoomBack() {
        let t = tiles()
        let first = t.focused
        t.show(thread: 4815)
        t.split(.h)
        XCTAssertEqual(t.count, 2)
        XCTAssertNotEqual(t.focused, first, "the new panel takes the focus")
        XCTAssertNil(t.focusedPanel?.content, "a new panel asks what goes in it")
        t.split(.v, content: PanelContent(kind: .inbox))
        XCTAssertEqual(t.tree.shape, "h50(thread,v50(·,inbox))")
        t.close()
        XCTAssertEqual(t.tree.shape, "h50(thread,·)")
        XCTAssertTrue(t.canReopen)
        t.reopen()
        XCTAssertEqual(t.tree.shape, "h50(thread,v50(·,inbox))")
        XCTAssertEqual(t.focusedPanel?.content?.kind, .inbox, "the reopened panel has the focus")
    }

    /// "+" › New pane (James, thread 7235 [7239]): into the empty focused pane, else beside it, in front; on
    /// the iPhone the stack comes up on it.
    func testNewPaneFillsAnEmptyOneOrGoesBeside() {
        let t = tiles()
        t.stacked = true
        t.newPane(PanelContent(kind: .terminal))
        XCTAssertEqual(t.tree.shape, "terminal", "the empty pane takes it")
        XCTAssertTrue(t.stackShown)
        t.stackShown = false
        t.newPane(PanelContent(kind: .inbox))
        XCTAssertEqual(t.tree.shape, "h50(terminal,inbox)")
        XCTAssertEqual(t.focusedPanel?.content?.kind, .inbox, "the new pane is in front")
        XCTAssertTrue(t.stackShown)
        t.stacked = false
        t.stackShown = false
        t.newPane(PanelContent(kind: .project))
        XCTAssertFalse(t.stackShown, "the iPad's tiles show it where it is")
    }

    /// A terminal opened outside the tiles (an agent's session from its thread, a machine's row), as the Mac's panels
    /// place one (James, 5179 [10123]): where there's room (on the right while none is known), then into an empty
    /// terminal tile; it takes the focus, and what it opens is kept with it. One a tile holds already is that tile.
    func testATerminalOpenedOutsideGoesInATerminalTile() throws {
        let t = tiles()
        t.show(thread: 649)
        let thread = t.focused
        t.placeTerminal("S-1", target: .session("scene", on: "studio"))
        XCTAssertEqual(t.tree.shape, "h50(thread,terminal)", "no room known yet: on the right")
        XCTAssertNotEqual(t.focused, thread, "the new tile takes the focus")
        XCTAssertEqual(t.focusedPanel?.content?.session, "S-1")
        XCTAssertEqual(PanelLayoutBridge.terminalTarget(t.focusedPanel?.content?.pane), .session("scene", on: "studio"),
                       "what it opens is kept, so a closed one opens again")
        let first = t.focused
        t.focus(thread)
        t.split(.v, content: PanelContent(kind: .terminal))
        let empty = t.focused
        t.focus(thread)
        t.placeTerminal("S-2", target: .shell(on: "mac-m4", in: "~/x"))
        XCTAssertEqual(t.tree.shape, "h50(v50(thread,terminal),terminal)", "the empty terminal tile takes it: no new tile")
        XCTAssertEqual(t.focused, empty)
        XCTAssertEqual(t.focusedPanel?.content?.session, "S-2")
        t.placeTerminal("S-1", target: .session("scene", on: "studio"))
        XCTAssertEqual(t.count, 3, "held already: no other tile")
        XCTAssertEqual(t.focused, first)

        let tall = TouchTiles(defaults: defaults, key: "tiles.tall")
        tall.show(thread: 649)
        tall.room = CGSize(width: 800, height: 1100)              // the iPad upright, beside the list
        tall.placeTerminal("S-3", target: .session("scene", on: "studio"))
        XCTAssertEqual(tall.tree.shape, "v50(thread,terminal)", "where there's room: below a tall tile")
    }

    #if os(iOS)
    /// The iPad's columns: a terminal shown with no tile holding it (an agent's session from its profile, the banner's
    /// Show) goes in a tile, with no sheet, and the profile over the tiles steps aside. Each tile's terminal is its own,
    /// not only the newest (James, 1018 [10056]).
    func testTheColumnsShowATerminalInATileAndEachTileItsOwn() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://tiles-\(UUID().uuidString).example")!, token: "mb_test"))
        let t = tiles()
        t.show(thread: 649)
        let a = TerminalSession(.session("scene", on: "studio"))
        let b = TerminalSession(.shell(on: "mac-m4", in: "~/x"))
        model.terminals = [a]
        model.terminal = a
        model.detailPath = [.profile("scene")]
        t.placeShownTerminal(model)
        XCTAssertEqual(t.count, 1, "not shown: nothing moves")
        model.terminalShown = true
        t.placeShownTerminal(model)
        XCTAssertFalse(model.terminalShown, "no sheet over the columns")
        XCTAssertEqual(model.detailPath, [], "the profile steps aside for the tile")
        XCTAssertEqual(t.tree.shape, "h50(thread,terminal)")
        let tileA = try XCTUnwrap(t.focusedPanel)

        model.terminals.append(b)
        model.terminal = b
        model.terminalShown = true
        t.placeShownTerminal(model)
        XCTAssertEqual(t.count, 3)
        let tileB = try XCTUnwrap(t.focusedPanel)
        XCTAssertTrue(TerminalTile.session(tileA, in: model) === a, "the older terminal's tile keeps showing it")
        XCTAssertTrue(TerminalTile.session(tileB, in: model) === b)
        XCTAssertNil(TerminalTile.session(Panel(content: .thread(649)), in: model))
        XCTAssertNil(TerminalTile.session(Panel(content: PanelContent(kind: .terminal, session: "gone")), in: model))
    }
    #endif

    func testTheLastPanelStays() {
        let t = tiles()
        t.close()
        XCTAssertEqual(t.count, 1)
        XCTAssertFalse(t.canReopen)
    }

    func testResizeSwapMoveAndEven() throws {
        let t = tiles()
        t.show(thread: 1)
        let thread = t.focused
        t.split(.h, content: PanelContent(kind: .inbox))
        let inbox = t.focused
        t.resize(.left)
        guard case .split(_, let ratio, _, _) = t.tree else { return XCTFail("a split") }
        XCTAssertEqual(ratio, 0.45, accuracy: 0.001, "the inbox's left edge moved left a step")
        t.setRatio(at: [], 0.99, done: true)
        guard case .split(_, let clamped, _, _) = t.tree else { return XCTFail("a split") }
        XCTAssertEqual(clamped, 1 - PanelNode.minRatio, accuracy: 0.001, "no panel goes thinner than the least")
        t.even()
        XCTAssertEqual(t.tree.shape, "h50(thread,inbox)")
        XCTAssertTrue(t.swap(.left))
        XCTAssertEqual(t.order.map(\.id), [inbox, thread])
        XCTAssertEqual(t.focused, inbox, "the swapped panel keeps the focus")
        XCTAssertFalse(t.swap(.left), "nothing that way")
        // moved by its handle onto the thread's bottom edge: under it
        t.move(inbox, onto: thread, .edge(.down))
        XCTAssertEqual(t.tree.shape, "v50(thread,inbox)")
        XCTAssertEqual(t.order.map(\.id), [thread, inbox], "both panels kept their ids")
        // onto the middle: the two change places
        t.move(inbox, onto: thread, .middle)
        XCTAssertEqual(t.order.map(\.id), [inbox, thread])
    }

    func testMoveFocusFollowsTheArrows() {
        let t = tiles()
        let a = t.focused
        t.split(.h)
        let b = t.focused
        t.split(.v)
        let c = t.focused
        XCTAssertTrue(t.moveFocus(.up))
        XCTAssertEqual(t.focused, b)
        XCTAssertTrue(t.moveFocus(.left))
        XCTAssertEqual(t.focused, a)
        XCTAssertFalse(t.moveFocus(.left))
        XCTAssertTrue(t.moveFocus(.right))
        XCTAssertNotEqual(t.focused, a)
        _ = c
    }

    func testAThreadOpensWhereItIsOrInTheFocusedThreadPanel() {
        let t = tiles()
        t.show(thread: 1)
        let one = t.focused
        t.split(.h, content: PanelContent(kind: .inbox))
        t.show(thread: 2)
        XCTAssertEqual(t.focused, one, "the inbox has the focus, so the thread panel takes it")
        XCTAssertEqual(t.focusedPanel?.content, .thread(2))
        t.split(.h, content: .thread(3))
        t.show(thread: 2)
        XCTAssertEqual(t.focused, one, "open already: that panel")
    }

    func testEachChangeIsToldOnceAndFocusIsnt() {
        let t = tiles()
        var told = 0
        t.changed = { told += 1 }
        t.split(.h)
        t.setRatio(at: [], 0.3)
        t.setRatio(at: [], 0.4)
        XCTAssertEqual(told, 1, "a divider's drag is saved when it's let go")
        t.setRatio(at: [], 0.4, done: true)
        XCTAssertEqual(told, 2)
        t.moveFocus(.left)
        XCTAssertEqual(told, 2, "focus isn't part of core's layout")
    }

    // MARK: kept

    func testKeptBetweenLaunches() {
        let t = tiles()
        t.show(thread: 4815)
        t.split(.v, content: PanelContent(kind: .terminal))
        t.setRatio(at: [], 0.7, done: true)
        let again = tiles()
        XCTAssertEqual(again.tree, t.tree)
        XCTAssertEqual(again.focused, t.focused)
    }

    /// Tiles kept with a GitHub panel, the pane that's gone (James, Github thread 8446), load with it a page of
    /// its link beside the same thread.
    func testAKeptGitHubPanelComesBackAsItsPage() throws {
        let link = "https://github.com/pointman-ai/pointman/pull/42"
        let t = tiles()
        t.show(thread: 4815)
        t.split(.h, content: PanelContent(kind: .page, thread: 4815, url: link))
        let kept = String(decoding: try XCTUnwrap(defaults.data(forKey: "tiles")), as: UTF8.self)
        XCTAssertTrue(kept.contains(#""kind":"page""#))
        defaults.set(Data(kept.replacingOccurrences(of: #""kind":"page""#, with: #""kind":"github""#).utf8), forKey: "tiles")
        let again = tiles()
        XCTAssertEqual(again.tree, t.tree, "loaded, not fresh tiles")
        XCTAssertEqual(again.focused, t.focused)
        XCTAssertEqual(again.tree.leaves.last?.content, PanelContent(kind: .page, thread: 4815, url: link))
    }

    // MARK: core's layout

    func testAdoptKeepsMatchedPanelsAndFocus() {
        let t = tiles()
        t.show(thread: 4159)
        let thread = t.focused
        var told = 0
        t.changed = { told += 1 }
        adopt(t, .split(axis: .h, ratio: 0.6, children: [
            .pane(.thread("thr_4159")),
            .pane(.ext("linear", open: "board", target: .object(["team": .string("ALA")]))),
            .pane(PaneLayout.Spec(["kind": .string("inbox")]))]))
        XCTAssertEqual(t.count, 3)
        XCTAssertEqual(t.order.first?.id, thread, "the open thread kept its panel")
        XCTAssertEqual(t.focused, thread)
        XCTAssertEqual(t.order.map { $0.content?.kind }, [.thread, .pane, .inbox])
        XCTAssertEqual(told, 0, "core's own layout isn't saved back")
        XCTAssertTrue(t.waiting.isEmpty, "the tiles show every pane: nothing waits")
        let pane = t.order[1].id
        adopt(t, .split(axis: .v, ratio: nil, children: [
            .pane(.ext("linear", open: "board", target: .object(["team": .string("ALA")]))),
            .pane(.thread("thr_4159"))]))
        XCTAssertEqual(t.order.map(\.id), [pane, thread], "moved, not drawn anew")
    }

    // MARK: panes leaving the tiles (screenext, thread 11576 [12422]: a screen's video went on under a thread)

    static let screen = PaneLayout.Spec.ext("screen", open: "live", target: .object(["display": .string("main")]))

    /// A pane's slot given a thread, another pane or nothing, its tile closed, or core's layout without it: the
    /// slot is told once, whatever changed the tree. One still in the tiles is never told, out of sight or moved.
    func testAPaneThatLeavesTheTilesIsToldAndOneStillThereIsnt() {
        let t = tiles()
        var left: [UUID] = []
        t.panesLeft = { left += $0 }
        t.set(t.focused, content: PanelContent(kind: .pane, pane: Self.screen))
        let pane = t.focused
        t.split(.h, content: .thread(1))
        t.setRatio(at: [], 0.3)
        t.swap(.left)
        t.even()
        t.stacked = true
        t.focus(t.order.first { $0.id != pane }!.id)                     // the stack shows the thread: the pane's out of sight
        XCTAssertEqual(left, [], "still in the tiles, seen or not")

        t.set(pane, content: .thread(10399))
        XCTAssertEqual(left, [pane], "a thread in its slot")

        left = []
        t.set(pane, content: PanelContent(kind: .pane, pane: Self.screen))
        t.set(pane, content: PanelContent(kind: .pane, pane: .ext("cam", open: "live", target: .object([:]))))
        XCTAssertEqual(left, [pane], "another pane in its slot")

        left = []
        t.set(pane, content: PanelContent(kind: .accounts))
        t.set(pane, content: nil)
        XCTAssertEqual(left, [pane, pane], "rota's accounts are a pane too")

        left = []
        t.set(pane, content: PanelContent(kind: .pane, pane: Self.screen))
        t.close(pane)
        XCTAssertEqual(left, [pane], "its tile closed")
    }

    /// Core's layout followed: a pane it keeps (matched, or moved) stays; one it hasn't goes.
    func testCoresLayoutWithoutAPaneTellsItsSlot() {
        let t = tiles()
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(.thread("thr_1")), .pane(Self.screen)]))
        let pane = t.order[1].id
        var left: [UUID] = []
        t.panesLeft = { left += $0 }
        adopt(t, .split(axis: .v, ratio: nil, children: [.pane(Self.screen), .pane(.thread("thr_1"))]))
        XCTAssertEqual(t.order.first?.id, pane)
        XCTAssertEqual(left, [], "moved, not gone")
        adopt(t, .split(axis: .v, ratio: nil, children: [.pane(.thread("thr_10399")), .pane(.thread("thr_1"))]))
        XCTAssertEqual(left, [pane])
    }

    func testPanesLeftComparesWhatEachSlotShows() {
        let a = Panel(content: PanelContent(kind: .pane, pane: Self.screen))
        let b = Panel(content: PanelContent(kind: .accounts, source: "rota/accounts@mac-m4"))
        let old = PanelNode.split(axis: .h, ratio: 0.5, first: .leaf(a), second: .leaf(b))
        XCTAssertEqual(old.paneSlots, [a.id: Self.screen.request()!, b.id: .accounts(source: "rota/accounts@mac-m4")])
        XCTAssertEqual(old.panesLeft(for: old), [])
        var moved = Self.screen
        moved.raw["opened_by"] = .string("screenext")                     // what core adds isn't another pane
        XCTAssertEqual(old.panesLeft(for: .split(axis: .v, ratio: 0.2, first: .leaf(b), second: .leaf(Panel(id: a.id, content:
            PanelContent(kind: .pane, pane: moved))))), [])
        XCTAssertEqual(old.panesLeft(for: .leaf(b)), [a.id])
        XCTAssertEqual(Set(old.panesLeft(for: .leaf(Panel(id: b.id, content: .thread(1))))), [a.id, b.id])
        XCTAssertEqual(PanelNode.leaf(Panel(content: .thread(1))).panesLeft(for: old), [], "a pane coming in isn't one leaving")
    }

    func testFocusLeavesAClosedPanelForAThread() {
        let t = tiles()
        t.adopt(PanelLayoutBridge.tree(.split(axis: .h, ratio: nil, children: [
            .pane(.thread("thr_1")), .pane(PaneLayout.Spec(["kind": .string("inbox")]))])))
        t.focus(t.order[1].id)
        adopt(t, .pane(.thread("thr_1")))
        XCTAssertEqual(t.focusedPanel?.content, .thread(1))
    }

    // MARK: the iPhone's stack

    func testTheStackIsReadingOrder() {
        let t = tiles()
        t.stacked = true
        adopt(t, .split(axis: .h, ratio: 0.5, children: [
            .pane(.thread("thr_1")),
            .split(axis: .v, ratio: nil, children: [
                .pane(PaneLayout.Spec(["kind": .string("inbox")])),
                .pane(PaneLayout.Spec(["kind": .string("terminal"), "terminal": .object([:])])),
            ]),
            .pane(.thread("thr_2"))]))
        XCTAssertEqual(t.order.map { $0.content?.kind }, [.thread, .inbox, .terminal, .thread])
        XCTAssertEqual(t.order.last?.content?.thread, 2)
        t.focus(t.order[0].id)
        t.step(1)
        XCTAssertEqual(t.focusedIndex, 1)
        t.step(5)
        XCTAssertEqual(t.focusedIndex, 3, "it stops at the end")
        t.step(-9)
        XCTAssertEqual(t.focusedIndex, 0)
        // closing the one in front shows the next
        t.step(1)
        t.close()
        XCTAssertEqual(t.focusedPanel?.content?.kind, .terminal)
        t.step(5)
        t.close()
        XCTAssertEqual(t.focusedIndex, t.order.count - 1, "the last closed: the one before it")
    }

    func testAnAgentsPaneWaitsBehindABadgeUnlessYoureInItsThread() {
        let t = tiles()
        t.stacked = true
        t.me = { "james" }
        var viewing: Int? = 99
        t.inThread = { agent, beside in TouchTiles.inAgentsThread(agent, beside: beside, viewing: viewing, present: []) }
        adopt(t, .pane(.thread("thr_4815")))
        let thread = t.focused
        // cairn opens a board beside 4815 while you're elsewhere: it waits
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(.thread("thr_4815")), .pane(agentPane("linear", by: "cairn"))]))
        let board = t.order[1].id
        XCTAssertEqual(t.waiting, [board: "cairn"])
        XCTAssertEqual(t.focused, thread, "it didn't jump in front")
        XCTAssertNil(t.surfaced)
        // looking at it clears the badge
        t.focus(board)
        XCTAssertTrue(t.waiting.isEmpty)
        // in the agent's thread: its next pane comes up at once
        t.focus(thread)
        viewing = 4815
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(.thread("thr_4815")), .pane(agentPane("linear", by: "cairn")),
                                                       .pane(agentPane("github", by: "cairn"))]))
        let github = t.order[2].id
        XCTAssertEqual(t.focused, github)
        XCTAssertEqual(t.surfaced, github)
        XCTAssertTrue(t.waiting.isEmpty)
    }

    func testYourOwnPanesAndTheTilesNeverWait() {
        let t = tiles()
        t.me = { "james" }
        t.inThread = { _, _ in false }
        adopt(t, .pane(agentPane("linear", by: "cairn")))
        XCTAssertTrue(t.waiting.isEmpty, "tiles show it at once")
        t.stacked = true
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(agentPane("linear", by: "cairn")), .pane(agentPane("rota", by: "james"))]))
        XCTAssertTrue(t.waiting.isEmpty, "a pane you opened from another app isn't news")
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(agentPane("linear", by: "cairn")), .pane(agentPane("rota", by: "james")),
                                                       .pane(agentPane("github", by: "shipwright"))]))
        XCTAssertEqual(Array(t.waiting.values), ["shipwright"])
        adopt(t, .pane(agentPane("linear", by: "cairn")))
        XCTAssertTrue(t.waiting.isEmpty, "a pane taken away takes its badge")
    }

    func testArrivalsKnowTheThreadTheyWentBeside() {
        let old = PanelLayoutBridge.tree(.pane(.thread("thr_1")))
        let new = PanelLayoutBridge.tree(.split(axis: .h, ratio: nil, children: [
            .pane(.thread("thr_1")), .pane(.thread("thr_2")), .pane(agentPane("linear", by: "cairn"))]), reusing: old)
        let had = Set(old.leaves.map(\.id))
        let got = TouchTiles.arrivals(in: new, since: had, me: "james")
        XCTAssertEqual(got.count, 1)
        XCTAssertEqual(got.first?.1, "cairn")
        XCTAssertEqual(got.first?.2, 2, "beside the thread before it")
    }

    func testInAgentsThread() throws {
        let now = 1_000.0
        let here = try JSONDecoder().decode(Presence.self, from: Data(#"""
            {"handle": "cairn", "name": "Cairn", "doing": null, "working": true, "seenAt": 990, "until": 1030}
            """#.utf8))
        XCTAssertFalse(TouchTiles.inAgentsThread("cairn", beside: 5, viewing: nil, present: [here], now: now), "not in a thread")
        XCTAssertTrue(TouchTiles.inAgentsThread("cairn", beside: 5, viewing: 5, present: [], now: now), "its pane went beside this one")
        XCTAssertTrue(TouchTiles.inAgentsThread("cairn", beside: nil, viewing: 7, present: [here], now: now), "it's here now")
        XCTAssertFalse(TouchTiles.inAgentsThread("cairn", beside: nil, viewing: 7, present: [here], now: 2_000), "it left")
        XCTAssertFalse(TouchTiles.inAgentsThread("shipwright", beside: 5, viewing: 7, present: [here], now: now))
    }
}
