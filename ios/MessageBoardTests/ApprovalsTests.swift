import CryptoKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import UserNotifications
import XCTest
@testable import MessageBoard

/// Approvals (thread 10562 [11205], [11221]): the card's hash and the signed payload are core's, byte for byte (the
/// vector core's test checks too, tests/fixtures/approval_vector.json); an expired card, or one whose hash isn't the
/// card's, is never signed; a member who isn't an owner never has one; Approve asks the owner's check, signs with
/// this device's key and posts it; Deny asks nothing. The key is in memory here, never the Keychain.
@MainActor
final class ApprovalsTests: XCTestCase {
    /// core's fixture, as both sides check it
    enum Vector {
        static let canonical = #"{"command":"pm import-mcp --from ~/.claude.json --name “café”","expires_at":"2026-10-15T07:30:00.000Z","limit":12,"machine":"mac-m4","routes":[{"method":"POST","path":"/v1/workspaces/ws_1/secrets"},{"method":"PUT","path":"/v1/workspaces/ws_1/secrets/*/seals"},{"method":"PUT","path":"/v1/workspaces/ws_1/extensions/*"}]}"#
        static let sha = "6df00dc52d05c5071bc892e0d386e9e3bb6e72d4165ef303b8be2ab0cb4984b0"
        static let payload = #"{"id":"apr_12","machine":"mac-m4","nonce":"00112233445566778899aabbccddeeff","op":"approval","request_sha256":"6df00dc52d05c5071bc892e0d386e9e3bb6e72d4165ef303b8be2ab0cb4984b0","ts":1792049100,"ws":"ws_1"}"#
        static let key = Data((1...32).map { UInt8($0) })
        static let publicKey = "BFFcPW6545a5BNP+yn9U/c0MwemXvzddylFa0KbDtANfRTa+OlDzGPv5pUdZAqIhUCvvDVfgjFOyzApW8X2fk1Q="
        static let device = "4269-8894-31E3-1319"
        static let signature = "pXzQ+DoLUnlkPUnrsVSG71uVm4vQHHQS71s/HU9cH2qtcbUvTEkcjkfLOEeDRTJlaGjHndbFAbaqUO9Q6PaPMQ=="
    }

