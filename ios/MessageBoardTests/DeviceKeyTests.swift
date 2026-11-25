import CryptoKit
import LocalAuthentication
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// This device's key (MB-271; Support/DeviceKey.swift): its fingerprint, the payload's canonical form,
/// and signatures in the form core and the nodes check (channel 2800 [4002], [4007]): ECDSA P-256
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
    /// key, so a new sign-in posts the key again (panes per device, channel 7235 [7416]).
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

    /// N3: a key signs with no prompt while the device is unlocked. One kept as asking for Face ID, Touch ID
    /// or the passcode (or kept before that was written down) is replaced before it's ever used, so it
    /// never prompts, and the new one registers and waits to be let in.
    func testAKeyThatAskedIsReplaced() {
        XCTAssertFalse(DeviceKey.retires(kept: "none"))
        for asked in ["biometry", "presence", nil] { XCTAssertTrue(DeviceKey.retires(kept: asked), "\(asked ?? "nil")") }
        XCTAssertEqual(DeviceKey.signsUnasked, "none")
        XCTAssertNotNil(DeviceKey.accessControl())
    }

    /// On a simulator (no enclave) a debug build keeps a stand-in key: the same one each time.
    /// MB-720 (James, 1018 [27041]): the key is read from the Keychain once a launch, not for every signature: on the
    /// Mac each read of an item that trusts another build asked for the login password again.
    func testTheKeychainIsReadOnceForManySignatures() throws {
        #if !targetEnvironment(simulator)
        throw XCTSkip("on a device or a Mac this would make the app's real key")
        #else
        try XCTSkipUnless(DeviceKey.available, "no key can be had here")
        _ = try DeviceKey.fingerprint()                 // made or found, kept
        DeviceKey.dropKeptForTests()
        let before = DeviceKey.keychainReads
        let first = try DeviceKey.fingerprint()
        for _ in 0..<20 { _ = try DeviceKey.sign("payload") }
        XCTAssertEqual(try DeviceKey.fingerprint(), first)
        XCTAssertEqual(DeviceKey.keychainReads - before, 1, "one read for a fingerprint and twenty signatures")
        #endif
    }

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
