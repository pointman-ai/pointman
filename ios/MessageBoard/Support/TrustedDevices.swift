import SwiftUI

// Settings › Devices (MB-323, D3 of "Approving a device from one the machine trusts" in
// docs/dev/terminals-signing.md; James picked option 1, thread 4555 [4716]): your devices, and the
// machines that trust each one (each machine's node says which devices it has pinned, in its heartbeat).
// On a machine that trusts this device, your other devices get **Trust on …**: this device signs
// `device.allow` with the other's fingerprint, as it signs a terminal's open, and core hands that to the
// machine's node unchanged. The node pins the key core lists under that fingerprint. **Remove from …**
// signs `device.remove`. Core can't do either alone, since only a device the machine trusts can sign.
// Shared with the Mac.

extension BoardV1 {
    typealias MyDevice = Components.Schemas.DeviceOut

    /// Your devices' keys, as their apps registered them (`current`: this app's).
    func myDevices() async throws -> [MyDevice] {
        switch try await client.listDevices() {
        case .ok(let ok): return try ok.body.json
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks `machine`'s node to trust the device `signed` names: the job core queued for it (202),
    /// followed as any job is. 409: its node isn't on the stream taking device approvals; 403: that's
    /// someone else's device.
    func trustDevice(on machine: String, signed: SignedRequest, in ws: String) async throws -> Job {
        let body = Components.Schemas.DeviceApproval(signed: Self.signed(signed))
        switch try await client.trustDevice(path: .init(machine: machine, ws: ws), body: .json(body)) {
        case .accepted(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that approval.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks `machine`'s node to stop trusting `fingerprint`, as trusting one is asked.
    func untrustDevice(_ fingerprint: String, on machine: String, signed: SignedRequest, in ws: String) async throws -> Job {
        let body = Components.Schemas.DeviceApproval(signed: Self.signed(signed))
        switch try await client.untrustDevice(path: .init(machine: machine, fingerprint: fingerprint, ws: ws), body: .json(body)) {
        case .accepted(let ok): return try ok.body.json
        case .unprocessableContent: throw Failure.invalid("Core couldn't take that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

enum DeviceApproval {
    static let allow = "device.allow"
    static let remove = "device.remove"

    /// What Trust on … and Remove from … sign (terminals-signing.md, "What's signed"): the op and the
    /// other device's fingerprint, with the workspace, machine, time and a fresh nonce.
    static func payload(_ op: String, device: String, machine: String, ws: String, now: Date = Date(),
                        nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: machine, ["op": op, "device": device], now: now, nonce: nonce)
    }

    /// "D8B2-…" in the form core and the nodes write fingerprints: uppercase, in fours.
    static func plain(_ fp: String) -> String {
        let chars = Array(fp.uppercased().filter { $0.isLetter || $0.isNumber })
        return stride(from: 0, to: chars.count, by: 4).map { String(chars[$0..<min($0 + 4, chars.count)]) }.joined(separator: "-")
    }
}

/// Where each device is trusted, and what this one can sign about it. A device can approve or remove
/// another only on a machine that trusts it already.
struct DeviceTrust: Equatable {
    /// machine → the fingerprints its node has pinned
    let pinned: [String: [String]]
    /// this device's fingerprint (nil: it has no key)
    let me: String?

    init(pinned: [String: [String]], me: String?) {
        self.pinned = pinned.mapValues { $0.map(DeviceApproval.plain) }
        self.me = me.map(DeviceApproval.plain)
    }

    /// The machines that trust `fp`, by name.
    func trusting(_ fp: String) -> [String] {
        let fp = DeviceApproval.plain(fp)
        return pinned.filter { $0.value.contains(fp) }.keys.sorted()
    }

    /// Where this device can sign for the others: the machines that trust it.
    var mine: [String] { me.map(trusting) ?? [] }

    /// Trust on …: machines that trust this device and not `fp` yet.
    func canTrust(_ fp: String) -> [String] {
        let fp = DeviceApproval.plain(fp)
        return mine.filter { !(pinned[$0] ?? []).contains(fp) }
    }

    /// Remove from …: machines that trust both this device and `fp`. Not this device itself: that's for
    /// another of your devices (or `pointman devices remove` on the machine), so a slip here can't cut
    /// this one off, and it's never a machine's last device, which its node refuses.
    func canRemove(_ fp: String) -> [String] {
        let fp = DeviceApproval.plain(fp)
        guard fp != me else { return [] }
        return mine.filter { (pinned[$0] ?? []).contains(fp) }
    }

    /// Fingerprints a machine that trusts this device has pinned that aren't among `known` (your
    /// devices on the board): a key of yours that's been replaced (a Mac's after 7a72071), or another
    /// owner's device. Machine → fingerprints, only where there are some.
    func others(known: [String]) -> [(machine: String, fingerprints: [String])] {
        let known = Set(known.map(DeviceApproval.plain))
        return mine.compactMap { m in
            let rest = (pinned[m] ?? []).filter { !known.contains($0) }
            return rest.isEmpty ? nil : (m, rest)
        }
    }

    static func == (a: DeviceTrust, b: DeviceTrust) -> Bool { a.pinned == b.pinned && a.me == b.me }
}

struct TrustedDevicesSection: View {
    @Environment(AppModel.self) private var model
    @State private var devices: [BoardV1.MyDevice] = []
    @State private var machines: [MachineKey] = []
    @State private var me: String?
    @State private var problem: String?
    /// core says where devices are trusted (`devices` on each machine, D2); nil until loaded
    @State private var reported: Bool?
    /// what a node said it pins after a job (its result's `devices`), until its heartbeat reaches core
    @State private var fresh: [String: (devices: [String], at: Date)] = [:]
    /// a change on its way, or its outcome: "fingerprint machine" → what to show
    @State private var progress: [String: Progress] = [:]

    struct Progress: Equatable {
        var words: String
        var running: Bool
        var failed = false
    }

    private var trust: DeviceTrust {
        var pinned: [String: [String]] = [:]
        for m in machines { pinned[m.machine] = m.devices ?? [] }
        for (m, f) in fresh where Date().timeIntervalSince(f.at) < 90 { pinned[m] = f.devices }
        return DeviceTrust(pinned: pinned, me: me)
    }

    var body: some View {
        if model.canOpenTerminals && DeviceKey.available {
            let trust = trust
            Section {
                if reported == false {
                    Text("This board doesn't say yet which machines trust which devices.").foregroundStyle(.secondary)
                } else if devices.isEmpty && problem == nil {
                    Text("None yet").foregroundStyle(.secondary)
                }
                ForEach(reported == false ? [] : devices, id: \.id) { d in
                    DeviceTrustRow(name: d.name, fingerprint: d.fingerprint, isThis: me.map { DeviceApproval.same($0, d.fingerprint) } ?? false,
                                   trust: trust, progress: progress,
                                   change: { op, machine in Task { await change(op, d.fingerprint, name: d.name, on: machine) } })
                }
                ForEach(trust.others(known: devices.map(\.fingerprint)), id: \.machine) { other in
                    ForEach(other.fingerprints, id: \.self) { fp in
                        DeviceTrustRow(name: nil, fingerprint: fp, isThis: false, trust: trust, progress: progress, onlyOn: other.machine,
                                       change: { op, machine in Task { await change(op, fp, name: fp, on: machine) } })
                    }
                }
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                }
            } header: {
                Text("Devices")
            } footer: {
                if reported == true { Text(footer(trust)) }
            }
            .task { await load() }
        }
    }

    private func footer(_ trust: DeviceTrust) -> String {
        if trust.mine.isEmpty {
            return "This device isn't trusted on a machine yet, so it can't approve others. Approve it from a device that is, or run `pointman devices add \(me ?? "…")` on the machine."
        }
        return "A machine that trusts this device takes your others when it signs for them\(DeviceKey.asks ? ", behind \(TerminalGate.name)" : ""). The machine checks the signature itself, so the board can't add a device."
    }

    private func load() async {
        guard let api = model.api else { return }
        me = try? DeviceKey.fingerprint()
        do {
            async let mine = BoardV1(api).myDevices()
            async let keys = api.machineKeys()
            let (d, k) = try await (mine, keys)
            // this device first, then by name
            devices = d.sorted { ($0.current ?? false) != ($1.current ?? false) ? ($0.current ?? false) : $0.name < $1.name }
            machines = k
            reported = k.isEmpty || k.contains { $0.devices != nil }   // a core before D2 leaves `devices` out
            for (m, f) in fresh where machines.first(where: { $0.machine == m }).map({ Set(($0.devices ?? []).map(DeviceApproval.plain)) == Set(f.devices) }) ?? false {
                fresh[m] = nil                            // core has what the node said
            }
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
    }

    /// Signs the change with this device's key (behind Face ID or Touch ID where the key asks), sends
    /// it, and follows the node's job until it says what it did.
    private func change(_ op: String, _ fp: String, name: String, on machine: String) async {
        guard let api = model.api else { return }
        let key = Self.key(fp, machine)
        guard progress[key]?.running != true else { return }
        let v1 = BoardV1(api)
        let doing = op == DeviceApproval.allow ? "Trusting \(name) on \(machine)" : "Removing \(name) from \(machine)"
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            let context = try await TerminalGate.unlock(op == DeviceApproval.allow ? "Trust \(name) on \(machine)" : "Remove \(name) from \(machine)")
            progress[key] = Progress(words: "\(doing)…", running: true)
            let signed = try TerminalSigning.sign(try DeviceApproval.payload(op, device: DeviceApproval.plain(fp), machine: machine, ws: ws),
                                                  context: context)
            let job = op == DeviceApproval.allow
                ? try await v1.trustDevice(on: machine, signed: signed, in: ws)
                : try await v1.untrustDevice(DeviceApproval.plain(fp), on: machine, signed: signed, in: ws)
            await follow(job.id, key: key, machine: machine, ws: ws, v1: v1)
        } catch is CancellationError {
            progress[key] = nil                           // Face ID cancelled: nothing sent
        } catch {
            progress[key] = Progress(words: LoadFailure(error).message, running: false, failed: true)
        }
    }

    /// The node's job, every second for a minute: what it says it did, and the devices it pins now.
    private func follow(_ job: String, key: String, machine: String, ws: String, v1: BoardV1) async {
        for _ in 0..<60 {
            try? await Task.sleep(for: .seconds(1))
            guard let j = try? await v1.job(job, in: ws) else { continue }
            switch j.status {
            case "done":
                if let got = j.result.flatMap({ V1Models.decoded($0, as: Outcome.self) })?.devices {
                    fresh[machine] = (got.map(DeviceApproval.plain), Date())
                }
                progress[key] = Progress(words: j.message ?? "Done", running: false)
                await load()
                return
            case "failed", "cancelled":
                progress[key] = Progress(words: j.message ?? "\(machine) didn't do it.", running: false, failed: true)
                return
            default:
                if j.status == "queued" { progress[key]?.words = "Waiting for \(machine)…" }
            }
        }
        progress[key] = Progress(words: "\(machine) hasn't answered yet: look again in a minute.", running: false, failed: true)
    }

    /// what the node's job result carries (terminals.rs, device_change)
    private struct Outcome: Decodable { let device: String?; let devices: [String]? }

    static func key(_ fp: String, _ machine: String) -> String { "\(DeviceApproval.plain(fp)) \(machine)" }
}

/// One device: where it's trusted, and the buttons this device can sign. A key that isn't among your
/// devices (`name` nil) shows only on `onlyOn`, with Remove.
struct DeviceTrustRow: View {
    let name: String?
    let fingerprint: String
    let isThis: Bool
    let trust: DeviceTrust
    let progress: [String: TrustedDevicesSection.Progress]
    var onlyOn: String? = nil
    let change: (String, String) -> Void
    @State private var removing: String?

    var body: some View {
        let on = trust.trusting(fingerprint)
        let add = onlyOn == nil ? trust.canTrust(fingerprint) : []
        let remove = onlyOn.map { m in trust.canRemove(fingerprint).filter { $0 == m } } ?? trust.canRemove(fingerprint)
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(name ?? "A key that isn't one of your devices").fontWeight(.medium)
                Spacer()
                if isThis {
                    Text("This device").font(.caption).foregroundStyle(.secondary)
                }
            }
            .font(.callout)
            Text(fingerprint).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
            if let onlyOn {
                Text("\(onlyOn) trusts it. It may be a key of yours that's been replaced, or another owner's device.")
                    .font(.caption).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Label(on.isEmpty ? "Not trusted on a machine yet" : "Trusted on \(on.joined(separator: ", "))",
                      systemImage: on.isEmpty ? "lock.slash" : "checkmark.shield")
                    .font(.caption).foregroundStyle(on.isEmpty ? .secondary : Tone.done)
            }
            if !add.isEmpty || !remove.isEmpty {
                FlowButtons(add: add, remove: remove, busy: busy, onTrust: { change(DeviceApproval.allow, $0) },
                            onRemove: { removing = $0 })
            }
            ForEach(progressLines, id: \.machine) { line in
                HStack(spacing: 6) {
                    if line.p.running { ProgressView().controlSize(.small) }
                    Text(line.p.words).font(.caption).foregroundStyle(line.p.failed ? Tone.needsYou : .secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("device-\(fingerprint)")
        .confirmationDialog("Remove \(name ?? fingerprint) from \(removing ?? "")?",
                            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                            titleVisibility: .visible, presenting: removing) { m in
            Button("Remove from \(m)", role: .destructive) { change(DeviceApproval.remove, m) }
            Button("Cancel", role: .cancel) {}
        } message: { m in
            Text(isThis ? "This device won't open terminals or answer questions on \(m) until a device \(m) trusts adds it again."
                        : "\(m) stops taking what \(name ?? fingerprint) signs: no terminals, keys or answers from it there.")
        }
    }

    private var busy: Set<String> {
        Set(progress.filter { $0.value.running && $0.key.hasPrefix(DeviceApproval.plain(fingerprint) + " ") }
            .map { String($0.key.dropFirst(DeviceApproval.plain(fingerprint).count + 1)) })
    }

    private var progressLines: [(machine: String, p: TrustedDevicesSection.Progress)] {
        let prefix = DeviceApproval.plain(fingerprint) + " "
        return progress.filter { $0.key.hasPrefix(prefix) }
            .map { (String($0.key.dropFirst(prefix.count)), $0.value) }
            .filter { onlyOn == nil || $0.0 == onlyOn }
            .sorted { $0.0 < $1.0 }
    }
}

/// Trust on … and Remove from … buttons, wrapping onto more lines when there are many machines.
private struct FlowButtons: View {
    let add: [String]
    let remove: [String]
    let busy: Set<String>
    let onTrust: (String) -> Void
    let onRemove: (String) -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: Space.s) { buttons }
            VStack(alignment: .leading, spacing: Space.s) { buttons }
        }
        .font(.callout)
        .controlSize(.small)
        .clickable()
    }

    @ViewBuilder
    private var buttons: some View {
        ForEach(add, id: \.self) { m in
            Button("Trust on \(m)") { onTrust(m) }
                .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                .disabled(busy.contains(m))
                .accessibilityHint("Signs it with this device's key.\(TerminalGate.asksFirst)")
                .accessibilityIdentifier("device-trust-\(m)")
        }
        ForEach(remove, id: \.self) { m in
            Button("Remove from \(m)…", role: .destructive) { onRemove(m) }
                .buttonStyle(.bordered)
                .disabled(busy.contains(m))
                .accessibilityIdentifier("device-remove-\(m)")
        }
    }
}

extension DeviceApproval {
    static func same(_ a: String, _ b: String) -> Bool { plain(a) == plain(b) }
}
