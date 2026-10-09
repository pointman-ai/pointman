import SwiftUI

// A spawn into a folder its machine's node doesn't let agents run in, as a card (James, thread 1018 [6064];
// core's half shipwright's 700cca0, [6072]). An owner's Allow signs `folder.allow` with this device's key, as
// a permission card's Approve does, and the node checks it against the devices pinned there before it adds
// the folder and the agent starts there. Not now, unsigned, or nobody before the deadline (counted down on
// the card): the agent starts in its node's own folder, `~/agents/<name>`, instead. The card follows
// `folder.updated`. By keyboard too (James, 5179 [5994]): with the card's post selected (⇧Tab, ↑/↓), A
// allows and N says not now. Shared with the Mac (SwiftUI only).

/// `folder` on a post: the folder, whose node, the agent, and how it stands.
struct SpawnFolderCard: Codable, Hashable {
    let id: String                   // fold_3
    let machine: String
    let folder: String               // ~/Documents/sheepbench
    let agent: String                // a handle
    var askedBy: String? = nil       // a handle
    var state: String                // open | approved | added | declined | expired | failed
    var deadline: Double? = nil      // seconds since 1970
    var instead: String              // ~/agents/<agent>
    var decidedBy: String? = nil
    var device: String? = nil
    var result: String? = nil

    var isOpen: Bool { state == "open" }
    /// allowed, and its node is adding it
    var isAdding: Bool { state == "approved" }
    var isAdded: Bool { state == "added" }
    /// declined, expired or failed: the agent starts in `instead`
    var wentInstead: Bool { ["declined", "expired", "failed"].contains(state) }
}

enum FolderSigning {
    /// What Allow signs (core's check, 700cca0): the card's request, machine and folder, with the
    /// workspace, time and a fresh nonce SignedPayload adds.
    static func allowPayload(_ f: SpawnFolderCard, ws: String, now: Date = Date(),
                             nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: f.machine, ["op": "folder.allow", "request": f.id, "folder": f.folder],
                               now: now, nonce: nonce)
    }

    /// "2:41" left, or nil once it's past
    static func left(until deadline: Double?, now: Date = Date()) -> String? {
        guard let deadline else { return nil }
        let s = Int(deadline - now.timeIntervalSince1970)
        guard s > 0 else { return nil }
        return String(format: "%d:%02d", s / 60, s % 60)
    }
}

extension Notification.Name {
    /// A card's keys from the thread (the Mac's selected post): `object` is a FolderCardKey.
    static let folderCardKey = Notification.Name("folderCardKey")
    /// the same for a permission card
    static let permissionCardKey = Notification.Name("permissionCardKey")
}

/// A selected post's A or N, for its folder or permission card.
struct FolderCardKey {
    let message: Int
    let allow: Bool
}

struct FolderCard: View {
    @Environment(AppModel.self) private var model
    let message: Message
    let folder: SpawnFolderCard
    /// the card as core answered the tap, before the event or the thread's reload has it
    @State private var answered: SpawnFolderCard?
    @State private var sending = false
    @State private var late: String?

    /// the newest of what came with the post and what the tap's answer said: a card only moves on
    private var f: SpawnFolderCard {
        guard let answered else { return folder }
        return Self.rank(answered) >= Self.rank(folder) ? answered : folder
    }

    static func rank(_ f: SpawnFolderCard) -> Int {
        switch f.state { case "open": return 0; case "approved": return 1; default: return 2 }
    }

    var body: some View {
        let canDecide = f.isOpen && model.canOpenTerminals
        VStack(alignment: .leading, spacing: 6) {
            header(canDecide: canDecide)
            Text(f.folder)
                .font(.callout.monospaced())
                .foregroundStyle(f.isOpen || f.isAdding ? .primary : .secondary)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8).padding(.vertical, 6)
                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
                .accessibilityIdentifier("folder-path")
            detail
            if f.wentInstead, let result = f.result, !result.isEmpty {
                Text(result).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if let late { Text(late).font(.caption).foregroundStyle(.secondary) }
            if canDecide { buttons }
        }
        .padding(10)
        .frame(maxWidth: 520, alignment: .leading)
        .statusCard(tone, quiet: !(f.isOpen || f.isAdding))
        .animation(.easeInOut(duration: 0.2), value: f)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("folder-card")
        .task(id: f.state) { if f.isAdding { await follow() } }
        .onReceive(NotificationCenter.default.publisher(for: .folderCardKey)) { note in
            guard let key = note.object as? FolderCardKey, key.message == message.id, canDecide, !sending else { return }
            Task { if key.allow { await allow() } else { await decline() } }
        }
    }

    private var tone: Color { f.isOpen || f.isAdding ? Tone.warm : f.isAdded ? Tone.done : Color.primary }

    /// where it runs, and while it's open, the countdown to starting in its node's own folder
    @ViewBuilder private var detail: some View {
        if f.isOpen {
            TimelineView(.periodic(from: .now, by: 1)) { context in
                if let left = FolderSigning.left(until: f.deadline, now: context.date) {
                    Text("@\(f.agent) on \(f.machine). Unless it's allowed, it starts in \(f.instead) in \(left).")
                } else {
                    Text("@\(f.agent) on \(f.machine). It's starting in \(f.instead) now.")
                }
            }
            .font(.caption).foregroundStyle(.secondary).monospacedDigit()
            .fixedSize(horizontal: false, vertical: true)
        } else {
            Text("@\(f.agent) on \(f.machine)").font(.caption).foregroundStyle(.secondary)
        }
    }

