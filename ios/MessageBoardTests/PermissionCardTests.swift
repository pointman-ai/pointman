import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// MB-336: what Approve signs is exactly permissions.md's payload, and the card only moves on.
final class PermissionCardTests: XCTestCase {
    static let request = PermissionRequest(id: "perm_12", rule: "Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)",
                                           list: "permissions.allow", machine: "mac-m4", file: "~/.claude/settings.json",
                                           why: "the Mac's terminal key", askedBy: "loupe", state: "open")

    func testPayloadIsTheDocsOwn() throws {
        let payload = try PermissionSigning.addPayload(Self.request, ws: "ws_1", now: Date(timeIntervalSince1970: 1760000000),
                                                       nonce: "0123456789abcdef0123456789abcdef")
        // sorted keys, no spaces, slashes as they are: the node checks these fields against the job's
        XCTAssertEqual(payload, #"{"file":"~/.claude/settings.json","list":"permissions.allow","machine":"mac-m4","nonce":"0123456789abcdef0123456789abcdef","op":"permission.add","request":"perm_12","rule":"Edit(//**/ios/MessageBoard/Support/DeviceKey.swift)","ts":1760000000,"ws":"ws_1"}"#)
        XCTAssertNotNil(SignedPayload.nonce().wholeMatch(of: /[0-9a-f]{32}/))
    }

    func testOnlyMovesOn() {
        var approved = Self.request
        approved.state = "approved"
        var added = Self.request
        added.state = "added"
        XCTAssertLessThan(PermissionCard.rank(Self.request), PermissionCard.rank(approved))
        XCTAssertLessThan(PermissionCard.rank(approved), PermissionCard.rank(added))
    }

    /// core's `Permission`, as the generated client decodes it, becomes the card's request
    func testCoreShapeMaps() throws {
        let json = #"{"id":"perm_3","rule":"Bash(cargo test:*)","list":"permissions.allow","machine":"nixos","file":"~/.claude/settings.json","why":"run the node's tests","asked_by":"pm-cli","state":"failed","decided_by":"james","device":"293E-AB12","result":"settings.json isn't valid JSON"}"#
        let core = try JSONDecoder().decode(BoardV1.Permission.self, from: Data(json.utf8))
        let p = V1Models.permission(core)
        XCTAssertEqual(p.id, "perm_3")
        XCTAssertEqual(p.listName, "Allow")
        XCTAssertEqual(p.askedBy, "pm-cli")
        XCTAssertEqual(p.decidedBy, "james")
        XCTAssertTrue(p.isFailed)
        XCTAssertEqual(p.result, "settings.json isn't valid JSON")
    }
}
