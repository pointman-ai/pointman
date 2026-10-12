import CryptoKit
import Foundation
import LocalAuthentication
import Security
import SwiftUI

// This install's device key (MB-271, signing step S1: docs/dev/terminals-signing.md; the review's B3):
// a P-256 key made in the Secure Enclave that signs only after Face ID or Touch ID (a Mac's, whenever
// the Mac is unlocked: thread 4841 [4941]), so the private half never leaves the chip. Its public half goes to core
// (`POST /v1/me/devices`), and the person pins it on each machine by its fingerprint
// (`pointman devices add …`, S6), never through core. A node then does what a request signed
// by it asks (a shell, the keys, an answer), and nothing core asks on its own. Shared with the Mac.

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

    /// The prefix every signed payload goes under (thread 2800 [4002]).
    static let domain = "pointman-sig-v1\n"

    enum Problem: LocalizedError, Equatable {
        case noEnclave, keychain(OSStatus), cancelled, biometryOff(String)

        var errorDescription: String? {
            switch self {
            case .noEnclave: return "This device has no Secure Enclave, so it can't sign what it opens."
            case .keychain(let status): return "The device key couldn't be kept in the Keychain (\(status))."
            case .cancelled: return "Not signed: \(TerminalGate.name) was cancelled."
            case .biometryOff(let why): return why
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
        if UserDefaults.standard.bool(forKey: "MBNoDeviceKey") { return false }   // renders and harnesses: no Touch ID asked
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

    /// What a key asks for before each signature, by what's kept beside it: "biometry", Face ID or
    /// Touch ID (enrolling a new face or finger voids the key); "presence", the passcode on a phone or
    /// iPad without either set up; "none", nothing: a Mac's, which signs whenever the Mac is unlocked
    /// (James dropped its password, thread 4841 [4941]). Still this device's chip alone, so only it can
    /// sign, and the nodes still take only devices pinned on them.
    static func accessControl(needs: String) -> SecAccessControl? {
        let flags: SecAccessControlCreateFlags
        switch needs {
        case "biometry": flags = [.privateKeyUsage, .biometryCurrentSet]
        case "none": flags = [.privateKeyUsage]
        default: flags = [.privateKeyUsage, .userPresence]
        }
        return SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, flags, nil)
    }

    /// What a new key asks for: nothing on a Mac, Face ID or Touch ID where one's set up, else the passcode.
    static var newKeyNeeds: String {
        #if os(macOS)
        return "none"
        #else
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) ? "biometry" : "presence"
        #endif
    }

    /// The key asks for something before it signs (the one kept, or the one the next use makes), so
    /// TerminalGate asks first; a Mac's doesn't.
    static var asks: Bool {
        if let asked { return asked }
        let kept = try? stored()
        let now = asks(kept: kept?.needs, new: newKeyNeeds, hasKey: kept != nil)
        asked = now
        return now
    }

    /// `asks`, read once per key: every terminal button's hint reads it as it's drawn (1018 [4611])
    nonisolated(unsafe) private static var asked: Bool?

    static func asks(kept: String?, new: String, hasKey: Bool) -> Bool {
        hasKey ? kept != "none" : new != "none"
    }

    /// The key signs only after Face ID or Touch ID, so the passcode won't do (MB-303: a Mac with its
    /// lid closed took the password, then its key refused). What a key was made to ask for is kept
    /// beside it in the Keychain, "biometry" or "presence"; one made before that (8 Oct) took biometry
    /// wherever the device has it.
    static var needsBiometry: Bool {
        let context = LAContext()
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        return needsBiometry(kept: (try? stored())?.needs, biometryType: context.biometryType)
    }

    static func needsBiometry(kept: String?, biometryType: LABiometryType) -> Bool {
        if let kept { return kept == "biometry" }
        return biometryType != .none
    }

    /// The key, made the first time it's asked for. Making it asks for nothing; signing does. With
    /// `context` (one that has just been through Face ID), signing doesn't ask again.
    static func key(context: LAContext? = nil) throws -> DeviceSigner {
        #if DEBUG && targetEnvironment(simulator)
        if !enclave {                                    // the simulator: a stand-in, kept in its Keychain
            if let raw = try stored()?.blob { return try P256.Signing.PrivateKey(rawRepresentation: raw) }
            let key = P256.Signing.PrivateKey()
            try store(key.rawRepresentation, needs: nil)
            return key
        }
        #endif
        guard enclave else { throw Problem.noEnclave }
        if let blob = try stored()?.blob {
            return try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob, authenticationContext: context)
        }
        let needs = newKeyNeeds
        guard let access = accessControl(needs: needs) else { throw Problem.keychain(errSecParam) }
        let key = try SecureEnclave.P256.Signing.PrivateKey(compactRepresentable: false, accessControl: access,
                                                            authenticationContext: context)
        try store(key.dataRepresentation, needs: needs)
        return key
    }

    /// The public half as core and the nodes take it: X9.63, base64.
    static func publicKey() throws -> String { try key().publicKeyX963.base64EncodedString() }

    /// "3E9D-2B26-01EA-5740": the first 16 hex (uppercase) of SHA-256 over the 65 bytes, as machine
    /// keys are shown.
    static func fingerprint(of x963: Data) -> String {
        let hex = Array(SHA256.hash(data: x963).map { String(format: "%02X", $0) }.joined().prefix(16))
        return stride(from: 0, to: 16, by: 4).map { String(hex[$0..<$0 + 4]) }.joined(separator: "-")
    }

    static func fingerprint() throws -> String { fingerprint(of: try key().publicKeyX963) }

    /// Signs `pointman-sig-v1\n` + payload, raw r ‖ s, base64. Asks for Face ID or Touch ID unless
    /// `context` has just been through it.
    static func sign(_ payload: String, context: LAContext? = nil) throws -> String {
        do {
            return try key(context: context).sign(Data((domain + payload).utf8)).base64EncodedString()
        } catch let e as LAError where [.userCancel, .appCancel, .systemCancel].contains(e.code) {
            throw TerminalGate.biometryOff.map(Problem.biometryOff) ?? Problem.cancelled   // a Mac's lid closed: say so
        }
    }

    /// A Mac's key that still asks (Touch ID only, or Touch ID or the password: made before 8 Oct's
    /// evening) is forgotten once, so the next use makes one that asks for nothing; registering it
    /// removes the old one from core. Each machine then needs the new fingerprint pinned.
    static func retireAskingMacKey() {
        #if os(macOS)
        guard enclave, let kept = try? stored(), kept.needs != "none" else { return }
        SecItemDelete(query() as CFDictionary)
        asked = nil
        #endif
    }

    /// Forgets the key (a reset, or one the enclave voided): the next use makes a new one.
    static func forget() {
        SecItemDelete(query() as CFDictionary)
        asked = nil
        UserDefaults.standard.removeObject(forKey: DeviceRegistration.registeredKey)
    }

    // MARK: - the Keychain

    private static func query() -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
         kSecAttrAccount as String: account]
    }

    /// the key's blob, and what it was made to ask for (nil for one made before that was kept)
    private static func stored() throws -> (blob: Data, needs: String?)? {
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
        return (blob, item[kSecAttrDescription as String] as? String)
    }

    private static func store(_ blob: Data, needs: String?) throws {
        var q = query()
        q[kSecValueData as String] = blob
        q[kSecAttrDescription as String] = needs
        q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        let status = SecItemAdd(q as CFDictionary, nil)
        asked = nil
        guard status == errSecSuccess || status == errSecDuplicateItem else { throw Problem.keychain(status) }
    }
}

