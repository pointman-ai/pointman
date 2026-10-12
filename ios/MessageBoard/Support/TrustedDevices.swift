import SwiftUI

// Settings › Devices (N3 of "One check per device: joining the network" in docs/dev/terminals-signing.md;
// James, 1018 [7320], [7321], signed approvals [7802]): your devices, and whether each is in. A device is
// checked once, when it joins. One that's in (a root, which a machine pinned itself, or one let in since)
// signs **Let in** for one that's waiting, and every machine trusts a chain of joins back to a device it
// pinned, so the board can't add a device on its own. **Remove** signs a leave: the device, and whatever
// it let in, are out everywhere within a minute. A device that's waiting shows as a card on your others
// (DeviceWaitingCards), with Let in right there. Shared with the Mac.

/// One of your devices as core has it (`GET /v1/me/devices`): its key, and whether it's in.
struct MyDevice: Decodable, Identifiable, Equatable {
    enum State: String, Decodable { case root, joined, waiting }

    let id: String
    let name: String
    /// its public key, X9.63, base64
    let key: String
    let fingerprint: String
    /// registered by this app
    var current = false
    /// nil from a core before N2, which doesn't say
    var state: State?
    /// the fingerprint of the device that let it in
    var approvedBy: String?
    /// the machines that pinned it themselves
    var rootsOn: [String] = []

    var isIn: Bool { state == .root || state == .joined }

    enum CodingKeys: String, CodingKey {
        case id, name, key, fingerprint, current, state
        case approvedBy = "approved_by", rootsOn = "roots_on"
    }

    init(id: String, name: String, key: String, fingerprint: String, current: Bool = false, state: State? = nil,
         approvedBy: String? = nil, rootsOn: [String] = []) {
        self.id = id
        self.name = name
        self.key = key
        self.fingerprint = fingerprint
        self.current = current
        self.state = state
        self.approvedBy = approvedBy
        self.rootsOn = rootsOn
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        key = try c.decode(String.self, forKey: .key)
        fingerprint = try c.decode(String.self, forKey: .fingerprint)
        current = try c.decodeIfPresent(Bool.self, forKey: .current) ?? false
        state = try? c.decodeIfPresent(State.self, forKey: .state)
        approvedBy = try c.decodeIfPresent(String.self, forKey: .approvedBy)
        rootsOn = try c.decodeIfPresent([String].self, forKey: .rootsOn) ?? []
    }
}

/// What Let in and Remove sign (terminals-signing.md, "Roots and joins"): in §3's envelope, but with no
/// `machine`, since a join holds on every machine.
enum DeviceJoin {
    static let join = "device.join"
    static let leave = "device.leave"

    /// Let `device` in: its fingerprint, the key it registered and its name.
    static func joinPayload(_ device: MyDevice, ws: String, now: Date = Date(),
                            nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: nil, ["op": join, "device": plain(device.fingerprint), "key": device.key,
                                                      "name": device.name], now: now, nonce: nonce)
    }

    /// Take `device` out, and whatever it let in.
    static func leavePayload(_ device: MyDevice, ws: String, now: Date = Date(),
                             nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: nil, ["op": leave, "device": plain(device.fingerprint)], now: now, nonce: nonce)
    }

    /// "D8B2-…" in the form core and the nodes write fingerprints: uppercase, in fours.
    static func plain(_ fp: String) -> String {
        let chars = Array(fp.uppercased().filter { $0.isLetter || $0.isNumber })
        return stride(from: 0, to: chars.count, by: 4).map { String(chars[$0..<min($0 + 4, chars.count)]) }.joined(separator: "-")
    }

    static func same(_ a: String, _ b: String) -> Bool { plain(a) == plain(b) }
}

/// What this device can do about your others, from your devices as core has them: Let in a waiting one
/// and Remove any, while this one is in itself.
struct DeviceNetwork: Equatable {
    let devices: [MyDevice]

    /// this app's own
    var this: MyDevice? { devices.first { $0.current } }
    /// core says which devices are in (a core before N2 doesn't)
    var told: Bool { devices.contains { $0.state != nil } }
    var thisIsIn: Bool { this?.isIn == true }

    /// The ones waiting that this device can let in: none while it isn't in itself.
    var waitingForMe: [MyDevice] { thisIsIn ? devices.filter { $0.state == .waiting && !$0.current } : [] }