    @ViewBuilder
    private func header(canDecide: Bool) -> some View {
        Group {
            if f.isAdded {
                Label("\(who) allowed it: @\(f.agent) works here", systemImage: "checkmark.circle.fill").foregroundStyle(Tone.done)
            } else if f.isAdding {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text("\(who) allowed it: adding it on \(f.machine)…")
                }
                .foregroundStyle(Tone.warm)
            } else if f.state == "declined" {
                Label("\(who) said not now: @\(f.agent) works in \(f.instead)", systemImage: "xmark.circle").foregroundStyle(.secondary)
            } else if f.state == "expired" {
                Label("No one answered: @\(f.agent) works in \(f.instead)", systemImage: "clock.badge.xmark").foregroundStyle(.secondary)
            } else if f.state == "failed" {
                Label("\(f.machine) couldn't add it: @\(f.agent) works in \(f.instead)", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.secondary)
            } else if canDecide {
                Label("\(asker) spawned @\(f.agent) into a folder \(f.machine) doesn't allow yet", systemImage: "folder.badge.questionmark")
                    .foregroundStyle(Tone.warm)
            } else {
                Label("Waiting on a workspace owner", systemImage: "hourglass").foregroundStyle(.secondary)
            }
        }
        .font(.caption.weight(.semibold))
        .fixedSize(horizontal: false, vertical: true)
    }

    /// "You", "@james", "Someone"
    private var who: String {
        guard let by = f.decidedBy else { return "Someone" }
        return by == model.me?.handle ? "You" : "@\(by)"
    }

    private var asker: String { f.askedBy.map { "@\($0)" } ?? "Someone" }

    /// Allow (signed, behind Touch ID or Face ID) and Not now. A device with no key can't sign, so it says
    /// where to allow it instead of offering a button that can't work.
    @ViewBuilder
    private var buttons: some View {
        if DeviceKey.available {
            HStack(spacing: Space.m) {
                Button { Task { await allow() } } label: {
                    HStack(spacing: 6) {
                        if sending { ProgressView().controlSize(.small) }
                        Text("Allow")
                    }
                    #if os(iOS)
                    .frame(minHeight: 32)
                    #endif
                }
                .buttonStyle(.borderedProminent).tint(Tone.warm)
                .disabled(sending)
                .help("Adds \(f.folder) on \(f.machine) for agents, signed by this device. Keyboard: select the post, then A")
                .accessibilityHint("Signs it with this device's key. Asks for \(TerminalGate.name) first")
                .accessibilityIdentifier("folder-allow")
                Button("Not now") { Task { await decline() } }
                    .buttonStyle(.bordered)
                    .disabled(sending)
                    .help("@\(f.agent) works in \(f.instead) instead. Keyboard: select the post, then N")
                    .accessibilityIdentifier("folder-decline")
            }
            #if os(iOS)
            .controlSize(.large)
            #endif
            .clickable()
            .padding(.top, 2)
        } else {
            Text("This device has no key to sign with: allow it from a paired iPhone, iPad or Mac.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func allow() async {
        guard let api = model.api, !sending, f.isOpen, DeviceKey.available else { return }
        sending = true
        defer { sending = false }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            // signed by this device, so the node adds it only for a device pinned there
            let context = try await TerminalGate.unlock("Let agents run in \(f.folder) on \(f.machine)")
            let signed = try TerminalSigning.sign(try FolderSigning.allowPayload(f, ws: ws), context: context)
            answered = try await v1.allowFolder(f.id, signed: signed, in: ws)
            late = nil
        } catch is CancellationError {
            return                                               // Touch ID cancelled: nothing sent
        } catch let e as BoardV1.Failure where e.status == 409 {
            await settled(v1, message: e.message)
        } catch {
            model.notice = "Couldn't allow it: \(LoadFailure(error).message)"
        }
    }

    private func decline() async {
        guard let api = model.api, !sending, f.isOpen else { return }
        sending = true
        defer { sending = false }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            answered = try await v1.declineFolder(f.id, in: ws)
            late = nil
        } catch let e as BoardV1.Failure where e.status == 409 {
            await settled(v1, message: e.message)
        } catch {
            model.notice = "Couldn't answer it: \(LoadFailure(error).message)"
        }
    }

    /// 409: answered before the tap, or its node isn't on the stream: show what it is now, and why.
    private func settled(_ v1: BoardV1, message: String) async {
        if let ws = try? await model.workspaceID(v1), let now = try? await v1.folderCard(f.id, in: ws) {
            answered = now
            late = now.isOpen ? message : "It was already answered before your tap."
        } else {
            late = message
        }
    }

    /// Allowed: the node adds it at once, and `folder.updated` says so. Ask a few times as well, in case
    /// the event doesn't reach this app (a backgrounded phone).
    private func follow() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        for wait in [1, 2, 3, 5, 8] {
            try? await Task.sleep(for: .seconds(wait))
            guard !Task.isCancelled, f.isAdding else { return }
            if let ws = try? await model.workspaceID(v1), let now = try? await v1.folderCard(f.id, in: ws), !now.isAdding {
                answered = now
                return
            }
        }
    }
}
