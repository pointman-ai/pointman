import XCTest
import SwiftUI
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// A spawn's folder card (James, 1018 [6064]; core 700cca0): what Allow signs is exactly core's check, the
/// countdown, core's shape as the generated client decodes it, and the card only moving on.
final class FolderCardTests: XCTestCase {
    static let card = SpawnFolderCard(id: "fold_3", machine: "nixos", folder: "~/Documents/sheepbench", agent: "synth-nixos",
                                      askedBy: "james", state: "open", deadline: 1_760_000_180, instead: "~/agents/synth-nixos")

    func testAllowSignsCoresFields() throws {
        let payload = try FolderSigning.allowPayload(Self.card, ws: "ws_1", now: Date(timeIntervalSince1970: 1_760_000_000),
                                                     nonce: "0123456789abcdef0123456789abcdef")
        // sorted keys, no spaces, slashes as they are: op, request, machine and folder as core checks them
        XCTAssertEqual(payload, #"{"folder":"~/Documents/sheepbench","machine":"nixos","nonce":"0123456789abcdef0123456789abcdef","op":"folder.allow","request":"fold_3","ts":1760000000,"ws":"ws_1"}"#)
    }

    func testTheCountdown() {
        XCTAssertEqual(FolderSigning.left(until: 1_760_000_180, now: Date(timeIntervalSince1970: 1_760_000_000)), "3:00")
        XCTAssertEqual(FolderSigning.left(until: 1_760_000_180, now: Date(timeIntervalSince1970: 1_760_000_121)), "0:59")
        XCTAssertNil(FolderSigning.left(until: 1_760_000_180, now: Date(timeIntervalSince1970: 1_760_000_180)), "past it")
        XCTAssertNil(FolderSigning.left(until: nil))
    }

    func testCoreShapeMapsAndTheCardOnlyMovesOn() throws {
        let json = #"{"id":"fold_7","machine":"nixos","folder":"~/Documents/sheepbench","agent":"synth-nixos","asked_by":"james","state":"expired","deadline":"2026-10-09T10:03:00Z","instead":"~/agents/synth-nixos","result":"no answer in 3 minutes"}"#
        let core = try JSONDecoder().decode(Components.Schemas.SpawnFolder.self, from: Data(json.utf8))
        let f = V1Models.folder(core)
        XCTAssertEqual(f.id, "fold_7")
        XCTAssertEqual(f.askedBy, "james")
        XCTAssertTrue(f.wentInstead)
        XCTAssertFalse(f.isOpen)
        XCTAssertEqual(f.deadline, BoardV1.seconds("2026-10-09T10:03:00Z"))
        var approved = Self.card
        approved.state = "approved"
        var added = Self.card
        added.state = "added"
        XCTAssertLessThan(FolderCard.rank(Self.card), FolderCard.rank(approved))
        XCTAssertLessThan(FolderCard.rank(approved), FolderCard.rank(added))
        XCTAssertTrue(approved.isAdding)
    }
}
