import CryptoKit
import Foundation
import LocalAuthentication
import Security
import SwiftUI

// This install's device key (MB-271, signing step S1: docs/dev/terminals-signing.md; the review's B3):
// a P-256 key made in the Secure Enclave, so the private half never leaves the chip. It signs with no
// prompt while the device is unlocked: the device's own lock is the check, checked once when the device
// joins (N3, "No prompt per request"; James, 1018 [7320]). Its public half goes to core
// (CreateDevice); a machine pins one device itself (`pointman init`), and a device that's in lets the
// others in with a signed join (Support/TrustedDevices.swift), never through core alone. Shared with the Mac.

/// What signs: the Secure Enclave's key, or (debug builds on a simulator, which has no enclave) a
/// key kept in the Keychain.
protocol DeviceSigner {
    /// X9.63, 65 bytes: 04 ‖ X ‖ Y
    var publicKeyX963: Data { get }
    /// ECDSA P-256 over SHA-256 of `data`, raw r ‖ s (64 bytes)
    func sign(_ data: Data) throws -> Data
}

extension SecureEnclave.P256.Signing.PrivateKey: DeviceSigner {
    var publicKeyX963: Data { publicKey.x963Representation }
    func sign(_ data: Data) throws -> Data { try signature(for: data).rawRepresentation }
}

extension P256.Signing.PrivateKey: DeviceSigner {
    var publicKeyX963: Data { publicKey.x963Representation }
    func sign(_ data: Data) throws -> Data { try signature(for: data).rawRepresentation }
}

enum DeviceKey {
    /// where the key (the Secure Enclave's handle to it) is kept: only this device's chip can use it
    static var service: String { PairedBoard.keychain("ai.aurelio.pointman.device-key") }
    static let account = "p256-signing"

    /// The prefix every signed payload goes under (channel 2800 [4002]).
    static let domain = "pointman-sig-v1\n"

    enum Problem: LocalizedError, Equatable {
        case noEnclave, keychain(OSStatus)

        var errorDescription: String? {
            switch self {
            case .noEnclave: return "This device has no Secure Enclave, so it can't sign what it opens."
            case .keychain(let status): return "The device key couldn't be kept in the Keychain (\(status))."
            }
        }
    }

    /// The Secure Enclave can make keys here: not an Intel Mac without a T2, and not the simulator,
    /// which says it has one and then refuses to use it ("not supported on iOS Simulator").
    static var enclave: Bool {
        #if targetEnvironment(simulator)
        return false
        #else
        #if DEBUG
        if UserDefaults.standard.bool(forKey: "MBNoDeviceKey") { return false }   // renders and harnesses: no key made
        #endif
        return SecureEnclave.isAvailable
        #endif
    }

    /// A key can be had here: the enclave's, or a debug build's stand-in on a simulator.
    static var available: Bool {
        #if DEBUG && targetEnvironment(simulator)
        return true
        #else
        return enclave
        #endif
    }