/// A payload as core and the nodes check it: JSON with sorted keys and no spaces (thread 2800 [4002]).
enum SignedPayload {
    /// `fields` plus `ws`, `machine`, `ts` (whole seconds) and a fresh 32-hex `nonce`. A nil field
    /// goes as JSON null.
    static func make(ws: String, machine: String, _ fields: [String: Any?], now: Date = Date(),
                     nonce: String = SignedPayload.nonce()) throws -> String {
        var all: [String: Any] = [:]
        for (k, v) in fields { all[k] = v ?? NSNull() }
        all["ws"] = ws
        all["machine"] = machine
        all["ts"] = Int(now.timeIntervalSince1970)
        all["nonce"] = nonce
        let data = try JSONSerialization.data(withJSONObject: all, options: [.sortedKeys, .withoutEscapingSlashes])
        return String(decoding: data, as: UTF8.self)
    }

    static func nonce() -> String { (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined() }
}

/// This device as core knows it (`POST /v1/me/devices`): registered once per key, then kept.
enum DeviceRegistration {
    static let registeredKey = "deviceKeyRegistered"     // the fingerprint core has

    struct Device: Decodable { let id: String; let name: String?; let fingerprint: String }
    struct NoContent: Decodable {}

    /// What it's called in the person's device list: the device's own name where the system gives it.
    static var name: String {
        #if os(iOS)
        let kind = UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone"
        let given = UIDevice.current.name
        return given == kind ? "Pointman on this \(kind)" : given
        #else
        return Host.current().localizedName ?? "Pointman on this Mac"
        #endif
    }

    /// Which of the built-in groups its settings read (docs/dev/config.md, "Per device and per group"):
    /// app.mobile.toml on the iPhone and iPad, app.desktop.toml on the Mac.
    static var kind: String {
        #if os(iOS)
        "mobile"
        #else
        "desktop"
        #endif
    }

