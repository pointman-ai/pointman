import CryptoKit
import LocalAuthentication
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// This device's key (MB-271; Support/DeviceKey.swift): its fingerprint, the payload's canonical form,
/// and signatures in the form core and the nodes check (thread 2800 [4002], [4007]): ECDSA P-256
/// over SHA-256 of "pointman-sig-v1\n" + payload, raw r ‖ s. The vectors are Python's `cryptography`.
/// Compiled into the Mac's tests too.
final class DeviceKeyTests: XCTestCase {
    /// the vectors' key: the scalar with bytes 1…32
    static let key = try! P256.Signing.PrivateKey(rawRepresentation: Data(1...32))

    func testItsFingerprint() {
        XCTAssertEqual(Self.key.publicKeyX963.base64EncodedString(),
                       "BFFcPW6545a5BNP+yn9U/c0MwemXvzddylFa0KbDtANfRTa+OlDzGPv5pUdZAqIhUCvvDVfgjFOyzApW8X2fk1Q=")
        XCTAssertEqual(Self.key.publicKeyX963.count, 65, "X9.63: 04 ‖ X ‖ Y")
        XCTAssertEqual(DeviceKey.fingerprint(of: Self.key.publicKeyX963), "4269-8894-31E3-1319")
    }

    /// A sign-in is told apart without keeping its token: core knows a device by the token that posted its
    /// key, so a new sign-in posts the key again (panes per device, thread 7235 [7416]).
    func testASignInIsKnownWithoutItsToken() {
        let a = DeviceRegistration.signIn("mb_first"), b = DeviceRegistration.signIn("mb_second")
        XCTAssertEqual(a.count, 16)
        XCTAssertEqual(a, DeviceRegistration.signIn("mb_first"))
        XCTAssertNotEqual(a, b)
        XCTAssertFalse(a.contains("first"))
    }

    /// The built-in group a device's settings read, sent when it registers (docs/dev/config.md, "Per device
    /// and per group"): app.mobile.toml on the iPhone and iPad, app.desktop.toml on the Mac.
    func testItsKind() {
        #if os(iOS)
        XCTAssertEqual(DeviceRegistration.kind, "mobile")
        #else
        XCTAssertEqual(DeviceRegistration.kind, "desktop")
        #endif
    }