    /// What a key is made with: only this device's chip uses it, while the device is unlocked, with no
    /// Face ID, Touch ID or passcode asked for each signature (N3).
    static func accessControl() -> SecAccessControl? {
        SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage], nil)
    }

    /// What a key made now is kept as asking for: nothing. A key kept as anything else (or as nothing, made
    /// before that was kept) asked for Face ID, Touch ID or the passcode, and is replaced once, let in by
    /// itself (DeviceRegistration.replaceAskingKey).
    static let signsUnasked = "none"

    /// The key, made the first time it's asked for, asking for nothing. A kept key that still asks (made
    /// before N3) goes on signing, with its prompt, until it's replaced at launch.
    static func key() throws -> DeviceSigner {
        let kept = try stored()
        #if DEBUG && targetEnvironment(simulator)
        if !enclave {                                    // the simulator: a stand-in, kept in its Keychain
            if let raw = kept?.blob { return try P256.Signing.PrivateKey(rawRepresentation: raw) }
            let key = P256.Signing.PrivateKey()
            try store(key.rawRepresentation, needs: signsUnasked)
            return key
        }
        #endif
        guard enclave else { throw Problem.noEnclave }
        if let blob = kept?.blob {
            return try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob)
        }
        let made = try makeUnasked()
        try store(made.blob, needs: signsUnasked)
        return made.key
    }

    /// The kept key, when it still asks before it signs: what's replaced, after it signs its successor in
    /// (the one last prompt, which says so).
    static func askingKey() throws -> DeviceSigner? {
        guard let kept = try stored(), retires(kept: kept.needs) else { return nil }
        #if DEBUG && targetEnvironment(simulator)
        if !enclave { return try P256.Signing.PrivateKey(rawRepresentation: kept.blob) }
        #endif
        guard enclave else { return nil }
        let context = LAContext()
        context.localizedReason = "let this device's new key in, so it signs with no prompt from now on"
        return try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: kept.blob, authenticationContext: context)
    }

    /// A new key that asks for nothing, not kept yet: its signer and what the Keychain keeps of it.
    static func makeUnasked() throws -> (key: DeviceSigner, blob: Data) {
        #if DEBUG && targetEnvironment(simulator)
        if !enclave {
            let key = P256.Signing.PrivateKey()
            return (key, key.rawRepresentation)
        }
        #endif
        guard enclave else { throw Problem.noEnclave }
        guard let access = accessControl() else { throw Problem.keychain(errSecParam) }
        let key = try SecureEnclave.P256.Signing.PrivateKey(compactRepresentable: false, accessControl: access)
        return (key, key.dataRepresentation)
    }

    /// `blob` is this device's key from now on, in the old one's place.
    static func adopt(_ blob: Data) throws {
        if !Keychain.inMemoryOnly { SecItemDelete(query() as CFDictionary) }
        kept.withLock { $0 = nil }
        try store(blob, needs: signsUnasked)
    }

    /// Reads the kept key's item now (off the main thread, at launch), so the first use answers from memory (MB-739).
    static func preload() { _ = try? stored() }

    /// The public half as core and the nodes take it: X9.63, base64.
    static func publicKey() throws -> String { try key().publicKeyX963.base64EncodedString() }

    /// "3E9D-2B26-01EA-5740": the first 16 hex (uppercase) of SHA-256 over the 65 bytes, as machine
    /// keys are shown.
    static func fingerprint(of x963: Data) -> String {
        let hex = Array(SHA256.hash(data: x963).map { String(format: "%02X", $0) }.joined().prefix(16))
        return stride(from: 0, to: 16, by: 4).map { String(hex[$0..<$0 + 4]) }.joined(separator: "-")
    }

    static func fingerprint() throws -> String { fingerprint(of: try key().publicKeyX963) }

    /// Signs `pointman-sig-v1\n` + payload, raw r ‖ s, base64, asking for nothing.
    static func sign(_ payload: String) throws -> String {
        try key().sign(Data((domain + payload).utf8)).base64EncodedString()
    }

    /// whether a key kept as asking for `kept` is replaced: anything but nothing, and one kept before
    /// that was written down
    static func retires(kept: String?) -> Bool { kept != signsUnasked }

    #if DEBUG && targetEnvironment(simulator)
    /// Tests on the simulator: `raw`, a stand-in key, kept as this device's, as made to ask for `needs` (nil:
    /// one made before that was written down), so a replacement can be run.
    static func keepForTests(_ raw: Data, needs: String?) throws {
        if !Keychain.inMemoryOnly { SecItemDelete(query() as CFDictionary) }
        kept.withLock { $0 = nil }
        try store(raw, needs: needs)
    }
    #endif

    /// Forgets the key (a reset, or one the enclave voided): the next use makes a new one.
    static func forget() {
        if !Keychain.inMemoryOnly { SecItemDelete(query() as CFDictionary) }
        kept.withLock { $0 = nil }
        UserDefaults.standard.removeObject(forKey: DeviceRegistration.registeredKey)
    }

    // MARK: - the Keychain

    /// What the Keychain gave for the key, kept for the app's life (MB-720): every signature read the item again, and
    /// on the Mac a read of an item that trusts only another build's signature asks for the login password each time
    /// (James, 1018 [27041]: "I had to allow maybe 20 times over and over"). Read once a launch now; it holds only the
    /// enclave's handle, which no other device can use. Nil until read, and when there's none.
    private static let kept = Locked<(blob: Data, needs: String?)?>(nil)
    #if DEBUG
    /// how many times the Keychain itself was read for the key, for tests
    nonisolated(unsafe) static var keychainReads = 0
    /// Tests: the next use reads the Keychain again.
    static func dropKeptForTests() { kept.withLock { $0 = nil } }
    #endif

    private static func query() -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
         kSecAttrAccount as String: account]
    }

    /// the key's blob, and what it was made to ask for (nil for one made before that was kept)
    private static func stored() throws -> (blob: Data, needs: String?)? {
        if let held = kept.withLock({ $0 }) { return held }
        if Keychain.inMemoryOnly { return nil }           // a harness or a test: a key of its own, in memory (MB-740)
        #if DEBUG
        keychainReads += 1
        #endif
        var q = query()
        q[kSecReturnData as String] = true
        q[kSecReturnAttributes as String] = true
        var out: AnyObject?
        let status = SecItemCopyMatching(q as CFDictionary, &out)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw Problem.keychain(status) }
        guard let item = out as? [String: Any], let blob = item[kSecValueData as String] as? Data else {
            throw Problem.keychain(errSecDecode)
        }
        let found = (blob: blob, needs: item[kSecAttrDescription as String] as? String)
        kept.withLock { $0 = found }
        return found
    }

    private static func store(_ blob: Data, needs: String?) throws {
        if Keychain.inMemoryOnly { kept.withLock { $0 = (blob: blob, needs: needs) }; return }
        var q = query()
        q[kSecValueData as String] = blob
        q[kSecAttrDescription as String] = needs
        q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        let status = SecItemAdd(q as CFDictionary, nil)
        guard status == errSecSuccess || status == errSecDuplicateItem else { throw Problem.keychain(status) }
        // a duplicate: what's kept is another's, so the next use reads it rather than trust this one
        kept.withLock { $0 = status == errSecSuccess ? (blob: blob, needs: needs) : nil }
    }
}