    /// Makes the key if there isn't one and tells core its public half and kind, once per key and sign-in
    /// (and when the key changed, the old one goes). Core knows a device by the token that posted its key,
    /// which is how it finds this device's panes, so a new sign-in posts it again and core moves the device
    /// onto the new token (panedev, thread 7235 [7416]). One registered before it sent its kind posts once
    /// more with it, the same key being the same device. Quietly does nothing where there's no key to be
    /// had, or on a core without the route.
    static func ensure(_ api: API) async {
        let before = UserDefaults.standard.string(forKey: registeredKey)
        guard DeviceKey.available, let key = try? DeviceKey.key() else { return }
        let mark = "\(DeviceKey.fingerprint(of: key.publicKeyX963)) \(signIn(api.token)) \(kind)"
        guard before != mark else { return }
        do {
            let made: Device = try await send("POST", "v1/me/devices",
                                              ["name": name, "key": key.publicKeyX963.base64EncodedString(), "kind": kind], api: api)
            UserDefaults.standard.set("\(made.fingerprint) \(signIn(api.token)) \(kind)", forKey: registeredKey)
            if let old = before?.split(separator: " ").first.map(String.init), old != made.fingerprint {
                await remove(old, api: api)
            }
        } catch {
            // a core before MB-272 answers 404: tried again next launch
        }
    }

    /// Which sign-in this is, without keeping the token: the start of its SHA-256.
    static func signIn(_ token: String) -> String {
        SHA256.hash(data: Data(token.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
    }

    /// This device's last key, gone from the Keychain: off the person's device list in core too.
    /// Nodes that pinned it keep it until it's unpinned there, though it can't sign any more.
    static func remove(_ fingerprint: String, api: API) async {
        guard let mine: [Device] = try? await send("GET", "v1/me/devices", nil, api: api),
              let old = mine.first(where: { $0.fingerprint == fingerprint }) else { return }
        let _: NoContent? = try? await send("DELETE", "v1/me/devices/\(old.id)", nil, api: api)
    }

    /// the mark ensure() keeps starts with the fingerprint core has
    static var registered: Bool {
        guard let mark = UserDefaults.standard.string(forKey: registeredKey), let now = try? DeviceKey.fingerprint() else { return false }
        return mark.split(separator: " ").first.map(String.init) == now
    }

    private struct Envelope: Decodable { struct E: Decodable { let message: String }; let error: E }

    /// One call to core with the app's token (as the vault's calls are), core's message as the error.
    static func send<T: Decodable>(_ method: String, _ path: String, _ body: [String: Any]?, api: API) async throws -> T {
        var req = URLRequest(url: api.baseURL.appending(path: path))
        req.httpMethod = method
        req.setValue("Bearer \(api.token)", forHTTPHeaderField: "Authorization")
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await API.session.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            throw VaultWrite.Problem((try? JSONDecoder().decode(Envelope.self, from: data))?.error.message ?? "Core answered \(status).")
        }
        if data.isEmpty, let none = NoContent() as? T { return none }      // 204
        return try JSONDecoder().decode(T.self, from: data)
    }
}

extension AppModel {
    /// At launch: an owner's app makes its device key and tells core its public half (once per key).
    /// Never under XCTest: the Mac's test host is a Debug Pointman with the app's own defaults.
    func registerDevice() async {
        guard NSClassFromString("XCTestCase") == nil else { return }
        guard let api, (try? await workspaceID(BoardV1(api))) != nil, canOpenTerminals else { return }
        DeviceKey.retireAskingMacKey()
        await DeviceRegistration.ensure(api)
    }
}

/// Settings › This device: its fingerprint, and the one command that lets a machine take what it
/// signs. Pinned on the machine itself, never through the board, so the board can't add a device.
struct ThisDeviceSection: View {
    @Environment(AppModel.self) private var model
    @State private var fingerprint: String?
    @State private var problem: String?
    @State private var registered = DeviceRegistration.registered
    @State private var copied = false

    var command: String { "pointman devices add \(fingerprint ?? "…")" }

    var body: some View {
        if model.canOpenTerminals && DeviceKey.available {
            Section {
                if let fingerprint {
                    LabeledContent("Fingerprint") {
                        Text(fingerprint).font(.body.monospaced()).textSelection(.enabled)
                    }
                    .accessibilityIdentifier("device-fingerprint")
                    LabeledContent("On the board", value: registered ? "Registered" : "Not yet")
                    HStack(spacing: Space.s) {
                        Text(command).font(.caption.monospaced()).textSelection(.enabled).lineLimit(2)
                        Spacer(minLength: Space.s)
                        Button(copied ? "Copied" : "Copy") { copy() }.buttonStyle(.bordered).clickable()
                    }
                } else if let problem {
                    Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Tone.needsYou)
                } else {
                    ProgressView()
                }
            } header: {
                Text("This device")
            } footer: {
                Text("Shells, the keys to a session and answers to its questions are signed here\(DeviceKey.asks ? ", behind \(TerminalGate.name)" : ""). Run the command on each machine you'll use, at its own terminal, so it takes what this device signs.")
            }
            .task { await load() }
        }
    }

    private func load() async {
        do {
            fingerprint = try DeviceKey.fingerprint()
            problem = nil
        } catch {
            problem = error.localizedDescription
        }
        if let api = model.api, !registered {
            await DeviceRegistration.ensure(api)
            registered = DeviceRegistration.registered
        }
    }

    private func copy() {
        #if os(iOS)
        UIPasteboard.general.string = command
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(command, forType: .string)
        #endif
        copied = true
    }
}
