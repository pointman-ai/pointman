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

    /// The sidebar steps aside only at accessibility text sizes with several tiles open (loupe, 7376 [7588]).
    func testTheSidebarStepsAsideOnlyWhenCrowded() {
        XCTAssertTrue(SplitView.crowded(.accessibility1, tiles: 2))
        XCTAssertFalse(SplitView.crowded(.accessibility1, tiles: 1), "one tile")
        XCTAssertFalse(SplitView.crowded(.xxxLarge, tiles: 3), "the largest text that isn't an accessibility size")
    }
}
