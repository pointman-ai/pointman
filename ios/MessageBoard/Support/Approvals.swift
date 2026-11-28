import CryptoKit
import Foundation
import SwiftUI

// Approvals (James, channel 10562 [11200]; irohnix's spec [11205], [11215];/// node | mcp | harness | core's routes [11221], [11245]): a
// command on one of your machines that acts as you (`pm import-mcp`, `pm grant`, …) asks first, and nothing that
// can act as you stays on the machine. Its card says which machine asks, what for, the command as typed, and the
// routes it may call and how many times, for 10 minutes. Approve asks Face ID, Touch ID or the device's password,
// then signs the card's hash with this device's key (DeviceKey, as a terminal's open is signed);/// node | mcp | harness | core checks it
// came from one of your devices that's in, and runs the command's calls as you for 2 minutes, keeping each on the
// card. Deny needs neither. Owners only. Cards come from GET …/approvals, then approval.created and
// approval.updated; a push opens one. A setup card (kind `setup`, AP4 and AP5: patchbay, channel 7431 [13370]) is a
// /spawn from an agent profile that needs something first: each need, the rules and capabilities it gets, and the
// calls Approve makes; it's signed with all of that, and waits a day. A read card (kind `read`, PT-3 and PT-9,
// channel 2800 [17141]) is a node asking to read as you, GET routes only, while `pm`'s view is open: no limit, and it
// lasts `lasts` seconds once approved (12 h at most), which its hash covers, with what asked (`asker`, PT-10) when
// the node says. A kind this app doesn't know is shown, never signed: its hash may cover more than the app writes.
// Shared with the Mac.

/// One command asking to act as you, as/// node | mcp | harness | core serves it (ApprovalOut).
struct Approval: Codable, Hashable, Identifiable {
    struct Route: Codable, Hashable {
        let method: String
        /// a route, `*` (or `{name}`) standing for one segment
        let path: String
    }

    struct Call: Codable, Hashable {
        let method: String
        let path: String
        /// its answer's; nil while it runs
        let status: Int?
        let at: String
    }

    let id: String                   // apr_12
    /// whose devices decide (a handle)
    let person: String
    let machine: String
    /// the node that asked
    let askedBy: String
    /// the command as typed
    let command: String
    let summary: String
    let routes: [Route]
    /// how many calls at most (a read card's: 0, as its calls aren't counted)
    let limit: Int
    /// what a device signs: the card's hash, as/// node | mcp | harness | core works it out
    let requestSHA256: String
    var state: String                // pending | approved | denied | expired | done
    let createdAt: String
    let expiresAt: String
    var approvedAt: String? = nil
    /// approved: its calls run until then, or until the command's done
    var endsAt: String? = nil
    /// the fingerprint of the device that approved or denied it
    var decidedByDevice: String? = nil
    var calls: [Call] = []
    /// command: a command on a machine acting as you | setup: an agent from a profile, set up first | upgrade: a
    /// profile's release that asks for more | read: a node reading as you, GET routes only
    var kind = "command"
    /// a read card's: the seconds it reads for once approved (12 h at most), or until its node's done
    var lasts: Int? = nil
    /// a read card's: the process that asked, as its node saw it (PT-10)
    var asker: Asker? = nil
    /// a setup card's: what it sets up
    var setup: Setup? = nil
    /// a setup or upgrade card's: the calls Approve runs, in order (patchbay, channel 7431 [13452]; depcore [13463])
    var plan: [PlanCall]? = nil
    /// an upgrade card's: the profile's versions and what the new one asks for (AP6, MB-404; patchbay [13456])
    var upgrade: Upgrade? = nil

    /// An upgrade card's (upgrades.py): a profile's release that asks for more than the version the workspace approved,
    /// held for an owner's OK. Signed as served.
    struct Upgrade: Codable, Hashable {
        struct Added: Codable, Hashable {
            /// required dependencies' ids
            let dependencies: [String]
            /// Claude Code permission rules
            let rules: [String]
            let capabilities: [String]
        }

        let profile: String
        let from: String
        let to: String
        let added: Added
        /// a community publisher's: its persona's and skills' changes, as a unified diff (at most 8000 characters)
        var personaDiff: String? = nil

        enum CodingKeys: String, CodingKey { case profile, from, to, added, personaDiff = "persona_diff" }

        /// As/// node | mcp | harness | core hashes it: no `persona_diff` key when there's none.
        var card: CanonicalJSON {
            var fields: [String: CanonicalJSON] = [
                "profile": .string(profile), "from": .string(from), "to": .string(to),
                "added": .object(["dependencies": .array(added.dependencies.map(CanonicalJSON.string)),
                                  "rules": .array(added.rules.map(CanonicalJSON.string)),
                                  "capabilities": .array(added.capabilities.map(CanonicalJSON.string))])]
            if let personaDiff { fields["persona_diff"] = .string(personaDiff) }
            return .object(fields)
        }
    }

    /// A read card's asker (PT-10, channel 2800 [17314]): the process that asked, as its node saw it. Signed as served.
    struct Asker: Codable, Hashable {
        /// its command line (pm)
        let command: String
        /// its controlling terminal (ttys004, pts/3)
        let tty: String
        let pid: Int
        /// when it asked, ISO-8601 UTC
        let at: String

        var card: CanonicalJSON {
            .object(["command": .string(command), "tty": .string(tty), "pid": .int(pid), "at": .string(at)])
        }
    }

    /// One call of a setup card's plan: its method, route and body (none: the call sends none). Signed as served.
    struct PlanCall: Codable, Hashable {
        let method: String
        let path: String
        var body: JSONValue? = nil

        /// As/// node | mcp | harness | core hashes it: no `body` key for a call without one. Nil when its body has a number Python would
        /// write otherwise (a fraction): this app can't sign that exactly.
        var card: CanonicalJSON? {
            var fields: [String: CanonicalJSON] = ["method": .string(method), "path": .string(path)]
            if let body {
                guard let written = body.canonical else { return nil }
                fields["body"] = written
            }
            return .object(fields)
        }
    }

    /// A setup card's (depcore, channel 7431 [13387]): the profile, the agent and its machine, what it needs, and the
    /// rules and capabilities it gets. Signed as/// node | mcp | harness | core serves it.
    struct Setup: Codable, Hashable {
        /// One dependency of the profile, as that machine and the workspace have it.
        struct Need: Codable, Hashable {
            let id: String
            /// node | mcp | harness | core: where it's set up
            let kind: String
            let required: Bool
            /// ok | missing | outdated | not_in_catalogue | unsupported | unconnected
            let state: String
            var why: String? = nil
            /// the range the profile asks for
            var version: String? = nil
            /// official | verified | community: the marketplace's
            var tier: String? = nil
            /// add | install | upgrade | grant | connect: what Approve does for it
            var action: String? = nil
            var name: String? = nil