    func testThePayloadIsSortedWithNoSpaces() throws {
        let payload = try SignedPayload.make(ws: "ws_1", machine: "studio", ["op": "terminal.open", "kind": "shell"],
                                             now: Date(timeIntervalSince1970: 1791340800.7),
                                             nonce: "00112233445566778899aabbccddeeff")
        XCTAssertEqual(payload, #"{"kind":"shell","machine":"studio","nonce":"00112233445566778899aabbccddeeff","op":"terminal.open","ts":1791340800,"ws":"ws_1"}"#)
        let nulls = try SignedPayload.make(ws: "ws_1", machine: "m", ["folder": nil, "thread": 868, "target": "~/a/b"], nonce: "n")
        XCTAssertTrue(nulls.contains(#""folder":null"#), "a missing field is null, not left out")
        XCTAssertTrue(nulls.contains(#""target":"~/a/b""#), "slashes as they are")
        XCTAssertEqual(SignedPayload.nonce().count, 32)
        XCTAssertNotEqual(SignedPayload.nonce(), SignedPayload.nonce())
    }

    /// Python signed it; CryptoKit checks it as the node's p256 does, so the two agree on the form.
    func testASignatureFromPythonChecks() throws {
        let payload = #"{"kind":"shell","machine":"studio","nonce":"00112233445566778899aabbccddeeff","op":"terminal.open","ts":1791340800,"ws":"ws_1"}"#
        let raw = try XCTUnwrap(Data(base64Encoded: "C2CUOStxm6efhojZdIHYagIkk0WXqqQykpmCqNS90rXA7vkJGLH92eHdt3MZJ+y/JROijQ0yf/WLPd5vgbrWow=="))
        let signature = try P256.Signing.ECDSASignature(rawRepresentation: raw)
        XCTAssertTrue(Self.key.publicKey.isValidSignature(signature, for: Data((DeviceKey.domain + payload).utf8)))
        XCTAssertFalse(Self.key.publicKey.isValidSignature(signature, for: Data(payload.utf8)), "only under its prefix")
    }

    func testTheAppsSignaturesCheck() throws {
        let payload = try SignedPayload.make(ws: "ws_1", machine: "studio", ["op": "session.answer", "question": "q_1", "pane": "w1:p2", "key": "1"])
        let raw = try Self.key.sign(Data((DeviceKey.domain + payload).utf8))
        XCTAssertEqual(raw.count, 64, "raw r ‖ s")
        let signature = try P256.Signing.ECDSASignature(rawRepresentation: raw)
        XCTAssertTrue(Self.key.publicKey.isValidSignature(signature, for: Data((DeviceKey.domain + payload).utf8)))
        let other = P256.Signing.PrivateKey()
        XCTAssertFalse(other.publicKey.isValidSignature(signature, for: Data((DeviceKey.domain + payload).utf8)))
    }

    /// MB-303: what a key was made to ask for is kept beside it; one made before that was kept took
    /// biometry wherever the device has a sensor.
    func testWhatTheKeyNeeds() {
        XCTAssertTrue(DeviceKey.needsBiometry(kept: "biometry", biometryType: .none))
        XCTAssertFalse(DeviceKey.needsBiometry(kept: "presence", biometryType: .touchID))
        XCTAssertTrue(DeviceKey.needsBiometry(kept: nil, biometryType: .touchID))
        XCTAssertFalse(DeviceKey.needsBiometry(kept: nil, biometryType: .none))
        XCTAssertFalse(DeviceKey.needsBiometry(kept: "none", biometryType: .touchID))
    }

    /// 4841 [4941]: a Mac's key asks for nothing, so the gate doesn't either; an older Mac key that
    /// asks (or a phone's) still does until it's retired.
    func testAMacKeyDoesntAsk() {
        XCTAssertFalse(DeviceKey.asks(kept: "none", new: "none", hasKey: true))
        XCTAssertTrue(DeviceKey.asks(kept: "presence", new: "none", hasKey: true), "made before: asks until retired")
        XCTAssertTrue(DeviceKey.asks(kept: nil, new: "none", hasKey: true), "made before needs were kept")
        XCTAssertFalse(DeviceKey.asks(kept: nil, new: "none", hasKey: false), "the next one is made asking nothing")
        XCTAssertTrue(DeviceKey.asks(kept: nil, new: "biometry", hasKey: false))
        for needs in ["biometry", "presence", "none"] { XCTAssertNotNil(DeviceKey.accessControl(needs: needs), needs) }
        #if os(macOS)
        XCTAssertEqual(DeviceKey.newKeyNeeds, "none")
        #endif
    }

    /// MB-303: with the sensor off for now the gate says why, not "Face ID was cancelled"; with none
    /// set up it takes the passcode, as before.
    func testBiometryOffSaysWhy() {
        XCTAssertNil(TerminalGate.offReason(.biometryNotEnrolled))
        XCTAssertNil(TerminalGate.offReason(.biometryNotAvailable))
        XCTAssertNil(TerminalGate.offReason(.userCancel))
        XCTAssertNotNil(TerminalGate.offReason(.biometryLockout))
        #if os(macOS)
        XCTAssertEqual(TerminalGate.offReason(.systemCancel),
                       "Touch ID is off while the lid is closed: open the lid, or use a keyboard with Touch ID.")
        XCTAssertNotNil(TerminalGate.offReason(.biometryDisconnected))
        #endif
        XCTAssertEqual(DeviceKey.Problem.biometryOff("why").errorDescription, "why")
        XCTAssertEqual(DeviceKey.Problem.cancelled.errorDescription, "Not signed: \(TerminalGate.name) was cancelled.")
    }

    /// On a simulator (no enclave) a debug build keeps a stand-in key: the same one each time.
    func testTheKeyStays() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("on a device or a Mac this would make the app's real key")
        #else
        try XCTSkipUnless(DeviceKey.available, "no key can be had here")
        let first = try DeviceKey.fingerprint()
        XCTAssertEqual(try DeviceKey.fingerprint(), first)
        XCTAssertEqual(first.count, 19)
        #endif
    }
}
