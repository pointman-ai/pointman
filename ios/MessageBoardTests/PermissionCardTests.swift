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

    /// TYPES-28: core gives the card's machine as a ref, `{id, name}`, and the app keeps its id; Approve signs its name,
    /// which core's approve route and the node check. Signing `machine_1` had core refuse both of James's Approves.
    func testACardWhoseMachineCameAsARefSignsItsName() throws {
        defer { MachineNames.shared.forget() }      // machine_1 is mac-m4 only here
        let json = #"{"permission": {"id": "perm_29", "rule": "Bash(cargo test:*)", "list": "PERMISSION_LIST_ALLOW", "machine": {"id": "machine_1", "name": "mac-m4"}, "file": "~/.claude/settings.json", "why": "run the node's tests", "askedBy": {"id": "mem_30"}, "state": "STATE_OPEN"}, "linked": {"members": [{"id": "mem_30", "handle": "shipwright", "name": "Shipwright", "kind": "KIND_AGENT"}]}}"#
        let core = try BoardV1.decode(Components.Schemas.GetPermissionResponse.self, from: Data(json.utf8))
        let p = try XCTUnwrap(core.permission.flatMap { V1Models.permission($0, linked: Linked(core.linked)) })
        let payload = try PermissionSigning.addPayload(p, ws: "ws_1", now: Date(timeIntervalSince1970: 1760000000),
                                                       nonce: "0123456789abcdef0123456789abcdef")
        XCTAssertTrue(payload.contains(#""machine":"mac-m4""#), payload)
        XCTAssertFalse(payload.contains("machine_1"), payload)
    }

    func testOnlyMovesOn() {
        var approved = Self.request
        approved.state = "approved"
        var added = Self.request
        added.state = "added"
        XCTAssertLessThan(PermissionCard.rank(Self.request), PermissionCard.rank(approved))
        XCTAssertLessThan(PermissionCard.rank(approved), PermissionCard.rank(added))
    }

    /// Approve's (or Not now's) first send got to core and only its answer was lost: Wire sent it again after the lost
    /// connection, and the second met core's 409 ("that request isn't open any more"). As core has it now, decided as the
    /// tap asked by you: done, with no line (approved, the card follows it); by someone else, or the other way, it was
    /// decided before the tap (loupe, 1018 [14322]).
    func testA409AfterALostConnectionWithYourDecisionIsDone() async {
        func core(_ state: String, by: String?) -> BoardV1 {
            var fields: [String: Any] = ["id": "perm_12", "rule": Self.request.rule, "list": "PERMISSION_LIST_ALLOW",
                                         "machine": ["name": "mac-m4"], "file": "~/.claude/settings.json", "why": "the Mac's terminal key",
                                         "state": BoardV1.enumValue(state, "STATE_")]
            var members: [[String: Any]] = []
            if let by {
                fields["decidedBy"] = ["id": "mem_\(by.count)"]
                members.append(["id": "mem_\(by.count)", "handle": by, "name": by, "kind": "KIND_PERSON"])
            }
            let body = (try? JSONSerialization.data(withJSONObject: ["permission": fields, "linked": ["members": members]])) ?? Data()
            return BoardV1(base: URL(string: "https://perm.invalid")!, token: "t-\(UUID().uuidString)",
                           transport: StubTransport { method, path, _ in
                               XCTAssertEqual("\(method) \(path)", "GET \(Typed.path("/permissions/perm_12"))")
                               return (200, body)
                           })
        }
        let decided = "It was already decided before your tap."
        for (state, approving) in [("approved", true), ("added", true), ("failed", true), ("declined", false)] {
            let (now, line) = await PermissionCard.afterRefusal(Self.request, approving: approving, v1: core(state, by: "james"),
                                                                 ws: "ws_1", me: "james")
            XCTAssertEqual(now?.state, state)
            XCTAssertNil(line, "\(state) after \(approving ? "Approve" : "Not now"), by you: done")
        }
        var (_, line) = await PermissionCard.afterRefusal(Self.request, approving: true, v1: core("approved", by: "sam"), ws: "ws_1", me: "james")
        XCTAssertEqual(line, decided, "someone else's")
        (_, line) = await PermissionCard.afterRefusal(Self.request, approving: true, v1: core("declined", by: "james"), ws: "ws_1", me: "james")
        XCTAssertEqual(line, decided, "declined, and you tapped Approve")
        (_, line) = await PermissionCard.afterRefusal(Self.request, approving: true, v1: core("open", by: nil), ws: "ws_1", me: "james")
        XCTAssertEqual(line, "mac-m4 isn't taking permission rules right now.")
    }

    /// core's typed `Permission`, as the generated client decodes it, becomes the card's request
    func testCoreShapeMaps() throws {
        let json = #"{"permission": {"id": "perm_3", "rule": "Bash(cargo test:*)", "list": "PERMISSION_LIST_ALLOW", "machine": {"name": "nixos"}, "file": "~/.claude/settings.json", "why": "run the node's tests", "askedBy": {"id": "mem_30"}, "state": "STATE_FAILED", "decidedBy": {"id": "mem_9"}, "device": "293E-AB12", "result": "settings.json isn't valid JSON"}, "linked": {"members": [{"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON"}, {"id": "mem_30", "handle": "pm-cli", "name": "Pm-cli", "kind": "KIND_PERSON"}]}}"#
        let core = try BoardV1.decode(Components.Schemas.GetPermissionResponse.self, from: Data(json.utf8))
        let p = try XCTUnwrap(core.permission.flatMap { V1Models.permission($0, linked: Linked(core.linked)) })
        XCTAssertEqual(p.id, "perm_3")
        XCTAssertEqual(p.listName, "Allow")
        XCTAssertEqual(p.askedBy, "pm-cli")
        XCTAssertEqual(p.decidedBy, "james")
        XCTAssertTrue(p.isFailed)
        XCTAssertEqual(p.result, "settings.json isn't valid JSON")
    }
}
