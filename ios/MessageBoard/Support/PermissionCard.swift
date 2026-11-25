import SwiftUI

// A permission rule asked for in ~/.claude/settings.json, as a card (MB-336; docs/dev/permissions.md,
// James in channel 4841 [5113]). An agent (or `pointman permissions request`) names one rule; core
// posts it with `permission` on the post. Approve signs `permission.add` with this device's key, as a
// terminal's open is signed, and core hands the signature to the machine's node unchanged, which checks
// it against the devices pinned there before it writes the rule. Not now declines it, unsigned. The card
// follows `permission.updated`: approved, then added (or failed, with the node's message), or declined.
// Owners decide (core refuses anyone else). Shared with the Mac (SwiftUI only).

/// `permission` on a post: the rule, where it goes, who asked and why, and how it stands.
struct PermissionRequest: Codable, Hashable {
    let id: String                   // perm_12
    let rule: String
    let list: String                 // permissions.allow | permissions.ask | permissions.deny | autoMode.allow | autoMode.environment
    let machine: String
    let file: String                 // ~/.claude/settings.json
    var why: String? = nil
    var askedBy: String? = nil       // a handle
    var state: String                // open | approved | added | failed | declined
    var decidedBy: String? = nil     // a handle
    var device: String? = nil        // the fingerprint that signed it
    var result: String? = nil        // the node's message

    var isOpen: Bool { state == "open" }
    /// approved and on its way to the node
    var isAdding: Bool { state == "approved" }
    var isAdded: Bool { state == "added" }
    var isFailed: Bool { state == "failed" }
    var isDeclined: Bool { state == "declined" }

    /// "Allow", "Ask first", "Deny"…: what the rule will do, said plainly
    var listName: String {
        switch list {
        case "permissions.allow": return "Allow"
        case "permissions.ask": return "Ask first"
        case "permissions.deny": return "Deny"
        case "autoMode.allow": return "Auto mode: allow"
        case "autoMode.environment": return "Auto mode: trusted"
        default: return list
        }
    }
}

enum PermissionSigning {
    /// What Approve signs (permissions.md, "What's signed"): the card's request, rule, list and file,
    /// with the workspace, machine, time and a fresh nonce SignedPayload adds.
    static func addPayload(_ p: PermissionRequest, ws: String, now: Date = Date(),
                           nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: p.machine,
                               ["op": "permission.add", "request": p.id, "rule": p.rule, "list": p.list, "file": p.file],
                               now: now, nonce: nonce)
    }
}

extension Notification.Name {
    /// A permission card's keys from the channel (the Mac's selected post): `object` is a PermissionCardKey.
    static let permissionCardKey = Notification.Name("permissionCardKey")
    /// Return on the Mac's selected post, for its decision card's "Sign in to <it>" (EXT-173): `object` is its id.
    static let decisionSignInKey = Notification.Name("decisionSignInKey")
}

/// A selected post's A or N, for its permission card.
struct PermissionCardKey {
    let message: Int
    let allow: Bool
}