    nonisolated static func approval(id: String = "apr_12", state: String = "pending", expires: String = "2026-10-15T07:30:00.000Z",
                         sha: String = Vector.sha, command: String = "pm import-mcp --from ~/.claude.json --name “café”",
                         calls: [Approval.Call] = [], created: String = "2026-10-15T07:20:00.000Z") -> Approval {
        Approval(id: id, person: "james", machine: "mac-m4", askedBy: "mac-m4", command: command,
                 summary: "Import 6 MCP servers and 3 secrets from mac-m4's ~/.claude.json",
                 routes: [.init(method: "POST", path: "/v1/workspaces/ws_1/secrets"),
                          .init(method: "PUT", path: "/v1/workspaces/ws_1/secrets/*/seals"),
                          .init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/*")],
                 limit: 12, requestSHA256: sha, state: state, createdAt: created, expiresAt: expires, calls: calls)
    }

    /// an expiry this far from now, as core serves it
    nonisolated static func expiry(_ seconds: TimeInterval) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: Date(timeIntervalSinceNow: seconds))
    }

    override func tearDown() async throws {
        AppModel.approvalCheck = { try await OwnerCheck.ask($0) }
        AppModel.approvalKey = { try DeviceKey.key() }
        try await super.tearDown()
    }

    // MARK: what's signed

    /// The card's canonical JSON and hash are core's fixture's, and so is the payload Approve signs.
    func testCardAndPayloadAreCoresVector() throws {
        let a = Self.approval()
        XCTAssertEqual(a.card.text, Vector.canonical)
        XCTAssertEqual(a.cardSHA256, Vector.sha)
        XCTAssertTrue(a.matchesCard)
        let payload = try ApprovalSigning.payload(a, ws: "ws_1", now: Date(timeIntervalSince1970: 1792049100),
                                                  nonce: "00112233445566778899aabbccddeeff")
        XCTAssertEqual(payload, Vector.payload)
    }

    /// Signed with the vector's key (in memory): its fingerprint, a signature over "pointman-sig-v1\n" + the payload
    /// that the public key checks, and the fixture's own signature checks the same way.
    func testSignatureIsTheDevicesOwn() throws {
        let key = try P256.Signing.PrivateKey(rawRepresentation: Vector.key)
        XCTAssertEqual(key.publicKey.x963Representation.base64EncodedString(), Vector.publicKey)
        let signed = try ApprovalSigning.sign(Vector.payload, with: key)
        XCTAssertEqual(signed.device, Vector.device)
        XCTAssertEqual(signed.payload, Vector.payload)
        let message = Data(("pointman-sig-v1\n" + Vector.payload).utf8)
        let ours = try P256.Signing.ECDSASignature(rawRepresentation: try XCTUnwrap(Data(base64Encoded: signed.signature)))
        XCTAssertTrue(key.publicKey.isValidSignature(ours, for: message))
        let fixture = try P256.Signing.ECDSASignature(rawRepresentation: try XCTUnwrap(Data(base64Encoded: Vector.signature)))
        XCTAssertTrue(key.publicKey.isValidSignature(fixture, for: message))
    }

    /// Python's escapes with ensure_ascii off, byte for byte: quotes, backslashes and \b\f\n\r\t short, other control
    /// characters as \u00xx, slashes and everything else as they are. The hash is Python's for the same card.
    func testCanonicalIsPythons() {
        XCTAssertEqual(CanonicalJSON.quoted("a/b \"c\" \\ é"), #""a/b \"c\" \\ é""#)
        XCTAssertEqual(CanonicalJSON.quoted("\n\t\r\u{08}\u{0C}"), #""\n\t\r\b\f""#)
        XCTAssertEqual(CanonicalJSON.quoted("\u{01}\u{1F}\u{7F}"), "\"\\u0001\\u001f\u{7F}\"")
        let a = Approval(id: "apr_1", person: "james", machine: "nixos", askedBy: "nixos",
                         command: "pm add \"x\" \\ a/b\n\t\u{01}\u{1F}\u{7F} é “q” \u{2028} 😀 \u{08}\u{0C}\r", summary: "",
                         routes: [.init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/{name}")], limit: 1,
                         requestSHA256: "", state: "pending", createdAt: "", expiresAt: "2026-10-15T07:30:00.000Z")
        // json.dumps(card, sort_keys=True, separators=(",", ":"), ensure_ascii=False), hashed in Python
        XCTAssertEqual(a.cardSHA256, "9397af9352f8a64957ccef647d03855e16c072c0a708e8ba91cea7825b19d5b5")
    }

    /// A GetApproval answer as the app keeps the card.
    nonisolated static func served(_ json: String) throws -> Approval {
        let got = try BoardV1.decode(Components.Schemas.GetApprovalResponse.self, from: Data(json.utf8))
        return try XCTUnwrap(got.approval.flatMap { V1Models.approval($0, linked: Linked(got.linked)) })
    }

    /// core's Approval, as the generated client decodes it, becomes the card
    func testCoreShapeMaps() throws {
        let json = #"{"approval": {"id": {"value": "apr_3"}, "kind": "KIND_COMMAND", "person": {"value": "mem_9"}, "machine": "nixos", "askedBy": "nixos", "command": "pm grant linear a b", "summary": "Grant linear to a and b", "routes": [{"method": "PUT", "path": "/v1/workspaces/ws_1/extensions/linear/agents/*"}], "limit": 2, "requestSha256": "ab", "state": "STATE_DONE", "createdAt": "2026-10-15T07:20:00Z", "expiresAt": "2026-10-15T07:30:00Z", "approvedAt": "2026-10-15T07:21:00Z", "endsAt": "2026-10-15T07:23:00Z", "decidedByDevice": "4269-8894-31E3-1319", "calls": [{"method": "PUT", "path": "/v1/workspaces/ws_1/extensions/linear/agents/a", "status": 200, "at": "2026-10-15T07:21:01Z"}, {"method": "PUT", "path": "/v1/workspaces/ws_1/extensions/linear/agents/b", "at": "2026-10-15T07:21:02Z"}]}, "linked": {"members": [{"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON"}]}}"#
        let a = try Self.served(json)
        XCTAssertEqual(a.askedBy, "nixos")
        XCTAssertEqual(a.limit, 2)
        XCTAssertEqual(a.state, "done")
        XCTAssertEqual(a.decidedByDevice, "4269-8894-31E3-1319")
        XCTAssertEqual(a.calls.map(\.status), [200, nil], "a call still running has no status")
        XCTAssertEqual(ApprovalCard.outcome(a), "Done · 1 call ran, 1 running")
    }

    // MARK: what can't be approved

    /// Past its 10 minutes it can't be approved: nothing asks Face ID, nothing's signed, nothing's sent.
    func testExpiredCantBeApproved() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        AppModel.approvalCheck = { _ in XCTFail("the owner's check asked for an expired card") }
        AppModel.approvalKey = { XCTFail("signed an expired card"); return P256.Signing.PrivateKey() }
        let expired = Self.approval(expires: Self.expiry(-1))
        XCTAssertFalse(expired.isOpen())
        XCTAssertNotNil(ApprovalSigning.refusal(expired))
        do {
            try await model.approve(expired)
            XCTFail("approved an expired card")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("expired"), LoadFailure(error).message)
        }
        XCTAssertFalse(core.hits.contains { $0.hasSuffix(":approve") })
        // and an open one that runs out while Face ID is up isn't sent either
        let soon = Self.approval(id: "apr_13", expires: Self.expiry(1), sha: "")
        let late = Approval(id: soon.id, person: soon.person, machine: soon.machine, askedBy: soon.askedBy, command: soon.command,
                            summary: soon.summary, routes: soon.routes, limit: soon.limit, requestSHA256: soon.cardSHA256,
                            state: "pending", createdAt: soon.createdAt, expiresAt: soon.expiresAt)
        AppModel.approvalCheck = { _ in try await Task.sleep(for: .seconds(1.5)) }
        do {
            try await model.approve(late)
            XCTFail("approved a card that expired during the check")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("expired"), LoadFailure(error).message)
        }
        XCTAssertFalse(core.hits.contains { $0.hasSuffix(":approve") })
        // an expired one leaves Needs you, and the badge
        model.keepApprovals([expired])
        XCTAssertTrue(model.shownApprovals().isEmpty)
        XCTAssertEqual(model.approvalsWaiting, 0)
    }

    /// A card whose hash isn't its own (core asking this device to sign something else) can't be approved.
    func testMismatchedCardCantBeApproved() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        AppModel.approvalCheck = { _ in XCTFail("asked for a card that can't be signed") }
        let wrong = Self.approval(expires: Self.expiry(600), sha: Vector.sha)      // its expiry moved: not the hash's card
        XCTAssertFalse(wrong.matchesCard)
        do {
            try await model.approve(wrong)
            XCTFail("approved a mismatched card")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("isn't the one"), LoadFailure(error).message)
        }
        XCTAssertFalse(core.hits.contains { $0.hasSuffix(":approve") })
    }

    // MARK: who sees them

    /// A member who isn't an owner never has one: not from GET …/approvals (never asked), nor from an event.
    func testMemberWhoIsntAnOwnerNeverSeesOne() async throws {
        let core = ApprovalCore(role: "member")
        let model = await core.model()
        XCTAssertFalse(model.canOpenTerminals)
        await model.loadApprovals()
        XCTAssertFalse(core.hits.contains { $0.contains("/approvals") }, "a member's app never asks")
        model.keepApproval(Self.approval(expires: Self.expiry(600)))      // as an approval.created would
        XCTAssertTrue(model.approvals.isEmpty)
        XCTAssertTrue(model.shownApprovals().isEmpty)
        XCTAssertEqual(model.needsYou, 0)
    }

    /// An owner's are loaded, waiting on them in Needs you and its badge, newest first.
    func testOwnerSeesTheirsNewestFirst() async throws {
        let core = ApprovalCore(role: "owner")
        core.pending = [Self.json(Self.approval(id: "apr_1", expires: Self.expiry(300), created: "2026-10-15T07:20:00.000Z")),
                        Self.json(Self.approval(id: "apr_2", expires: Self.expiry(500), created: "2026-10-15T07:22:00.000Z"))]
        let model = await core.model()
        await model.loadApprovals()
        XCTAssertTrue(core.hits.contains("GET /next/v1/workspaces/ws_1/approvals"))
        XCTAssertEqual(model.shownApprovals().map(\.id), ["apr_2", "apr_1"])
        XCTAssertEqual(model.approvalsWaiting, 2)
        XCTAssertEqual(model.needsYou, 2)
    }

    // MARK: approving and denying

    /// Approve: the owner's check (its reason names the machine and the command), then the payload signed by this
    /// device's key, posted as `signed`; the card is core's answer, and stays here until dismissed.
    func testApproveChecksSignsAndPosts() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        let key = P256.Signing.PrivateKey()
        var asked: [String] = []
        AppModel.approvalCheck = { asked.append($0) }
        AppModel.approvalKey = { key }
        let card = Self.approval(sha: "", command: "pm grant linear loupe")
        let open = Approval(id: card.id, person: card.person, machine: card.machine, askedBy: card.askedBy, command: card.command,
                            summary: card.summary, routes: card.routes, limit: card.limit, requestSHA256: "",
                            state: "pending", createdAt: card.createdAt, expiresAt: Self.expiry(540))
        let pending = Approval(id: open.id, person: open.person, machine: open.machine, askedBy: open.askedBy, command: open.command,
                               summary: open.summary, routes: open.routes, limit: open.limit, requestSHA256: open.cardSHA256,
                               state: "pending", createdAt: open.createdAt, expiresAt: open.expiresAt)
        model.keepApproval(pending)
        XCTAssertEqual(model.needsYou, 1)
        try await model.approve(pending)

        XCTAssertEqual(asked, ["let mac-m4 run pm grant linear loupe as you"])
        let body = try XCTUnwrap(core.approveBody)
        let signed = try XCTUnwrap((try JSONSerialization.jsonObject(with: body) as? [String: Any])?["signed"] as? [String: String])
        XCTAssertEqual(signed["device"], DeviceKey.fingerprint(of: key.publicKey.x963Representation))
        let payload = try XCTUnwrap(signed["payload"])
        let fields = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any])
        XCTAssertEqual(fields["op"] as? String, "approval")
        XCTAssertEqual(fields["id"] as? String, "apr_12")
        XCTAssertEqual(fields["request_sha256"] as? String, pending.requestSHA256)
        XCTAssertEqual(fields["ws"] as? String, "ws_1")
        XCTAssertEqual(fields["machine"] as? String, "mac-m4")
        XCTAssertNotNil((fields["nonce"] as? String)?.wholeMatch(of: /[0-9a-f]{32}/))
        XCTAssertEqual(Set(fields.keys), ["op", "id", "request_sha256", "ws", "machine", "ts", "nonce"])
        let sig = try P256.Signing.ECDSASignature(rawRepresentation: try XCTUnwrap(Data(base64Encoded: try XCTUnwrap(signed["signature"]))))
        XCTAssertTrue(key.publicKey.isValidSignature(sig, for: Data(("pointman-sig-v1\n" + payload).utf8)))

        XCTAssertEqual(model.approvals.first?.state, "approved", "core's answer")
        XCTAssertEqual(model.shownApprovals().map(\.id), ["apr_12"], "decided here: it stays, with its calls")
        XCTAssertEqual(model.needsYou, 0, "nothing waiting")
        // its calls come with approval.updated; an older event never moves it back
        var done = model.approvals[0]
        done.state = "done"
        done.calls = [.init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/linear/agents/loupe", status: 200, at: "2026-10-15T07:21:01.000Z")]
        model.keepApproval(done)
        model.keepApproval(pending)
        XCTAssertEqual(model.approvals.first?.state, "done")
        XCTAssertEqual(model.approvals.first?.calls.count, 1)
        model.dismissApproval("apr_12")
        XCTAssertTrue(model.shownApprovals().isEmpty)
    }

    /// The owner's check cancelled: nothing's signed or sent, and it's still waiting.
    func testCancelledCheckSendsNothing() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        AppModel.approvalCheck = { _ in throw VaultWrite.Problem("Cancelled.") }
        AppModel.approvalKey = { XCTFail("signed after a cancelled check"); return P256.Signing.PrivateKey() }
        let card = Self.approval(sha: "")
        let a = Approval(id: card.id, person: card.person, machine: card.machine, askedBy: card.askedBy, command: card.command,
                         summary: card.summary, routes: card.routes, limit: card.limit, requestSHA256: "", state: "pending",
                         createdAt: card.createdAt, expiresAt: Self.expiry(300))
        let pending = Approval(id: a.id, person: a.person, machine: a.machine, askedBy: a.askedBy, command: a.command,
                               summary: a.summary, routes: a.routes, limit: a.limit, requestSHA256: a.cardSHA256,
                               state: "pending", createdAt: a.createdAt, expiresAt: a.expiresAt)
        model.keepApproval(pending)
        do { try await model.approve(pending); XCTFail("approved without the check") } catch {}
        XCTAssertFalse(core.hits.contains { $0.hasSuffix(":approve") })
        XCTAssertEqual(model.approvalsWaiting, 1)
    }

    /// Deny asks nothing and signs nothing.
    func testDenyAsksNothing() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        AppModel.approvalCheck = { _ in XCTFail("Deny asked the owner's check") }
        AppModel.approvalKey = { XCTFail("Deny signed"); return P256.Signing.PrivateKey() }
        let a = Self.approval(expires: Self.expiry(300))
        model.keepApproval(a)
        try await model.deny(a)
        XCTAssertTrue(core.hits.contains("POST /next/v1/workspaces/ws_1/approvals/apr_12:deny"))
        let denied = try XCTUnwrap(try JSONSerialization.jsonObject(with: try XCTUnwrap(core.denyBody)) as? [String: Any])
        XCTAssertEqual(denied as? [String: [String: String]], ["approval": ["value": "apr_12"]], "the card's id alone: nothing signed")
        XCTAssertEqual(model.approvals.first?.state, "denied")
        XCTAssertEqual(ApprovalCard.outcome(model.approvals[0]), "Denied: nothing ran")
    }

    /// Approve's first send got to core and only its answer was lost: Wire sent it again after the lost connection, and
    /// the second met core's 409 ("it's approved: nothing to approve"). Core has it approved, so it's done: no throw, so
    /// no "Not approved: …" by the card, and it stays to show its calls (loupe, 1018 [14322]).
    func testA409AfterALostConnectionWithItApprovedIsDone() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        let key = P256.Signing.PrivateKey()
        AppModel.approvalCheck = { _ in }
        AppModel.approvalKey = { key }
        let card = Self.approval(sha: "", command: "pm grant linear loupe")
        let pending = Approval(id: card.id, person: card.person, machine: card.machine, askedBy: card.askedBy, command: card.command,
                               summary: card.summary, routes: card.routes, limit: card.limit, requestSHA256: "", state: "pending",
                               createdAt: card.createdAt, expiresAt: Self.expiry(540))
        let open = Approval(id: pending.id, person: pending.person, machine: pending.machine, askedBy: pending.askedBy,
                            command: pending.command, summary: pending.summary, routes: pending.routes, limit: pending.limit,
                            requestSHA256: pending.cardSHA256, state: "pending", createdAt: pending.createdAt, expiresAt: pending.expiresAt)
        var approved = open
        approved.state = "approved"
        approved.approvedAt = Self.expiry(-1)
        core.refuse = "it's approved: nothing to approve"
        core.one = Self.json(approved)
        model.keepApproval(open)
        try await model.approve(open)
        XCTAssertTrue(core.hits.contains("POST /next/v1/workspaces/ws_1/approvals/apr_12:approve"))
        XCTAssertTrue(core.hits.contains("GET /next/v1/workspaces/ws_1/approvals/apr_12"), "the card as core has it, after the 409")
        XCTAssertEqual(model.approvals.first?.state, "approved")
        XCTAssertEqual(model.shownApprovals().map(\.id), ["apr_12"], "decided here: it stays, with its calls")
        XCTAssertEqual(model.needsYou, 0)

        // done with nothing approved (another owner's choice closed it) isn't this tap's
        var closed = open
        closed.state = "done"
        XCTAssertFalse(AppModel.approvedNow(closed))
        XCTAssertTrue(AppModel.approvedNow(approved))
    }

    /// Deny's, the same: core's 409 ("it's denied: nothing to deny") for a card it has denied is done, not "Couldn't
    /// deny it". A 409 for a card someone approved meanwhile is still said.
    func testA409AfterALostConnectionWithItDeniedIsDone() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        let a = Self.approval(expires: Self.expiry(300))
        model.keepApproval(a)
        core.refuse = "it's denied: nothing to deny"
        core.one = Self.json(Self.approval(state: "denied", expires: a.expiresAt))
        try await model.deny(a)
        XCTAssertEqual(model.approvals.first?.state, "denied")
        XCTAssertEqual(ApprovalCard.outcome(model.approvals[0]), "Denied: nothing ran")

        let core2 = ApprovalCore(role: "owner")
        let model2 = await core2.model()
        let b = Self.approval(expires: Self.expiry(300))
        model2.keepApproval(b)
        core2.refuse = "it's approved: nothing to deny"
        var approved = Self.approval(state: "approved", expires: b.expiresAt)
        approved.approvedAt = Self.expiry(-1)
        core2.one = Self.json(approved)
        do {
            try await model2.deny(b)
            XCTFail("approved meanwhile: the Deny didn't happen, and says so")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 409)
            XCTAssertEqual(LoadFailure.line("Couldn't deny it", e), "Couldn't deny it: it's approved: nothing to deny")
        }
    }

    /// Decided on another of your devices: its card leaves this one when the event comes.
    func testDecidedElsewhereLeaves() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        let a = Self.approval(expires: Self.expiry(300))
        model.keepApproval(a)
        XCTAssertEqual(model.shownApprovals().count, 1)
        var approved = a
        approved.state = "approved"
        model.keepApproval(approved)
        XCTAssertTrue(model.approvals.isEmpty)
        XCTAssertEqual(model.needsYou, 0)
    }

    // MARK: the notification

    /// Approve opens the app (its card, approving); Deny is done from the notification once the phone's unlocked.
    func testNotificationActions() {
        let info: [AnyHashable: Any] = ["approval": "apr_12"]
        XCTAssertEqual(NotificationActions.act(action: NotificationActions.approve, text: nil, info: info), .approve(approval: "apr_12"))
        XCTAssertEqual(NotificationActions.act(action: NotificationActions.deny, text: nil, info: info), .deny(approval: "apr_12"))
        XCTAssertNil(NotificationActions.act(action: NotificationActions.deny, text: nil, info: [:]))
        let category = NotificationActions.approvalActions
        XCTAssertEqual(category.identifier, "approval", "core's aps.category")
        XCTAssertEqual(category.actions.map(\.identifier), [NotificationActions.approve, NotificationActions.deny])
        XCTAssertTrue(category.actions[0].options.contains(.foreground), "signing needs the app")
        XCTAssertTrue(category.actions[1].options.contains(.authenticationRequired))
        XCTAssertTrue(NotificationActions.categories(existing: [], adding: []).contains { $0.identifier == "approval" })
    }

    // MARK: the Mac's keys

    /// ⌫ denies in Needs you (list.deny) and Return approves (list.reply, as a record's button): keys.toml's, with no
    /// clash between them and the rest.
    func testKeys() {
        XCTAssertEqual(Keys.shared.problems, [])
        let deny = Keys.shared.actions.first { $0.id == "list.deny" }
        XCTAssertEqual(deny?.defaults.map(\.description), ["delete"])
        XCTAssertEqual(deny?.place, "list")
        XCTAssertTrue(Keys.shared.actions.first { $0.id == "list.reply" }?.defaults.map(\.description).contains("enter") ?? false)
        XCTAssertNil(Keys.shared.clash([:]))
    }

    // MARK: the card's words

    func testWords() {
        XCTAssertEqual(ApprovalCard.clock(581), "9:41")
        XCTAssertEqual(ApprovalCard.clock(5), "0:05")
        XCTAssertEqual(Self.approval().routesLine, "3 routes, up to 12 calls")
        XCTAssertEqual(ApprovalCard.outcome(Self.approval(state: "expired")), "Expired: nothing ran")
        var approved = Self.approval(state: "approved")
        approved.calls = [.init(method: "POST", path: "/v1/workspaces/ws_1/secrets", status: 201, at: "")]
        XCTAssertTrue(ApprovalCard.outcome(approved).hasPrefix("Approved: running as you"))
        XCTAssertTrue(ApprovalCard.outcome(approved).hasSuffix("1 call ran"))
    }

    // MARK: read cards (PT-3, PT-9: thread 2800 [17141])

    /// r22's core hashes a read card with `kind` and `lasts` (approvals.card_sha256, dcf68bf6), and PT-10's with its
    /// `asker` too when it has one (382c0990, the same hash without one); these are their hashes, worked out with
    /// those functions, for 12 h and for 10 minutes, with two askers, and the one an app before read cards would sign.
    enum ReadVector {
        static let routes: [Approval.Route] = [.init(method: "GET", path: "/v1/workspaces/ws_1/needs-you"),
                                               .init(method: "GET", path: "/v1/workspaces/ws_1/events"),
                                               .init(method: "GET", path: "/v1/workspaces/ws_1/threads/{thr}/posts")]
        static let canonical = #"{"command":"pm","expires_at":"2026-10-21T08:40:00.000Z","kind":"read","lasts":43200,"limit":0,"machine":"mac-m4","routes":[{"method":"GET","path":"/v1/workspaces/ws_1/needs-you"},{"method":"GET","path":"/v1/workspaces/ws_1/events"},{"method":"GET","path":"/v1/workspaces/ws_1/threads/{thr}/posts"}]}"#
        static let sha = "e84c82be52d26e568c9e6e5a03371f2e0919c574bafc1ba875c9f9b7c26a6729"
        static let shaTenMinutes = "f72cdf16187c2b77e87c04edc24e9258aa3d400850d390fc3fe211b03fedd7a3"
        /// the same card without `kind` and `lasts`: what core refuses
        static let olderApps = "43515d86e769ae1475a17ea3887c17a6a9b9e32b4f755961f68c2c5ea3c1f210"
        static let summary = "Let pm on mac-m4 read your Needs you and DMs until you quit."
        static let asker = Approval.Asker(command: "pm", tty: "ttys004", pid: 4242, at: "2026-10-21T10:02:11Z")
        static let askerCanonical = #"{"asker":{"at":"2026-10-21T10:02:11Z","command":"pm","pid":4242,"tty":"ttys004"},"command":"pm","expires_at":"2026-10-21T08:40:00.000Z","kind":"read","lasts":43200,"limit":0,"machine":"mac-m4","routes":[{"method":"GET","path":"/v1/workspaces/ws_1/needs-you"},{"method":"GET","path":"/v1/workspaces/ws_1/events"},{"method":"GET","path":"/v1/workspaces/ws_1/threads/{thr}/posts"}]}"#
        static let askerSha = "c441e9557f659ecaf8c38f75208fda15bdfb952854716e73caeba5ad46bc03da"
        /// quotes, a backslash, an accent, a fraction of a second and the largest pid core takes
        static let oddAsker = Approval.Asker(command: #"pm --view "café" \ x"#, tty: "pts/3", pid: 2147483647,
                                             at: "2026-10-21T10:02:11.250Z")
        static let oddAskerSha = "d4035a1b73aad97efdc5f67918672f574ee306c0e0c105c2bde2193e66c54aa3"
    }

    nonisolated static func readCard(id: String = "apr_20", state: String = "pending", lasts: Int? = 43200,
                                     expires: String = "2026-10-21T08:40:00.000Z", sha: String = ReadVector.sha,
                                     kind: String = "read", asker: Approval.Asker? = nil) -> Approval {
        Approval(id: id, person: "james", machine: "mac-m4", askedBy: "mac-m4", command: "pm", summary: ReadVector.summary,
                 routes: ReadVector.routes, limit: 0, requestSHA256: sha, state: state, createdAt: "2026-10-21T08:30:00.000Z",
                 expiresAt: expires, kind: kind, lasts: lasts, asker: asker)
    }

    /// The same card, its hash this app's own (an expiry from now, so it can be approved).
    nonisolated static func openReadCard(id: String = "apr_20", lasts: Int? = 43200, kind: String = "read",
                                         asker: Approval.Asker? = nil) -> Approval {
        let a = readCard(id: id, lasts: lasts, expires: expiry(540), sha: "", kind: kind, asker: asker)
        return Approval(id: a.id, person: a.person, machine: a.machine, askedBy: a.askedBy, command: a.command, summary: a.summary,
                        routes: a.routes, limit: a.limit, requestSHA256: a.cardSHA256, state: a.state, createdAt: a.createdAt,
                        expiresAt: a.expiresAt, kind: a.kind, lasts: a.lasts, asker: a.asker)
    }

    /// Signed with `kind` and `lasts`, byte for byte as core's card_sha256 writes them; never the hash an app before
    /// read cards would sign, which core refuses.
    func testReadCardIsCoresHash() throws {
        let a = Self.readCard()
        XCTAssertEqual(a.card.text, ReadVector.canonical)
        XCTAssertEqual(a.cardSHA256, ReadVector.sha)
        XCTAssertTrue(a.matchesCard)
        XCTAssertEqual(Self.readCard(lasts: 600, sha: ReadVector.shaTenMinutes).cardSHA256, ReadVector.shaTenMinutes)
        XCTAssertTrue(Self.readCard(lasts: 600, sha: ReadVector.shaTenMinutes).matchesCard)
        XCTAssertNotEqual(a.cardSHA256, ReadVector.olderApps)
        XCTAssertFalse(Self.readCard(sha: ReadVector.olderApps).matchesCard, "the older apps' hash isn't this card's")
        XCTAssertFalse(Self.readCard(lasts: 600).matchesCard, "how long it reads is signed")
        let payload = try ApprovalSigning.payload(a, ws: "ws_1", now: Date(timeIntervalSince1970: 1792049100),
                                                  nonce: "00112233445566778899aabbccddeeff")
        XCTAssertTrue(payload.contains(#""request_sha256":"\#(ReadVector.sha)""#), payload)
        // a command's card is hashed as before: no `kind`, no `lasts`
        XCTAssertFalse(Self.approval().card.text.contains("kind"))
    }

    /// With an asker (PT-10), it's signed too, a nested object as core's card_sha256 writes it (382c0990); without
    /// one, the hash is r22's.
    func testReadCardSignsItsAsker() {
        let a = Self.readCard(sha: ReadVector.askerSha, asker: ReadVector.asker)
        XCTAssertEqual(a.card.text, ReadVector.askerCanonical)
        XCTAssertEqual(a.cardSHA256, ReadVector.askerSha)
        XCTAssertTrue(a.matchesCard)
        XCTAssertFalse(Self.readCard(sha: ReadVector.sha, asker: ReadVector.asker).matchesCard, "the asker is signed")
        XCTAssertFalse(Self.readCard(sha: ReadVector.askerSha).matchesCard, "nor dropped")
        let odd = Self.readCard(sha: ReadVector.oddAskerSha, asker: ReadVector.oddAsker)
        XCTAssertEqual(odd.cardSHA256, ReadVector.oddAskerSha)
        XCTAssertTrue(odd.matchesCard)
        XCTAssertEqual(Self.readCard().cardSHA256, ReadVector.sha, "no asker: r22's hash")
        // only a read card's asker is hashed
        XCTAssertFalse(Self.readCard(kind: "command", asker: ReadVector.asker).card.text.contains("asker"))
    }

    /// core's ApprovalOut for a read card, through the generated client: its `lasts` and `kind` are read, and its
    /// hash matches.
    func testReadCardThroughTheClient() throws {
        let json = #"{"approval": {"id": {"value": "apr_20"}, "kind": "KIND_READ", "person": {"value": "mem_9"}, "machine": "mac-m4", "askedBy": "mac-m4", "command": "pm", "summary": "\#(ReadVector.summary)", "routes": [{"method": "GET", "path": "/v1/workspaces/ws_1/needs-you"}, {"method": "GET", "path": "/v1/workspaces/ws_1/events"}, {"method": "GET", "path": "/v1/workspaces/ws_1/threads/{thr}/posts"}], "requestSha256": "\#(ReadVector.sha)", "state": "STATE_PENDING", "createdAt": "2026-10-21T08:30:00Z", "expiresAt": "2026-10-21T08:40:00Z", "lasts": "43200s"}, "linked": {"members": [{"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON"}]}}"#
        let a = try Self.served(json)
        XCTAssertEqual(a.kind, "read")
        XCTAssertEqual(a.lasts, 43200)
        XCTAssertEqual(a.limit, 0)
        XCTAssertNil(a.asker)
        XCTAssertTrue(a.matchesCard)
        // and with an asker
        let asked = json.replacingOccurrences(of: #""lasts": "43200s""#, with: #""lasts": "43200s", "asker": {"command": "pm", "tty": "ttys004", "pid": 4242, "at": "2026-10-21T10:02:11Z"}"#)
            .replacingOccurrences(of: ReadVector.sha, with: ReadVector.askerSha)
        XCTAssertNotEqual(asked, json)
        let b = try Self.served(asked)
        XCTAssertEqual(b.asker, ReadVector.asker)
        XCTAssertTrue(b.matchesCard)
    }

    /// A read card with no `lasts` can't be hashed whole: Approve stays off.
    func testReadCardWithoutLastsIsntSigned() {
        let a = Self.openReadCard(lasts: nil)
        XCTAssertEqual(a.cardSHA256, a.requestSHA256, "its hash, without kind and lasts, is the app's own here")
        XCTAssertFalse(a.matchesCard)
        XCTAssertNotNil(ApprovalSigning.refusal(a))
    }

    /// A kind this app doesn't know is shown, with Approve off and a line saying to update the app: nothing asks the
    /// owner's check, nothing's signed or sent, even when the hash this app works out happens to match.
    func testAnUnknownKindIsShownNeverSigned() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        AppModel.approvalCheck = { _ in XCTFail("the owner's check asked for a kind this app doesn't know") }
        AppModel.approvalKey = { XCTFail("signed a kind this app doesn't know"); return P256.Signing.PrivateKey() }
        let newer = Self.openReadCard(id: "apr_21", lasts: nil, kind: "export")
        XCTAssertEqual(newer.cardSHA256, newer.requestSHA256)
        XCTAssertFalse(newer.isKnownKind)
        XCTAssertFalse(newer.matchesCard)
        XCTAssertEqual(ApprovalSigning.refusal(newer), ApprovalSigning.updateApp)
        do {
            try await model.approve(newer)
            XCTFail("approved a kind this app doesn't know")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("Update the app"), LoadFailure(error).message)
        }
        XCTAssertFalse(core.hits.contains { $0.hasSuffix(":approve") })
        model.keepApproval(newer)
        XCTAssertEqual(model.shownApprovals().map(\.id), ["apr_21"], "shown, so it can be denied")
    }

    /// Approve on a read card: the owner's check says how long it reads, then the device signs the card's hash.
    func testApproveAReadCard() async throws {
        let core = ApprovalCore(role: "owner")
        let model = await core.model()
        let key = P256.Signing.PrivateKey()
        var asked: [String] = []
        AppModel.approvalCheck = { asked.append($0) }
        AppModel.approvalKey = { key }
        let pending = Self.openReadCard()
        XCTAssertTrue(pending.matchesCard)
        var approved = pending
        approved.state = "approved"
        approved.approvedAt = Self.expiry(0)
        approved.endsAt = Self.expiry(43200)
        core.decided = Self.json(approved)
        model.keepApproval(pending)
        try await model.approve(pending)
        XCTAssertEqual(asked, ["let mac-m4 read as you for 12 h"])
        let body = try XCTUnwrap(core.approveBody)
        let signed = try XCTUnwrap((try JSONSerialization.jsonObject(with: body) as? [String: Any])?["signed"] as? [String: String])
        let fields = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(try XCTUnwrap(signed["payload"]).utf8)) as? [String: Any])
        XCTAssertEqual(fields["request_sha256"] as? String, pending.requestSHA256)
        let shown = try XCTUnwrap(model.approvals.first)
        XCTAssertEqual(shown.state, "approved")
        XCTAssertEqual(shown.lasts, 43200)
        XCTAssertTrue(ApprovalCard.outcome(shown).hasPrefix("Approved: read-only until "), ApprovalCard.outcome(shown))
    }

    /// The card's words: read-only, for how long, no "up to N calls"; once approved, until when.
    func testReadCardWords() throws {
        XCTAssertEqual(ApprovalCard.span(43200), "12 h")
        XCTAssertEqual(ApprovalCard.span(600), "10 min")
        XCTAssertEqual(ApprovalCard.span(5400), "1 h 30 min")
        XCTAssertEqual(ApprovalCard.span(90), "1 min 30 s")
        XCTAssertEqual(ApprovalCard.span(60), "1 min")
        XCTAssertEqual(ApprovalCard.readOnly(43200), "Read-only, for 12 h once approved")
        XCTAssertEqual(ApprovalCard.askerLine(ReadVector.asker), "Asked by pm on ttys004 (pid 4242) at 10:02 UTC")
        XCTAssertEqual(ApprovalCard.askerLine(ReadVector.oddAsker), #"Asked by pm --view "café" \ x on pts/3 (pid 2147483647) at 10:02 UTC"#)
        XCTAssertEqual(ApprovalCard.askerWhere(.init(command: "pm", tty: "pts/3", pid: 7, at: "soon")), " on pts/3 (pid 7) at soon")
        let a = Self.readCard()
        XCTAssertEqual(a.routesLine, "3 routes", "a read card has no limit")
        XCTAssertEqual(Self.approval().routesLine, "3 routes, up to 12 calls", "a command's still says its limit")
        let now = Date()
        var approved = Self.readCard(state: "approved")
        approved.endsAt = Self.expiry(3600)
        let until = ApprovalCard.until(try XCTUnwrap(approved.ends), now: now)
        XCTAssertEqual(ApprovalCard.outcome(approved, at: now), "Approved: read-only until \(until)")
        XCTAssertEqual(ApprovalCard.until(now, now: now), Fmt.time(now))
        let tomorrow = try XCTUnwrap(Calendar.current.date(byAdding: .day, value: 1, to: now))
        XCTAssertEqual(ApprovalCard.until(tomorrow, now: now), "tomorrow \(Fmt.time(tomorrow))")
        XCTAssertEqual(ApprovalCard.outcome(Self.readCard(state: "done")), "Done: no longer reading as you")
        XCTAssertEqual(ApprovalCard.outcome(Self.readCard(state: "denied")), "Denied: nothing read")
        XCTAssertEqual(ApprovalCard.outcome(Self.readCard(state: "expired")), "Expired: nothing read")
    }

    /// core's push for one, "mac-m4 asks to read as you", is an approval push like any: Deny from the
    /// notification, Approve… opening its card.
    func testReadCardPush() {
        let info: [AnyHashable: Any] = ["approval": "apr_20"]
        XCTAssertEqual(NotificationActions.act(action: NotificationActions.deny, text: nil, info: info), .deny(approval: "apr_20"))
        XCTAssertEqual(NotificationActions.act(action: NotificationActions.approve, text: nil, info: info), .approve(approval: "apr_20"))
    }

    // MARK: renders

    /// The Inbox with an approval waiting and one approved here (its calls), and the push's sheet with its routes
    /// open, day and night, as PNGs in APPROVALS_PROOF_DIR (TEST_RUNNER_APPROVALS_PROOF_DIR). Skipped without it.
    func testRenderApprovals() async throws {
        guard let dir = ProcessInfo.processInfo.environment["APPROVALS_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("APPROVALS_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        func open(_ id: String, _ command: String, summary: String, left: TimeInterval, created: TimeInterval) -> Approval {
            let routes: [Approval.Route] = [.init(method: "POST", path: "/v1/workspaces/ws_1/secrets"),
                                            .init(method: "PUT", path: "/v1/workspaces/ws_1/secrets/*/seals"),
                                            .init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/*")]
            let f = ISO8601DateFormatter()
            f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            let a = Approval(id: id, person: "james", machine: "mac-m4", askedBy: "mac-m4", command: command, summary: summary,
                             routes: routes, limit: 12, requestSHA256: "", state: "pending",
                             createdAt: f.string(from: Date(timeIntervalSinceNow: -created)), expiresAt: Self.expiry(left))
            return Approval(id: a.id, person: a.person, machine: a.machine, askedBy: a.askedBy, command: a.command,
                            summary: a.summary, routes: a.routes, limit: a.limit, requestSHA256: a.cardSHA256, state: "pending",
                            createdAt: a.createdAt, expiresAt: a.expiresAt)
        }
        let waiting = open("apr_14", "pm import-mcp --from ~/.claude.json", summary: "Import 6 MCP servers and 3 secrets from mac-m4's ~/.claude.json",
                           left: 552, created: 48)
        var ran = open("apr_13", "pm grant linear loupe cairn", summary: "Grant linear to loupe and cairn", left: 300, created: 300)
        ran.state = "approved"
        ran.endsAt = Self.expiry(85)
        ran.calls = [.init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/linear/agents/loupe", status: 200, at: ""),
                     .init(method: "PUT", path: "/v1/workspaces/ws_1/extensions/linear/agents/cairn", status: nil, at: "")]
        let core = ApprovalCore(role: "owner")
        core.pending = [Self.json(waiting)]
        core.one = Self.json(waiting)
        let model = await core.model()
        model.approvalsDecidedHere = ["apr_13"]
        model.keepApprovals([waiting, ran])
        XCTAssertEqual(model.shownApprovals().map(\.id), ["apr_14", "apr_13"])

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let screens: [(String, AnyView)] = [
            ("inbox", AnyView(NavigationStack { InboxView() })),
            ("sheet", AnyView(ApprovalSheet(asked: ApprovalAsked(id: "apr_14")))),
        ]
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view) in screens {
                window.frame = scene.screen.bounds
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                try await Task.sleep(for: .seconds(2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("iphone-approval-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }

    /// Read cards (PT-9): the push's sheet for one waiting (what asked, read-only, for 12 h), the Inbox with it, one
    /// approved here (until when) and a kind this app doesn't know, and that one's sheet (Approve off, update the app),
    /// day and night, as PNGs in APPROVALS_PROOF_DIR. Skipped without it.
    func testRenderReadCards() async throws {
        guard let dir = ProcessInfo.processInfo.environment["APPROVALS_PROOF_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("APPROVALS_PROOF_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let waiting = Self.openReadCard(id: "apr_22", asker: ReadVector.asker)
        var reading = Self.openReadCard(id: "apr_20")
        reading.state = "approved"
        reading.approvedAt = Self.expiry(-60)
        reading.endsAt = Self.expiry(43140)
        let newer = Self.openReadCard(id: "apr_21", lasts: nil, kind: "export")
        let core = ApprovalCore(role: "owner")
        core.pending = [Self.json(waiting), Self.json(newer)]
        core.one = Self.json(waiting)
        let model = await core.model()
        model.approvalsDecidedHere = ["apr_20"]
        model.keepApprovals([waiting, reading, newer])
        XCTAssertEqual(Set(model.shownApprovals().map(\.id)), ["apr_20", "apr_21", "apr_22"])

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let screens: [(String, AnyView)] = [
            ("read-sheet", AnyView(ApprovalSheet(asked: ApprovalAsked(id: "apr_22")))),
            ("read-inbox", AnyView(NavigationStack { InboxView() })),
            ("unknown-sheet", AnyView(ApprovalSheet(asked: ApprovalAsked(id: "apr_21")))),
        ]
        for style in [UIUserInterfaceStyle.light, .dark] {
            window.overrideUserInterfaceStyle = style
            for (name, view) in screens {
                window.frame = scene.screen.bounds
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                try await Task.sleep(for: .seconds(2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("iphone-approval-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }

    /// A card as /next serves it (protobuf's JSON): its person mem_9, @james in `linked`.
    nonisolated static func json(_ a: Approval) -> [String: Any] {
        var out: [String: Any] = ["id": ["value": a.id], "person": ["value": "mem_9"], "machine": a.machine, "askedBy": a.askedBy,
                                  "command": a.command, "summary": a.summary,
                                  "routes": a.routes.map { ["method": $0.method, "path": $0.path] }, "limit": a.limit,
                                  "requestSha256": a.requestSHA256, "state": BoardV1.enumValue(a.state, "STATE_"),
                                  "kind": BoardV1.enumValue(a.kind, "KIND_")]
        if !a.createdAt.isEmpty { out["createdAt"] = a.createdAt }
        if !a.expiresAt.isEmpty { out["expiresAt"] = a.expiresAt }
        if let lasts = a.lasts { out["lasts"] = "\(lasts)s" }
        if let asker = a.asker { out["asker"] = ["command": asker.command, "tty": asker.tty, "pid": asker.pid, "at": asker.at] }
        if let d = a.decidedByDevice { out["decidedByDevice"] = d }
        if let at = a.approvedAt { out["approvedAt"] = at }
        if let e = a.endsAt { out["endsAt"] = e }
        out["calls"] = a.calls.map { c -> [String: Any] in
            var call: [String: Any] = ["method": c.method, "path": c.path]
            if let status = c.status { call["status"] = status }
            if !c.at.isEmpty { call["at"] = c.at }
            return call
        }
        return out
    }

    /// The members an answer names: @james, whose cards they are.
    nonisolated static let linked: [String: Any] = ["members": [["id": ["value": "mem_9"], "handle": "james", "name": "James",
                                                                 "kind": "KIND_PERSON"]]]
}

/// A stand-in core for one person: who they are (an owner or a member), their pending approvals, and Approve and
/// Deny answered as core does, keeping what was sent.
private final class ApprovalCore: ClientTransport, @unchecked Sendable {
    let role: String
    let token = "mb_approvals_\(UUID().uuidString)"           // workspaces are kept by token: one each
    var pending: [[String: Any]] = []
    /// what GET …/approvals/{id} answers
    var one: [String: Any]?
    /// core's words for a 409 to Approve or Deny (decided already), if it gives one
    var refuse: String?
    /// what Approve or Deny answers, when not a command's card
    var decided: [String: Any]?
    private let lock = NSLock()
    private var _hits: [String] = []
    private var _approveBody: Data?
    private var _denyBody: Data?

    init(role: String) { self.role = role }

    var hits: [String] { lock.withLock { _hits } }
    var approveBody: Data? { lock.withLock { _approveBody } }
    var denyBody: Data? { lock.withLock { _denyBody } }

    /// An app signed in to it, its role read (as the events' first round reads it).
    @MainActor func model() async -> AppModel {
        let api = API(baseURL: URL(string: "https://approvals.invalid")!, token: token)
        BoardV1.answer(api, with: self)
        let model = AppModel(api: api)
        _ = try? await model.workspaceID(BoardV1(api))
        return model
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let data = body == nil ? Data() : try await Data(collecting: body!, upTo: 1 << 20)
        let full = baseURL.path + (request.path ?? "")
        let path = full.split(separator: "?").first.map(String.init) ?? full      // its query left out
        let method = request.method.rawValue
        lock.withLock {
            _hits.append("\(method) \(path)")
            if path.hasSuffix(":approve") { _approveBody = data }
            if path.hasSuffix(":deny") { _denyBody = data }
        }
        func ok(_ object: Any) throws -> (HTTPResponse, HTTPBody?) {
            (HTTPResponse(status: .ok, headerFields: [.contentType: "application/json"]),
             HTTPBody(try JSONSerialization.data(withJSONObject: object)))
        }
        if path.hasSuffix("/me") {
            return try ok(["id": "mem_9", "handle": "james", "name": "James", "kind": "human",
                           "workspaces": [["id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": role]]])
        }
        if path.contains("/approvals"), method == "GET", !path.contains("/approvals/") {
            return try ok(["approvals": pending, "linked": ApprovalsTests.linked])
        }
        if path.contains("/approvals/"), method == "GET", let one { return try ok(["approval": one, "linked": ApprovalsTests.linked]) }
        if path.hasSuffix("/inbox") || path.hasSuffix("/needsYou") || path.hasSuffix("/needRecords") {   // the typed lists, empty
            return try ok([String: Any]())
        }
        if path.hasSuffix(":approve") || path.hasSuffix(":deny"), let refuse {
            let body = try JSONSerialization.data(withJSONObject: ["error": ["code": "conflict", "message": refuse]])
            return (HTTPResponse(status: .conflict, headerFields: [.contentType: "application/json"]), HTTPBody(body))
        }
        if path.hasSuffix(":approve") || path.hasSuffix(":deny"), let decided {
            return try ok(["approval": decided, "linked": ApprovalsTests.linked])
        }
        if path.hasSuffix(":approve") || path.hasSuffix(":deny") {
            let card = ApprovalsTests.json(ApprovalsTests.approval(state: path.hasSuffix(":approve") ? "approved" : "denied",
                                                                   expires: ApprovalsTests.expiry(300)))
            return try ok(["approval": card, "linked": ApprovalsTests.linked])
        }
        return (HTTPResponse(status: .notFound, headerFields: [.contentType: "application/json"]),
                HTTPBody(Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8)))
    }
}
