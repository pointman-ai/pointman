import LocalAuthentication
import OSLog
import SwiftUI

// Settings › Devices (N3 of "One check per device: joining the network" in docs/dev/terminals-signing.md;
// James, 1018 [7320], [7321], signed approvals [7802], one network [8579], [8580]): your devices, each
// **In** or **Waiting**, never per machine; your machines among them (kind `machine`; [8588]). A device is
// checked once, when it joins. One that's in signs **Let in** for one that's waiting, and every machine
// trusts a chain of joins back to the network's first device, so the board can't add a device on its own.
// **Remove** signs a leave: the device, and whatever it let in, are out everywhere within a minute. Both ask
// Face ID, Touch ID or the passcode first ([8603]); nothing else asks. A device that's waiting shows as a
// card on your others (DeviceWaitingCards), with Let in right there, and its push opens Let in
// (LetInSheet). Shared with the Mac.

/// One of your devices as core has it (ListDevices): its key, and whether it's in.
struct MyDevice: Identifiable, Equatable {
    /// an open list (rule 3): a state a newer core adds reads as none
    enum State: String { case root, joined, waiting }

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
    /// "mobile", "desktop", or "machine" for a machine's own key
    var kind: String?
    /// the app sign-in it registered from (ListApps), which Remove signs out too; none for a machine
    var app: String?

    var isIn: Bool { state == .root || state == .joined }
    var isMachine: Bool { kind == "machine" }

    /// what it is, by its kind
    var symbol: String {
        switch kind {
        case "machine": "server.rack"
        case "desktop": "laptopcomputer"
        case "mobile": "iphone"
        default: "lock.shield"
        }
    }

    init(id: String, name: String, key: String, fingerprint: String, current: Bool = false, state: State? = nil,
         approvedBy: String? = nil, kind: String? = nil, app: String? = nil) {
        self.id = id
        self.name = name
        self.key = key
        self.fingerprint = fingerprint
        self.current = current
        self.state = state
        self.approvedBy = approvedBy
        self.kind = kind
        self.app = app
    }

    /// core's Device: kinds and states as their words
    init(_ d: Components.Schemas.Device) {
        self.init(id: d.id ?? "", name: d.name ?? "", key: d.key ?? "", fingerprint: d.fingerprint ?? "", current: d.current ?? false,
                  state: BoardV1.word(d.state, "STATE_").flatMap(State.init(rawValue:)), approvedBy: d.approvedBy,
                  kind: BoardV1.word(d.kind, "KIND_"), app: d.app?.id)
    }
}

/// What Let in and Remove sign (terminals-signing.md, "Roots and joins"): in §3's envelope, but with no
/// `machine`, since a join holds on every machine.
enum DeviceJoin {
    static let join = "device.join"
    static let leave = "device.leave"