            /// As/// node | mcp | harness | core hashes it: a key with no value left out.
            var card: CanonicalJSON {
                var fields: [String: CanonicalJSON] = ["id": .string(id), "kind": .string(kind), "required": .bool(required),
                                                       "state": .string(state)]
                for (key, value) in [("why", why), ("version", version), ("tier", tier), ("action", action), ("name", name)] {
                    if let value { fields[key] = .string(value) }
                }
                return .object(fields)
            }
        }

        let profile: String
        let version: String
        /// the agent's handle
        let agent: String
        let machine: String
        let needs: [Need]
        /// Claude Code permission rules its runs get
        let rules: [String]
        let capabilities: [String]

        var card: CanonicalJSON {
            .object(["profile": .string(profile), "version": .string(version), "agent": .string(agent), "machine": .string(machine),
                     "needs": .array(needs.map(\.card)), "rules": .array(rules.map(CanonicalJSON.string)),
                     "capabilities": .array(capabilities.map(CanonicalJSON.string))])
        }
    }

    /// The kinds this app shows and signs whole (core's approvals.KINDS). Another, a newer/// node | mcp | harness | core's, is shown with
    /// Approve off: its hash may cover fields this app doesn't write.
    static let kinds: Set<String> = ["command", "setup", "upgrade", "read"]

    var isSetup: Bool { kind == "setup" }
    var isUpgrade: Bool { kind == "upgrade" }
    var isRead: Bool { kind == "read" }
    var isKnownKind: Bool { Self.kinds.contains(kind) }

    var isPending: Bool { state == "pending" }
    var isApproved: Bool { state == "approved" }

    var expires: Date? { BoardV1.seconds(expiresAt).map(Date.init(timeIntervalSince1970:)) }
    var ends: Date? { BoardV1.seconds(endsAt).map(Date.init(timeIntervalSince1970:)) }
    var created: Double { BoardV1.seconds(createdAt) ?? 0 }

    /// Still waiting on you at `now`: pending, inside its 10 minutes. Only then can it be approved or denied.
    func isOpen(at now: Date = .now) -> Bool {
        guard isPending, let expires else { return false }
        return now < expires
    }

    /// Whole seconds left to decide it at `now` (0 once it's past).
    func secondsLeft(at now: Date = .now) -> Int {
        guard let expires else { return 0 }
        return max(0, Int(expires.timeIntervalSince(now).rounded(.up)))
    }

    /// How far it has got: an answer or event that's older than what's shown never moves a card back.
    var rank: Int {
        switch state {
        case "pending": 0
        case "approved": 1
        default: 2
        }
    }

    /// What's signed, through its hash: the command, its routes, the limit, the machine and the expiry, each as
    ////// node | mcp | harness | core serves them; a setup card's `setup` and an upgrade card's `upgrade` too, with their plan (core's
    /// CORE_KINDS); a read card's `kind` and `lasts`, so the device signs how long it reads, and its `asker` when it
    /// has one.
    var card: CanonicalJSON {
        var fields: [String: CanonicalJSON] = [
            "command": .string(command),
            "routes": .array(routes.map { .object(["method": .string($0.method), "path": .string($0.path)]) }),
            "limit": .int(limit), "machine": .string(machine), "expires_at": .string(expiresAt)]
        if isRead, let lasts {
            fields["kind"] = .string(kind)
            fields["lasts"] = .int(lasts)
            if let asker { fields["asker"] = asker.card }
        }
        if let setup { fields["setup"] = setup.card }
        if let upgrade { fields["upgrade"] = upgrade.card }
        if let plan { fields["plan"] = .array(plan.compactMap(\.card)) }
        return .object(fields)
    }