/// A payload as core and the nodes check it: JSON with sorted keys and no spaces (channel 2800 [4002]).
enum SignedPayload {
    /// `fields` plus `ws`, `machine`, `ts` (whole seconds) and a fresh 32-hex `nonce`. A nil field
    /// goes as JSON null. With no `machine` (a join or a leave, which hold on every machine) it's left out.
    /// The machine is signed by its name, which core and the nodes check (permissions.md, terminals-signing.md),
    /// though since TYPES-20 the apps keep it by id: signing `machine_1` refused every Approve and open (TYPES-28).
    static func make(ws: String, machine: String?, _ fields: [String: Any?], now: Date = Date(),
                     nonce: String = SignedPayload.nonce()) throws -> String {
        var all: [String: Any] = [:]
        for (k, v) in fields { all[k] = v ?? NSNull() }
        all["ws"] = ws
        if let machine { all["machine"] = MachineNames.shared.name(machine) }
        all["ts"] = Int(now.timeIntervalSince1970)
        all["nonce"] = nonce
        let data = try JSONSerialization.data(withJSONObject: all, options: [.sortedKeys, .withoutEscapingSlashes])
        return String(decoding: data, as: UTF8.self)
    }

    static func nonce() -> String { (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined() }
}

/// This device as core knows it (CreateDevice): registered once per key, then kept.
enum DeviceRegistration {
    static let registeredKey = "deviceKeyRegistered"     // the fingerprint core has

    /// What it's called in the person's device list: the device's own name where the system gives it.
    static var name: String {
        let kind = UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone"
        let given = UIDevice.current.name
        return given == kind ? "Pointman on this \(kind)" : given
    }

    /// Which of the built-in groups its settings read (docs/dev/config.md, "Per device and per group"):
    /// app.mobile.toml on the iPhone and iPad, app.desktop.toml on the Mac.
    static var kind: String {
        "mobile"
    }

    /// Makes the key if there isn't one and tells core its public half and kind, once per key and sign-in
    /// (and when the key changed, the old one goes). Core knows a device by the token that posted its key,
    /// which is how it finds this device's panes, so a new sign-in posts it again and core moves the device
    /// onto the new token (panedev, channel 7235 [7416]). One registered before it sent its kind posts once
    /// more with it, the same key being the same device. Quietly does nothing where there's no key to be
    /// had, or on a core without the route; any other failure is logged and given back, for Settings to say.
    @discardableResult
    static func ensure(_ api: API, v1: BoardV1? = nil) async -> LoadFailure? {
        let before = UserDefaults.standard.string(forKey: registeredKey)
        guard DeviceKey.available, let key = try? DeviceKey.key() else { return nil }
        let mark = "\(DeviceKey.fingerprint(of: key.publicKeyX963)) \(signIn(api.token)) \(kind)"
        guard before != mark else { return nil }
        do {
            let made = try await (v1 ?? BoardV1(api)).addDevice(name: name, key: key.publicKeyX963.base64EncodedString(), kind: kind)
            UserDefaults.standard.set("\(made.fingerprint) \(signIn(api.token)) \(kind)", forKey: registeredKey)
            if let old = before?.split(separator: " ").first.map(String.init), old != made.fingerprint {
                await remove(old, api: api)
            }
            return nil
        } catch let e as BoardV1.Failure where e.status == 404 {
            return nil                                       // a core before MB-272: tried again next launch
        } catch {
            let failure = LoadFailure(error)
            DeviceNetwork.log.error("DEVICES not registered: \(failure.message, privacy: .public)")
            return failure
        }
    }

