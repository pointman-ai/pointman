import XCTest
@testable import MessageBoard

/// Pairing a new device (Support/Pairing.swift): which links pair, and how long a code has left.
@MainActor
final class PairingTests: XCTestCase {
    func testCodeAndTokenLinksBothPair() throws {
        let code = try XCTUnwrap(AppModel.parsePairing("dailies://pair?url=https%3A%2F%2Fjames.pointman.network&code=abcd1234efgh"))
        XCTAssertEqual(code.url.absoluteString, "https://james.pointman.network")
        XCTAssertEqual(code.code, "abcd1234efgh")
        XCTAssertNil(code.token)                           // a QR from Settings › Pair a device never holds a token
        let token = try XCTUnwrap(AppModel.parsePairing(" dailies://pair?url=http://mac.local:8787&token=dl_x&name=ipad\n"))
        XCTAssertEqual(token.token, "dl_x")                // mb pair's links still work
        XCTAssertEqual(token.name, "ipad")
        XCTAssertNil(AppModel.parsePairing("dailies://pair?url=https://james.pointman.network"))
        XCTAssertNil(AppModel.parsePairing("dailies://pair?url=https://james.pointman.network&code="))
        XCTAssertNil(AppModel.parsePairing("https://james.pointman.network/pair?code=abcd1234"))
    }

    func testCodesCountDown() {
        let now = Date(timeIntervalSince1970: 1000)
        XCTAssertEqual(Pairing.left(until: 1600, now: now), "10:00")
        XCTAssertEqual(Pairing.left(until: 1065.9, now: now), "1:05")
        XCTAssertNil(Pairing.left(until: 1000, now: now))
        XCTAssertNotNil(Pairing.qr("dailies://pair?url=https%3A%2F%2Fjames.pointman.network&code=abcd1234efgh"))
    }

    /// A code is traded at core for this device's own token (CreateApp, no token), and a code core won't take says why.
    func testACodeIsTradedForAToken() async throws {
        let core = URL(string: "https://core.test")!
        BoardV1.answer(API(baseURL: core, token: ""), with: CoreRoutes.transport)
        CoreRoutes.start { _, _ in
            (201, #"{"token": "mb_ipad", "app": {"id": {"value": "app_9"}, "name": "Test iPad", "current": true, "lastUsedAt": "2026-10-24T05:00:00Z"}, "member": {"id": {"value": "mem_1"}, "handle": "james"}}"#)
        }
        let token = try await Pairing.redeem(code: "abcd1234efgh", name: "Test iPad", at: core)
        XCTAssertEqual(token, "mb_ipad")
        let asked = CoreRoutes.asked.withLock { $0 }
        XCTAssertEqual(asked.map { "\($0.method) \($0.url)" }, ["POST https://core.test\(Typed.v1("/me/apps"))"])
        XCTAssertEqual(asked.first?.body, .object(["app": .object(["name": .string("Test iPad")]), "pairingCode": .string("abcd1234efgh")]))

        CoreRoutes.start { _, _ in (400, #"{"error": {"code": "invalid_request", "message": "That code has been used."}}"#) }
        do {
            _ = try await Pairing.redeem(code: "abcd1234efgh", name: "Again", at: core)
            XCTFail("a used code")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e, BoardV1.Failure(status: 400, code: "pairing", message: "That code has been used."))
        }
        CoreRoutes.start { _, _ in (502, "Bad gateway") }
        do {
            _ = try await Pairing.redeem(code: "abcd1234efgh", name: "Again", at: core)
            XCTFail("a core that didn't answer")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.message, "The board didn't take that code. Ask for a new one.", "no words from core: ours")
        }
    }

    /// Against a real core (TEST_RUNNER_MB_SERVER, TEST_RUNNER_MB_TOKEN): a code signs a new device in
    /// as you, once.
    func testPairingThroughCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MB_SERVER"].flatMap(URL.init(string:)), let token = env["MB_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_MB_SERVER and TEST_RUNNER_MB_TOKEN")
        }
        let me = try await BoardV1(API(baseURL: server, token: token)).me()
        let made = try await BoardV1(API(baseURL: server, token: token)).newPairing()
        let link = try XCTUnwrap(AppModel.parsePairing(made.link))
        XCTAssertEqual(link.code, made.code)
        let theirs = try await Pairing.redeem(code: made.code, name: "Test iPad", at: link.url)
        XCTAssertNotEqual(theirs, token)
        let them = try await BoardV1(API(baseURL: link.url, token: theirs)).me()
        XCTAssertEqual(them.handle, me.handle, "the new device is signed in as you")
        do {
            _ = try await Pairing.redeem(code: made.code, name: "Again", at: link.url)
            XCTFail("a code works once")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.status, 400)
        }
    }
}
