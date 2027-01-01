import XCTest
@testable import MessageBoard
import SwiftUI
import UIKit
import UIKit.UIGestureRecognizerSubclass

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
        t.show(channel: 4815)
        t.split(.h)
        XCTAssertEqual(t.count, 2)
        XCTAssertNotEqual(t.focused, first, "the new panel takes the focus")
        XCTAssertNil(t.focusedPanel?.content, "a new panel asks what goes in it")
        t.split(.v, content: PanelContent(kind: .inbox))
        XCTAssertEqual(t.tree.shape, "h50(channel,v50(·,inbox))")
        t.close()
        XCTAssertEqual(t.tree.shape, "h50(channel,·)")
        XCTAssertTrue(t.canReopen)
        t.reopen()
        XCTAssertEqual(t.tree.shape, "h50(channel,v50(·,inbox))")
        XCTAssertEqual(t.focusedPanel?.content?.kind, .inbox, "the reopened panel has the focus")
    }

    /// "+" › New pane (James, channel 7235 [7239]): into the empty focused pane, else beside it, in front; on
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

    /// A terminal opened outside the tiles (an agent's session from its channel, a machine's row), as the Mac's panels
    /// place one (James, 5179 [10123]): where there's room (on the right while none is known), then into an empty
    /// terminal tile; it takes the focus, and what it opens is kept with it. One a tile holds already is that tile.
    func testATerminalOpenedOutsideGoesInATerminalTile() throws {
        let t = tiles()
        t.show(channel: 649)
        let channel = t.focused
        t.placeTerminal("S-1", target: .session("scene", on: "studio"))
        XCTAssertEqual(t.tree.shape, "h50(channel,terminal)", "no room known yet: on the right")
        XCTAssertNotEqual(t.focused, channel, "the new tile takes the focus")
        XCTAssertEqual(t.focusedPanel?.content?.session, "S-1")
        XCTAssertEqual(PanelLayoutBridge.terminalTarget(t.focusedPanel?.content?.pane), .session("scene", on: "studio"),
                       "what it opens is kept, so a closed one opens again")
        let first = t.focused
        t.focus(channel)
        t.split(.v, content: PanelContent(kind: .terminal))
        let empty = t.focused
        t.focus(channel)
        t.placeTerminal("S-2", target: .shell(on: "mac-m4", in: "~/x"))
        XCTAssertEqual(t.tree.shape, "h50(v50(channel,terminal),terminal)", "the empty terminal tile takes it: no new tile")
        XCTAssertEqual(t.focused, empty)
        XCTAssertEqual(t.focusedPanel?.content?.session, "S-2")
        t.placeTerminal("S-1", target: .session("scene", on: "studio"))
        XCTAssertEqual(t.count, 3, "held already: no other tile")
        XCTAssertEqual(t.focused, first)

        let tall = TouchTiles(defaults: defaults, key: "tiles.tall")
        tall.show(channel: 649)
        tall.room = CGSize(width: 800, height: 1100)              // the iPad upright, beside the list
        tall.placeTerminal("S-3", target: .session("scene", on: "studio"))
        XCTAssertEqual(tall.tree.shape, "v50(channel,terminal)", "where there's room: below a tall tile")
    }

    /// The iPad's columns: a terminal shown with no tile holding it (an agent's session from its profile, the banner's
    /// Show) goes in a tile, with no sheet, and the profile over the tiles steps aside. Each tile's terminal is its own,
    /// not only the newest (James, 1018 [10056]).
    func testTheColumnsShowATerminalInATileAndEachTileItsOwn() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://tiles-\(UUID().uuidString).example")!, token: "mb_test"))
        let t = tiles()
        t.show(channel: 649)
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
        XCTAssertEqual(t.tree.shape, "h50(channel,terminal)")
        let tileA = try XCTUnwrap(t.focusedPanel)

        model.terminals.append(b)
        model.terminal = b
        model.terminalShown = true
        t.placeShownTerminal(model)
        XCTAssertEqual(t.count, 3)
        let tileB = try XCTUnwrap(t.focusedPanel)
        XCTAssertTrue(TerminalTile.session(tileA, in: model) === a, "the older terminal's tile keeps showing it")
        XCTAssertTrue(TerminalTile.session(tileB, in: model) === b)
        XCTAssertNil(TerminalTile.session(Panel(content: .channel(649)), in: model))
        XCTAssertNil(TerminalTile.session(Panel(content: PanelContent(kind: .terminal, session: "gone")), in: model))
    }

    func testTheLastPanelStays() {
        let t = tiles()
        t.close()
        XCTAssertEqual(t.count, 1)
        XCTAssertFalse(t.canReopen)
    }

    func testResizeSwapMoveAndEven() throws {
        let t = tiles()
        t.show(channel: 1)
        let channel = t.focused
        t.split(.h, content: PanelContent(kind: .inbox))
        let inbox = t.focused
        t.resize(.left)
        guard case .split(_, let ratio, _, _) = t.tree else { return XCTFail("a split") }
        XCTAssertEqual(ratio, 0.45, accuracy: 0.001, "the inbox's left edge moved left a step")
        t.setRatio(at: [], 0.99, done: true)
        guard case .split(_, let clamped, _, _) = t.tree else { return XCTFail("a split") }
        XCTAssertEqual(clamped, 1 - PanelNode.minRatio, accuracy: 0.001, "no panel goes thinner than the least")
        t.even()
        XCTAssertEqual(t.tree.shape, "h50(channel,inbox)")
        XCTAssertTrue(t.swap(.left))
        XCTAssertEqual(t.order.map(\.id), [inbox, channel])
        XCTAssertEqual(t.focused, inbox, "the swapped panel keeps the focus")
        XCTAssertFalse(t.swap(.left), "nothing that way")
        // moved by its handle onto the channel's bottom edge: under it
        t.move(inbox, onto: channel, .edge(.down))
        XCTAssertEqual(t.tree.shape, "v50(channel,inbox)")
        XCTAssertEqual(t.order.map(\.id), [channel, inbox], "both panels kept their ids")
        // onto the middle: the two change places
        t.move(inbox, onto: channel, .middle)
        XCTAssertEqual(t.order.map(\.id), [inbox, channel])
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

    func testAChannelOpensWhereItIsOrInTheFocusedChannelPanel() {
        let t = tiles()
        t.show(channel: 1)
        let one = t.focused
        t.split(.h, content: PanelContent(kind: .inbox))
        t.show(channel: 2)
        XCTAssertEqual(t.focused, one, "the inbox has the focus, so the channel panel takes it")
        XCTAssertEqual(t.focusedPanel?.content, .channel(2))
        t.split(.h, content: .channel(3))
        t.show(channel: 2)
        XCTAssertEqual(t.focused, one, "open already: that panel")
    }

    /// A project picked in the iPad's Projects (James, channel 2141 [15646]) goes as a channel does: in the focused channel
    /// tile's place, into the channel tile while another kind has the focus, and to the tile showing it if there's one.
    func testAProjectOpensWhereItIsOrWhereAChannelWould() {
        let t = tiles()
        t.show(channel: 1)
        let one = t.focused
        t.show(board: .project("PFE"))
        XCTAssertEqual(t.count, 1, "no new tile")
        XCTAssertEqual(t.focusedPanel?.content, PanelContent(kind: .project, project: "PFE"), "in the channel's place")
        t.show(board: .project("MB"))
        XCTAssertEqual(t.focusedPanel?.content?.project, "MB", "a project in the focused one takes its place too")
        t.show(channel: 1)
        XCTAssertEqual(t.focusedPanel?.content, .channel(1), "and a channel picked next takes it back")

        t.split(.h, content: PanelContent(kind: .inbox))
        t.show(board: .project("PFE"))
        XCTAssertEqual(t.focused, one, "the inbox has the focus: the channel tile takes it")
        XCTAssertEqual(t.tree.shape, "h50(project,inbox)")
        t.split(.v, content: .channel(2))
        t.show(board: .project("PFE"))
        XCTAssertEqual(t.focused, one, "open already: that tile, no other")
        XCTAssertEqual(t.count, 3)
        // the Roadmap (2141 [16126]) goes the same way: in the focused channel tile's place, the project's tile beside it
        guard let two = t.tree.leaves.first(where: { $0.content == .channel(2) })?.id else { return XCTFail("channel 2's tile") }
        t.focus(two)
        t.show(board: .roadmap)
        XCTAssertEqual(t.focused, two)
        XCTAssertEqual(t.focusedPanel?.content, .roadmap)
        XCTAssertEqual(t.focusedPanel?.content?.board, "roadmap")
        XCTAssertTrue(t.tree.leaves.contains { $0.content == .project("PFE") }, "the project's tile stays")
        t.focus(one)
        t.show(board: .roadmap)
        XCTAssertEqual(t.focused, two, "open already: that tile, no other")
        XCTAssertEqual(t.count, 3)
    }

    /// iPhone Duo folded closed (MB-1164): the columns become the tabs, and a thread open in the focused pane comes
    /// with its channel, on top of it, so you're still in it; with none open, only the channel.
    func testFoldingToTheTabsKeepsThePanesThread() throws {
        try XCTSkipIf(OneRailView.applies, "a phone: the left page is the tab's stack (testTheOpenDuosLeftPageIsThePhonesStack)")
        let model = AppModel(api: API(baseURL: URL(string: "https://tiles-\(UUID().uuidString).example")!, token: "mb_test"))
        model.columns = true
        let t = tiles()
        t.connect(model)
        t.show(channel: 649)
        model.detailRoot = .channel(649)
        t.openThread(ThreadRef(channel: 649, root: 901))
        model.useColumns(false)
        XCTAssertEqual(model.paths[model.tab], [.channel(649), .thread(649, root: 901)], "the thread, over its channel")

        model.useColumns(true)
        model.detailPath = []
        t.show(channel: 650)
        model.detailRoot = .channel(650)
        model.useColumns(false)
        XCTAssertEqual(model.paths[model.tab], [.channel(650)], "a channel with no thread open: only it")
    }

    /// iPhone Duo unfolded (MB-1164): a thread open on the phone opens beside its channel in its pane, as a link
    /// opens one in the columns, not as a page pushed over the panes.
    func testUnfoldingOpensThePhonesThreadInItsPaneNotOverThePanes() async throws {
        try XCTSkipIf(OneRailView.applies, "a phone: the left page is the tab's stack (testTheOpenDuosLeftPageIsThePhonesStack)")
        let model = AppModel(api: API(baseURL: URL(string: "https://tiles-\(UUID().uuidString).example")!, token: "mb_test"))
        model.useColumns(false)
        model.tab = .board
        model.paths[.board] = [.channel(649), .thread(649, root: 901)]
        let opened = expectation(forNotification: .openThread, object: nil) { note in
            (note.object as? ThreadRef) == ThreadRef(channel: 649, root: 901)
        }
        let asked = PostJumps.shared.latest
        model.useColumns(true)
        XCTAssertTrue(ThreadPlace.carried.contains(901), "its view opens where the phone's was")
        XCTAssertEqual(model.detailPath, [], "nothing pushed over the panes")
        XCTAssertEqual(model.detailRoot?.channelID, 649, "its channel in the panes")
        await fulfillment(of: [opened], timeout: 2)
        XCTAssertEqual(PostJumps.shared.latest, asked, "a resize, not a jump: no post marked")
    }

    /// The open Duo (MB-1187): the left page is the phone's own stack for its list, so a channel and a thread are pushed
    /// there, never a pane on the right, and folding either way keeps it as it is; what's over the panes comes with it.
    func testTheOpenDuosLeftPageIsThePhonesStack() throws {
        try XCTSkipUnless(OneRailView.applies, "the iPhone Duo's")
        let model = AppModel(api: API(baseURL: URL(string: "https://tiles-\(UUID().uuidString).example")!, token: "mb_test"))
        let t = tiles()
        t.connect(model)
        t.show(channel: 700)                                   // a channel pane open before: it stays a pane
        model.tab = .board
        model.useColumns(true)
        model.sidebarPick = .board
        let panes = t.tree.leaves.map(\.content)

        model.open(.channel(649))
        XCTAssertEqual(model.paths[.board], [.channel(649)], "pushed on the left page")
        XCTAssertNil(model.detailRoot, "not on the right")
        model.show(PostJump(channel: 649, post: 950, root: 901))
        XCTAssertEqual(model.paths[.board], [.channel(649), .thread(649, root: 901)], "its thread, over the channel")
        XCTAssertEqual(t.tree.leaves.map(\.content), panes, "no pane opened or closed")
        model.paths[.board]?.removeLast()                      // Back
        XCTAssertEqual(model.paths[.board], [.channel(649)])
        model.show(.thread(649, root: 901))                    // Reply on a post
        model.open(.profile("loupe"))
        XCTAssertEqual(model.detailRoot, .profile("loupe"), "anything else: on the right, as before")

        model.useColumns(false)
        XCTAssertEqual(model.tab, .board)
        XCTAssertEqual(model.paths[.board], [.channel(649), .thread(649, root: 901), .profile("loupe")],
                       "folded: the same stack, what was over the panes on top; their channel stays a pane")
        model.paths[.board]?.removeLast()
        model.useColumns(true)
        XCTAssertEqual(model.paths[.board], [.channel(649), .thread(649, root: 901)], "unfolded: the same again")
        XCTAssertNil(model.detailRoot)
        XCTAssertEqual(t.tree.leaves.map(\.content), panes)
    }

    /// A fold's place once its thread loads (MB-1180): kept if the reply is there; none if it's gone (deleted in the fold,
    /// or past what loads), so the view opens at its end as any other does, and isn't left waiting to scroll.
    func testACarriedPlaceThatIsntLoadedOpensAtTheEnd() {
        func post(_ id: Int) -> Message {
            Message(id: id, channelId: 649, author: nil, body: "words", kind: "message", meta: [:], createdAt: Double(id),
                    editedAt: nil, deleted: false, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
        let thread = [post(901), post(902), post(903)]
        XCTAssertEqual(ThreadPlace.loaded(902, in: thread), 902, "there: opens at it")
        XCTAssertNil(ThreadPlace.loaded(950, in: thread), "gone: at its end")
        XCTAssertNil(ThreadPlace.loaded(902, in: []), "nothing loaded")
        XCTAssertNil(ThreadPlace.loaded(nil, in: thread), "carried at its end")
    }

    /// The iPad's columns: a project's row and the Roadmap's open their tiles every time, the row picked while it shows
    /// (James, 2141 [15646], [16126]).
    func testTheColumnsOpenAProjectInATile() {
        let model = AppModel(api: API(baseURL: URL(string: "https://tiles-\(UUID().uuidString).example")!, token: "mb_test"))
        model.columns = true
        let t = tiles()
        t.connect(model)
        t.show(channel: 649)
        model.detailPath = [.profile("scene")]
        model.show(.project("PFE"), replace: true)
        XCTAssertEqual(t.focusedPanel?.content, PanelContent(kind: .project, project: "PFE"))
        XCTAssertEqual(model.detailRoot, .project("PFE"))
        XCTAssertTrue(model.isOpen(.project("PFE")), "its row is picked")
        XCTAssertEqual(model.detailPath, [], "nothing over the tiles, and no screen pushed")
        t.split(.h, content: PanelContent(kind: .inbox))
        model.show(.project("PFE"), replace: true)
        XCTAssertEqual(t.focusedPanel?.content?.project, "PFE", "the same row again brings its tile forward")
        XCTAssertEqual(t.count, 2)
        model.show(.roadmap, replace: true)
        XCTAssertEqual(t.focusedPanel?.content, .roadmap, "the Roadmap's row: a tile too, in the project's place")
        XCTAssertEqual(model.detailRoot, .roadmap)
        XCTAssertEqual(model.detailPath, [], "no screen pushed")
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

    // MARK: threads inside their channel's tile (James, channel 649 [18017]; MB-592)

    private let thread901 = ThreadRef(channel: 649, root: 901)

    /// iPad tiles `wide` across, one showing channel 649 with its thread on 901 open inside it.
    private func split(wide: CGFloat = 1100) -> (TouchTiles, UUID) {
        let t = tiles()
        t.room = CGSize(width: wide, height: 800)
        t.show(channel: 649)
        let tile = t.focused
        t.openThread(thread901)
        return (t, tile)
    }

    /// Opening a thread splits its channel's tile, with no new tile; another takes its place there, and the keys go
    /// to it. ⌘W while it has them closes it, not the tile.
    func testAThreadOpensInsideItsChannelsTile() {
        let (t, tile) = split()
        XCTAssertEqual(t.count, 1, "no new tile")
        XCTAssertEqual(t.threads.thread(in: tile), thread901)
        XCTAssertEqual(t.focusedThread, thread901, "the thread has the keys, its reply box ready")
        XCTAssertEqual(t.sideAxis(tile), .h, "beside the channel in a wide tile")
        t.openThread(ThreadRef(channel: 649, root: 905))
        XCTAssertEqual(t.count, 1)
        XCTAssertEqual(t.threads.thread(in: tile), ThreadRef(channel: 649, root: 905), "another thread takes its place")
        t.close()
        XCTAssertEqual(t.count, 1, "⌘W with the thread's keys closes the thread")
        XCTAssertNil(t.threads.thread(in: tile))
        XCTAssertEqual(t.focusedPanel?.content, .channel(649), "the channel has its tile again")
        XCTAssertNil(t.focusedThread)
    }

    /// The panel keys go between the two halves first (left and right side by side, up and down stacked), then on to the
    /// tiles beside; a tile beside takes the keys at its near half.
    func testThePanelKeysGoBetweenTheHalves() {
        let (t, tile) = split()
        XCTAssertFalse(t.moveFocus(.right), "nothing right of the thread")
        XCTAssertTrue(t.moveFocus(.left))
        XCTAssertEqual(t.focused, tile)
        XCTAssertNil(t.focusedThread, "the channel's half has the keys")
        XCTAssertTrue(t.moveFocus(.right))
        XCTAssertEqual(t.focusedThread, thread901, "back to the thread")
        t.focus(tile, thread: false)
        t.split(tile, .h, before: true, content: PanelContent(kind: .inbox))
        let inbox = t.focused
        t.room = CGSize(width: 2000, height: 800)                 // room for the channel's tile to stay wide
        XCTAssertTrue(t.moveFocus(.right))
        XCTAssertEqual(t.focused, tile)
        XCTAssertNil(t.focusedThread, "from the left, the channel's half")
        XCTAssertTrue(t.moveFocus(.right))
        XCTAssertEqual(t.focusedThread, thread901)
        XCTAssertTrue(t.moveFocus(.left))
        XCTAssertTrue(t.moveFocus(.left))
        XCTAssertEqual(t.focused, inbox)
        XCTAssertTrue(t.moveFocus(.right))
        XCTAssertNil(t.focusedThread, "into the split tile from the left: its channel")
    }

    /// A narrow tile has the thread under its channel (James: "a narrow panel stacks them"): up and down go between.
    func testANarrowTileStacksTheThreadUnderItsChannel() {
        let (t, tile) = split(wide: 500)
        XCTAssertEqual(t.sideAxis(tile), .v)
        XCTAssertFalse(t.moveFocus(.left), "left isn't across a stacked split")
        XCTAssertTrue(t.moveFocus(.up))
        XCTAssertNil(t.focusedThread)
        XCTAssertTrue(t.moveFocus(.down))
        XCTAssertEqual(t.focusedThread, thread901)
        let halves = ThreadSplit.halves(CGRect(x: 0, y: 0, width: 500, height: 800), share: 0.45)
        XCTAssertEqual(halves.main, CGRect(x: 0, y: 0, width: 500, height: 360))
        XCTAssertEqual(halves.thread, CGRect(x: 0, y: 361, width: 500, height: 439), "under the channel, past a 1 pt line")
    }

    /// The tile switching to another channel closes the thread in it; one moved to a tile of its own stays, and opening
    /// it again goes to that tile.
    func testAThreadInsideClosesWhenItsTileMovesOnButOneMovedOutStays() {
        let (t, tile) = split()
        t.show(channel: 650)
        XCTAssertEqual(t.focusedPanel?.content, .channel(650))
        XCTAssertNil(t.threads.thread(in: tile), "switching the tile's channel closes the thread in it")

        t.show(channel: 649)
        t.openThread(thread901)
        XCTAssertTrue(t.moveThreadOut())
        XCTAssertEqual(t.count, 2, "moved out: a tile of its own, as threads opened before")
        XCTAssertNil(t.threads.thread(in: tile))
        XCTAssertEqual(t.focusedPanel?.content, .thread(649, root: 901), "and it has the focus")
        XCTAssertFalse(t.moveThreadOut(), "nothing left inside to move")
        t.focus(tile)
        t.show(channel: 650)
        XCTAssertTrue(t.tree.leaves.contains { $0.content == .thread(649, root: 901) }, "its own tile stays")
        t.show(channel: 649)
        t.openThread(thread901)
        XCTAssertEqual(t.count, 2)
        XCTAssertTrue(t.threads.isEmpty, "opened again: its own tile, not a split")
        XCTAssertEqual(t.focusedPanel?.content, .thread(649, root: 901))
    }

    /// A tile's thread is the app's, not core's layout's: an echo of the layout keeps it, a layout putting another
    /// channel in its tile closes it; it's kept between launches.
    func testAThreadInsideIsKeptButNotInCoresLayout() {
        let (t, tile) = split()
        let node = PanelLayoutBridge.node(t.tree)
        XCTAssertEqual(node, .pane(.channel("ch_649")), "core's layout has the channel alone")
        XCTAssertEqual(TouchTiles(defaults: defaults, key: "tiles").threads.thread(in: tile), thread901, "kept between launches")
        adopt(t, node)
        XCTAssertEqual(t.threads.thread(in: tile), thread901, "core's echo of it keeps it")
        adopt(t, .pane(.channel("ch_650")))
        XCTAssertTrue(t.threads.isEmpty, "core's layout putting another channel there closes it")
    }

    /// The iPhone, and an iPad window narrow enough to stack: a thread opens as a pane of its own, as before.
    func testAStackStillOpensAThreadAsItsOwnPane() {
        let t = tiles()
        t.stacked = true
        t.show(channel: 649)
        t.openThread(thread901)
        XCTAssertEqual(t.count, 2)
        XCTAssertTrue(t.threads.isEmpty)
        XCTAssertEqual(t.focusedPanel?.content, .thread(649, root: 901))
        XCTAssertTrue(t.stackShown, "the stack comes up on it")
    }

    // MARK: gestures (James, 12433 [12440])

    /// One finger: a move before the hold is a scroll; held, then dragged far enough, the ring; held still, the menu
    /// that's there (it waits, and the menu takes the touch).
    func testOneFingerHeldThenDraggedIsTheRing() {
        XCTAssertEqual(TileGesture.one(held: 0.1, moved: 4), .waiting, "could be either yet")
        XCTAssertEqual(TileGesture.one(held: 0.1, moved: 11), .fails, "moved before the hold: a scroll")
        XCTAssertEqual(TileGesture.one(held: 0.29, moved: 40), .fails)
        XCTAssertEqual(TileGesture.one(held: 0.35, moved: 6), .waiting, "held, a little drift: still holding")
        XCTAssertEqual(TileGesture.one(held: 0.35, moved: 12), .begins(.ring))
        XCTAssertEqual(TileGesture.one(held: 2, moved: 80), .begins(.ring))
    }

    /// Two fingers: closer is a pinch, further apart a zoom that's the content's, together across a move; whichever
    /// leads once one passes 16 pt.
    func testTwoFingersPinchMoveOrLeaveItToTheContent() {
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 192, travel: 5), .waiting)
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 180, travel: 2), .begins(.pinch))
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 220, travel: 2), .fails, "apart: a picture zooms in")
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 198, travel: 30), .begins(.move))
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 170, travel: 20), .begins(.pinch), "closing faster than moving")
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 185, travel: 25), .begins(.move), "moving faster than closing")
        XCTAssertEqual(TileGesture.two(spread0: 200, spread: 225, travel: 40), .begins(.move), "a move that spreads a little")
    }

    func testAPinchShrinksTheTileAndClosesItPastTwoThirds() {
        XCTAssertEqual(TileGesture.scale(spread0: 200, spread: 100), 0.5)
        XCTAssertEqual(TileGesture.scale(spread0: 200, spread: 300), 1, "never larger")
        XCTAssertEqual(TileGesture.scale(spread0: 200, spread: 10), TileGesture.least, "never gone under the fingers")
        XCTAssertEqual(TileGesture.scale(spread0: 0, spread: 50), 1)
        XCTAssertTrue(TileGesture.closes(0.6))
        XCTAssertFalse(TileGesture.closes(0.7), "springs back")
        XCTAssertFalse(TileGesture.closes(1))
    }

    /// The ring's slices: the first at the top, on clockwise; the hub is nothing; each slice's middle is its own.
    func testTheRingsSliceIsWhereTheFingerPoints() {
        XCTAssertEqual(TileRing.slice(dx: 0, dy: -100, count: 4), 0, "up")
        XCTAssertEqual(TileRing.slice(dx: 100, dy: 0, count: 4), 1, "right")
        XCTAssertEqual(TileRing.slice(dx: 0, dy: 100, count: 4), 2, "down")
        XCTAssertEqual(TileRing.slice(dx: -100, dy: 0, count: 4), 3, "left")
        XCTAssertNil(TileRing.slice(dx: 20, dy: -25, count: 4), "in the hub")
        XCTAssertNil(TileRing.slice(dx: 0, dy: -100, count: 0))
        // just either side of the line between the first two of eight, 22.5° clockwise from the top
        let line = -Double.pi / 2 + Double.pi / 8
        XCTAssertEqual(TileRing.slice(dx: CGFloat(cos(line - 0.02) * 90), dy: CGFloat(sin(line - 0.02) * 90), count: 8), 0)
        XCTAssertEqual(TileRing.slice(dx: CGFloat(cos(line + 0.02) * 90), dy: CGFloat(sin(line + 0.02) * 90), count: 8), 1)
        XCTAssertEqual(TileRing.slice(dx: -5, dy: -100, count: 8), 0, "just left of the top: still the first")
        for n in 1...8 {
            for i in 0..<n {
                let a = TileRing.angle(i, of: n)
                XCTAssertEqual(TileRing.slice(dx: CGFloat(cos(a) * 80), dy: CGFloat(sin(a) * 80), count: n), i, "slice \(i) of \(n)")
            }
        }
    }

    /// The ring's kinds: the app's own, then the extensions' panes, at most eight.
    func testTheRingHasTheKindsThenTheExtensionsPanes() {
        let menu = (1...5).map { ExtensionPanes.MenuPane(ext: "ext\($0)", pane: "screen", title: "Screen \($0)") }
        let items = TileRing.items(kinds: [.channel, .project, .inbox, .terminal, .accounts], menu: menu)
        XCTAssertEqual(items.count, TileRing.most)
        XCTAssertEqual(items.map(\.title), ["Channel", "Project", "Inbox", "Terminal", "Rota", "Screen 1", "Screen 2", "Screen 3"])
        XCTAssertEqual(items[2].content, PanelContent(kind: .inbox))
        XCTAssertEqual(items[5].content.kind, .pane)
        XCTAssertEqual(items[5].content.pane, menu[0].spec)
        XCTAssertEqual(Set(items.map(\.id)).count, items.count, "each its own")
    }

    /// A kind let go on: a tile of it beside the held one, on its longer side; an empty held tile takes it itself.
    func testTheRingOpensBesideTheHeldTile() throws {
        let t = tiles()
        t.room = CGSize(width: 1000, height: 700)
        t.show(channel: 1)
        t.split(.h, content: .channel(2))
        let left = try XCTUnwrap(t.order.first?.id), right = t.focused
        t.open(PanelContent(kind: .inbox), beside: left)
        XCTAssertEqual(t.tree.shape, "h50(v50(channel,inbox),channel)", "a tall tile: below it, not beside the focused one")
        XCTAssertEqual(t.focusedPanel?.content?.kind, .inbox, "the new one takes the focus")
        XCTAssertNotEqual(t.focused, right)

        t.split(.h)                                               // asking what goes in it
        let empty = t.focused
        t.focus(left)
        t.open(PanelContent(kind: .project), beside: empty)
        XCTAssertEqual(t.count, 4, "the empty tile takes it: no other tile")
        XCTAssertEqual(t.tree.panel(empty)?.content?.kind, .project)
        XCTAssertEqual(t.focused, empty)

        t.stacked = true
        t.open(PanelContent(kind: .terminal), beside: left)
        XCTAssertTrue(t.stackShown, "on the iPhone the stack comes up on it")
    }

    /// Full screen from a tile's menu: it fills the room and keeps the focus; a split, a move or closing it puts it back.
    func testFullScreen() throws {
        let t = tiles()
        t.toggleZoom()
        XCTAssertNil(t.zoomed, "one tile has nothing to fill")
        t.show(channel: 1)
        t.split(.h, content: .channel(2))
        let left = try XCTUnwrap(t.order.first?.id), right = t.focused
        t.toggleZoom(left)
        XCTAssertEqual(t.zoomed, left)
        XCTAssertEqual(t.focused, left, "full screen takes the focus")
        t.focus(right)
        XCTAssertEqual(t.zoomed, right, "the focus moved: that one fills the room, as on the Mac")
        t.toggleZoom(right)
        XCTAssertNil(t.zoomed, "and back")

        t.toggleZoom(left)
        t.split(.v)
        XCTAssertNil(t.zoomed, "a new tile shows them all again")
        t.toggleZoom(left)
        t.close(right)
        XCTAssertEqual(t.zoomed, left, "another closing leaves it full screen")
        t.close(left)
        XCTAssertNil(t.zoomed)
        XCTAssertEqual(t.count, 1)
        t.split(.h)
        t.toggleZoom()
        t.move(t.focused, onto: t.order[0].id, .middle)
        XCTAssertNil(t.zoomed, "moved: all of them again")
    }

    // MARK: kept

    func testKeptBetweenLaunches() {
        let t = tiles()
        t.show(channel: 4815)
        t.split(.v, content: PanelContent(kind: .terminal))
        t.setRatio(at: [], 0.7, done: true)
        let again = tiles()
        XCTAssertEqual(again.tree, t.tree)
        XCTAssertEqual(again.focused, t.focused)
    }

    /// Tiles kept with a GitHub panel, the pane that's gone (James, Github channel 8446), load with it a page of
    /// its link beside the same channel.
    func testAKeptGitHubPanelComesBackAsItsPage() throws {
        let link = "https://github.com/pointman-ai/pointman/pull/42"
        let t = tiles()
        t.show(channel: 4815)
        t.split(.h, content: PanelContent(kind: .page, channel: 4815, url: link))
        let kept = String(decoding: try XCTUnwrap(defaults.data(forKey: "tiles")), as: UTF8.self)
        XCTAssertTrue(kept.contains(#""kind":"page""#))
        defaults.set(Data(kept.replacingOccurrences(of: #""kind":"page""#, with: #""kind":"github""#).utf8), forKey: "tiles")
        let again = tiles()
        XCTAssertEqual(again.tree, t.tree, "loaded, not fresh tiles")
        XCTAssertEqual(again.focused, t.focused)
        XCTAssertEqual(again.tree.leaves.last?.content, PanelContent(kind: .page, channel: 4815, url: link))
    }

    // MARK: core's layout

    func testAdoptKeepsMatchedPanelsAndFocus() {
        let t = tiles()
        t.show(channel: 4159)
        let channel = t.focused
        var told = 0
        t.changed = { told += 1 }
        adopt(t, .split(axis: .h, ratio: 0.6, children: [
            .pane(.channel("ch_4159")),
            .pane(.ext("linear", open: "board", target: .object(["team": .string("ALA")]))),
            .pane(PaneLayout.Spec(["kind": .string("inbox")]))]))
        XCTAssertEqual(t.count, 3)
        XCTAssertEqual(t.order.first?.id, channel, "the open channel kept its panel")
        XCTAssertEqual(t.focused, channel)
        XCTAssertEqual(t.order.map { $0.content?.kind }, [.channel, .pane, .inbox])
        XCTAssertEqual(told, 0, "core's own layout isn't saved back")
        XCTAssertTrue(t.waiting.isEmpty, "the tiles show every pane: nothing waits")
        let pane = t.order[1].id
        adopt(t, .split(axis: .v, ratio: nil, children: [
            .pane(.ext("linear", open: "board", target: .object(["team": .string("ALA")]))),
            .pane(.channel("ch_4159"))]))
        XCTAssertEqual(t.order.map(\.id), [pane, channel], "moved, not drawn anew")
    }

    // MARK: panes leaving the tiles (screenext, channel 11576 [12422]: a screen's video went on under a channel)

    static let screen = PaneLayout.Spec.ext("screen", open: "live", target: .object(["display": .string("main")]))

    /// A pane's slot given a channel, another pane or nothing, its tile closed, or core's layout without it: the
    /// slot is told once, whatever changed the tree. One still in the tiles is never told, out of sight or moved.
    func testAPaneThatLeavesTheTilesIsToldAndOneStillThereIsnt() {
        let t = tiles()
        var left: [UUID] = []
        t.panesLeft = { left += $0 }
        t.set(t.focused, content: PanelContent(kind: .pane, pane: Self.screen))
        let pane = t.focused
        t.split(.h, content: .channel(1))
        t.setRatio(at: [], 0.3)
        t.swap(.left)
        t.even()
        t.stacked = true
        t.focus(t.order.first { $0.id != pane }!.id)                     // the stack shows the channel: the pane's out of sight
        XCTAssertEqual(left, [], "still in the tiles, seen or not")

        t.set(pane, content: .channel(10399))
        XCTAssertEqual(left, [pane], "a channel in its slot")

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

    /// A video pane's tile pinched closed (James, 12433 [12440]) goes as ✕ closes it: its slot is told, so its stream
    /// stops. A small pinch springs back, and two fingers moving it keep it and its stream. A slice of the ring opens
    /// a tile beside it; let go in the hub, nothing.
    func testTheHandsPinchMoveAndOpenThroughTheTiles() {
        let t = tiles()
        var left: [UUID] = []
        t.panesLeft = { left += $0 }
        t.set(t.focused, content: PanelContent(kind: .pane, pane: Self.screen))
        let pane = t.focused
        t.split(.h, content: .channel(1))
        let channel = t.focused
        let hands = TileHands()
        let items = TileRing.items(kinds: [.inbox, .project], menu: [])
        func step(_ g: TileGesture, _ state: UIGestureRecognizer.State, scale: CGFloat = 1,
                  at: CGPoint = CGPoint(x: 200, y: 300), moved: CGSize = .zero) {
            hands.handle(TileTouches.Event(state: state, gesture: g, at: at, moved: moved, scale: scale), panel: pane,
                         frame: CGRect(x: 0, y: 0, width: 400, height: 600), items: { items },
                         close: { t.close(pane) }, open: { t.open($0, beside: pane) },
                         drop: { _ in t.move(pane, onto: channel, .edge(.right)) })
        }

        step(.move, .began, moved: CGSize(width: 20, height: 0))
        XCTAssertEqual(hands.lift?.panel, pane, "lifted")
        step(.move, .changed, moved: CGSize(width: 500, height: 0))
        XCTAssertEqual(hands.offset(pane), CGSize(width: 500, height: 0), "it follows the fingers")
        step(.move, .ended)
        XCTAssertNil(hands.lift)
        XCTAssertEqual(t.order.last?.id, pane, "dropped on the channel's right")
        XCTAssertEqual(left, [], "moved: its stream goes on")

        step(.pinch, .began, scale: 0.92, at: CGPoint(x: 100, y: 450))
        XCTAssertEqual(hands.anchor(pane), UnitPoint(x: 0.25, y: 0.75), "it shrinks toward the fingers")
        step(.pinch, .changed, scale: 0.8)
        XCTAssertFalse(hands.closing)
        step(.pinch, .ended)
        XCTAssertNil(hands.pinch)
        XCTAssertNotNil(t.tree.panel(pane), "not far enough: back as it was")

        step(.ring, .began, at: CGPoint(x: 212, y: 300), moved: CGSize(width: 12, height: 0))
        XCTAssertEqual(hands.ring?.center, CGPoint(x: 200, y: 300), "the ring is where the finger landed")
        step(.ring, .changed, at: CGPoint(x: 220, y: 300))
        XCTAssertNil(hands.ring?.lit, "in the hub")
        step(.ring, .ended, at: CGPoint(x: 220, y: 300))
        XCTAssertNil(hands.ring)
        XCTAssertEqual(t.count, 2, "let go in the hub: nothing")
        step(.ring, .began, at: CGPoint(x: 212, y: 300), moved: CGSize(width: 12, height: 0))
        step(.ring, .changed, at: CGPoint(x: 200, y: 390))
        XCTAssertEqual(hands.ring?.lit, 1, "down: the second of two")
        step(.ring, .ended, at: CGPoint(x: 200, y: 390))
        XCTAssertEqual(t.count, 3)
        XCTAssertEqual(t.focusedPanel?.content?.kind, .project, "a project tile beside it")

        step(.pinch, .began, scale: 0.9)
        step(.pinch, .changed, scale: 0.5)
        XCTAssertTrue(hands.closing, "past two thirds: let go and it closes")
        step(.pinch, .ended)
        XCTAssertNil(t.tree.panel(pane), "pinched closed")
        XCTAssertEqual(left, [pane], "its slot told once, so its stream stops")
    }

    /// Core's layout followed: a pane it keeps (matched, or moved) stays; one it hasn't goes.
    func testCoresLayoutWithoutAPaneTellsItsSlot() {
        let t = tiles()
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(.channel("ch_1")), .pane(Self.screen)]))
        let pane = t.order[1].id
        var left: [UUID] = []
        t.panesLeft = { left += $0 }
        adopt(t, .split(axis: .v, ratio: nil, children: [.pane(Self.screen), .pane(.channel("ch_1"))]))
        XCTAssertEqual(t.order.first?.id, pane)
        XCTAssertEqual(left, [], "moved, not gone")
        adopt(t, .split(axis: .v, ratio: nil, children: [.pane(.channel("ch_10399")), .pane(.channel("ch_1"))]))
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
        XCTAssertEqual(Set(old.panesLeft(for: .leaf(Panel(id: b.id, content: .channel(1))))), [a.id, b.id])
        XCTAssertEqual(PanelNode.leaf(Panel(content: .channel(1))).panesLeft(for: old), [], "a pane coming in isn't one leaving")
    }

    func testFocusLeavesAClosedPanelForAChannel() {
        let t = tiles()
        t.adopt(PanelLayoutBridge.tree(.split(axis: .h, ratio: nil, children: [
            .pane(.channel("ch_1")), .pane(PaneLayout.Spec(["kind": .string("inbox")]))])))
        t.focus(t.order[1].id)
        adopt(t, .pane(.channel("ch_1")))
        XCTAssertEqual(t.focusedPanel?.content, .channel(1))
    }

    // MARK: the iPhone's stack

    func testTheStackIsReadingOrder() {
        let t = tiles()
        t.stacked = true
        adopt(t, .split(axis: .h, ratio: 0.5, children: [
            .pane(.channel("ch_1")),
            .split(axis: .v, ratio: nil, children: [
                .pane(PaneLayout.Spec(["kind": .string("inbox")])),
                .pane(PaneLayout.Spec(["kind": .string("terminal"), "terminal": .object([:])])),
            ]),
            .pane(.channel("ch_2"))]))
        XCTAssertEqual(t.order.map { $0.content?.kind }, [.channel, .inbox, .terminal, .channel])
        XCTAssertEqual(t.order.last?.content?.channel, 2)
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

    func testAnAgentsPaneWaitsBehindABadgeUnlessYoureInItsChannel() {
        let t = tiles()
        t.stacked = true
        t.me = { "james" }
        var viewing: Int? = 99
        t.inChannel = { agent, beside in TouchTiles.inAgentsChannel(agent, beside: beside, viewing: viewing, present: []) }
        adopt(t, .pane(.channel("ch_4815")))
        let channel = t.focused
        // cairn opens a board beside 4815 while you're elsewhere: it waits
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(.channel("ch_4815")), .pane(agentPane("linear", by: "cairn"))]))
        let board = t.order[1].id
        XCTAssertEqual(t.waiting, [board: "cairn"])
        XCTAssertEqual(t.focused, channel, "it didn't jump in front")
        XCTAssertNil(t.surfaced)
        // looking at it clears the badge
        t.focus(board)
        XCTAssertTrue(t.waiting.isEmpty)
        // in the agent's channel: its next pane comes up at once
        t.focus(channel)
        viewing = 4815
        adopt(t, .split(axis: .h, ratio: nil, children: [.pane(.channel("ch_4815")), .pane(agentPane("linear", by: "cairn")),
                                                       .pane(agentPane("github", by: "cairn"))]))
        let github = t.order[2].id
        XCTAssertEqual(t.focused, github)
        XCTAssertEqual(t.surfaced, github)
        XCTAssertTrue(t.waiting.isEmpty)
    }

    func testYourOwnPanesAndTheTilesNeverWait() {
        let t = tiles()
        t.me = { "james" }
        t.inChannel = { _, _ in false }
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

    func testArrivalsKnowTheChannelTheyWentBeside() {
        let old = PanelLayoutBridge.tree(.pane(.channel("ch_1")))
        let new = PanelLayoutBridge.tree(.split(axis: .h, ratio: nil, children: [
            .pane(.channel("ch_1")), .pane(.channel("ch_2")), .pane(agentPane("linear", by: "cairn"))]), reusing: old)
        let had = Set(old.leaves.map(\.id))
        let got = TouchTiles.arrivals(in: new, since: had, me: "james")
        XCTAssertEqual(got.count, 1)
        XCTAssertEqual(got.first?.1, "cairn")
        XCTAssertEqual(got.first?.2, 2, "beside the channel before it")
    }

    func testInAgentsChannel() throws {
        let now = 1_000.0
        let here = try JSONDecoder().decode(Presence.self, from: Data(#"""
            {"handle": "cairn", "name": "Cairn", "doing": null, "working": true, "seenAt": 990, "until": 1030}
            """#.utf8))
        XCTAssertFalse(TouchTiles.inAgentsChannel("cairn", beside: 5, viewing: nil, present: [here], now: now), "not in a channel")
        XCTAssertTrue(TouchTiles.inAgentsChannel("cairn", beside: 5, viewing: 5, present: [], now: now), "its pane went beside this one")
        XCTAssertTrue(TouchTiles.inAgentsChannel("cairn", beside: nil, viewing: 7, present: [here], now: now), "it's here now")
        XCTAssertFalse(TouchTiles.inAgentsChannel("cairn", beside: nil, viewing: 7, present: [here], now: 2_000), "it left")
        XCTAssertFalse(TouchTiles.inAgentsChannel("shipwright", beside: 5, viewing: 7, present: [here], now: now))
    }
}

/// iPhone Duo unfolding (MB-1174): the columns come up as the open book, the list beside what it opens, with the
/// sidebar away; not with all three, which the 951-pt screen can only show with the sidebar over the rest.
@MainActor
final class UnfoldBookTests: XCTestCase {
    func testTheGuardUndoesTheFirstAllThreeInTheBookOnly() {
        var guarded = BookGuard(armed: true)
        XCTAssertNil(guarded.shown(.doubleColumn, book: true), "the book is what it's for")
        XCTAssertNil(guarded.shown(.all, book: false), "all three fit: the iPad's columns")
        XCTAssertEqual(guarded.shown(.all, book: true), .doubleColumn, "UIKit's all three, just after the book")
        XCTAssertNil(guarded.shown(.all, book: true), "once: all three after it are yours")
        var unarmed = BookGuard()
        XCTAssertNil(unarmed.shown(.all, book: true), "not made by an unfold (launched open)")
    }

    func testUnfoldingOpensTheBookNotTheSidebarOverThePanes() async throws {
        let (window, host, model) = try await unfold()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(1500))           // the columns coming up, UIKit's putting back included
        XCTAssertTrue(model.columns, "the columns")
        let split = try XCTUnwrap(Self.split(in: host))
        XCTAssertEqual(split.preferredDisplayMode, .oneBesideSecondary, "the open book: the list beside the panes")
        XCTAssertNotEqual(split.displayMode, .twoOverSecondary, "no sidebar over them")
    }

    /// MB-1223: hidden, the left page had no way back.
    func testTheOpenDuosLeftPageNeverStaysHidden() async throws {
        try XCTSkipUnless(OneRailView.applies, "the iPad's right column has the button")
        let (window, host, _) = try await unfold()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(1500))
        let split = try XCTUnwrap(Self.split(in: host))
        split.preferredDisplayMode = .secondaryOnly
        try await Task.sleep(for: .milliseconds(1500))
        XCTAssertEqual(split.displayMode, .oneBesideSecondary, "the list is back beside the panes")
    }

    /// MB-1223: unfolded from Inbox or You, which have no left page, it's your channels, not Today.
    func testUnfoldingFromATabWithNoLeftPageShowsTheChannels() throws {
        try XCTSkipUnless(OneRailView.applies, "the iPad keeps its sidebar's pick")
        for tab in [MessageBoard.Tab.inbox, .you] {
            let model = AppModel(api: API(baseURL: URL(string: "https://book.example")!, token: "mb_test"))
            model.tab = tab
            model.useColumns(true)
            XCTAssertEqual(model.sidebarPick, .board, "from \(tab)")
        }
    }

    /// MB-1249: launched open, the left page is your channels; unfolded from Today, it stays Today.
    func testLaunchingOpenShowsTheChannels() throws {
        try XCTSkipUnless(OneRailView.applies, "the iPad keeps its sidebar's pick")
        for (unfolded, pick) in [(false, SidebarPick.board), (true, .today)] {
            let model = AppModel(api: API(baseURL: URL(string: "https://book.example")!, token: "mb_test"))
            model.unfolded = unfolded
            model.useColumns(true)
            XCTAssertEqual(model.sidebarPick, pick, unfolded ? "unfolded from Today" : "launched open")
        }
    }

    /// MB-1249: core's layout keeps a Channels pane as one; a channel pane with nothing named still asks what goes in it.
    func testTheLayoutKeepsAChannelsPane() {
        let pane = PanelContent(kind: .channel)
        let spec = PanelLayoutBridge.spec(pane)
        XCTAssertEqual(spec.raw, ["kind": .string("channel"), "list": .string("channels")])
        XCTAssertEqual(PanelLayoutBridge.content(spec), pane)
        XCTAssertNil(PanelLayoutBridge.content(.channel(nil)))
        XCTAssertEqual(PanelLayoutBridge.spec(.channel(7)).raw, ["kind": .string("channel"), "channel": .string("ch_7")])
    }

    /// The sidebar's button straight after unfolding can't be undone: UIKit's putting back of all three comes before
    /// the columns can be touched, so the guard is done by then (and after it, all three are yours: the test above). A
    /// hosted test can't press the button itself: SwiftUI's split has no action on `displayModeButtonItem`, and
    /// `show(.primary)` doesn't reach the `columnVisibility` binding.
    func testTheGuardIsDoneBeforeTheColumnsCanBeTouched() async throws {
        let (window, host, _) = try await unfold()
        defer { window.isHidden = true }
        var split: UISplitViewController?
        for _ in 0..<40 where split == nil {
            split = Self.split(in: host)
            if split == nil { try await Task.sleep(for: .milliseconds(25)) }
        }
        _ = try XCTUnwrap(split, "the columns")
        XCTAssertNil(window.gestureRecognizers?.first { $0 is TouchWatch.Recognizer },
                     "the guard disarmed by UIKit's putting back, before any touch can come")
    }

    /// The guard's touch: seen anywhere in the window, never taken from what's under it.
    func testATouchAnywhereDisarmsWithoutTakingIt() async throws {
        final class Count { var touches = 0 }
        let count = Count()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 300, height: 300)
        window.rootViewController = UIHostingController(rootView: TouchWatch { count.touches += 1 })
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(200))
        let watch = try XCTUnwrap(window.gestureRecognizers?.first { $0 is TouchWatch.Recognizer } as? TouchWatch.Recognizer,
                                  "on the window")
        XCTAssertFalse(watch.cancelsTouchesInView, "the touch goes on to what's under it")
        XCTAssertFalse(watch.delaysTouchesBegan)
        let tap = UITapGestureRecognizer()
        XCTAssertFalse(watch.canPrevent(tap), "it never blocks another gesture")
        XCTAssertFalse(watch.canBePrevented(by: tap), "nor is it blocked")
        watch.touchesBegan([], with: UIEvent())
        XCTAssertEqual(count.touches, 1)
    }

    /// RootView on the closed screen with a thread open, then the open screen.
    private func unfold() async throws -> (UIWindow, UIViewController, AppModel) {
        let model = AppModel(api: API(baseURL: URL(string: "https://book-\(UUID().uuidString).example")!, token: "mb_test"))
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let host = UIHostingController(rootView: AnyView(RootView().environment(model).environment(TouchTiles())))
        window.frame = CGRect(x: 0, y: 0, width: 466, height: 678)                 // closed: the phone's tabs
        host.traitOverrides.horizontalSizeClass = .compact
        host.traitOverrides.verticalSizeClass = .regular
        window.rootViewController = host
        window.makeKeyAndVisible()
        try await Task.sleep(for: .milliseconds(800))
        model.tab = .board
        model.paths[.board] = [.channel(649), .thread(649, root: 901)]
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertFalse(model.columns, "closed: the phone's tabs")
        window.frame = CGRect(x: 0, y: 0, width: 951, height: 669)                 // unfolded
        host.traitOverrides.horizontalSizeClass = .regular
        return (window, host, model)
    }

    private static func split(in vc: UIViewController) -> UISplitViewController? {
        if let s = vc as? UISplitViewController { return s }
        for child in vc.children { if let s = split(in: child) { return s } }
        return nil
    }
}
