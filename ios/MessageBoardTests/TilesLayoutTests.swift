import SwiftUI
import XCTest
@testable import MessageBoard

/// The iPad's tiles (Views/Tiles/TilesView.swift) at any size the column is given.
@MainActor
final class TilesLayoutTests: XCTestCase {
    /// Several tiles in a column smaller than their gaps (as on a first layout pass) draw: insetting the
    /// room by the gap made it CGRect.null, whose origin is infinite, and the tiles' offset and clip took
    /// it, so CALayer threw "position contains NaN" and the app crashed at launch (iobugs, channel 7376).
    func testTilesDrawInARoomSmallerThanTheirGaps() async throws {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "tiles-layout"))
        kept.removePersistentDomain(forName: "tiles-layout")
        defer { kept.removePersistentDomain(forName: "tiles-layout") }
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.split(.h, content: PanelContent(kind: .inbox))
        XCTAssertEqual(tiles.count, 2)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 400, height: 400)
        window.rootViewController = UIHostingController(rootView: TilesView().frame(width: 10, height: 10)
            .environment(AppModel()).environment(tiles))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .seconds(1))
        window.layoutIfNeeded()
        for size in [CGSize.zero, CGSize(width: 10, height: 10), CGSize(width: 15, height: 900)] {
            let room = TilesView.room(size, multi: true)
            XCTAssertTrue(room.origin.x.isFinite && room.origin.y.isFinite, "\(size): \(room)")
            XCTAssertGreaterThanOrEqual(room.width, 0)
            XCTAssertGreaterThanOrEqual(room.height, 0)
        }
    }

    /// A panel's ⋯ menu opens what its strip names besides the panel (MB-660): a terminal's agent and machine, who opened
    /// a pane and its extension, each once. A list names nothing.
    func testAPanelsMenuOpensWhatItsStripNames() {
        let model = AppModel()
        // a layout from before TYPES-20 names a terminal's agent by handle: one the workspace has still links
        Directory.shared.learn(members: [Member(id: 4, handle: "scene", name: "Scene", kind: "agent", description: nil, lastSeen: nil,
                                                wake: true)])
        let terminal = PaneLayout.Spec(["kind": .string("terminal"),
                                        "terminal": .object(["kind": .string("session"), "machine": .string("studio"),
                                                             "handle": .string("scene")]),
                                        "opened_by": .string("scene")])
        XCTAssertEqual(TileTitles.refs(PanelContent(kind: .terminal, pane: terminal), model: model).map(\.url.absoluteString),
                       ["pointman://member/scene", "pointman://machine/studio"])
        let pane = PaneLayout.Spec(["extension": .string("rota"), "open": .string("accounts"), "opened_by": .string("rotabot")])
        XCTAssertEqual(TileTitles.refs(PanelContent(kind: .pane, pane: pane), model: model).map(\.url.absoluteString),
                       ["pointman://member/rotabot", "pointman://extension/rota"])
        XCTAssertEqual(TileTitles.refs(PanelContent(kind: .inbox), model: model), [])
        XCTAssertEqual(TileTitles.refs(nil, model: model), [])
    }

    /// One column at compact width or accessibility text sizes; the three columns otherwise (GTM-27).
    func testOneColumnAtCompactWidthOrAccessibilitySizes() {
        XCTAssertFalse(MainTabs.usesStack(sizeClass: .regular, typeSize: .large))
        XCTAssertFalse(MainTabs.usesStack(sizeClass: .regular, typeSize: .xxxLarge), "the largest that isn't an accessibility size")
        XCTAssertTrue(MainTabs.usesStack(sizeClass: .regular, typeSize: .accessibility1))
        XCTAssertTrue(MainTabs.usesStack(sizeClass: .regular, typeSize: .accessibility5))
        XCTAssertTrue(MainTabs.usesStack(sizeClass: .compact, typeSize: .large))
        XCTAssertTrue(MainTabs.usesStack(sizeClass: .compact, typeSize: .accessibility3))
        XCTAssertTrue(MainTabs.usesStack(sizeClass: nil, typeSize: .large), "no size class yet: not the columns")
        // iPhone Duo's inner screen is regular both ways: the columns; an iPhone sideways keeps its tabs (MB-1143)
        XCTAssertTrue(MainTabs.wantsColumns(pad: false, sizeClass: .regular, heightClass: .regular, typeSize: .large))
        XCTAssertFalse(MainTabs.wantsColumns(pad: false, sizeClass: .regular, heightClass: .compact, typeSize: .large))
        XCTAssertFalse(MainTabs.wantsColumns(pad: false, sizeClass: .compact, heightClass: .regular, typeSize: .large))
        XCTAssertTrue(MainTabs.wantsColumns(pad: true, sizeClass: .regular, heightClass: .compact, typeSize: .large))
        XCTAssertFalse(MainTabs.wantsColumns(pad: false, sizeClass: .regular, heightClass: .regular, typeSize: .accessibility2))
        // the open book: half each under 1100 pt, the iPad's three columns above
        XCTAssertTrue(SplitView.book(width: 951))
        XCTAssertFalse(SplitView.book(width: 1194))
        XCTAssertEqual(SplitView.listWidth(width: 887), 443.5)
        XCTAssertEqual(SplitView.listWidth(width: 1194), SplitView.list)
    }
}