    /// Let `device` in: its fingerprint, the key it registered and its name.
    /// `replaces`: the signer's own fingerprint, only when `device` is its new key (core then moves its panes
    /// and settings over; shipwright, 8284 [8692]).
    static func joinPayload(_ device: MyDevice, ws: String, replaces: String? = nil, now: Date = Date(),
                            nonce: String = SignedPayload.nonce()) throws -> String {
        var fields = ["op": join, "device": plain(device.fingerprint), "key": device.key, "name": device.name]
        if let replaces { fields["replaces"] = plain(replaces) }
        return try SignedPayload.make(ws: ws, machine: nil, fields, now: now, nonce: nonce)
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
/// and Remove any, while this one is in itself. A waiting device whose sign-in was paired as a device is let in
/// with nothing to tap (pairedWaiting); any other waits for a person's Let in.
struct DeviceNetwork: Equatable {
    static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "devices")
    let devices: [MyDevice]

    /// this app's own
    var this: MyDevice? { devices.first { $0.current } }
    /// core says which devices are in (a core before N2 doesn't)
    var told: Bool { devices.contains { $0.state != nil } }
    var thisIsIn: Bool { this?.isIn == true }

    /// The ones waiting that this device can let in: none while it isn't in itself.
    var waitingForMe: [MyDevice] { thisIsIn ? devices.filter { $0.state == .waiting && !$0.current } : [] }

    /// The waiting ones whose sign-in was paired as a device (`device` on `GET /v1/apps`: from another device's QR,
    /// or marked where core runs), which this device lets in itself as soon as it sees them (James, thread 1018 [10384],
    /// [10387]: "once it's in it's in - nothing more should be required"). Not machines: a node's key joins at init.
    func pairedWaiting(_ pairedApps: Set<String>) -> [MyDevice] {
        waitingForMe.filter { d in !d.isMachine && d.app.map(pairedApps.contains) == true }
    }

    /// Let in: a waiting device, from one that's in (shipwright, 8284 [8585])
    func canLetIn(_ d: MyDevice) -> Bool { thisIsIn && d.state == .waiting && !d.current }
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

    /// What Remove does about a device's sign-in to the board, which is apart from its key (James was
    /// surprised his removed iPhone could still read the board: loupe, thread 9175 [9208]).
    enum SignIn: Equatable {
        /// its own sign-in, signed out with it
        case signsOut(String)
        /// this device's sign-in too (James's Mac and iPhone shared one): signing it out would sign this out
        case sharesThis
        /// a machine's node, which stays connected
        case node
        /// this device, or a sign-in that's gone already
        case none
    }

    func signIn(of d: MyDevice) -> SignIn {
        if d.isMachine { return .node }
        guard !d.current, let app = d.app else { return .none }
        return app == this?.app ? .sharesThis : .signsOut(app)
    }

    /// This device's old key (it let this one in, under the same name), kept on the board unused.
    func isOldKeyOfThis(_ d: MyDevice) -> Bool {
        guard let this, !d.current, d.name == this.name, let by = this.approvedBy else { return false }
        return DeviceJoin.same(by, d.fingerprint)
    }

    /// Another of your devices that's in: where to let this one in from.
    var letInFrom: MyDevice? { devices.first { $0.isIn && !$0.current } }

    /// "In", "In · let in by James's MacBook Pro" or "Waiting to be let in": a root and a joined device
    /// alike, with no machines (James, 1018 [8579], [8580])
    func stateLine(_ d: MyDevice) -> String {
        let by = d.approvedBy.map { fp in "let in by " + (devices.first { DeviceJoin.same($0.fingerprint, fp) }?.name ?? DeviceJoin.plain(fp)) }
        switch d.state {
        case .root, .joined: return (["In"] + [by].compactMap { $0 }).joined(separator: " · ")
        case .waiting: return "Waiting to be let in"
        case nil: return ""
        }
    }

    /// One line for the log, each device public: "this CA7B-… root; D8B2-… joined by CA7B-…; …".
    var summary: String {
        devices.map { d in
            let joined = d.approvedBy.map { " by " + DeviceJoin.plain($0) } ?? ""
            return (d.current ? "this " : "") + DeviceJoin.plain(d.fingerprint) + " " + (d.state?.rawValue ?? "?") + joined
        }.joined(separator: "; ") + (this == nil ? " (none is this device)" : "")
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
        DeviceNetwork.sorted(thisByKey(try await BoardV1(api).devices(), key: try? DeviceKey.fingerprint()))
    }

    /// This device is the one with this app's key. Core's `current` is the sign-in a call came from, which
    /// two records can share (James's Mac and iPhone did: 8284 [8683]); without the key, core's word stands.
    static func thisByKey(_ all: [MyDevice], key: String?) -> [MyDevice] {
        guard let key else { return all }
        return all.map { d in
            var d = d
            d.current = DeviceJoin.same(d.fingerprint, key)
            return d
        }
    }

    /// Let in signs `device.join` for a waiting device with this one's key, asking for nothing, and core
    /// keeps it once it has checked who signed (JoinDevice).
    static func letIn(_ device: MyDevice, ws: String, api: API) async throws {
        try await BoardV1(api).joinDevice(device.id, signed: TerminalSigning.sign(DeviceJoin.joinPayload(device, ws: ws)))
    }

    /// Remove signs `device.leave`: core takes it out, with every join that hangs from it (LeaveDevice).
    static func leave(_ device: MyDevice, ws: String, api: API) async throws {
        try await BoardV1(api).leaveDevice(device.id, signed: TerminalSigning.sign(DeviceJoin.leavePayload(device, ws: ws)))
    }

    /// A waiting device off your list: it was never in, so there's nothing to sign.
    static func forget(_ device: MyDevice, api: API) async throws {
        try await BoardV1(api).removeDevice(device.id)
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
        let v1 = BoardV1(api)
        var made: MyDevice?
        do {
            let next = try DeviceKey.makeUnasked()
            let key = next.key.publicKeyX963.base64EncodedString()
            let added = try await v1.addDevice(name: name, key: key, kind: kind)
            made = added
            let oldFingerprint = DeviceKey.fingerprint(of: old.publicKeyX963)
            let was = try await mine(api: api).first { DeviceJoin.same($0.fingerprint, oldFingerprint) }
            if was?.isIn == true {
                let device = MyDevice(id: added.id, name: added.name.isEmpty ? name : added.name, key: key, fingerprint: added.fingerprint)
                try await v1.joinDevice(added.id, signed: try joinSigned(device, by: old, ws: ws))
            }
            try DeviceKey.adopt(next.blob)
            UserDefaults.standard.set("\(added.fingerprint) \(signIn(api.token)) \(kind)", forKey: registeredKey)
            if let was, !was.isIn { try? await forget(was, api: api) }
        } catch {
            if let made { try? await v1.removeDevice(made.id) }
        }
    }

    /// A new key's join, signed by the old key it replaces, and saying so (`replaces`).
    static func joinSigned(_ device: MyDevice, by signer: DeviceSigner, ws: String, now: Date = Date(),
                           nonce: String = SignedPayload.nonce()) throws -> SignedRequest {
        let fingerprint = DeviceKey.fingerprint(of: signer.publicKeyX963)
        let payload = try DeviceJoin.joinPayload(device, ws: ws, replaces: fingerprint, now: now, nonce: nonce)
        return SignedRequest(device: fingerprint, payload: payload,
                             signature: try signer.sign(Data((DeviceKey.domain + payload).utf8)).base64EncodedString())
    }
}

extension BoardV1 {
    /// Your devices, every page: their keys, whether each is in, and which is this sign-in's.
    func devices() async throws -> [MyDevice] {
        try await every { (after: String?) -> ([MyDevice], String?) in
            switch try await client.listDevices(query: .init(after: after, limit: 500)) {
            case .ok(let ok):
                let page = try ok.body.json
                return ((page.devices ?? []).map(MyDevice.init), page.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// Tells core a device's public key (X9.63, base64) and kind (`mobile`, `desktop`): the device, waiting until one
    /// that's in lets it in. The same key again is the same device, moved onto this sign-in.
    func addDevice(name: String, key: String, kind: String) async throws -> MyDevice {
        let device = Components.Schemas.Device(key: key, kind: BoardV1.enumValue(kind, "KIND_"), name: name)
        switch try await client.createDevice(body: .json(.init(device: device))) {
        case .created(let created):
            guard let made = try created.body.json.device else { throw Failure.answer("device") }
            return MyDevice(made)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A device's join, signed by one that's in.
    @discardableResult
    func joinDevice(_ id: String, signed: SignedRequest) async throws -> MyDevice {
        let body = Components.Schemas.JoinDeviceRequest(device: .init(id), signed: .init(signed))
        switch try await client.joinDevice(path: .init(device_id: id), body: .json(body)) {
        case .ok(let ok):
            guard let device = try ok.body.json.device else { throw Failure.answer("device") }
            return MyDevice(device)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A device's leave, signed by one that's in: it's out, with everything it let in.
    @discardableResult
    func leaveDevice(_ id: String, signed: SignedRequest) async throws -> MyDevice {
        let body = Components.Schemas.LeaveDeviceRequest(device: .init(id), signed: .init(signed))
        switch try await client.leaveDevice(path: .init(device_id: id), body: .json(body)) {
        case .ok(let ok):
            guard let device = try ok.body.json.device else { throw Failure.answer("device") }
            return MyDevice(device)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// A device off your list.
    func removeDevice(_ id: String) async throws {
        switch try await client.deleteDevice(path: .init(device_id: id)) {
        case .ok: return
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Whether a device shows its panes on your others (Settings › Panels); the device as it is now.
    func shareDevicePanes(_ id: String, _ on: Bool) async throws -> Components.Schemas.Device {
        let body = Components.Schemas.UpdateDeviceRequest(changes: .init(shares: on), device: .init(id), updateMask: "shares")
        switch try await client.updateDevice(path: .init(device_id: id), body: .json(body)) {
        case .ok(let ok): return try ok.body.json.device ?? .init()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension Components.Schemas.Signed {
    init(_ s: SignedRequest) { self.init(device: s.device, payload: s.payload, signature: s.signature) }
}

extension AppModel {
    /// Your devices again, from core: at launch, on `device.updated`, and as Settings › Devices shows.
    func refreshDevices() async {
        guard let api, canOpenTerminals, DeviceKey.available else { return }
        let all: [MyDevice]
        do {
            all = try await DeviceRegistration.mine(api: api)
        } catch {
            DeviceNetwork.log.notice("DEVICES couldn't list them: \(LoadFailure(error).message, privacy: .public)")
            return
        }
        if all != myDevices { myDevices = all }
        DeviceNetwork.log.notice("DEVICES \(DeviceNetwork(devices: all).summary, privacy: .public)")
        await letInPaired(all, api: api)
    }

    /// A device paired as one is in: this one, if it's in, signs the join of each that's waiting with a paired
    /// sign-in, with no owner's check (pairing was that), then reads your devices again.
    private func letInPaired(_ all: [MyDevice], api: API) async {
        let network = DeviceNetwork(devices: all)
        guard !network.waitingForMe.isEmpty, let apps = try? await BoardV1(api).apps() else { return }
        let waiting = network.pairedWaiting(Set(apps.filter { $0.device == true }.map(\.id)))
            .filter { !Self.joining.contains($0.id) }
        guard !waiting.isEmpty, let ws = try? await workspaceID(BoardV1(api)) else { return }
        var joined = false
        for d in waiting {
            Self.joining.insert(d.id)
            defer { Self.joining.remove(d.id) }
            do {
                try await DeviceRegistration.letIn(d, ws: ws, api: api)
                joined = true
                DeviceNetwork.log.notice("DEVICES let in \(DeviceJoin.plain(d.fingerprint), privacy: .public) (\(d.name, privacy: .public)): paired")
            } catch {
                DeviceNetwork.log.notice("DEVICES couldn't let \(DeviceJoin.plain(d.fingerprint), privacy: .public) in: \(LoadFailure(error).message, privacy: .public)")
            }
        }
        guard joined, let again = try? await DeviceRegistration.mine(api: api) else { return }
        if again != myDevices { myDevices = again }
    }

    /// devices whose join is on its way, so two reads at once don't both sign it
    private static var joining: Set<String> = []

    /// Your devices waiting to be let in, when this one can let them in.
    var waitingDevices: [MyDevice] { DeviceNetwork(devices: myDevices ?? []).waitingForMe }

    /// Let in, Remove and Not mine, as Settings, the card and the push do them: the owner's check first,
    /// then the list again.
    func letIn(_ device: MyDevice) async throws {
        guard let api, let ws = try await workspaceID(BoardV1(api)) else { return }
        try await OwnerCheck.ask("let \(device.name) in")
        try await DeviceRegistration.letIn(device, ws: ws, api: api)
        await refreshDevices()
    }

    /// Remove also signs the device out of the board when it has a sign-in of its own (loupe, 9175 [9208]).
    func remove(_ device: MyDevice) async throws {
        guard let api else { return }
        let signIn = DeviceNetwork(devices: myDevices ?? []).signIn(of: device)
        try await OwnerCheck.ask("remove \(device.name)")
        if device.isIn {
            guard let ws = try await workspaceID(BoardV1(api)) else { return }
            try await DeviceRegistration.leave(device, ws: ws, api: api)
        } else {
            try await DeviceRegistration.forget(device, api: api)
        }
        await refreshDevices()
        if case .signsOut(let app) = signIn {
            do {
                try await BoardV1(api).signOut(app: app)
            } catch {
                throw VaultWrite.Problem("\(device.name) is removed but still signed in: \(LoadFailure(error).message) "
                                         + "Sign it out under Apps signed in as you.")
            }
        }
    }
}

/// Face ID, Touch ID or the device's passcode (LocalAuthentication's device-owner check) before Let in and
/// Remove (James, 1018 [8603]): the one thing on a phone or Mac that asks. Signing after it doesn't.
enum OwnerCheck {
    /// Throws when it's cancelled or fails, or the device has no passcode to check.
    static func ask(_ reason: String) async throws {
        let context = LAContext()
        var why: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &why) else {
            throw VaultWrite.Problem(why?.code == LAError.passcodeNotSet.rawValue
                                     ? "Set a passcode on this device first: letting a device in asks for it."
                                     : why.map { LoadFailure($0).message } ?? "This device can't check it's you.")
        }
        do {
            try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
        } catch let e as LAError where e.code == .userCancel || e.code == .systemCancel || e.code == .appCancel {
            throw VaultWrite.Problem("Cancelled.")
        }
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
                    MarkLoader()
                } else if net.devices.isEmpty {
                    Text("None yet").foregroundStyle(.secondary)
                }
                ForEach(net.devices) { d in
                    let letIn = { Task { await act(d) { try await model.letIn(d) } } }
                    DeviceRow(device: d, net: net, progress: progress[d.id], letIn: { _ = letIn() }, remove: { removing = d })
                        .settingStop(d.id == net.devices.first?.id ? SettingsItem.devices.id : "account.device.\(d.id)",
                                     activate: net.canLetIn(d) ? { _ = letIn() } : nil,
                                     delete: net.canLeave(d) || net.canForget(d) ? { removing = d } : nil)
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
                Button(Self.removeTitle(d, net: DeviceNetwork(devices: model.myDevices ?? [])), role: .destructive) {
                    Task { await act(d) { try await model.remove(d) } }
                }
                Button("Cancel", role: .cancel) {}
            } message: { d in
                Text(Self.removing(d, net: DeviceNetwork(devices: model.myDevices ?? [])))
            }
        }
    }

    static func footer(_ net: DeviceNetwork) -> String {
        guard net.told else { return "This board doesn't say yet which of your devices are in." }
        if net.thisIsIn {
            return "A device you let in can open terminals on all your machines, with no prompt for each one. Remove takes a device, and any it let in, out everywhere within a minute."
        }
        if let from = net.letInFrom { return "This device is waiting: let it in from \(from.name) (Settings › Account & devices)." }
        return "None of your devices is in yet. Make this one the first: run `pointman init` at a machine's own terminal and check its fingerprint, \(net.this.map { DeviceJoin.plain($0.fingerprint) } ?? "…"), there. Then let your others in from here."
    }

    /// "Remove and Sign Out" when Remove signs the device out of the board too.
    static func removeTitle(_ d: MyDevice, net: DeviceNetwork) -> String {
        if case .signsOut = net.signIn(of: d) { return "Remove and Sign Out" }
        return "Remove"
    }

    /// What Remove says it does, before it's done, naming each device that leaves with it, and saying
    /// plainly what happens to its sign-in to the board.
    static func removing(_ d: MyDevice, net: DeviceNetwork) -> String {
        let signIn = net.signIn(of: d)
        guard d.isIn else {
            if case .signsOut = signIn { return "\(d.name) comes off your list and is signed out of the board: it needs a new pairing to come back." }
            return "\(d.name) comes off your list. If it's yours, it shows again when its app next starts." + signedIn(signIn)
        }
        var words = "\(d.name) leaves every machine within a minute."
        let with = net.leavingWith(d)
        if !with.isEmpty {
            words += " So do the devices it let in: " + with.map { $0.current ? "\($0.name) (this device)" : $0.name }.joined(separator: ", ") + "."
        }
        if d.state == .root {
            words += " A machine that pinned it keeps it, though: run `pointman devices remove \(DeviceJoin.plain(d.fingerprint))` at each too."
        }
        if d.current || with.contains(where: \.current) {
            words += " This device then opens nothing until another of yours lets it in again."
        }
        return words + signedIn(signIn)
    }

    /// The sign-in, in one line: what stays, or what goes.
    private static func signedIn(_ s: DeviceNetwork.SignIn) -> String {
        switch s {
        case .signsOut: " It's signed out of the board too, and needs a new pairing to come back."
        case .sharesThis: " It stays signed in to the board: it shares this device's sign-in. Pair it again (Pair a device) to give it its own."
        case .node: " Its node stays connected to the board."
        case .none: ""
        }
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
                Label(device.name, systemImage: device.symbol).fontWeight(.medium)
                Spacer()
                if device.current { Text("This device").font(.caption).foregroundStyle(.secondary) }
            }
            .font(.callout)
            Text(DeviceJoin.plain(device.fingerprint)).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
            if device.state != nil {
                Label(net.stateLine(device), systemImage: device.isIn ? "checkmark.shield" : "hourglass")
                    .font(.caption).foregroundStyle(device.isIn ? Tone.done : Tone.needsYou)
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
                            .inkButton()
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
                // its name opens its row in Settings › Account & devices (MB-660), where it's let in or removed too
                Text(RefLinks.words(device.name, Self.link(device, among: model.myDevices ?? [])) + AttributedString(" wants in"))
                    .font(.headline)
            } icon: {
                Image(systemName: device.isMachine ? device.symbol : "lock.shield").foregroundStyle(Tone.needsYou)
            }
            Text(Self.words(device))
                .font(.callout).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: Space.s) {
                Button("Let in") { Task { await act { try await model.letIn(device) } } }
                    .inkButton()
                    .accessibilityIdentifier("device-card-let-in")
                Button("Not mine…", role: .destructive) { notMine = true }
                    .buttonStyle(.bordered)
                if progress?.running == true { MarkLoader().controlSize(.small) }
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
            Button(DevicesSection.removeTitle(device, net: DeviceNetwork(devices: model.myDevices ?? [])), role: .destructive) {
                Task { await act { try await model.remove(device) } }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(DevicesSection.removing(device, net: DeviceNetwork(devices: model.myDevices ?? [])))
        }
    }

    /// A device's row in Settings › Account & devices: the section's own stop for the first, as DevicesSection has them.
    static func link(_ device: MyDevice, among devices: [MyDevice]) -> URL {
        let first = DeviceNetwork(devices: devices).devices.first?.id
        return SettingsNav.link(.account, item: device.id == first ? SettingsItem.devices.id : "account.device.\(device.id)")
    }

    static func words(_ device: MyDevice) -> String {
        let fp = "Its fingerprint: \(DeviceJoin.plain(device.fingerprint))"
        if device.isMachine {
            return "A new machine of yours is waiting. If it's yours, let it in: your devices can then open terminals on it, and it can let others in too. " + fp
        }
        return "A new device of yours is waiting. If it's yours, let it in: it can then open terminals on all your machines, like this one. " + fp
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

// MARK: - the push

/// "Let James's iPad in?" (core's push for a new device, `{"device": "dev_N"}`; shipwright, 8284 [8608]):
/// that device's card, with Let in and Not mine, once your devices are read again. Says so when it's in
/// already, gone, or this device can't let it in.
struct LetInSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let id: String
    @State private var loaded = false

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: Space.m) {
                    let net = DeviceNetwork(devices: model.myDevices ?? [])
                    if let words = Self.words(id, net: net, loaded: loaded) {
                        // the device named opens its row in Settings (MB-660)
                        let device = net.devices.first { $0.id == id }
                        Text(RefLinks.linked(words, device.map { [($0.name, DeviceWaitingCard.link($0, among: net.devices) as URL?)] } ?? []))
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    } else if let device = net.devices.first(where: { $0.id == id }) {
                        DeviceWaitingCard(device: device)
                    }
                }
                .padding(Space.m)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .navigationTitle("Let in")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
        .linksClose { dismiss() }                       // Settings opens once this has gone, not under it
        .task {
            await model.refreshDevices()
            loaded = true
        }
    }

    /// What it says in place of the card, if anything.
    static func words(_ id: String, net: DeviceNetwork, loaded: Bool) -> String? {
        guard let device = net.devices.first(where: { $0.id == id }) else {
            return loaded ? "That device isn't on your list any more." : "…"
        }
        if device.isIn { return "\(device.name) is in." }
        if !net.thisIsIn {
            return "This device isn't in itself, so it can't let \(device.name) in. Let it in from another of yours that is."
        }
        return nil
    }
}

/// The device a push asked to let in, for `.sheet(item:)`.
struct LetInAsked: Identifiable, Equatable {
    let id: String
}