struct PermissionCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let permission: PermissionRequest
    /// the card as core answered the tap, before the event or the channel's reload has it
    @State private var answered: PermissionRequest?
    @State private var sending: Bool = false
    /// sent again after a lost connection, and that's taken a while (TryingAgain)
    @State private var tryingAgain = false
    @State private var late: String?

    /// the newest of what came with the post and what the tap's answer said: a card only moves on
    private var p: PermissionRequest {
        guard let answered else { return permission }
        return Self.rank(answered) >= Self.rank(permission) ? answered : permission
    }

    static func rank(_ p: PermissionRequest) -> Int {
        switch p.state { case "open": return 0; case "approved": return 1; default: return 2 }
    }

    var body: some View {
        let canDecide = p.isOpen && model.canOpenTerminals
        VStack(alignment: .leading, spacing: 6) {
            header(canDecide: canDecide)
            Text(p.rule)
                .font(.mono(.callout))
                .foregroundStyle(p.isOpen || p.isAdding ? .primary : .secondary)
                .lineLimit(6)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8).padding(.vertical, 6)
                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
                .accessibilityIdentifier("permission-rule")
            Text(RefLinks.linked("\(p.listName) · \(p.file) on \(MachineNames.shared.name(p.machine))", [(p.machine, Ref.machine(p.machine))]))   // MB-660
                .font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if let why = p.why, !why.isEmpty {
                Text(why).font(.callout).fixedSize(horizontal: false, vertical: true)
            }
            if p.isFailed, let result = p.result, !result.isEmpty {
                Text(result).font(.mono(.caption)).foregroundStyle(.secondary).textSelection(.enabled)
            }
            if canDecide { buttons }
            if canDecide, sending, tryingAgain { TryingAgainLine() }
            if let late {               // by the buttons, where the tap was: a grey caption read as nothing happening
                Label(late, systemImage: "exclamationmark.circle")    // (James, channel 1018 [13727], [13732])
                    .font(.callout).foregroundStyle(Tone.warm)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("permission-late")
            }
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(tone, quiet: !(p.isOpen || p.isAdding))
        .animation(.easeInOut(duration: 0.2), value: p)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("permission-card")
        .task(id: p.state) { if p.isAdding { await follow() } }
        // by keyboard: the channel's selected post, A approves, N says not now
        .onReceive(NotificationCenter.default.publisher(for: .permissionCardKey)) { note in
            guard let key = note.object as? PermissionCardKey, key.message == message.id, canDecide, !sending else { return }
            Task { if key.allow { await approve() } else { await decline() } }
        }
    }

    private var tone: Color { p.isOpen || p.isAdding ? Tone.warm : p.isAdded ? Tone.done : Color.primary }

    @ViewBuilder
    private func header(canDecide: Bool) -> some View {
        Group {
            if p.isAdded {
                Label { people("\(who) approved it: added on \(MachineNames.shared.name(p.machine))") } icon: { Image(systemName: "checkmark.circle.fill") }
                    .foregroundStyle(Tone.done)
            } else if p.isAdding, !machineOnline {   // kept by core till its node is back (1018 [13734])
                Label { people("\(who) approved it: it's added when \(MachineNames.shared.name(p.machine)) is back") } icon: { Image(systemName: "clock") }
                    .foregroundStyle(Tone.warm)
            } else if p.isAdding {
                HStack(spacing: 6) {
                    MarkLoader().controlSize(.small)
                    people("\(who) approved it: adding on \(MachineNames.shared.name(p.machine))…")
                }
                .foregroundStyle(Tone.warm)
            } else if p.isFailed {
                Label { people("\(who) approved it, but \(MachineNames.shared.name(p.machine)) couldn't add it") } icon: { Image(systemName: "exclamationmark.triangle") }
                    .foregroundStyle(.secondary)
            } else if p.isDeclined {
                Label { people("\(who) said not now") } icon: { Image(systemName: "xmark.circle") }.foregroundStyle(.secondary)
            } else if canDecide {
                Label { people("\(asker) asks for a permission rule") } icon: { Image(systemName: "lock.shield") }.foregroundStyle(Tone.warm)
            } else {
                Label("Waiting on a workspace owner", systemImage: "hourglass").foregroundStyle(.secondary)
            }
        }
        .font(.caption.weight(.semibold))
    }

    /// "You", "@james", "Someone"
    private var who: String {
        guard let by = p.decidedBy else { return "Someone" }
        return by == model.me?.handle ? "You" : "@\(by)"
    }

    private var asker: String { (p.askedBy ?? message.author?.handle).map { "@\($0)" } ?? "An agent" }

    /// a header's line with who decided and who asked links to their profiles (MB-610)
    private func people(_ line: String) -> Text {
        let decider = p.decidedBy.flatMap { $0 == model.me?.handle ? nil : $0 }
        return Text(PeopleLinks.linked(line, [(who, decider), (asker, p.askedBy ?? message.author?.handle)]))
    }

    /// whether the rule's machine has a node on now, as Machines has it (one this app doesn't know of: as if on)
    private var machineOnline: Bool { model.machines.first { $0.machine == p.machine }?.online ?? true }

    /// Approve (signed by this device) and Not now. A device with no key can't sign, so it
    /// says where to approve instead of offering a button that can't work.
    @ViewBuilder
    private var buttons: some View {
        if DeviceKey.available {
            HStack(spacing: Space.m) {
                Button { Task { await approve() } } label: {
                    HStack(spacing: 6) {
                        if sending { MarkLoader().controlSize(.small) }
                        Text("Approve")
                    }
                    #if os(iOS)
                    .frame(minHeight: 32)
                    #endif
                }
                .inkButton()
                .disabled(sending)
                .accessibilityHint("Signs it with this device's key")
                .accessibilityIdentifier("permission-approve")
                Button("Not now") { Task { await decline() } }
                    .buttonStyle(.bordered)
                    .disabled(sending)
                    .accessibilityIdentifier("permission-decline")
            }
            #if os(iOS)
            .controlSize(.large)
            #endif
            .clickable()
            .padding(.top, 2)
        } else {
            Text("This device has no key to sign with: approve it from a paired iPhone, iPad or Mac.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func approve() async {
        guard let api = model.api, !sending else { return }
        sending = true
        defer { sending = false; tryingAgain = false }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            // signed by this device (as a terminal's open), so the node writes it for a device that's in
            let signed = try TerminalSigning.sign(try PermissionSigning.addPayload(p, ws: ws))
            answered = try await TryingAgain.watch({ tryingAgain = $0 }) { try await v1.approvePermission(p.id, signed: signed, in: ws) }
            late = nil
        } catch is CancellationError {
            return
        } catch let e as BoardV1.Failure where e.status == 409 {
            await settled(v1, approving: true)
        } catch {
            model.notice = "Couldn't approve it: \(LoadFailure(error).message)"
        }
    }

    private func decline() async {
        guard let api = model.api, !sending else { return }
        sending = true
        defer { sending = false; tryingAgain = false }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            answered = try await TryingAgain.watch({ tryingAgain = $0 }) { try await v1.declinePermission(p.id, in: ws) }
            late = nil
        } catch let e as BoardV1.Failure where e.status == 409 {
            await settled(v1, approving: false)
        } catch {
            model.notice = "Couldn't decline it: \(LoadFailure(error).message)"
        }
    }

    /// 409: decided by someone else before the tap, or its machine's node isn't taking it: show what it is now.
    private func settled(_ v1: BoardV1, approving: Bool) async {
        let ws = try? await model.workspaceID(v1)
        let (now, line) = await Self.afterRefusal(p, approving: approving, v1: v1, ws: ws, me: model.me?.handle)
        if let now { answered = now }
        late = line
    }

    /// The request as core has it after its 409, and what to say by the buttons. Decided as the tap asked (approved
    /// after Approve, declined after Not now) by you, it was this tap: its first send got there and only the answer was
    /// lost, so Wire sent it again (loupe, 1018 [14322]). That's done, with nothing to say; approved, it's followed.
    static func afterRefusal(_ p: PermissionRequest, approving: Bool, v1: BoardV1, ws: String?,
                             me: String?) async -> (PermissionRequest?, String?) {
        guard let ws, let now = try? await v1.permission(p.id, in: ws) else {
            return (nil, "\(MachineNames.shared.name(p.machine)) isn't taking permission rules right now.")
        }
        if now.isOpen { return (now, "\(MachineNames.shared.name(p.machine)) isn't taking permission rules right now.") }
        let asTapped = approving ? !now.isDeclined : now.isDeclined
        return (now, asTapped && (now.decidedBy == nil || now.decidedBy == me) ? nil : "It was already decided before your tap.")
    }

    /// Approved: the node adds it at once, and `permission.updated` says so. Ask a few times as well, in
    /// case the event doesn't reach this app (a backgrounded phone).
    private func follow() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        for wait in [1, 2, 3, 5, 8] {
            try? await Task.sleep(for: .seconds(wait))
            guard !Task.isCancelled, p.isAdding else { return }
            if let ws = try? await model.workspaceID(v1), let now = try? await v1.permission(p.id, in: ws), !now.isAdding {
                answered = now
                return
            }
        }
    }
}