    /// SHA-256 of the card's canonical JSON, lowercase hex: what/// node | mcp | harness | core's `request_sha256` should be.
    var cardSHA256: String {
        SHA256.hash(data: Data(card.text.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    /// The card shown is the card/// node | mcp | harness | core asks this device to sign, of a kind this app hashes whole (a read card with
    /// its `lasts`). When it isn't, Approve can't be pressed.
    var matchesCard: Bool {
        isKnownKind && (!isRead || lasts != nil) && (plan ?? []).allSatisfy { $0.card != nil } && cardSHA256 == requestSHA256
    }

    /// "2 routes", "1 route"; "up to 12 calls"; no limit (a read card's 0): the routes alone
    var routesLine: String {
        "\(routes.count) route\(routes.count == 1 ? "" : "s")" + (limit > 0 ? ", up to \(limit) call\(limit == 1 ? "" : "s")" : "")
    }
}

/// JSON as/// node | mcp | harness | core hashes it: Python's `json.dumps(x, sort_keys=True, separators=(",", ":"), ensure_ascii=False)`,
/// byte for byte. Written out here rather than left to JSONSerialization, whose escapes aren't Python's for every
/// character (control characters, `/`) and may change between systems.
indirect enum CanonicalJSON: Equatable {
    case string(String), int(Int), bool(Bool), null, array([CanonicalJSON]), object([String: CanonicalJSON])

    var text: String {
        switch self {
        case .string(let s): return Self.quoted(s)
        case .int(let n): return String(n)
        case .bool(let b): return b ? "true" : "false"
        case .null: return "null"
        case .array(let list): return "[" + list.map(\.text).joined(separator: ",") + "]"
        case .object(let fields):
            // Python sorts keys by code point; Swift's < on String is by Unicode scalars too for these (ASCII) keys
            return "{" + fields.keys.sorted { Array($0.unicodeScalars.map(\.value)).lexicographicallyPrecedes($1.unicodeScalars.map(\.value)) }
                .map { Self.quoted($0) + ":" + fields[$0]!.text }.joined(separator: ",") + "}"
        }
    }

    /// Python's escapes with ensure_ascii off: `"` and `\`, \b \f \n \r \t, any other control character as \u00xx
    /// (lowercase), everything else as it is.
    static func quoted(_ s: String) -> String {
        var out = "\""
        for u in s.unicodeScalars {
            switch u {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\u{08}": out += "\\b"
            case "\u{0C}": out += "\\f"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            case _ where u.value < 0x20: out += String(format: "\\u%04x", u.value)
            default: out.unicodeScalars.append(u)
            }
        }
        return out + "\""
    }
}

extension JSONValue {
    /// As Python's json.dumps writes it, for a hash: whole numbers as integers (as/// node | mcp | harness | core's bodies have them). Nil for a
    /// fraction, whose digits this app can't promise to write as Python does.
    var canonical: CanonicalJSON? {
        switch self {
        case .string(let s): return .string(s)
        case .bool(let b): return .bool(b)
        case .null: return .null
        case .number(let n):
            guard n == n.rounded(), abs(n) < 9_007_199_254_740_992 else { return nil }
            return .int(Int(n))
        case .array(let list):
            let written = list.compactMap(\.canonical)
            return written.count == list.count ? .array(written) : nil
        case .object(let fields):
            var written: [String: CanonicalJSON] = [:]
            for (k, v) in fields {
                guard let w = v.canonical else { return nil }
                written[k] = w
            }
            return .object(written)
        }
    }
}

enum ApprovalSigning {
    /// What Approve signs (channel 10562 [11221]): `{op: "approval", id, request_sha256, ws, machine, ts, nonce}`.
    static func payload(_ a: Approval, ws: String, now: Date = Date(), nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: a.machine,
                               ["op": "approval", "id": a.id, "request_sha256": a.requestSHA256], now: now, nonce: nonce)
    }

    /// Signed by `key` (this device's, DeviceKey), with its fingerprint.
    static func sign(_ payload: String, with key: DeviceSigner) throws -> SignedRequest {
        let signature = try key.sign(Data((DeviceKey.domain + payload).utf8)).base64EncodedString()
        return SignedRequest(device: DeviceKey.fingerprint(of: key.publicKeyX963), payload: payload, signature: signature)
    }

    /// A kind of approval this app doesn't know: it's shown, never signed.
    static let updateApp = "This version of Pointman can't approve this kind of request. Update the app to approve it."

    /// Why it can't be approved at `now`, if it can't: decided or out of time, a kind this app doesn't know, or a
    /// card that isn't the one signed.
    static func refusal(_ a: Approval, at now: Date = .now) -> String? {
        if !a.isPending { return "It's \(a.state) already." }
        if !a.isOpen(at: now) { return "It expired before it was approved: nothing ran. Run the command again." }
        if !a.isKnownKind { return Self.updateApp }
        if !a.matchesCard { return "This card isn't the one/// node | mcp | harness | core asks this device to sign, so it can't be approved." }
        return nil
    }
}

/// The approval a push asked for, for `.sheet(item:)`: Approve in the notification opens it approving.
struct ApprovalAsked: Identifiable, Equatable {
    let id: String
    var approving = false
}

/// Return or ⌫ on the Mac (list.reply, list.deny), where an approval's card has the keys: the card does it, as its
/// button would.
struct ApprovalPress: Equatable {
    enum Kind { case approve, deny }
    let kind: Kind
    let id: String
    private let at = UUID()

    init(_ kind: Kind, _ id: String) {
        self.kind = kind
        self.id = id
    }
}

extension AppModel {
    /// The device owner's check before anything's signed: Face ID or Touch ID, or the passcode or password. Tests
    /// put their own in.
    static var approvalCheck: (String) async throws -> Void = { try await OwnerCheck.ask($0) }
    /// What signs an approval: this device's key. Tests give one in memory.
    static var approvalKey: () throws -> DeviceSigner = { try DeviceKey.key() }

    /// What Needs you and the Inbox show at `now`: those waiting on you, and those this device decided (until
    /// dismissed), newest first. One that ran out of time with no answer goes; one decided on another of your
    /// devices goes from this one when its event comes.
    func shownApprovals(at now: Date = .now) -> [Approval] {
        guard canOpenTerminals else { return [] }
        return approvals.filter { $0.isOpen(at: now) || approvalsDecidedHere.contains($0.id) }
    }

    /// For the badge.
    var approvalsWaiting: Int { canOpenTerminals ? approvals.filter { $0.isOpen() }.count : 0 }

    /// Yours waiting on you, from/// node | mcp | harness | core: when the events start, and when you ask (pull to refresh, ⌘R). Owners only.
    func loadApprovals() async {
        guard let api else { return }
        let v1 = BoardV1(api)
        guard let ws = try? await workspaceID(v1), canOpenTerminals else { return }   // its role, read with it
        do {
            keepApprovals(try await v1.approvals(in: ws))
        } catch let e as BoardV1.Failure where e.status == 404 {
            return                                                      // a/// node | mcp | harness | core before approvals
        } catch {}
    }

    /// Core's pending list: those it no longer has pending go unless this device decided them; the rest are kept
    /// as the newest of what's here and what came.
    func keepApprovals(_ pending: [Approval]) {
        let ids = Set(pending.map(\.id))
        var list = approvals.filter { ids.contains($0.id) || approvalsDecidedHere.contains($0.id) }
        for a in pending { merge(a, into: &list) }
        setApprovals(list)
    }

    /// One approval as it is now (an event, or the answer to an Approve or Deny). A member who isn't an owner
    /// never has any.
    func keepApproval(_ a: Approval) {
        guard canOpenTerminals else { return }
        var list = approvals
        if !a.isPending && !approvalsDecidedHere.contains(a.id) {
            list.removeAll { $0.id == a.id }                           // decided on another of your devices
        } else {
            merge(a, into: &list)
        }
        setApprovals(list)
    }

    private func merge(_ a: Approval, into list: inout [Approval]) {
        if let i = list.firstIndex(where: { $0.id == a.id }) {
            if a.rank > list[i].rank || (a.rank == list[i].rank && a.calls.count >= list[i].calls.count) { list[i] = a }
        } else {
            list.append(a)
        }
    }

    private func setApprovals(_ list: [Approval]) {
        let sorted = list.sorted { $0.created > $1.created }
        if sorted != approvals { approvals = sorted }
        countNeedsYou()
        expireApprovalsLater()
    }

    /// The badge drops when the first open one runs out of time, as its card leaves the list.
    private func expireApprovalsLater() {
        approvalsExpiry?.cancel()
        guard let next = approvals.filter({ $0.isOpen() }).compactMap(\.expires).min() else { return }
        approvalsExpiry = Task { [weak self] in
            try? await Task.sleep(for: .seconds(max(0.5, next.timeIntervalSinceNow + 0.5)))
            guard !Task.isCancelled, let self else { return }
            let decided = approvalsDecidedHere
            approvals = approvals.filter { $0.isOpen() || decided.contains($0.id) }
            countNeedsYou()
            expireApprovalsLater()
        }
    }

    /// Approve: the owner's check, then this device signs the card, then/// node | mcp | harness | core runs the command's calls as you.
    /// Throws, in words, when it can't: expired, decided already, a card that isn't the one signed, the check
    /// cancelled, or/// node | mcp | harness | core's refusal (a device that isn't in). Core's 409 for a card it now has approved is this
    /// tap's own: its first send got there and only the answer was lost, so Wire sent it again (loupe, 1018 [14322]).
    func approve(_ a: Approval) async throws {
        if let why = ApprovalSigning.refusal(a) { throw VaultWrite.Problem(why) }
        guard let api, approvalsDeciding.insert(a.id).inserted else { return }   // one at a time, wherever it's pressed
        defer { approvalsDeciding.remove(a.id) }
        let v1 = BoardV1(api)
        guard let ws = try await workspaceID(v1) else { return }
        try await Self.approvalCheck(a.isRead ? "let \(MachineNames.shared.name(a.machine)) read as you for \(ApprovalCard.span(a.lasts ?? 0))"
                                              : "let \(MachineNames.shared.name(a.machine)) run \(a.command) as you")
        if let why = ApprovalSigning.refusal(a) { throw VaultWrite.Problem(why) }   // the prompt took its time
        let signed = try ApprovalSigning.sign(try ApprovalSigning.payload(a, ws: ws), with: try Self.approvalKey())
        approvalsDecidedHere.insert(a.id)
        do {
            keepApproval(try await v1.approve(a.id, signed: signed, in: ws))
        } catch let e as BoardV1.Failure where e.status == 409 || e.status == 404 {
            await settle(a, v1: v1, ws: ws)
            if approvals.first(where: { $0.id == a.id }).map(Self.approvedNow) == true { return }
            throw e
        } catch {
            if approvals.first(where: { $0.id == a.id })?.isPending ?? true { approvalsDecidedHere.remove(a.id) }
            throw error
        }
    }

    /// Deny: unsigned, with no check, as it grants nothing. Core's 409 for a card it now has denied is this tap's
    /// own, sent again after a lost connection, as Approve's.
    func deny(_ a: Approval) async throws {
        guard a.isPending, let api, approvalsDeciding.insert(a.id).inserted else { return }
        defer { approvalsDeciding.remove(a.id) }
        let v1 = BoardV1(api)
        guard let ws = try await workspaceID(v1) else { return }
        approvalsDecidedHere.insert(a.id)
        do {
            keepApproval(try await v1.deny(a.id, in: ws))
        } catch let e as BoardV1.Failure where e.status == 409 || e.status == 404 {
            await settle(a, v1: v1, ws: ws)
            if approvals.first(where: { $0.id == a.id })?.state == "denied" { return }
            throw e
        } catch {
            approvalsDecidedHere.remove(a.id)
            throw error
        }
    }

    /// Approved, its calls running or run: not a card another owner's choice closed (`done` with nothing approved).
    static func approvedNow(_ a: Approval) -> Bool {
        a.isApproved || (a.state == "done" && a.approvedAt != nil)
    }

    /// Decided or gone before the tap: the card as/// node | mcp | harness | core has it now.
    private func settle(_ a: Approval, v1: BoardV1, ws: String) async {
        if let now = try? await v1.approval(a.id, in: ws) { keepApproval(now) } else {
            approvalsDecidedHere.remove(a.id)
            setApprovals(approvals.filter { $0.id != a.id })
        }
    }

    /// Off the list here (a decided one, read).
    func dismissApproval(_ id: String) {
        approvalsDecidedHere.remove(id)
        setApprovals(approvals.filter { $0.id != id || $0.isOpen() })
    }

    /// Approved: the command's calls come on the card with each approval.updated. Asked a few times too, in case
    /// the events don't reach this app (a phone in the background).
    func followApproval(_ id: String) async {
        guard let api else { return }
        let v1 = BoardV1(api)
        for wait in [2, 3, 5, 8, 13, 21, 34, 55] {
            try? await Task.sleep(for: .seconds(wait))
            guard !Task.isCancelled, approvals.first(where: { $0.id == id })?.isApproved == true else { return }
            if let ws = try? await workspaceID(v1), let now = try? await v1.approval(id, in: ws) { keepApproval(now) }
        }
    }
}

// MARK: - the card

/// Every approval waiting on you, as cards (Needs you, the Inbox, Today). Nothing for a member who isn't an
/// owner, or while none is waiting.
struct ApprovalCards: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        TimelineView(.periodic(from: .now, by: 5)) { context in
            let shown = model.shownApprovals(at: context.date)
            if !shown.isEmpty {
                VStack(alignment: .leading, spacing: Space.s) {
                    ForEach(shown) { ApprovalCard(approval: $0) }
                }
            }
        }
    }
}