    /// Let in: any other device of yours with no join yet, a root elsewhere included, so two devices let
    /// each other in once and either can be the one a new machine pins (shipwright, 8284 [8315])
    func canLetIn(_ d: MyDevice) -> Bool { thisIsIn && d.state != nil && d.approvedBy == nil && !d.current }
    /// a signed leave: for a device that's in, this one included
    func canLeave(_ d: MyDevice) -> Bool { thisIsIn && d.isIn }
    /// a waiting device off the list: it was never in, so nothing's signed
    func canForget(_ d: MyDevice) -> Bool { d.state == .waiting && !d.current }

    /// The devices a leave of `d` takes out with it: every one it let in, and every one those let in.
    func leavingWith(_ d: MyDevice) -> [MyDevice] {
        var out: [MyDevice] = []
        var next = [d.fingerprint]
        while let fp = next.popLast() {
            for x in devices where x.approvedBy.map({ DeviceJoin.same($0, fp) }) == true && !out.contains(x) && x != d {
                out.append(x)
                next.append(x.fingerprint)
            }
        }
        return out
    }

    /// This device's old key (it let this one in, under the same name), kept on the board unused.
    func isOldKeyOfThis(_ d: MyDevice) -> Bool {
        guard let this, !d.current, d.name == this.name, let by = this.approvedBy else { return false }
        return DeviceJoin.same(by, d.fingerprint)
    }

    /// Another of your devices that's in: where to let this one in from.
    var letInFrom: MyDevice? { devices.first { $0.isIn && !$0.current } }

    /// "In on mac-m4 only, until it's let in", "In · let in by James's MacBook Pro", both for a root that was let in
    /// too, or "Waiting to be let in"
    func stateLine(_ d: MyDevice) -> String {
        let by = d.approvedBy.map { fp in "let in by " + (devices.first { DeviceJoin.same($0.fingerprint, fp) }?.name ?? DeviceJoin.plain(fp)) }
        switch d.state {
        case .root:
            let on = d.rootsOn.isEmpty ? "the machine that pinned it" : Self.list(d.rootsOn)
            // pinned there, but trusted nowhere else until it's let in: never read as everywhere (as the
            // CLI says it; shipwright, 1018 [8557])
            guard let by else { return "In on \(on) only, until it's let in" }
            return "In · root on \(on) · \(by)"
        case .joined: return (["In"] + [by].compactMap { $0 }).joined(separator: " · ")
        case .waiting: return "Waiting to be let in"
        case nil: return ""
        }
    }

    /// A root with no join: in only where it's pinned, until another device lets it in.
    func inOnlyWherePinned(_ d: MyDevice) -> Bool { d.state == .root && d.approvedBy == nil }

    /// "mac-m4", "mac-m4 and nixos", "mac-m4, nixos and studio"
    static func list(_ names: [String]) -> String {
        guard names.count > 1 else { return names.first ?? "" }
        return names.dropLast().joined(separator: ", ") + " and " + names.last!
    }

    /// This device first, then those that are in, then the waiting ones, each by name.
    static func sorted(_ all: [MyDevice]) -> [MyDevice] {
        func rank(_ d: MyDevice) -> Int { d.current ? 0 : d.isIn ? 1 : 2 }
        return all.sorted { rank($0) != rank($1) ? rank($0) < rank($1) : $0.name < $1.name }
    }
}

extension DeviceRegistration {
    /// Your devices as core has them, in the order Settings shows them.
    static func mine(api: API) async throws -> [MyDevice] {
        DeviceNetwork.sorted(try await send("GET", "v1/me/devices", nil, api: api))
    }

    /// Let in signs `device.join` for a waiting device with this one's key, asking for nothing, and core
    /// keeps it once it has checked who signed (`POST /v1/me/devices/{id}/join`).
    static func letIn(_ device: MyDevice, ws: String, api: API) async throws {
        try await call(request("POST", "v1/me/devices/\(device.id)/join",
                               ["signed": envelope(TerminalSigning.sign(DeviceJoin.joinPayload(device, ws: ws)))], api: api))
    }

