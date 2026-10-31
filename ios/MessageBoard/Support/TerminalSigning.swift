import CryptoKit
import Foundation
import Security
import SwiftUI

// Terminals signed by this device (MB-274, signing step S4: docs/dev/terminals-signing.md; the review's
// B3). An open and an answer carry a signature by this device's key (Support/DeviceKey.swift), which
// core passes through and the machine's node checks against the devices pinned on it. Then a signed
// terminal's controls (keys on and off, resize, close) go inside its sealed frames, where core can't
// forge them. And the app seals only to a machine key whose fingerprint the person confirmed on this
// device, so a core handing out a key of its own can't sit in the middle. Shared with the Mac.

/// What core passes through to the node, unchanged (thread 2800 [4002]).
struct SignedRequest: Equatable {
    /// the device's fingerprint
    let device: String
    /// the JSON that was signed
    let payload: String
    /// raw r ‖ s, base64
    let signature: String
}

enum TerminalSigning {
    /// The id the app picks for an open, 16 to 64 of [A-Za-z0-9_-]: core binds its terminal's id to it.
    static func openID() -> String {
        let bytes = (0..<18).map { _ in UInt8.random(in: 0...255) }
        return Data(bytes).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
    }

    /// SHA-256 of the sealed key's 92 bytes (not its base64), lowercase hex ([4007]).
    static func sealedKeySHA256(_ sealed: String) -> String {
        SHA256.hash(data: Data(base64Encoded: sealed) ?? Data()).map { String(format: "%02x", $0) }.joined()
    }

    /// The open's payload: what it opens, where, and the key it carries.
    static func openPayload(_ target: TerminalTarget, ws: String, sealedKey: String, openID: String, driverUntil: Int? = nil,
                            now: Date = Date(), nonce: String = SignedPayload.nonce()) throws -> String {
        var fields: [String: Any?] = [
            "op": "terminal.open",
            "kind": target.kind.rawValue,
            "handle": target.handle,
            "folder": target.kind == .session ? nil : target.folder,
            "open_id": openID,
            "sealed_key_sha256": sealedKeySHA256(sealedKey),
        ]
        // a shell that starts a program (EXT-16): its line, beside the folder, so core can't add, change or
        // drop one; left out otherwise, so a plain shell signs as before
        if target.kind == .shell, let command = target.command { fields["command"] = command }
        // an agent asked to type in it (Panel Control, thread 7347 [7363]): who, and until when, signed, so
        // core can't grant it; left out otherwise, so today's signatures are unchanged
        if let driver = target.driver, let until = driverUntil {
            fields["driver"] = driver
            fields["driver_until"] = until
            fields["driver_mode"] = TerminalDriver.Mode.type.rawValue        // an agent's pane: always typing
        }
        return try SignedPayload.make(ws: ws, machine: target.machine, fields, now: now, nonce: nonce)
    }

    /// A video pane's open (docs/dev/video.md, "Opening one"; settled in thread 11576 [11655]): which
    /// extension's pane, on what (`target` as it's sent, `{}` when none), and the key it carries. Core binds
    /// the pane's id to `open_id`; the node checks every field against `pane.open`'s params.
    static func paneOpenPayload(ext: String, open: String, target: [String: Any], machine: String, ws: String,
                                sealedKey: String, openID: String, now: Date = Date(),
                                nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: machine,
                               ["op": "pane.open", "extension": ext, "open": open, "target": target,
                                "sealed_key_sha256": sealedKeySHA256(sealedKey), "open_id": openID],
                               now: now, nonce: nonce)
    }

    /// A call's pane's payload (VOICE-16; shipwright, 21420 [21519]): the call in place of an extension and its pane,
    /// no `extension` or `open` keys at all. The node checks the call is the job's and one it hosts.
    static func callOpenPayload(call: String, target: [String: Any], machine: String, ws: String, sealedKey: String,
                                openID: String, now: Date = Date(), nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: machine,
                               ["op": "pane.open", "call": call, "target": target,
                                "sealed_key_sha256": sealedKeySHA256(sealedKey), "open_id": openID],
                               now: now, nonce: nonce)
    }

    /// An answer's payload: which question, in which pane, and the key it types.
    static func answerPayload(question: String, pane: String, key: String, machine: String, ws: String,
                              now: Date = Date(), nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: machine,
                               ["op": "session.answer", "question": question, "pane": pane, "key": key],
                               now: now, nonce: nonce)
    }

    /// Signs a payload with this device's key, asking for nothing (N3).
    static func sign(_ payload: String) throws -> SignedRequest {
        let fingerprint = try DeviceKey.fingerprint()
        return SignedRequest(device: fingerprint, payload: payload, signature: try DeviceKey.sign(payload))
    }
}