/// One approval: which machine asks and what for, the command as typed, its routes and limit (all of them, never
/// cut short), the time left, and Approve and Deny. Once approved, the calls that ran.
struct ApprovalCard: View {
    @Environment(AppModel.self) private var model
    let approval: Approval
    /// selected in the Mac's Needs you, or open in its sheet, where Return approves and ⌫ denies (ApprovalPress)
    var selected = false
    /// opened from a push's Approve: approves once it's drawn (the owner's check still asks)
    var approveNow = false
    @State private var sending = false
    @State private var problem: String?
    /// sent again after a lost connection, and that's taken a while (TryingAgain)
    @State private var tryingAgain = false
    /// its routes listed: folded to a line in a list, open in the push's sheet
    @State private var routesShown: Bool

    init(approval: Approval, selected: Bool = false, approveNow: Bool = false, showsRoutes: Bool = false) {
        self.approval = approval
        self.selected = selected
        self.approveNow = approveNow
        _routesShown = State(initialValue: showsRoutes)
    }

    private var a: Approval { model.approvals.first { $0.id == approval.id } ?? approval }

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            card(now: context.date)
        }
        .task {
            guard approveNow, a.isOpen() else { return }
            await approve()
        }
        .onChange(of: model.approvalPress) { _, press in
            guard let press, press.id == a.id else { return }          // two cards of it: the model takes one press
            model.approvalPress = nil
            Task { if press.kind == .approve { await approve() } else { await deny() } }
        }
    }

    private func card(now: Date) -> some View {
        let open = a.isOpen(at: now)
        return VStack(alignment: .leading, spacing: Space.s) {
            header(now: now, open: open)
            if !a.isSetup && !a.isUpgrade {       ///// node | mcp | harness | core's cards' headlines say it all (loupe, channel 7431 [13429])
                Text(a.summary)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if a.isRead, let asker = a.asker {            // what asked, as its node saw it (PT-10)
                (Text("Asked by ") + Text(asker.command).font(.mono(.callout)) + Text(Self.askerWhere(asker)))
                    .font(.callout).foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel(Self.askerLine(asker))
                    .accessibilityIdentifier("approval-asker")
            }
            command
            if a.isRead, a.isPending, let lasts = a.lasts {
                Label(Self.readOnly(lasts), systemImage: "lock.fill")
                    .font(.subheadline.weight(.medium))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("approval-read-only")
            }
            if let setup = a.setup {
                SetupNeeds(setup: setup)
            }
            if let upgrade = a.upgrade {
                UpgradeAdds(upgrade: upgrade, machines: a.machine, plan: a.plan)
            }
            routes
            if open {
                if a.matchesCard {
                    buttons
                } else {
                    Label(ApprovalSigning.refusal(a, at: now) ?? "", systemImage: "exclamationmark.triangle.fill")
                        .font(.caption).foregroundStyle(Tone.needsYou)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Deny", role: .destructive) { Task { await deny() } }
                        .buttonStyle(.bordered).clickable()
                        .accessibilityIdentifier("approval-deny")
                }
            } else {
                outcome(now: now)
            }
            if sending, tryingAgain {
                TryingAgainLine()
            } else if let problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("approval-problem")
            }
        }
        .padding(Space.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card))
        #if os(macOS)
        .overlay {                                    // where Return and ⌫ go
            if selected {
                RoundedRectangle(cornerRadius: Radius.card).strokeBorder(Tone.needsYou.opacity(0.7), lineWidth: 1.5)
            }
        }
        #endif
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("approval-\(a.id)")
    }

    private func header(now: Date, open: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            Label {
                if let setup = a.setup {
                    // the agent and its machine open their pages (MB-660); a profile has no page of its own
                    (Text("Set up ") + Text(RefLinks.words("@\(setup.agent)", Ref.member(setup.agent))).fontWeight(.semibold)
                        + Text(" from \(setup.profile) \(setup.version) on ")
                        + Text(RefLinks.words(MachineNames.shared.name(setup.machine), Ref.machine(model.machine(ofNode: setup.machine)))))
                        .font(.headline)
                } else if let upgrade = a.upgrade {
                    (Text("Upgrade ") + Text(upgrade.profile).fontWeight(.semibold) + Text(" \(upgrade.from) → \(upgrade.to)"))
                        .font(.headline)
                } else {
                    (Text(RefLinks.words(MachineNames.shared.name(a.machine), Ref.machine(model.machine(ofNode: a.machine)))).fontWeight(.semibold)
                        + Text(a.isRead ? " asks to read as you" : " asks to act as you"))
                        .font(.headline)
                }
            } icon: {
                Image(systemName: a.isSetup ? "person.crop.circle.badge.plus" : a.isUpgrade ? "arrow.up.circle.fill"
                      : a.isRead ? "eye.fill" : "person.badge.key.fill")
                    .foregroundStyle(Tone.needsYou)
            }
            Spacer(minLength: Space.s)
            if open {
                let left = a.secondsLeft(at: now)
                Text(Self.clock(left) + " left")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(left < 60 ? Tone.needsYou : .secondary)
                    .lineLimit(1).fixedSize()
                    .accessibilityLabel(Self.spoken(left) + " left to decide")
            }
        }
    }

    /// The command as typed, whole and selectable.
    private var command: some View {
        Text(a.command)
            .font(.mono(.callout))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            .accessibilityLabel("Command: \(a.command)")
            .accessibilityIdentifier("approval-command")
    }

    /// What it may call as you, folded to one line until opened, each route whole when it is.
    private var routes: some View {
        DisclosureGroup(isExpanded: $routesShown) {
            VStack(alignment: .leading, spacing: Space.xs) {
                if let plan = a.plan {                  // a setup card's: each call as it runs, its body too (signed)
                    ForEach(Array(plan.enumerated()), id: \.offset) { _, call in
                        VStack(alignment: .leading, spacing: 1) {
                            route(call.method, call.path)
                            if let body = call.body {
                                Text(body.canonical?.text ?? "a body with a number this app can't sign exactly")
                                    .font(.mono(.caption2)).foregroundStyle(.secondary)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .padding(.leading, 48 + Space.s)
                            }
                        }
                    }
                } else {
                    ForEach(Array(a.routes.enumerated()), id: \.offset) { _, r in route(r.method, r.path) }
                }
                if a.askedBy != a.machine {
                    Text(RefLinks.linked("Asked by \(a.askedBy)", [(a.askedBy, Ref.machine(model.machine(ofNode: a.askedBy)))]))
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            .padding(.top, Space.xs)
        } label: {
            Text(a.plan.map { "Approve runs \($0.count) call\($0.count == 1 ? "" : "s")" } ?? (a.isRead ? "May read " : "May call ") + a.routesLine)
                .font(.subheadline).foregroundStyle(.secondary)
        }
        .accessibilityIdentifier("approval-routes")
    }

    private func route(_ method: String, _ path: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s) {
            Text(method.uppercased()).font(.mono(.caption).weight(.semibold))
                .frame(minWidth: 48, alignment: .leading)
            Text(path).font(.mono(.caption))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var buttons: some View {
        HStack(spacing: Space.s) {
            Button { Task { await approve() } } label: {
                HStack(spacing: 6) {
                    if sending { MarkLoader().controlSize(.small) }
                    Text("Approve")
                }
            }
            .inkButton()
            .accessibilityHint("Asks Face ID, Touch ID or your password, then signs it with this device's key")
            .accessibilityIdentifier("approval-approve")
            Button("Deny", role: .destructive) { Task { await deny() } }
                .buttonStyle(.bordered)
                .accessibilityIdentifier("approval-deny")
            #if os(macOS)
            if selected {
                Text("Return approves, ⌫ denies").font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            #endif
        }
        #if os(iOS)
        .controlSize(.large)
        #endif
        .clickable()
        .disabled(sending)
    }

    /// How it ended, or how it's going: approved and running, done, denied or expired, with the calls that ran.
    @ViewBuilder
    private func outcome(now: Date) -> some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            HStack(spacing: Space.s) {
                Label(Self.outcome(a, at: now), systemImage: Self.symbol(a))
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(a.isApproved || a.state == "done" ? AnyShapeStyle(Tone.working) : AnyShapeStyle(.secondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("approval-outcome")
                Spacer(minLength: Space.s)
                if !a.isPending || !a.isOpen(at: now) {
                    Button("Dismiss") { model.dismissApproval(a.id) }
                        .buttonStyle(.borderless).font(.caption).clickable()
                        .accessibilityIdentifier("approval-dismiss")
                }
            }
            ForEach(Array(a.calls.enumerated()), id: \.offset) { _, c in
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    Text(c.status.map(String.init) ?? "…").font(.caption.monospacedDigit().weight(.semibold))
                        .foregroundStyle(c.status.map { (200..<300).contains($0) } ?? true ? AnyShapeStyle(.secondary) : AnyShapeStyle(Tone.needsYou))
                        .frame(minWidth: 28, alignment: .leading)
                    Text("\(c.method.uppercased()) \(c.path)").font(.mono(.caption))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    // MARK: words

    /// "9:41"; a setup card's day, "23:59:41"
    static func clock(_ seconds: Int) -> String {
        seconds < 3600 ? String(format: "%d:%02d", seconds / 60, seconds % 60)
            : String(format: "%d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }

    /// How long a read card lasts: "12 h", "10 min", "1 h 30 min", "45 s"
    static func span(_ seconds: Int) -> String {
        let h = seconds / 3600, m = seconds / 60 % 60, s = seconds % 60
        let parts = [h > 0 ? "\(h) h" : nil, m > 0 ? "\(m) min" : nil, s > 0 || seconds <= 0 ? "\(max(0, s)) s" : nil]
        return parts.compactMap { $0 }.joined(separator: " ")
    }

    /// A read card's line, before it's approved: "Read-only, for 12 h once approved"
    static func readOnly(_ lasts: Int) -> String { "Read-only, for \(span(lasts)) once approved" }

    /// A read card's asker: "Asked by pm on ttys004 (pid 4242) at 10:02 UTC"
    static func askerLine(_ asker: Approval.Asker) -> String { "Asked by \(asker.command)\(askerWhere(asker))" }

    /// " on ttys004 (pid 4242) at 10:02 UTC", its time as the node sent it when it isn't ISO-8601
    static func askerWhere(_ asker: Approval.Asker) -> String {
        var at = asker.at
        if let t = BoardV1.seconds(asker.at) {
            let f = DateFormatter()
            f.locale = Locale(identifier: "en_US_POSIX")
            f.timeZone = TimeZone(identifier: "UTC")
            f.dateFormat = "HH:mm"
            at = f.string(from: Date(timeIntervalSince1970: t)) + " UTC"
        }
        return " on \(asker.tty) (pid \(asker.pid)) at \(at)"
    }

    /// "20:40"; on another day, "tomorrow 04:40" or its date
    static func until(_ d: Date, now: Date = .now) -> String {
        let cal = Calendar.current
        if cal.isDate(d, inSameDayAs: now) { return Fmt.time(d) }
        if let next = cal.date(byAdding: .day, value: 1, to: now), cal.isDate(d, inSameDayAs: next) { return "tomorrow \(Fmt.time(d))" }
        return d.formatted(date: .abbreviated, time: .shortened)
    }

    /// "9 minutes 41 seconds"
    static func spoken(_ seconds: Int) -> String {
        let f = DateComponentsFormatter()
        f.allowedUnits = [.hour, .minute, .second]
        f.unitsStyle = .full
        return f.string(from: TimeInterval(seconds)) ?? clock(seconds)
    }

    static func outcome(_ a: Approval, at now: Date = .now) -> String {
        let done = a.calls.filter { $0.status != nil }.count, running = a.calls.count - done
        let ran = "\(done) call\(done == 1 ? "" : "s") ran" + (running > 0 ? ", \(running) running" : "")
        if a.isRead {                                       // its calls aren't kept: how long it reads instead
            switch a.state {
            case "approved": return "Approved: read-only" + (a.ends.map { " until \(until($0, now: now))" } ?? "")
            case "done": return "Done: no longer reading as you"
            case "denied": return "Denied: nothing read"
            case "expired", "pending": return "Expired: nothing read"
            default: return a.state.capitalized
            }
        }
        switch a.state {
        case "approved" where a.upgrade != nil:
            return "Approved: \(a.upgrade?.profile ?? "") \(a.upgrade?.to ?? "") · \(ran)"
        case "approved" where a.setup != nil:
            return "Approved: setting up @\(a.setup?.agent ?? "") · \(ran)"
        case "approved":
            let until = a.ends.map { " until \(Fmt.time($0))" } ?? ""
            return "Approved: running as you\(until) · \(ran)"
        case "done": return "Done · \(ran)"
        case "denied": return "Denied: nothing ran"
        case "expired": return "Expired: nothing ran"
        case "pending": return "Expired: nothing ran"       // out of time here before/// node | mcp | harness | core's event
        default: return a.state.capitalized
        }
    }

    static func symbol(_ a: Approval) -> String {
        switch a.state {
        case "approved": "play.circle.fill"
        case "done": "checkmark.circle.fill"
        case "denied": "xmark.circle"
        default: "clock.badge.xmark"
        }
    }

    // MARK: acting

    func approve() async {
        guard !sending else { return }
        sending = true
        defer { sending = false; tryingAgain = false }
        do {
            try await TryingAgain.watch({ tryingAgain = $0 }) { try await model.approve(a) }
            problem = nil
            Task { await model.followApproval(a.id) }
        } catch is CancellationError {
            return
        } catch {
            problem = "Not approved: \(LoadFailure(error).message)"
        }
    }

    func deny() async {
        guard !sending else { return }
        sending = true
        defer { sending = false; tryingAgain = false }
        do {
            try await TryingAgain.watch({ tryingAgain = $0 }) { try await model.deny(a) }
            problem = nil
        } catch {
            problem = "Couldn't deny it: \(LoadFailure(error).message)"
        }
    }
}

// MARK: - an upgrade card's asks

/// What an upgrade card's version asks for that the approved one didn't (AP6, MB-404): its new required dependencies, its
/// new permission rules and capabilities, in the same rows as a setup card's, and, from a community publisher, its
/// persona's and skills' changes as a diff. All of it, never cut short: it's what the device signs.
struct UpgradeAdds: View {
    let upgrade: Approval.Upgrade

    /// A line naming the machines, each opening its page (MB-660).
    private func machineLinks(_ line: String) -> AttributedString {
        RefLinks.linked(line, UpgradeWords.machineList(machines).map { ($0, Ref.machine($0)) })
    }

    /// the machines that have the profile, as the card names them ("studio, nixos"; none yet: "")
    let machines: String
    /// the card's plan: its catalogue adds say which dependencies come from an unverified publisher
    var plan: [Approval.PlanCall]? = nil

    /// the new dependencies the plan adds with `allow_unverified` (loupe, channel 7431 [13530])
    private var unverified: [String] { upgrade.added.dependencies.filter { UpgradeWords.unverified($0, plan: plan) } }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if !upgrade.added.dependencies.isEmpty {
                CardPart(title: "What \(upgrade.to) needs that \(upgrade.from) didn't") {
                    ForEach(upgrade.added.dependencies, id: \.self) { id in
                        HStack(alignment: .top, spacing: Space.s) {
                            Image(systemName: "puzzlepiece.extension").foregroundStyle(.secondary).frame(width: 20)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 1) {
                                HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                                    RefLink(id, Ref.ext(id)).font(.subheadline.weight(.semibold))   // its page (MB-660)
                                    RequiredBadge(required: true)
                                    if unverified.contains(id) { CommunityBadge() }
                                }
                                Text(machineLinks(UpgradeWords.dependency(machines: machines))).font(.caption).foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("upgrade-dependency-\(id)")
                    }
                }
                if !unverified.isEmpty {
                    Label(SetupWords.warning(names: unverified), systemImage: "exclamationmark.shield")
                        .font(.caption).foregroundStyle(Tone.needsYou)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("upgrade-unverified-dependency")
                }
            }
            if !upgrade.added.rules.isEmpty {
                CardPart(title: "New permission rules its runs get") {
                    ForEach(upgrade.added.rules, id: \.self) { Text($0).font(.mono(.caption)).textSelection(.enabled) }
                }
            }
            if !upgrade.added.capabilities.isEmpty {
                CardPart(title: "New capabilities") {
                    ForEach(upgrade.added.capabilities, id: \.self) { Text($0).font(.mono(.caption)).textSelection(.enabled) }
                }
            }
            if let diff = upgrade.personaDiff {
                Label("Its persona or skills changed, from a publisher Pointman hasn't verified. Read what changed before you approve.",
                      systemImage: "exclamationmark.shield")
                    .font(.caption).foregroundStyle(Tone.needsYou)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("upgrade-unverified")
                CardPart(title: "What changed in its persona and skills") {
                    PersonaDiff(text: diff)
                }
            }
            Text(machineLinks(UpgradeWords.where(machines: machines))).font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("upgrade-adds")
    }
}

/// A unified diff, a line each, added lines in the working tone and removed ones in the warning tone, whole and
/// selectable, scrolling past a few dozen lines.
struct PersonaDiff: View {
    let text: String

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(text.split(separator: "\n", omittingEmptySubsequences: false).enumerated()), id: \.offset) { _, line in
                    Text(line.isEmpty ? " " : String(line))
                        .font(.mono(.caption2))
                        .foregroundStyle(PersonaDiff.tone(line))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(PersonaDiff.fill(line))
                }
            }
            .textSelection(.enabled)
            .padding(Space.s)
        }
        .frame(maxHeight: 320)
        .fixedSize(horizontal: false, vertical: true)
        .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .accessibilityLabel("The persona's changes: \(text)")
        .accessibilityIdentifier("upgrade-persona-diff")
    }

    static func tone(_ line: Substring) -> AnyShapeStyle {
        if line.hasPrefix("+++") || line.hasPrefix("---") || line.hasPrefix("@@") { return AnyShapeStyle(.secondary) }
        if line.hasPrefix("+") { return AnyShapeStyle(Tone.working) }
        if line.hasPrefix("-") { return AnyShapeStyle(Tone.needsYou) }
        return AnyShapeStyle(.primary)
    }

    static func fill(_ line: Substring) -> Color {
        if line.hasPrefix("+++") || line.hasPrefix("---") || line.hasPrefix("@@") { return .clear }
        if line.hasPrefix("+") { return Tone.working.opacity(0.08) }
        if line.hasPrefix("-") { return Tone.needsYou.opacity(0.08) }
        return .clear
    }
}

/// An upgrade card's words (shared, and tested).
enum UpgradeWords {
    /// Whether the plan adds dependency `id` to the catalogue with `allow_unverified`: its repo `<owner>/pointman-<id>`
    /// (or an old `mb-<id>`). `added` says nothing of a tier, but the plan does, and it's signed.
    static func unverified(_ id: String, plan: [Approval.PlanCall]?) -> Bool {
        (plan ?? []).contains { call in
            guard call.method == "POST", call.path.hasSuffix("/extensions"),
                  case .object(let body)? = call.body, body["allow_unverified"] == .bool(true),
                  case .string(let repo)? = body["repo"] else { return false }
            let name = repo.split(separator: "/").last.map(String.init) ?? repo
            return name == "pointman-\(id)" || name == "mb-\(id)"
        }
    }

    /// The machines that have the profile: "studio, nixos" as the card names them.
    static func machineList(_ machines: String) -> [String] {
        machines.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    /// A new required dependency's line: where Approve puts it.
    static func dependency(machines: String) -> String {
        let on = machineList(machines)
        return on.isEmpty ? "A new required dependency: Approve adds it" : "A new required dependency: Approve installs it on " + ExtensionList.list(on)
    }

    /// Where the new version goes once approved: "Agents on studio and nixos move to it at their next upgrade."
    static func `where`(machines: String) -> String {
        let on = machineList(machines)
        return on.isEmpty ? "No machine has this profile yet: approved, the next to add it gets this version."
            : "Approved, agents on \(ExtensionList.list(on)) move to it at their next upgrade."
    }
}

/// A titled part of one of/// node | mcp | harness | core's cards: what it needs, the rules it gets, what changed.
struct CardPart<Rows: View>: View {
    let title: String
    @ViewBuilder let rows: () -> Rows

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Text(title).font(.subheadline).foregroundStyle(.secondary)
            rows()
        }
    }
}

/// A setup or upgrade card's red "Community": a publisher Pointman hasn't verified, which the card's warning names.
struct CommunityBadge: View {
    var body: some View {
        Text("Community")
            .font(.caption2.weight(.semibold)).foregroundStyle(Tone.needsYou)
            .padding(.horizontal, Space.xs + 1).padding(.vertical, 1)
            .background(Capsule().fill(Tone.needsYou.opacity(Fill.chip)))
            .fixedSize()
            .accessibilityLabel("Community: an unverified publisher")
    }
}

/// "Required" or "Optional", as a setup or upgrade card's row says it.
struct RequiredBadge: View {
    let required: Bool

    var body: some View {
        Text(required ? "Required" : "Optional")
            .font(.caption2.weight(.semibold))
            .foregroundStyle(required ? AnyShapeStyle(Tone.working) : AnyShapeStyle(.secondary))
            .padding(.horizontal, Space.xs + 1).padding(.vertical, 1)
            .background(Capsule().fill(required ? Tone.working.opacity(Fill.chip) : Color.primary.opacity(0.06)))
            .fixedSize()
    }
}

// MARK: - a setup card's needs

/// A setup card's needs (a row each: where it's set up, its state on that machine and what Approve does for it, why the
/// profile wants it, required or optional, and its tier), a warning for any from an unverified publisher, then the rules
/// and capabilities the agent gets. All of it, never cut short: it's what the device signs.
struct SetupNeeds: View {
    let setup: Approval.Setup

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            if !setup.needs.isEmpty {
                CardPart(title: "What it needs") {
                    ForEach(setup.needs, id: \.id) { row($0) }
                }
            }
            let unverified = setup.needs.filter(SetupWords.unverified)
            if !unverified.isEmpty {
                Label(SetupWords.warning(unverified), systemImage: "exclamationmark.shield")
                    .font(.caption).foregroundStyle(Tone.needsYou)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("setup-unverified")
            }
            if !setup.rules.isEmpty {
                CardPart(title: "Permission rules its runs get") {
                    ForEach(setup.rules, id: \.self) { Text($0).font(.mono(.caption)).textSelection(.enabled) }
                }
            }
            if !setup.capabilities.isEmpty {
                CardPart(title: "Capabilities") {
                    ForEach(setup.capabilities, id: \.self) { Text($0).font(.mono(.caption)).textSelection(.enabled) }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("setup-needs")
    }

    private func row(_ need: Approval.Setup.Need) -> some View {
        let ready = need.state == "ok"
        return HStack(alignment: .top, spacing: Space.s) {
            Image(systemName: SetupWords.symbol(need.kind)).foregroundStyle(.secondary).frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                    if need.kind == "node" || need.kind == "mcp" {     // an extension: its page (MB-660)
                        RefLink(need.name ?? need.id, Ref.ext(need.id)).font(.subheadline.weight(.semibold))
                    } else {
                        Text(need.name ?? need.id).font(.subheadline.weight(.semibold))
                    }
                    if let version = need.version {
                        Text(version).font(.mono(.caption)).foregroundStyle(.tertiary)
                    }
                    RequiredBadge(required: need.required)
                    if SetupWords.unverified(need) {     // the warning below names it: this says why
                        CommunityBadge()
                    } else if let tier = need.tier.flatMap(Marketplace.Tier.init(rawValue:)) {
                        TierBadge(tier: tier)
                    }
                }
                Text(RefLinks.linked(SetupWords.state(need, in: setup), [(setup.machine, Ref.machine(setup.machine))]))
                    .font(.caption.weight(ready ? .regular : .medium))
                    .foregroundStyle(ready ? AnyShapeStyle(.secondary) : AnyShapeStyle(need.required ? Tone.needsYou : Tone.warm))
                    .fixedSize(horizontal: false, vertical: true)
                if let why = need.why {
                    Text(why).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("setup-need-\(need.id)")
    }
}

/// A setup card's words (shared, and tested).
enum SetupWords {
    static func symbol(_ kind: String) -> String {
        switch kind {
        case "node": "desktopcomputer"
        case "mcp": "server.rack"
        case "harness": "terminal"
        case "core": "cloud"
        default: "puzzlepiece.extension"
        }
    }

    /// Where it stands on the agent's machine, then what Approve does about it: "Not on studio · Approve installs it".
    static func state(_ need: Approval.Setup.Need, in setup: Approval.Setup) -> String {
        let machine = setup.machine
        let now: String = switch need.state {
        case "ok": need.kind == "node" || need.kind == "harness" ? "Ready on \(MachineNames.shared.name(machine))" : "Ready"
        case "missing": need.kind == "mcp" ? "Not given to @\(setup.agent) yet" : "Not on \(MachineNames.shared.name(machine))"
        case "outdated": "Older than \(need.version ?? "it asks for") on \(MachineNames.shared.name(machine))"
        case "not_in_catalogue": "Not in the workspace's extensions"
        case "unsupported": "Doesn't run on \(MachineNames.shared.name(machine))"
        case "unconnected": "Not connected"
        case let other: other.replacingOccurrences(of: "_", with: " ").capitalized
        }
        let then: String? = switch need.action {
        case "add": "Approve adds it"
        case "install": "Approve installs it on \(MachineNames.shared.name(machine))"
        case "upgrade": "Approve upgrades it on \(MachineNames.shared.name(machine))"
        case "grant": "Approve gives it to @\(setup.agent)"
        case "connect": "Connect it in Settings › Extensions"
        case nil where need.state != "ok" && !need.required: "Skipped: @\(setup.agent) is told how to ask for it"
        default: nil
        }
        return then.map { now + " · " + $0 } ?? now
    }

    /// From a publisher Pointman hasn't verified: community, or a tier this app doesn't know (badged Community).
    static func unverified(_ need: Approval.Setup.Need) -> Bool {
        guard let tier = need.tier else { return false }
        return tier != Marketplace.Tier.official.rawValue && tier != Marketplace.Tier.verified.rawValue
    }

    /// "opendesign is from an unverified publisher: …"
    static func warning(_ needs: [Approval.Setup.Need]) -> String {
        warning(names: needs.map { $0.name ?? $0.id })
    }

    /// The same for any names: a setup card's needs, an upgrade card's dependencies.
    static func warning(names: [String]) -> String {
        let list = ExtensionList.list(names)
        return names.count == 1
            ? "\(list) is from a publisher Pointman hasn't verified, and nobody here has checked it. Approve only if you trust them."
            : "\(list) are from publishers Pointman hasn't verified, and nobody here has checked them. Approve only if you trust them."
    }
}

// MARK: - the push

/// "mac-m4 asks to act as you" (core's push, `{"approval": "apr_N"}`, category `approval`): its card, read from
////// node | mcp | harness | core again, approving at once when the notification's Approve opened it. Says so when it's decided or gone.
struct ApprovalSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let asked: ApprovalAsked
    @State private var loaded = false
    @State private var missing = false
    /// as/// node | mcp | harness | core has it, decided on another device or not
    @State private var fetched: Approval?
    #if os(macOS)
    @FocusState private var focused: Bool
    #endif

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: Space.m) {
                    if let a = model.approvals.first(where: { $0.id == asked.id }) ?? fetched {
                        ApprovalCard(approval: a, selected: true, approveNow: asked.approving && loaded, showsRoutes: true)
                            .id(loaded)                      // its task runs again once it's read
                    } else if !model.canOpenTerminals {
                        Text("Only the workspace's owners approve commands.").foregroundStyle(.secondary)
                    } else {
                        Text(missing ? "That approval isn't yours, or it's gone." : "…").foregroundStyle(.secondary)
                    }
                }
                .padding(Space.m)
                .frame(maxWidth: .infinity, alignment: .leading)
                #if os(macOS)
                // Return approves and ⌫ denies, as in Needs you (list.reply, list.deny); Escape closes it
                .focusable().focusEffectDisabled().focused($focused)
                .onAppear { focused = true }
                .onKeyPress(phases: .down) { _ in
                    guard case .act(let id) = Keys.shared.pressed(in: "list"),
                          let a = model.approvals.first(where: { $0.id == asked.id }), a.isOpen() else { return .ignored }
                    switch id {
                    case "list.reply": model.approvalPress = ApprovalPress(.approve, a.id)
                    case "list.deny": model.approvalPress = ApprovalPress(.deny, a.id)
                    default: return .ignored
                    }
                    return .handled
                }
                #endif
            }
            .navigationTitle("Approve")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            #else
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } } }   // Return approves
            #endif
        }
        #if os(macOS)
        .frame(minWidth: 460, minHeight: 360)
        #endif
        .task { await load() }
    }

    private func load() async {
        defer { loaded = true }
        guard let api = model.api, model.canOpenTerminals else { return }
        let v1 = BoardV1(api)
        guard let ws = try? await model.workspaceID(v1) else { return }
        do {
            let a = try await v1.approval(asked.id, in: ws)
            fetched = a
            model.keepApproval(a)
        } catch {
            missing = model.approvals.first { $0.id == asked.id } == nil
        }
    }
}
