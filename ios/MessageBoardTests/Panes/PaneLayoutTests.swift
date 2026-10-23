import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a layout as core keeps it (windows, tabs, a tree of panes; GetPaneLayout) and its addresses
/// (`w1:t2:p3`).
final class PaneLayoutTests: XCTestCase {
    static let json = #"""
    {"layout": {"version": 3, "windows": [{"tabs": [{"title": "MB-286", "root": {"split": {"axis": "AXIS_H", "ratio": 0.6, "children": [
      {"pane": {"kind": "thread", "thread": "thr_4159"}},
      {"split": {"axis": "AXIS_V", "children": [
        {"pane": {"extension": "github", "open": "view", "target": {"item": "MB-286"}}},
        {"pane": {"kind": "terminal", "terminal": {"kind": "session", "handle": "shipwright"}}}]}}]}}},
      {"title": "Board", "root": {"pane": {"kind": "board", "project": "MB"}}}]},
      {"tabs": [{"root": {"pane": {"kind": "hologram", "future": true}}}]}]}}
    """#

    /// GetPaneLayout's answer as the app keeps it.
    static func read(_ json: String) throws -> PaneLayout {
        let got = try BoardV1.protoDecoder.decode(Components.Schemas.GetPaneLayoutResponse.self, from: Data(json.utf8))
        return PaneLayout(got.layout ?? .init(windows: []), linked: Linked(got.linked))
    }

    func layout() throws -> PaneLayout { try Self.read(Self.json) }

    /// What UpdatePaneLayout sends for it, read back as GetPaneLayout would answer it.
    static func saved(_ l: PaneLayout) throws -> (layout: PaneLayout, body: [String: Any]) {
        let request = Components.Schemas.UpdatePaneLayoutRequest(version: Int32(l.version), windows: try l.typedWindows())
        let body = try JSONSerialization.jsonObject(with: BoardV1.protoEncoder.encode(request)) as? [String: Any] ?? [:]
        return (PaneLayout(.init(version: request.version, windows: request.windows), linked: .none), body)
    }

    func testDecodesAndKeepsWhatItDoesntKnow() throws {
        let l = try layout()
        XCTAssertEqual(l.version, 3)
        XCTAssertEqual(l.windows.count, 2)
        let panes = l.windows[0].tabs[0].root.panes
        XCTAssertEqual(panes.map(\.kind), ["thread", "extension", "terminal"])
        XCTAssertEqual(panes[1].request()?.ext, "github")
        XCTAssertEqual(panes[1].request()?.target, .object(["item": .string("MB-286")]))
        XCTAssertNil(panes[0].request(), "a thread is core's own, not a node's")
        let (again, body) = try Self.saved(l)
        XCTAssertEqual(again, l, "a kind this app doesn't know survives a save")
        let root = ((body["windows"] as? [[String: Any]])?.first?["tabs"] as? [[String: Any]])?.first?["root"] as? [String: Any]
        XCTAssertEqual((root?["split"] as? [String: Any])?["axis"] as? String, "AXIS_H")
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
        let json = #"{"layout": {"version": 2, "device": {"id": {"value": "dev_7"}, "name": "James's iPhone"}}}"#
        let l = try Self.read(json)
        XCTAssertEqual(l.device, PaneLayout.Device(id: "dev_7", name: "James's iPhone", shares: false), "left out: doesn't share")
        XCTAssertEqual(l.windows, [PaneLayout.Window()], "none: one empty window")
        XCTAssertNil(try Self.saved(l).body["device"])
        XCTAssertNil(try Self.read(#"{"layout": {"version": 1}}"#).device, "a token with no device")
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
        let l = try Self.read(#"{"layout": {"version": 1, "windows": [{"tabs": []}]}}"#)
        XCTAssertEqual(l.windows[0].tabs.count, 1)
        XCTAssertEqual(l.front, PaneLayout.Tab())
    }
}