/// The machine keys the person confirmed on this device (S4's check 6): approving a machine in
/// Settings, or checking its fingerprint the first time a terminal opens on it. The app seals a
/// terminal's key only to one of these, whatever core says the machine's key is. Kept in the Keychain,
/// this app's only: on a Mac, agents running as the person can write its UserDefaults (shipwright, [4204]).
enum MachineTrust {
    static var service: String { PairedBoard.keychain("ai.aurelio.pointman.trusted-machines") }
    static let account = "v1"

    /// "9F91-BD99-0A58-A985" for a machine's X25519 key in base64 (vault.py's `fingerprint`)
    static func fingerprint(ofKey key: String) -> String? {
        guard let raw = Data(base64Encoded: key), raw.count == 32 else { return nil }
        return DeviceKey.fingerprint(of: raw)
    }

    static func trusted(_ machine: String) -> Set<String> {
        Set(all()[machine] ?? [])
    }

    static func isTrusted(_ fingerprint: String, for machine: String) -> Bool {
        trusted(machine).contains(plain(fingerprint))
    }

    /// Confirmed under the machine's id or its name: approvals from before TYPES-20 kept the name, Settings keeps the
    /// id since, and either is the person's word for that key (TYPES-29).
    static func isTrusted(_ fingerprint: String, forIdOrName machine: String) -> Bool {
        isTrusted(fingerprint, for: machine) || isTrusted(fingerprint, for: MachineNames.shared.name(machine))
    }

    /// two fingerprints alike, written however (as core compares them)
    static func same(_ a: String, _ b: String) -> Bool { plain(a) == plain(b) }

    static func trust(_ fingerprint: String, for machine: String) {
        var everything = all()
        everything[machine] = Array(trusted(machine).union([plain(fingerprint)])).sorted()
        save(everything)
    }

    /// Forgets every machine (tests; a device being handed on).
    static func forgetAll() {
        if !Keychain.inMemoryOnly { SecItemDelete(query() as CFDictionary) }
        kept.withLock { $0 = [:] }
    }

    // MARK: the Keychain

    private static func query() -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
    }

    /// What the Keychain gave, read once a launch (MB-739): the main thread asked for it at every launch and waited on a
    /// prompt. Nil until read.
    private static let kept = Locked<[String: [String]]?>(nil)

    /// Reads the Keychain now (off the main thread, at launch), so `all()` answers from memory.
    static func preload() { _ = all() }

    static func all() -> [String: [String]] {
        if let held = kept.withLock({ $0 }) { return held }
        if Keychain.inMemoryOnly { kept.withLock { $0 = [:] }; return [:] }   // a harness or a test: in memory (MB-740)
        if Thread.isMainThread && NSClassFromString("XCTestCase") == nil { return [:] }   // never a Keychain read on main
        let found = readKeychain()
        kept.withLock { $0 = found }
        return found
    }

    private static func readKeychain() -> [String: [String]] {
        var q = query()
        q[kSecReturnData as String] = true
        var out: AnyObject?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return [:] }
        return (try? JSONDecoder().decode([String: [String]].self, from: data)) ?? [:]
    }

    static func save(_ everything: [String: [String]]) {
        guard let data = try? JSONEncoder().encode(everything) else { return }
        kept.withLock { $0 = everything }
        if Keychain.inMemoryOnly { return }
        SecItemDelete(query() as CFDictionary)
        var q = query()
        q[kSecValueData as String] = data
        q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        SecItemAdd(q as CFDictionary, nil)
    }

    /// as core compares them: letters and digits, upper case, grouped in fours
    private static func plain(_ fp: String) -> String {
        let chars = Array(fp.uppercased().filter { $0.isLetter || $0.isNumber })
        return stride(from: 0, to: chars.count, by: 4).map { String(chars[$0..<min($0 + 4, chars.count)]) }.joined(separator: "-")
    }
}

/// A machine key to check before anything is sealed to it: the person compares it with what the
/// machine shows, and says so (or not).
struct MachineKeyCheck: Identifiable {
    let machine: String
    let fingerprint: String
    let answer: (Bool) -> Void
    var id: String { machine + fingerprint }
}

extension MachineKey {
    /// The key listed for `machine`. The list names machines by id since TYPES-20, where a shell may name one by
    /// hostname (the agents' status, a kept layout): both are read as MachineNames keeps them, once the list has
    /// taught it each id's name. Matching the text as it came found no key for mac-m4 (TYPES-29).
    static func listed(_ machine: String, in keys: [MachineKey]) -> MachineKey? {
        let want = MachineNames.shared.key(stored: machine)
        return keys.first { MachineNames.shared.key(stored: $0.machine) == want }
    }
}

