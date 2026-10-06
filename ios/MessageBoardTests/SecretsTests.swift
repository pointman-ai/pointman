import CryptoKit
import XCTest
@testable import MessageBoard

/// /secrets from a reply box (Support/Secrets.swift; thread 2318): what counts as the command, and
/// the vault's v1 seal (checked against agent/vault.py's unseal by hand, [2333]).
final class SecretsTests: XCTestCase {
    func testTheCommand() {
        XCTAssertEqual(SecretCommand.parse("/secrets add GRAFANA_API_KEY")?.name, "GRAFANA_API_KEY")
        XCTAssertNil(SecretCommand.parse("/secrets add GRAFANA_API_KEY")?.value)
        XCTAssertEqual(SecretCommand.parse("/secrets add KEY glc_abc=/+x")?.value, "glc_abc=/+x")
        XCTAssertEqual(SecretCommand.parse("/secret add hetzner-ssh")?.name, "hetzner-ssh")
        XCTAssertNil(SecretCommand.parse("please /secrets add KEY"), "only at the start")
        XCTAssertNil(SecretCommand.parse("/secrets list"))
        XCTAssertNil(SecretCommand.ready("/secrets add GRAFANA"), "still typing the name")
        XCTAssertEqual(SecretCommand.ready("/secrets add GRAFANA_API_KEY ")?.name, "GRAFANA_API_KEY")
        XCTAssertEqual(SecretCommand.ready("/secrets add K v")?.value, "v")
    }

    /// Typing past a command's last argument doesn't crash the suggestions (it did for /secrets).
    func testTypingPastTheArguments() {
        XCTAssertNil(CommandInput.typing("/secrets add KEY value more", commands: [CommandSuggestions.secrets()]))
        let bare = BoardCommand(name: "pin", usage: "/pin", summary: "", args: [])
        XCTAssertNil(CommandInput.typing("/pin a b", commands: [bare]))
    }

    /// The seal opens with the machine's key, and only for its own secret number.
    func testTheSealOpensForItsMachineOnly() throws {
        let machine = Curve25519.KeyAgreement.PrivateKey()
        let payload = try VaultSeal.payload(name: "K", value: "v")
        let sealed = try XCTUnwrap(Data(base64Encoded: try VaultSeal.seal(payload, to: machine.publicKey.rawRepresentation.base64EncodedString(), secret: 42)))
        let eph = sealed.prefix(32), box = sealed.dropFirst(32)
        func open(_ secret: Int) throws -> Data {
            let shared = try machine.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: eph))
            let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(eph) + machine.publicKey.rawRepresentation,
                                                     sharedInfo: VaultSeal.info, outputByteCount: 32)
            return try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: box), using: key, authenticating: Data(String(secret).utf8))
        }
        XCTAssertEqual(try open(42), payload)
        XCTAssertThrowsError(try open(43))
        XCTAssertThrowsError(try VaultSeal.seal(payload, to: "not a key", secret: 1))
    }

    /// An agent's request on its post (MB-68): read from core's plain object, and "Add it" answers
    /// that post, for that name, in its thread.
    func testARequestAndItsDraft() throws {
        let json = #"{"name": "GRAFANA_API_KEY", "why": "to read the dashboards", "by": "scene", "status": "stored", "stored_by": "james"}"#
        let payload = try JSONDecoder().decode(Components.Schemas.PostOut.SecretRequestPayload.self, from: Data(json.utf8))
        let request = try XCTUnwrap(V1Models.secretRequest(payload))
        XCTAssertEqual(request, SecretRequest(name: "GRAFANA_API_KEY", why: "to read the dashboards", by: "scene", status: "stored", storedBy: "james"))
        XCTAssertFalse(request.isOpen)
        let draft = SecretRequestCard.draft(for: request, post: 2902, thread: 2318)
        XCTAssertEqual(draft.name, "GRAFANA_API_KEY")
        XCTAssertEqual(draft.request, 2902)
        XCTAssertEqual(draft.thread, 2318)
        XCTAssertEqual(draft.asker, "scene")
    }
}
