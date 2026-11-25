import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Where a panel opened with no side named goes (PanelPlacement; James, channel 5179 [10027], [10042]): the
/// longer side of the panel it's opened from, else the roomiest panel's, else a shorter side, as tiling window
/// managers do.
@MainActor
final class PanelRoomTests: XCTestCase {
    private let channel = Panel(content: .channel(1))
    private let inbox = Panel(content: PanelContent(kind: .inbox))

    private func place(_ kind: PanelKind?, from: UUID, in tree: PanelNode, _ w: CGFloat, _ h: CGFloat) -> (UUID, PanelAxis) {
        let p = PanelPlacement.place(kind, from: from, in: tree, room: CGSize(width: w, height: h), gap: 6)
        return (p.panel, p.axis)
    }

    /// A wide panel takes it on its right, a tall one below.
    func testTheLongerSideOfThePanelItsOpenedFrom() {
        let one = PanelNode.leaf(channel)
        XCTAssert(place(.page, from: channel.id, in: one, 1400, 900) == (channel.id, .h))
        XCTAssert(place(.page, from: channel.id, in: one, 800, 1100) == (channel.id, .v))
    }

    /// A terminal needs its 80 columns: halving a 1000-wide channel leaves it 497, so the roomier inbox beside it
    /// takes it on its right, and the channel keeps its room.
    func testTheRoomiestPanelTakesWhatTheOneItsOpenedFromHasNoRoomFor() {
        let two = PanelNode.split(axis: .h, ratio: 1000.0 / 2400, first: .leaf(channel), second: .leaf(inbox))
        XCTAssert(place(.terminal, from: channel.id, in: two, 2406, 900) == (inbox.id, .h))
        XCTAssert(place(.inbox, from: channel.id, in: two, 2406, 900) == (channel.id, .h), "an inbox fits beside it")
    }

    /// No longer side has room: a shorter one that has, the panel it's opened from first.
    func testAShorterSideWhenNoLongerOneHasRoom() {
        let one = PanelNode.leaf(channel)
        XCTAssert(place(.terminal, from: channel.id, in: one, 1000, 900) == (channel.id, .v))
    }

    /// No room anywhere: the roomiest panel's longer side all the same. Nothing drawn yet: on the right, as before.
    func testWithNoRoomAnywhereTheRoomiestLongerSide() {
        let two = PanelNode.split(axis: .h, ratio: 0.3, first: .leaf(channel), second: .leaf(inbox))
        XCTAssert(place(.terminal, from: channel.id, in: two, 900, 300) == (inbox.id, .h))
        XCTAssert(place(.terminal, from: channel.id, in: two, 0, 0) == (channel.id, .h))
    }

    /// The iPad's "+" menu opens a tile where there's room: below a tall tile, beside a wide one.
    func testTheIPadsTilesOpenWhereThereIsRoom() throws {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "panel-placement"))
        kept.removePersistentDomain(forName: "panel-placement")
        defer { kept.removePersistentDomain(forName: "panel-placement") }
        let tiles = TouchTiles(defaults: kept, key: "tiles")
        tiles.newPane(.channel(1))
        tiles.room = CGSize(width: 800, height: 1100)
        tiles.newPane(PanelContent(kind: .inbox))
        XCTAssertEqual(tiles.tree.shape, "v50(channel,inbox)")
        tiles.room = CGSize(width: 1400, height: 800)
        tiles.newPane(PanelContent(kind: .page))
        XCTAssertEqual(tiles.tree.shape, "v50(channel,h50(inbox,page))")
    }
}