    /// Remove signs `device.leave`: core takes it out, with every join that hangs from it (`…/leave`).
    static func leave(_ device: MyDevice, ws: String, api: API) async throws {
        try await call(request("POST", "v1/me/devices/\(device.id)/leave",
                               ["signed": envelope(TerminalSigning.sign(DeviceJoin.leavePayload(device, ws: ws)))], api: api))
    }

    /// A waiting device off your list: it was never in, so there's nothing to sign.
    static func forget(_ device: MyDevice, api: API) async throws {
        try await call(request("DELETE", "v1/me/devices/\(device.id)", nil, api: api))
    }

    /// A kept key that still asks (made before N3) is replaced once, at launch, without leaving the device
    /// waiting (shipwright, 8284 [8334]): a root like James's iPhone would otherwise have nobody in to let it
    /// back, short of pinning it again at each machine. A new key that asks for nothing is made and
    /// registered; the old key, if it's in, signs its join (the one last prompt); only then does the new key
    /// take its place. The old one stays on the board, unused: removing it would take the new one out with
    /// it. One that isn't in comes off, and the new one waits like any new device. Should any step fail, the
    /// new one comes off the board and the old one goes on, to try again next launch.
    static func replaceAskingKey(api: API, ws: String) async {
        guard let old = try? DeviceKey.askingKey() else { return }
        var made: Device?
        do {
            let next = try DeviceKey.makeUnasked()
            let key = next.key.publicKeyX963.base64EncodedString()
            let added: Device = try await send("POST", "v1/me/devices", ["name": name, "key": key, "kind": kind], api: api)
            made = added
            let oldFingerprint = DeviceKey.fingerprint(of: old.publicKeyX963)
            let was = try await mine(api: api).first { DeviceJoin.same($0.fingerprint, oldFingerprint) }
            if was?.isIn == true {
                let device = MyDevice(id: added.id, name: added.name ?? name, key: key, fingerprint: added.fingerprint)
                try await call(request("POST", "v1/me/devices/\(added.id)/join",
                                       ["signed": envelope(try joinSigned(device, by: old, ws: ws))], api: api))
            }
            try DeviceKey.adopt(next.blob)
            UserDefaults.standard.set("\(added.fingerprint) \(signIn(api.token)) \(kind)", forKey: registeredKey)
            if let was, !was.isIn { try? await forget(was, api: api) }
        } catch {
            if let made { try? await call(request("DELETE", "v1/me/devices/\(made.id)", nil, api: api)) }
        }
    }

    /// `device`'s join, signed by `signer` (the key it replaces, or any key that's in).
    static func joinSigned(_ device: MyDevice, by signer: DeviceSigner, ws: String, now: Date = Date(),
                           nonce: String = SignedPayload.nonce()) throws -> SignedRequest {
        let payload = try DeviceJoin.joinPayload(device, ws: ws, now: now, nonce: nonce)
        return SignedRequest(device: DeviceKey.fingerprint(of: signer.publicKeyX963), payload: payload,
                             signature: try signer.sign(Data((DeviceKey.domain + payload).utf8)).base64EncodedString())
    }

    static func envelope(_ s: SignedRequest) -> [String: String] {
        ["device": s.device, "payload": s.payload, "signature": s.signature]
    }

    /// One call to core with the app's token, as `send` makes it.
    static func request(_ method: String, _ path: String, _ body: [String: Any]?, api: API) throws -> URLRequest {
        var req = URLRequest(url: api.baseURL.appending(path: path))
        req.httpMethod = method
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body, options: [.sortedKeys])
        }
        return req
    }

    /// Sends it, core's message as the error; what it answers otherwise isn't read.
    private static func call(_ req: URLRequest) async throws {
        let (data, response) = try await API.session.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            struct Envelope: Decodable { struct E: Decodable { let message: String }; let error: E }
            throw VaultWrite.Problem((try? JSONDecoder().decode(Envelope.self, from: data))?.error.message ?? "Core answered \(status).")
        }
    }
}

extension AppModel {
    /// Your devices again, from core: at launch, on `device.updated`, and as Settings › Devices shows.
    func refreshDevices() async {
        guard let api, canOpenTerminals, DeviceKey.available else { return }
        if let all = try? await DeviceRegistration.mine(api: api), all != myDevices { myDevices = all }
    }

