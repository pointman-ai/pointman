import AppKit
import CryptoKit
import HTTPTypes
import OpenAPIRuntime
import SwiftUI

// A read card by keys (PT-9, thread 2800 [17141]): core's push, "mac-m4 asks to read as you", opens its card over the
// window. Return approves it after the owner's check (a stand-in here, as is the key, in memory), signing the card's
// hash with `kind`, `lasts` and `asker`; Escape closes a card and denies nothing; ⌫ denies one with no check; and a
// kind this app doesn't know has Approve off, and Return sends nothing. Against a stand-in core. The card's words are
// the unit tests' and the shots': SwiftUI keeps its accessibility tree from an app no assistive client asks, so
// keys-smoke can't read them. `KEYS_SMOKE_ONLY=read` runs just these; with KEYS_SMOKE_SHOTS set, the card waiting,
// approved and of an unknown kind, by day and by night, as read-card-<state>-<day|night>.png.

/// The stand-in core's: each call, and Approve's body.
private struct ReadCardCore: ClientTransport {
    let sent: Locked<[String]>
    let approveBody: Locked<Data?>
    let answer: @Sendable (_ method: String, _ path: String) -> (Int, Data)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let path = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty
            ? request.path ?? "" : baseURL.path + (request.path ?? "")
        let method = request.method.rawValue
        sent.withLock { $0.append("\(method) \(path)") }
        if path.hasSuffix(":approve"), let body, let data = try? await Data(collecting: body, upTo: 1 << 16) {
            approveBody.withLock { $0 = data }
        }
        let (status, data) = answer(method, path)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}