    /// Which sign-in this is, without keeping the token: the start of its SHA-256.
    static func signIn(_ token: String) -> String {
        SHA256.hash(data: Data(token.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
    }

    /// This device's last key, gone from the Keychain: off the person's device list in core too.
    /// Nodes that pinned it keep it until it's unpinned there, though it can't sign any more.
    static func remove(_ fingerprint: String, api: API) async {
        guard let mine = try? await BoardV1(api).devices(), let old = mine.first(where: { $0.fingerprint == fingerprint }) else { return }
        try? await BoardV1(api).removeDevice(old.id)
    }

    /// the mark ensure() keeps starts with the fingerprint core has
    static var registered: Bool {
        guard let mark = UserDefaults.standard.string(forKey: registeredKey), let now = try? DeviceKey.fingerprint() else { return false }
        return mark.split(separator: " ").first.map(String.init) == now
    }
}

extension AppModel {
    /// At launch: an owner's app makes its device key and tells core its public half (once per key).
    /// Never under XCTest: the Mac's test host is a Debug Pointman with the app's own defaults.
    func registerDevice() async {
        guard NSClassFromString("XCTestCase") == nil else { return }
        guard let api, let ws = (try? await workspaceID(BoardV1(api))) ?? nil, canOpenTerminals else {
            let why = api == nil ? "no board yet" : workspaceRole == nil ? "no workspace" : "not an owner"
            DeviceNetwork.log.notice("DEVICES not registered at launch: \(why, privacy: .public)")
            return
        }
        await DeviceRegistration.replaceAskingKey(api: api, ws: ws)
        await DeviceRegistration.ensure(api)
        await refreshDevices()
    }
}

/// Settings › This device: its fingerprint, whether it's in, and how it gets in: let in from another of
/// your devices that is, or, while none is, pinned as the network's first device by `pointman init` at a
/// machine's own terminal, never by the board alone (N3).
struct ThisDeviceSection: View {
    @Environment(AppModel.self) private var model
    @State private var fingerprint: String?
    @State private var problem: String?
    @State private var registered = DeviceRegistration.registered
    /// why core didn't take its key
    @State private var refused: LoadFailure?

    var body: some View {
        if model.canOpenTerminals && DeviceKey.available {
            let net = DeviceNetwork(devices: model.myDevices ?? [])
            Section {
                if let fingerprint {
                    LabeledContent("Fingerprint") {
                        Text(fingerprint).font(.mono(.body)).textSelection(.enabled)
                    }
                    .settingStop(SettingsItem.thisDevice.id)
                    .accessibilityIdentifier("device-fingerprint")
                    LabeledContent("On the board", value: !registered ? "Not yet" : net.this.map { net.stateLine($0) }.flatMap { $0.isEmpty ? nil : $0 } ?? "Registered")
                    if !registered, let refused {
                        Label("Couldn't register this device: \(refused.message)", systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Tone.needsYou)
                            .accessibilityIdentifier("device-not-registered")
                    }
                } else if let problem {
                    Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou)
                } else {
                    MarkLoader()
                }
            } header: {
                Text("This device")
            } footer: {
                Text(Self.footer(net))
            }
            .task { await load() }
        }
    }

    static func footer(_ net: DeviceNetwork) -> String {
        let signs = "Shells, the keys to a session, answers and rules are signed here, with no prompt while this device is unlocked."
        if net.thisIsIn { return signs + " It's in, so all your machines take what it signs." }
        if let from = net.letInFrom { return signs + " Your machines take them once it's in: let it in from \(from.name) (Settings › Account & devices)." }
        return signs + " Your machines take them once it's in. None of your devices is yet: make this the first with `pointman init` at a machine's own terminal, checking this fingerprint there, then let your others in from here."
    }

    private func load() async {
        do {
            fingerprint = try DeviceKey.fingerprint()
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
        if let api = model.api, !registered {
            refused = await DeviceRegistration.ensure(api)
            registered = DeviceRegistration.registered
        }
        await model.refreshDevices()
    }
}