    /// Your devices waiting to be let in, when this one can let them in.
    var waitingDevices: [MyDevice] { DeviceNetwork(devices: myDevices ?? []).waitingForMe }

    /// Let in, Remove and Not mine, as both Settings and the card do them; then the list again.
    func letIn(_ device: MyDevice) async throws {
        guard let api, let ws = try await workspaceID(BoardV1(api)) else { return }
        try await DeviceRegistration.letIn(device, ws: ws, api: api)
        await refreshDevices()
    }

    func remove(_ device: MyDevice) async throws {
        guard let api else { return }
        if device.isIn {
            guard let ws = try await workspaceID(BoardV1(api)) else { return }
            try await DeviceRegistration.leave(device, ws: ws, api: api)
        } else {
            try await DeviceRegistration.forget(device, api: api)
        }
        await refreshDevices()
    }
}

// MARK: - Settings › Devices

struct DevicesSection: View {
    @Environment(AppModel.self) private var model
    @State private var problem: String?
    /// a device's Let in or Remove on its way, or what went wrong: its id → words
    @State private var progress: [String: DeviceProgress] = [:]
    @State private var removing: MyDevice?

    var body: some View {
        if model.canOpenTerminals && DeviceKey.available {
            let net = DeviceNetwork(devices: model.myDevices ?? [])
            Section {
                if model.myDevices == nil && problem == nil {
                    ProgressView()
                } else if net.devices.isEmpty {
                    Text("None yet").foregroundStyle(.secondary)
                }
                ForEach(net.devices) { d in
                    DeviceRow(device: d, net: net, progress: progress[d.id],
                              letIn: { Task { await act(d) { try await model.letIn(d) } } },
                              remove: { removing = d })
                }
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                }
            } header: {
                Text("Devices")
            } footer: {
                Text(Self.footer(net))
            }
            .task { await load() }
            .confirmationDialog(removing.map { "Remove \($0.name)?" } ?? "",
                                isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
                                titleVisibility: .visible, presenting: removing) { d in
                Button("Remove", role: .destructive) { Task { await act(d) { try await model.remove(d) } } }
                Button("Cancel", role: .cancel) {}
            } message: { d in
                Text(Self.removing(d, net: DeviceNetwork(devices: model.myDevices ?? [])))
            }
        }
    }

    static func footer(_ net: DeviceNetwork) -> String {
        guard net.told else { return "This board doesn't say yet which of your devices are in." }
        if net.thisIsIn {
            return "A device you let in is trusted on every machine that trusts this one, with no prompt for each terminal. Remove takes a device, and any it let in, out everywhere within a minute."
        }
        if let from = net.letInFrom { return "This device is waiting: let it in from \(from.name) (Settings › Devices)." }
        return "None of your devices is in yet. Pin this one on a machine with `pointman devices add \(net.this.map { DeviceJoin.plain($0.fingerprint) } ?? "…")` at its terminal, then let your others in from here."
    }

    /// What Remove says it does, before it's done, naming each device that leaves with it.
    static func removing(_ d: MyDevice, net: DeviceNetwork) -> String {
        guard d.isIn else { return "\(d.name) comes off your list. If it's yours, it shows again when its app next starts." }
        var words = "\(d.name) leaves every machine within a minute."
        let with = net.leavingWith(d)
        if !with.isEmpty {
            words += " So do the devices it let in: " + with.map { $0.current ? "\($0.name) (this device)" : $0.name }.joined(separator: ", ") + "."
        }
        if d.state == .root, !d.rootsOn.isEmpty {
            words += " It stays pinned on \(d.rootsOn.joined(separator: ", ")): run `pointman devices remove \(DeviceJoin.plain(d.fingerprint))` there too."
        }
        if d.current || with.contains(where: \.current) {
            words += " This device then opens nothing until another of yours lets it in again."
        }
        return words
    }

    private func load() async {
        await model.refreshDevices()
        problem = model.myDevices == nil ? "Your devices couldn't be loaded." : nil
    }

    private func act(_ d: MyDevice, _ what: () async throws -> Void) async {
        guard progress[d.id]?.running != true else { return }
        progress[d.id] = DeviceProgress(words: "…", running: true)
        do {
            try await what()
            progress[d.id] = nil
        } catch {
            progress[d.id] = DeviceProgress(words: LoadFailure(error).message, running: false, failed: true)
        }
    }
}

