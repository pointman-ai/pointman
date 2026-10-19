import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a layout as core keeps it (windows, tabs, a tree of panes) and its addresses (`w1:t2:p3`).
final class PaneLayoutTests: XCTestCase {
    static let json = #"""
    {"version": 3, "windows": [{"tab": 0, "tabs": [{"title": "MB-286", "root": {"split": "h", "ratio": 0.6, "children": [
      {"pane": {"kind": "thread", "thread": "thr_4159"}},
      {"split": "v", "children": [
        {"pane": {"extension": "github", "open": "view", "target": {"item": "MB-286"}}},
        {"pane": {"kind": "terminal", "terminal": {"kind": "session", "handle": "shipwright"}}}]}]}},
      {"title": "Board", "root": {"pane": {"kind": "board", "project": "MB"}}}]},
      {"tab": 0, "tabs": [{"root": {"pane": {"kind": "hologram", "future": true}}}]}]}
    """#

    func layout() throws -> PaneLayout { try JSONDecoder().decode(PaneLayout.self, from: Data(Self.json.utf8)) }

    func testDecodesAndKeepsWhatItDoesntKnow() throws {
        let l = try layout()
        XCTAssertEqual(l.version, 3)
        XCTAssertEqual(l.windows.count, 2)
        let panes = l.windows[0].tabs[0].root.panes
        XCTAssertEqual(panes.map(\.kind), ["thread", "extension", "terminal"])
        XCTAssertEqual(panes[1].request()?.ext, "github")
        XCTAssertEqual(panes[1].request()?.target, .object(["item": .string("MB-286")]))
        XCTAssertNil(panes[0].request(), "a thread is core's own, not a node's")
        let again = try JSONDecoder().decode(PaneLayout.self, from: try JSONEncoder().encode(l))
        XCTAssertEqual(again, l, "a kind this app doesn't know survives a save")
        XCTAssertEqual(again.windows[1].tabs[0].root.panes[0].raw["future"], .bool(true))
    }

    /// Inbox, Needs you, Machines and Telemetry are the one Inbox panel, its `list` in the layout (James, thread 5179
    /// [12954]), both ways; a list this app doesn't know reads as the inbox and goes back to core as it came.
    func testAnInboxPanelSaysTheListItShows() throws {
        for list in PanelList.allCases {
            let c = PanelContent.list(list)
            let spec = PanelLayoutBridge.spec(c)
            XCTAssertEqual(spec.raw, list == .inbox ? ["kind": .string("inbox")] : ["kind": .string("inbox"), "list": .string(list.rawValue)])
            XCTAssertEqual(PanelLayoutBridge.content(spec), c, list.rawValue)
            XCTAssertEqual(c.shownList, list)
            XCTAssertEqual(c.label, list.title)
            XCTAssertEqual(c.symbol, list.symbol)
        }
        XCTAssertEqual(PanelContent(kind: .inbox), .list(.inbox))
        XCTAssertEqual(PanelContent.list(.usage).label, "Telemetry")
        XCTAssertEqual(PanelContent(kind: .extensions).label, "Extensions")
        XCTAssertNil(PanelContent(kind: .thread).shownList)
        let later = PaneLayout.Spec(["kind": .string("inbox"), "list": .string("calendar")])
        let read = try XCTUnwrap(PanelLayoutBridge.content(later))
        XCTAssertEqual(read.shownList, .inbox)
        XCTAssertEqual(PanelLayoutBridge.spec(read).raw, later.raw)
        // as the device keeps its panels (Panels.key), and a list from a later app as the inbox
        let saved = try JSONEncoder().encode(PanelContent.list(.machines))
        XCTAssertEqual(try JSONDecoder().decode(PanelContent.self, from: saved), .list(.machines))
        let laterSaved = Data(#"{"kind": "inbox", "list": "calendar"}"#.utf8)
        XCTAssertEqual(try JSONDecoder().decode(PanelContent.self, from: laterSaved).shownList, .inbox)
    }

    /// The device whose panes these are (James, thread 7235 [7331]): read, never sent back, as core works
    /// it out from the token.
    func testCarriesItsDeviceButNeverSendsIt() throws {
        let json = #"{"version": 2, "windows": [], "device": {"id": "dev_7", "name": "James's iPhone", "shares": false}}"#
        let l = try JSONDecoder().decode(PaneLayout.self, from: Data(json.utf8))
        XCTAssertEqual(l.device, PaneLayout.Device(id: "dev_7", name: "James's iPhone", shares: false))
        let sent = try JSONSerialization.jsonObject(with: JSONEncoder().encode(l)) as? [String: Any]
        XCTAssertNil(sent?["device"])
        XCTAssertNil(try JSONDecoder().decode(PaneLayout.self, from: Data(#"{"version": 1}"#.utf8)).device, "a token with no device")
    }

    func testAddresses() throws {
        XCTAssertEqual(PaneAddress("w1:t2:p3"), PaneAddress(window: 1, tab: 2, pane: 3))
        XCTAssertEqual(PaneAddress("t2:p3"), PaneAddress(tab: 2, pane: 3))
        XCTAssertEqual(PaneAddress("P3"), PaneAddress(pane: 3))
        XCTAssertEqual(PaneAddress("w2:p1")?.description, "w2:p1")
        for bad in ["", "w1", "p0", "p3:w1", "t1:t2:p1", "x1:p1", "w1:t2:"] { XCTAssertNil(PaneAddress(bad), bad) }

        let l = try layout()
        XCTAssertTrue(try XCTUnwrap(l.resolve(PaneAddress(pane: 3))) == (0, 0, 2), "the front window's current tab")
        XCTAssertTrue(try XCTUnwrap(l.resolve(PaneAddress(tab: 2, pane: 1))) == (0, 1, 0))
        XCTAssertTrue(try XCTUnwrap(l.resolve(PaneAddress(window: 2, pane: 1))) == (1, 0, 0))
        XCTAssertNil(l.resolve(PaneAddress(pane: 4)))
        XCTAssertNil(l.resolve(PaneAddress(window: 3, pane: 1)))
        XCTAssertEqual(PaneLayout.address(window: 0, tab: 1, pane: 0).description, "w1:t2:p1")
    }

    /// A window with no tabs has one, as a layout with no windows has one: core takes `"tabs": []`, and the
    /// tab in front was tabs[-1] on every device (iobugs, thread 7376).
    func testAWindowWithNoTabsHasOne() throws {
        let l = try JSONDecoder().decode(PaneLayout.self, from: Data(#"{"version": 1, "windows": [{"tabs": [], "tab": 0}]}"#.utf8))
        XCTAssertEqual(l.windows[0].tabs.count, 1)
        XCTAssertEqual(l.front, PaneLayout.Tab())
    }
}
