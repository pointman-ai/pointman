import XCTest
@testable import Message_Board

/// MB-342/345: a layout from core moves the tiles, keeping panels it matches, and one made by
/// someone else can be undone.
@MainActor
final class LayoutSyncTests: XCTestCase {
    func testFollowingCoreKeepsPanelsAndOffersUndo() {
        let panels = Panels()
        let model = AppModel()
        model.me = Member(id: 1, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let sync = LayoutSync(panels: panels, model: model)
        let start = Panel(content: .thread(4159))
        panels.adopt(.leaf(start))                                  // whatever an earlier test left
        let thread = start.id
        var l = PaneLayout(version: 4, updatedBy: "cairn")
        l.front.root = .split(axis: .h, ratio: 0.5, children: [
            .pane(.thread("thr_4159")),
            .pane(.ext("linear", open: "board", target: .object(["team": .string("ALA")])))])
        sync.follow(l)
        XCTAssertEqual(panels.tree.count, 2)
        XCTAssertEqual(panels.tree.leaves[0].id, thread, "the open thread kept its panel")
        XCTAssertEqual(panels.focused, thread)
        XCTAssertEqual(sync.arranged?.by, "cairn")
        sync.undo()
        XCTAssertEqual(panels.tree.count, 1)
        XCTAssertEqual(panels.tree.leaves[0].id, thread)
        XCTAssertNil(sync.arranged)
    }

    func testYourOwnChangeIsntSomeoneElses() {
        let panels = Panels()
        panels.adopt(.leaf(Panel(content: .thread(1))))
        let model = AppModel()
        let sync = LayoutSync(panels: panels, model: model)
        var l = PaneLayout(version: 9, updatedBy: "james")
        l.front.root = .split(axis: .h, ratio: 0.5, children: [.pane(.thread("thr_1")), .pane(PaneLayout.Spec(["kind": .string("inbox")]))])
        sync.follow(l)                                            // before `me` loads: no "arranged", whoever it was
        XCTAssertEqual(panels.tree.count, 2)
        XCTAssertNil(sync.arranged)
        model.me = Member(id: 1, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        l.version = 10
        l.front.root = .pane(.thread("thr_1"))
        sync.follow(l)
        XCTAssertNil(sync.arranged, "your own change from another app")
    }

    /// Which thread you're reading stays per device: your other device picking another thread doesn't
    /// move this one, but its new panes do, and so does an agent picking one.
    func testAnotherDevicesThreadPickStaysThere() {
        let panels = Panels()
        let start = Panel(content: .thread(1))
        panels.adopt(.split(axis: .h, ratio: 0.5, first: .leaf(start), second: .leaf(Panel(content: PanelContent(kind: .inbox)))))
        let model = AppModel()
        model.me = Member(id: 1, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let sync = LayoutSync(panels: panels, model: model)
        var l = PaneLayout(version: 3, updatedBy: "james")
        l.front.root = .split(axis: .h, ratio: 0.5, children: [.pane(.thread("thr_2")), .pane(PaneLayout.Spec(["kind": .string("inbox")]))])
        sync.follow(l)
        XCTAssertEqual(panels.tree.leaves[0].content?.thread, 1, "the Mac picking thread 2 leaves the iPad on 1")
        l.version = 4
        l.updatedBy = "cairn"
        sync.follow(l)
        XCTAssertEqual(panels.tree.leaves[0].content?.thread, 2, "an agent opening a thread for you does move it")
        l.version = 5
        l.updatedBy = "james"
        l.front.root = .split(axis: .h, ratio: 0.5, children: [.pane(.thread("thr_3")), .pane(.thread("thr_4"))])
        sync.follow(l)
        XCTAssertEqual(panels.tree.leaves.map { $0.content?.kind }, [.thread, .thread], "a new pane from your other device comes")
    }
}