struct DeviceProgress: Equatable {
    var words: String
    var running: Bool
    var failed = false
}

/// One device: its name, fingerprint and whether it's in, and what this device can do about it.
struct DeviceRow: View {
    let device: MyDevice
    let net: DeviceNetwork
    let progress: DeviceProgress?
    let letIn: () -> Void
    let remove: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(device.name).fontWeight(.medium)
                Spacer()
                if device.current { Text("This device").font(.caption).foregroundStyle(.secondary) }
            }
            .font(.callout)
            Text(DeviceJoin.plain(device.fingerprint)).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
            if device.state != nil {
                let partly = net.inOnlyWherePinned(device)
                Label(net.stateLine(device), systemImage: partly ? "shield.lefthalf.filled" : device.isIn ? "checkmark.shield" : "hourglass")
                    .font(.caption).foregroundStyle(device.isIn && !partly ? Tone.done : Tone.needsYou)
            }
            if net.isOldKeyOfThis(device) {
                Text("This device's old key: it let the new one in, and isn't used any more. Removing it takes this device out too.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            let canRemove = net.canLeave(device) || net.canForget(device)
            if net.canLetIn(device) || canRemove {
                HStack(spacing: Space.s) {
                    if net.canLetIn(device) {
                        Button("Let in", action: letIn)
                            .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                            .accessibilityHint("Signs it in with this device's key")
                            .accessibilityIdentifier("device-let-in-\(device.id)")
                    }
                    if canRemove {
                        Button("Remove…", role: .destructive, action: remove)
                            .buttonStyle(.bordered)
                            .accessibilityIdentifier("device-remove-\(device.id)")
                    }
                }
                .font(.callout).controlSize(.small).clickable()
                .disabled(progress?.running == true)
            }
            if let progress, !progress.running {
                Text(progress.words).font(.caption).foregroundStyle(progress.failed ? Tone.needsYou : .secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("device-\(device.id)")
    }
}

// MARK: - the card on your other devices

/// Your devices waiting to be let in, as cards on each of your others that's in (`device.updated` brings
/// them): Let in right there, or Not mine. Nothing while none is waiting.
struct DeviceWaitingCards: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let waiting = model.waitingDevices
        if !waiting.isEmpty {
            VStack(alignment: .leading, spacing: Space.s) {
                ForEach(waiting) { DeviceWaitingCard(device: $0) }
            }
        }
    }
}

struct DeviceWaitingCard: View {
    @Environment(AppModel.self) private var model
    let device: MyDevice
    @State private var progress: DeviceProgress?
    @State private var notMine = false

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Label {
                Text("\(device.name) wants in").font(.headline)
            } icon: {
                Image(systemName: "lock.shield").foregroundStyle(Tone.needsYou)
            }
            Text("A new device of yours is waiting. If it's yours, let it in: every machine that trusts this one will trust it too. Its fingerprint: \(DeviceJoin.plain(device.fingerprint))")
                .font(.callout).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: Space.s) {
                Button("Let in") { Task { await act { try await model.letIn(device) } } }
                    .buttonStyle(.borderedProminent).foregroundStyle(Tone.ink)
                    .accessibilityIdentifier("device-card-let-in")
                Button("Not mine…", role: .destructive) { notMine = true }
                    .buttonStyle(.bordered)
                if progress?.running == true { ProgressView().controlSize(.small) }
            }
            .clickable()
            .disabled(progress?.running == true)
            if let progress, progress.failed {
                Text(progress.words).font(.caption).foregroundStyle(Tone.needsYou)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(Space.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.card))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("device-waiting-\(device.id)")
        .confirmationDialog("Remove \(device.name)?", isPresented: $notMine, titleVisibility: .visible) {
            Button("Remove", role: .destructive) { Task { await act { try await model.remove(device) } } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(DevicesSection.removing(device, net: DeviceNetwork(devices: model.myDevices ?? [])))
        }
    }

    private func act(_ what: () async throws -> Void) async {
        progress = DeviceProgress(words: "", running: true)
        do {
            try await what()
            progress = nil
        } catch {
            progress = DeviceProgress(words: LoadFailure(error).message, running: false, failed: true)
        }
    }
}