@MainActor func readCardChecks(model: AppModel, window: SmokeWindow) async {
    var checksAsked: [String] = []
    AppModel.approvalCheck = { checksAsked.append($0) }
    let key = P256.Signing.PrivateKey()
    AppModel.approvalKey = { key }
    let iso = ISO8601DateFormatter()
    iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    let asker = Approval.Asker(command: "pm", tty: "ttys004", pid: 4242, at: iso.string(from: Date(timeIntervalSinceNow: -12)))
    func card(_ id: String, kind: String = "read", lasts: Int? = 43200, age: Double, asker: Approval.Asker? = nil) -> Approval {
        let a = Approval(id: id, person: "james", machine: "mac-m4", askedBy: "mac-m4", command: "pm",
                         summary: "Let pm on mac-m4 read your Needs you and DMs until you quit.",
                         routes: [.init(method: "GET", path: "/v1/workspaces/ws_1/needs-you"),
                                  .init(method: "GET", path: "/v1/workspaces/ws_1/events"),
                                  .init(method: "GET", path: "/v1/workspaces/ws_1/threads/{thr}/posts")],
                         limit: 0, requestSHA256: "", state: "pending", createdAt: iso.string(from: Date(timeIntervalSinceNow: -age)),
                         expiresAt: iso.string(from: Date(timeIntervalSinceNow: 600 - age)), kind: kind, lasts: lasts, asker: asker)
        return Approval(id: a.id, person: a.person, machine: a.machine, askedBy: a.askedBy, command: a.command, summary: a.summary,
                        routes: a.routes, limit: a.limit, requestSHA256: a.cardSHA256, state: a.state, createdAt: a.createdAt,
                        expiresAt: a.expiresAt, kind: a.kind, lasts: a.lasts, asker: a.asker)
    }
    let reads = card("apr_30", age: 10, asker: asker), other = card("apr_31", age: 20), newer = card("apr_32", kind: "export", lasts: nil, age: 30)
    @Sendable func out(_ a: Approval, _ state: String) -> Data { typedApproval(a, state) }
    let sent = Locked<[String]>([]), approveBody = Locked<Data?>(nil)
    guard let api = model.api else { stop("no API") }
    BoardV1.answer(api, with: ReadCardCore(sent: sent, approveBody: approveBody) { method, path in
        if path.hasSuffix("/me") {
            return (200, Data(#"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#.utf8))
        }
        for a in [reads, other, newer] where path.hasSuffix("/approvals/\(a.id)") && method == "GET" { return (200, out(a, "pending")) }
        if path.hasSuffix("/apr_30:approve") { return (200, out(reads, "approved")) }
        if path.hasSuffix("/apr_31:deny") { return (200, out(other, "denied")) }
        return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
    })
    _ = try? await model.workspaceID(BoardV1(api))                        // an owner's: approvals are theirs
    model.keepApprovals([reads, other, newer])
    func shoot(_ name: String, _ sheet: NSWindow?) async {
        guard let sheet, let shots = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let theme = UserDefaults.standard.string(forKey: Look.key), appearance = window.appearance
        for (look, named) in [("day", NSAppearance.Name.aqua), ("night", .darkAqua)] {
            UserDefaults.standard.set(look, forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = NSAppearance(named: named)
            sheet.appearance = NSAppearance(named: named)
            await settle(0.9)
            if let image = capture(sheet), let dest = CGImageDestinationCreateWithURL(
                URL(fileURLWithPath: shots).appendingPathComponent("read-card-\(name)-\(look).png") as CFURL, "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(dest, image, nil)
                CGImageDestinationFinalize(dest)
            }
        }
        UserDefaults.standard.set(theme, forKey: Look.key)
        ActiveLook.shared.reload()
        window.appearance = appearance
        sheet.appearance = nil
        await settle(0.4)
    }
    func approvals(_ verb: String) -> [String] { sent.withLock { $0 }.filter { $0.hasPrefix("POST") && $0.hasSuffix(verb) } }

    // the push opens its card, one this app signs whole
    model.approvalAsked = ApprovalAsked(id: "apr_30")
    await settle(1.6)
    let sheet = window.attachedSheet
    let shownCard = model.approvals.first { $0.id == "apr_30" }
    check("a read card's push opens its card over the window, one this app can sign (kind, lasts and asker hashed)",
          sheet != nil && model.approvalAsked?.id == "apr_30" && shownCard?.isRead == true && shownCard?.matchesCard == true
          && shownCard?.asker == asker && shownCard?.routesLine == "3 routes",
          "sheet \(sheet != nil), asked \(String(describing: model.approvalAsked?.id)), matches \(String(describing: shownCard?.matchesCard))")
    await shoot("waiting", sheet)

    // Return approves it: the owner's check says how long, and what's signed is the card's hash with kind and lasts
    if let sheet { await press("enter", window: sheet) }
    for _ in 0..<20 where model.approvals.first(where: { $0.id == "apr_30" })?.state != "approved" { await settle(0.25) }
    let approved = model.approvals.first { $0.id == "apr_30" }
    let payload = approveBody.withLock { $0 }.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        .flatMap { $0["signed"] as? [String: Any] }?["payload"] as? String
    let signedHash = payload.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }?["request_sha256"] as? String
    await settle(0.6)
    check("↩ on a read card asks the owner's check for 12 h, then signs its hash (kind, lasts and asker) and sends Approve",
          approved?.state == "approved" && approvals("/approvals/apr_30/approve").count == 1
          && checksAsked == ["let mac-m4 read as you for 12 h"] && signedHash == reads.requestSHA256
          && reads.card.text.contains(#""kind":"read","lasts":43200"#) && reads.card.text.contains(#""asker":{"at":"#),
          "state \(String(describing: approved?.state)), sent \(approvals("/approve")), checks \(checksAsked), signed \(String(describing: signedHash))")
    let until = approved.map { ApprovalCard.outcome($0) } ?? ""
    check("approved, the card stays open with how long it reads: until ends_at", window.attachedSheet != nil
          && approved?.ends != nil && until.hasPrefix("Approved: read-only until "), "sheet \(window.attachedSheet != nil), \(until)")
    await shoot("approved", window.attachedSheet)

    // Escape closes the card, and denies nothing
    if let open = window.attachedSheet { await press("escape", window: open, gap: 0.8) }
    await settle(0.6)
    check("Escape closes the card and denies nothing", window.attachedSheet == nil && approvals("/deny").isEmpty,
          "sheet \(window.attachedSheet != nil), denies \(approvals("/deny"))")

    // ⌫ denies the next, with no check
    model.approvalAsked = ApprovalAsked(id: "apr_31")
    await settle(1.4)
    if let open = window.attachedSheet { await press("delete", window: open) }
    for _ in 0..<20 where model.approvals.first(where: { $0.id == "apr_31" })?.state != "denied" { await settle(0.25) }
    check("⌫ on a read card denies it, with no check",
          model.approvals.first { $0.id == "apr_31" }?.state == "denied" && approvals("/approvals/apr_31/deny").count == 1
          && checksAsked.count == 1,
          "state \(String(describing: model.approvals.first { $0.id == "apr_31" }?.state)), sent \(approvals("/deny")), checks \(checksAsked.count)")
    model.approvalAsked = nil
    await settle(0.8)

    // a kind this app doesn't know: shown, with the line to update and no Approve, and Return signs nothing
    model.approvalAsked = ApprovalAsked(id: "apr_32")
    await settle(1.4)
    let unknown = window.attachedSheet
    let newerShown = model.approvals.first { $0.id == "apr_32" }
    await shoot("unknown", unknown)
    if let unknown { await press("enter", window: unknown, gap: 0.8) }
    await settle(0.8)
    check("a kind this app doesn't know opens with Approve off and the line to update the app, and Return signs and sends nothing",
          unknown != nil && newerShown?.matchesCard == false && newerShown.flatMap { ApprovalSigning.refusal($0) } == ApprovalSigning.updateApp
          && approvals("/approvals/apr_32/approve").isEmpty && checksAsked.count == 1
          && model.approvals.first { $0.id == "apr_32" }?.isPending == true,
          "sheet \(unknown != nil), matches \(String(describing: newerShown?.matchesCard)), sent \(approvals("/approve")), checks \(checksAsked.count)")
    model.approvalAsked = nil
    await settle(0.8)
    for id in ["apr_30", "apr_31", "apr_32"] { model.dismissApproval(id) }
    model.keepApprovals([])
}

/// A card as the typed calls answer it (GetApproval, ApproveApproval, DenyApproval): protobuf's JSON, `state` its state now
/// (with `times`, an approved one's calls run from now, for its `lasts`), its person @james in `linked`.
func typedApproval(_ a: Approval, _ state: String, times: Bool = true) -> Data {
    var json: [String: Any] = ["id": ["value": a.id], "person": ["value": "mem_9"], "machine": a.machine, "askedBy": a.askedBy,
                               "command": a.command, "summary": a.summary, "routes": a.routes.map { ["method": $0.method, "path": $0.path] },
                               "limit": a.limit, "requestSha256": a.requestSHA256, "state": BoardV1.enumValue(state, "STATE_"),
                               "createdAt": a.createdAt, "expiresAt": a.expiresAt, "kind": BoardV1.enumValue(a.kind, "KIND_")]
    if let lasts = a.lasts { json["lasts"] = "\(lasts)s" }
    if let asker = a.asker { json["asker"] = ["command": asker.command, "tty": asker.tty, "pid": asker.pid, "at": asker.at] }
    if state == "approved", times {
        let f = ISO8601DateFormatter(), now = Date()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        json["approvedAt"] = f.string(from: now)
        json["endsAt"] = f.string(from: now.addingTimeInterval(Double(a.lasts ?? 0)))
    }
    let linked: [String: Any] = ["members": [["id": ["value": "mem_9"], "handle": "james", "name": "James", "kind": "KIND_PERSON"]]]
    return (try? JSONSerialization.data(withJSONObject: ["approval": json, "linked": linked])) ?? Data()
}
