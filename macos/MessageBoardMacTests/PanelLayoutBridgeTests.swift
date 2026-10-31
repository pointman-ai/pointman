import XCTest
@testable import Message_Board

/// MB-342: the Mac's tiles go to core as a layout and come back as the same tiles, keeping the panels
/// they can match so an open terminal or thread stays open.
final class PanelLayoutBridgeTests: XCTestCase {
    func tiles() -> PanelNode {
        .split(axis: .h, ratio: 0.6,
               first: .leaf(Panel(content: .thread(4159))),
               second: .split(axis: .v, ratio: 0.5,
                              first: .leaf(Panel(content: PanelContent(kind: .page, url: "https://github.com/pointman-ai/pointman/pull/42"))),
                              second: .leaf(Panel(content: PanelContent(kind: .terminal, session: "s1")))))
    }

    func testRoundTripKeepsPanels() {
        let old = tiles()
        let shell = TerminalTarget.session("shipwright", on: "mac-m4")
        let node = PanelLayoutBridge.node(old) { $0 == "s1" ? shell : nil }
        XCTAssertEqual(node.panes.map(\.kind), ["thread", "page", "terminal"])
        XCTAssertEqual(node.panes[0].raw["thread"], .string("thr_4159"))
        if case .object(let t)? = node.panes[2].raw["terminal"] {
            XCTAssertEqual(t["agent"]?.object?["name"], .string("shipwright"), "the agent as a ref, its id once a member has it")
            XCTAssertEqual(t["machine"], .string("mac-m4"))
        } else { XCTFail("terminal") }
        let back = PanelLayoutBridge.tree(node, reusing: old) { $0 == "s1" ? shell : nil }
        XCTAssertEqual(back, old, "same panels, same ids: nothing redrawn")
    }

    func testAMoveKeepsIdsAndNewPanesAreNew() {
        let old = tiles()
        let ids = old.leaves.map(\.id)
        // an agent swapped the thread to the right and added an extension's pane
        let moved: PaneLayout.Node = .split(axis: .h, ratio: 0.4, children: [
            .pane(PanelLayoutBridge.spec(old.leaves[1].content)),
            .pane(.thread("thr_4159")),
            .pane(.ext("linear", open: "board", target: .object(["team": .string("ALA")])))])
        let back = PanelLayoutBridge.tree(moved, reusing: old)
        XCTAssertEqual(back.leaves.map(\.id).prefix(2), [ids[1], ids[0]])
        XCTAssertEqual(back.leaves[2].content?.kind, .pane)
        XCTAssertEqual(back.leaves[2].content?.pane?.request()?.ext, "linear")
        XCTAssertFalse(ids.contains(back.leaves[2].id))
        if case .split(_, let ratio, _, .split(_, let inner, _, _)) = back {
            XCTAssertEqual(ratio, 0.4, accuracy: 0.001)
            XCTAssertEqual(inner, 0.5, accuracy: 0.001)
        } else { XCTFail("three across become nested halves") }
    }

    func testEveryKindHasACoreShape() {
        let kinds: [PanelContent] = [
            PanelContent(kind: .inbox), PanelContent(kind: .file, asset: 1392, version: 2, title: "a.png"),
            PanelContent(kind: .artifact, asset: 7), PanelContent(kind: .page, thread: 12, url: "https://spacesheep.dev/x"),
            PanelContent(kind: .accounts, source: "rota/accounts@mac-m4"), PanelContent(kind: .extensions),
            PanelContent(kind: .extensions, listing: "pointman-ai/cam")]
        for c in kinds {
            let s = PanelLayoutBridge.spec(c)
            XCTAssertEqual(PanelLayoutBridge.content(s), c, "\(c.kind)")
        }
        XCTAssertEqual(PanelLayoutBridge.spec(PanelContent(kind: .file, asset: 1392)).raw["asset"], .string("asset_1392"))
        XCTAssertNil(PanelLayoutBridge.content(.thread(nil)), "a panel asking what goes in it")
    }

    func testAnAgentsThreadPaneSaysWhoOpenedIt() {
        let s = PaneLayout.Spec(["kind": .string("thread"), "thread": .string("thr_12"), "opened_by": .string("cairn")])
        let c = PanelLayoutBridge.content(s)
        XCTAssertEqual(c?.thread, 12)
        XCTAssertEqual(c?.pane?.raw["opened_by"], .string("cairn"))
        XCTAssertEqual(PanelLayoutBridge.spec(c), s, "it goes back to core as it came")
        var moved = c
        moved?.thread = 13
        XCTAssertEqual(PanelLayoutBridge.spec(moved), .thread("thr_13"), "another thread picked there is yours")
        XCTAssertEqual(PanelLayoutBridge.content(.thread("thr_5"))?.pane, nil)
    }

    /// An agent's page, accounts or terminal reads back as the same panel, so it isn't opened
    /// again on every layout.updated (shipwright, 5179 [5451]).
    func testWhatCoreAddsKeepsThePanel() {
        let page = PaneLayout.Spec(["kind": .string("page"), "url": .string("https://github.com/a/b/pull/1"), "opened_by": .string("cairn")])
        let c = PanelLayoutBridge.content(page)
        XCTAssertEqual(c?.kind, .page)
        XCTAssertEqual(PanelLayoutBridge.spec(c), page, "back to core as it came")
        let old: PanelNode = .leaf(Panel(content: c))
        XCTAssertEqual(PanelLayoutBridge.tree(.pane(page), reusing: old).leaves[0].id, old.leaves[0].id, "matched: not opened again")

        let shell = TerminalTarget.shell(on: "mac-m4", in: nil)
        var t = PanelLayoutBridge.terminalSpec(shell)
        t.raw["opened_by"] = .string("cairn")
        var panel = PanelLayoutBridge.content(t)
        panel?.session = "s1"
        XCTAssertEqual(PanelLayoutBridge.spec(panel) { $0 == "s1" ? shell : nil }, t, "an open terminal keeps who opened it")

        let acct = PaneLayout.Spec(["extension": .string("rota"), "open": .string("accounts"), "target": .object([:]),
                                    "opened_by": .string("cairn")])
        XCTAssertEqual(PanelLayoutBridge.spec(PanelLayoutBridge.content(acct)), acct)
    }

    /// github's view pane is gone (James, Github thread 8446): one core's layout still has opens its link as a
    /// page, and goes back to core as that page.
    func testAGitHubPaneInCoresLayoutIsItsPage() {
        let link = "https://github.com/a/b/pull/1"
        let gh = PaneLayout.Spec(["extension": .string("github"), "open": .string("view"),
                                  "target": .object(["url": .string(link)]), "opened_by": .string("cairn")])
        let c = PanelLayoutBridge.content(gh)
        XCTAssertEqual(c?.kind, .page)
        XCTAssertEqual(c?.url, link)
        XCTAssertEqual(c?.pane?.raw["opened_by"], .string("cairn"), "who opened it still shows")
        XCTAssertEqual(PanelLayoutBridge.spec(c), PaneLayout.Spec(["kind": .string("page"), "url": .string(link)]))
        let tree = PanelLayoutBridge.tree(.split(axis: .h, ratio: 0.5, children: [.pane(.thread("thr_4")), .pane(gh)]))
        XCTAssertEqual(tree.leaves.map(\.content?.kind), [.thread, .page])
        XCTAssertEqual(PanelLayoutBridge.node(tree).panes.map(\.kind), ["thread", "page"])
    }
}