extension AppModel {
    /// The machine's vault key to seal a terminal's or a video pane's key to, as one the person confirmed on
    /// this device (S4: core can't swap it): asked for the first time it's seen. nil when they said no.
    func sealingKey(_ machine: String, v1: BoardV1, ws: String) async throws -> String? {
        let keys = try await v1.machineKeys(in: ws)            // learns each machine's name
        guard let listed = MachineKey.listed(machine, in: keys), let key = listed.key,
              let fingerprint = MachineTrust.fingerprint(ofKey: key) else {
            throw TerminalProblem("\(MachineNames.shared.name(machine))'s vault key isn't approved yet (Settings › Privacy & Security), so nothing can be sealed to it.")
        }
        if !MachineTrust.isTrusted(fingerprint, forIdOrName: listed.machine) {
            guard await confirmMachineKey(listed.machine, fingerprint: fingerprint) else { return nil }
            MachineTrust.trust(fingerprint, for: listed.machine)
        }
        return key
    }

    /// Asks the person to compare a machine key with what the machine shows; true once they've said it
    /// matches. Answered once, however the sheet goes away; one still open when another is asked (Open
    /// tapped again) is a no, else its terminal waited for ever (iobugs, thread 7376).
    func confirmMachineKey(_ machine: String, fingerprint: String) async -> Bool {
        await withCheckedContinuation { done in
            keyCheck?.answer(false)
            var answered = false
            keyCheck = MachineKeyCheck(machine: machine, fingerprint: fingerprint) { [weak self] yes in
                guard !answered else { return }
                answered = true
                self?.keyCheck = nil
                done.resume(returning: yes)
            }
        }
    }
}

extension View {
    /// The machine-key check, as a small sheet (loupe, thread 2800 [4223]: an alert is too cramped to
    /// compare by eye). `on`: from this view (false while a sheet over it shows it).
    func machineKeyCheck(_ model: AppModel, on: Bool = true) -> some View {
        sheet(item: Binding(get: { on ? model.keyCheck : nil }, set: { if $0 == nil { model.keyCheck?.answer(false) } })) { check in
            MachineKeyCheckSheet(check: check)
        }
    }
}

/// What to run on the machine, in a box with Copy; the fingerprint it should show, big and in its four
/// groups, to hold against the machine's screen; then "They match: Trust", with Cancel the default,
/// so Return never trusts a key by accident.
struct MachineKeyCheckSheet: View {
    let check: MachineKeyCheck
    @State private var copied = false
    static let command = "pointman machine fingerprint"

    var body: some View {
        VStack(alignment: .leading, spacing: Space.l) {
            VStack(alignment: .leading, spacing: Space.xs) {
                Text("Check \(MachineNames.shared.name(check.machine))'s key").font(.title3.weight(.semibold))
                Text("Before this device seals anything to \(MachineNames.shared.name(check.machine)), make sure the key the board has is the one the machine shows.")
                    .font(.subheadline).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: Space.s) {
                Text("1. On \(MachineNames.shared.name(check.machine)), run").font(.subheadline.weight(.medium))
                HStack(spacing: Space.s) {
                    Text(Self.command).font(.callout.monospaced()).textSelection(.enabled).lineLimit(1)
                        .minimumScaleFactor(0.7)
                    Spacer(minLength: Space.s)
                    Button(copied ? "Copied" : "Copy") { copy() }.buttonStyle(.bordered).clickable()
                        .accessibilityIdentifier("key-check-copy")
                }
                .padding(.horizontal, Space.m).padding(.vertical, Space.s)
                .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            }
            VStack(alignment: .leading, spacing: Space.s) {
                Text("2. It should show").font(.subheadline.weight(.medium))
                Text(check.fingerprint)
                    .font(.system(size: 30, weight: .medium, design: .monospaced))
                    .minimumScaleFactor(0.6).lineLimit(1)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(.vertical, Space.s)
                    .accessibilityLabel("Fingerprint " + check.fingerprint.map { $0 == "-" ? ", " : String($0) }.joined(separator: " "))
                    .accessibilityIdentifier("key-check-fingerprint")
            }
            Text("This device then seals terminals to that key alone.").font(.footnote).foregroundStyle(.secondary)
            HStack(spacing: Space.m) {
                Button("Cancel", role: .cancel) { check.answer(false) }
                    .keyboardShortcut(.defaultAction)          // Return cancels: trusting takes a deliberate tap
                    .accessibilityIdentifier("key-check-cancel")
                Spacer(minLength: Space.s)
                Button("They match: Trust") { check.answer(true) }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("key-check-trust")
            }
            #if os(iOS)
            .controlSize(.large)
            #endif
        }
        .padding(Space.xl)
        #if os(iOS)
        .presentationDetents([.medium])
        .presentationDragIndicator(.visible)
        #else
        .frame(width: 440)
        #endif
        .lookScheme()
    }

    private func copy() {
        #if os(iOS)
        UIPasteboard.general.string = Self.command
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(Self.command, forType: .string)
        #endif
        copied = true
    }
}
