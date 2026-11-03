import SwiftUI
import XCTest
@testable import MessageBoard

/// The iPad's tiles (Views/Tiles/TilesView.swift) at any size the column is given.
@MainActor
final class TilesLayoutTests: XCTestCase {
    /// Several tiles in a column smaller than their gaps (as on a first layout pass) draw: insetting the
    /// room by the gap made it CGRect.null, whose origin is infinite, and the tiles' offset and clip took
    /// it, so CALayer threw "position contains NaN" and the app crashed at launch (iobugs, thread 7376).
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
    }

    /// The sidebar steps aside only at accessibility text sizes with several tiles open (loupe, 7376 [7588]).
    func testTheSidebarStepsAsideOnlyWhenCrowded() {
        XCTAssertTrue(SplitView.crowded(.accessibility1, tiles: 2))
        XCTAssertFalse(SplitView.crowded(.accessibility1, tiles: 1), "one tile")
        XCTAssertFalse(SplitView.crowded(.xxxLarge, tiles: 3), "the largest text that isn't an accessibility size")
    }

    /// At accessibility text sizes the tiles fit only while each is 200 pt or more; else the iPad pages them as
    /// the iPhone does (loupe, 7376 [7660]). Upright, a 13-inch iPad's tiles get about 672 pt; on its side, 1016.
    func testTilesFitOnlyWhereEachIsWideEnoughForLargeText() {
        func row(_ n: Int) -> PanelNode {          // n tiles side by side, evenly
            n == 1 ? .leaf(Panel()) : .split(axis: .h, ratio: 1 / Double(n), first: .leaf(Panel()), second: row(n - 1))
        }
        XCTAssertFalse(TilesView.fit(row(4), width: 672, typeSize: .accessibility3), "four upright: one at a time")
        XCTAssertTrue(TilesView.fit(row(2), width: 1016, typeSize: .accessibility3), "two on its side: tiles")
        XCTAssertTrue(TilesView.fit(row(2), width: 672, typeSize: .accessibility3), "two upright: tiles")
        XCTAssertTrue(TilesView.fit(row(4), width: 672, typeSize: .large), "smaller text: tiles however narrow")
        XCTAssertTrue(TilesView.fit(row(1), width: 300, typeSize: .accessibility5), "one is never paged")
    }
}
