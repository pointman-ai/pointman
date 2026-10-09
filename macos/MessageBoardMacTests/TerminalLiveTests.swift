import XCTest
import CryptoKit
@testable import Message_Board

/// A terminal opened end to end as the app opens one (shipwright, 5179 [5755]): the open this app signs,
/// with no `thread` now an agent has one session (1018 [5701]), through a real core to a real node, which
/// checks the signature against the devices pinned on it. Never production: run it with MB_TERM_SERVER,
/// MB_TERM_TOKEN (a person), MB_TERM_MACHINE and MB_TERM_DEVICE (base64 of a throwaway P-256 key's raw
/// 32 bytes, registered in that core as the person's device and pinned in the node's allow file), so no
/// real device key is touched. It opens a shell, types, sees the answer, exits, and checks the exit is an
/// end (what `app.panes.terminal.on_exit` follows).
@MainActor
final class TerminalLiveTests: XCTestCase {
    private func until(_ seconds: Double, _ what: String, _ ok: () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !ok() {
            guard Date() < end else { throw NSError(domain: "TerminalLive", code: 1, userInfo: [NSLocalizedDescriptionKey: "timed out waiting for \(what)"]) }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    func testASignedShellOpensOnTheNodeAndItsExitIsAnEnd() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MB_TERM_SERVER"].flatMap(URL.init(string:)), let token = env["MB_TERM_TOKEN"],
              let machine = env["MB_TERM_MACHINE"], let raw = env["MB_TERM_DEVICE"].flatMap({ Data(base64Encoded: $0) }) else {
            throw XCTSkip("MB_TERM_SERVER, MB_TERM_TOKEN, MB_TERM_MACHINE and MB_TERM_DEVICE not set")
        }
        let device = try P256.Signing.PrivateKey(rawRepresentation: raw)
        let api = API(baseURL: server, token: token)
        let model = AppModel(api: api)
        let v1 = BoardV1(api)
        let found = try await model.workspaceID(v1)
        let ws = try XCTUnwrap(found)
        let keys = try await v1.machineKeys(in: ws)
        let key = try XCTUnwrap(keys.first { $0.machine == machine }?.key, "\(machine)'s key, approved")

        // as AppModel.openTerminal does, the device key aside: sealed to the machine, the open signed
        let target = TerminalTarget.shell(on: machine, in: nil)
        let session = TerminalSession(target, signed: true)
        let sealed = try session.sealedKey(to: key)
        let openID = TerminalSigning.openID()
        let payload = try TerminalSigning.openPayload(target, ws: ws, sealedKey: sealed, openID: openID)
        XCTAssertFalse(payload.contains("thread"), payload)
        let signature = try device.signature(for: Data((DeviceKey.domain + payload).utf8)).rawRepresentation
        let signed = SignedRequest(device: DeviceKey.fingerprint(of: device.publicKey.x963Representation), payload: payload,
                                   signature: signature.base64EncodedString())
        var got = Data()
        session.output = { got.append($0) }
        session.resized(cols: 100, rows: 30)
        let started = Date()
        Task {
            await session.start(socket: { try await StreamSocket.connect(api, app: "Mac") },
                                open: { try await v1.openTerminal($0, in: ws) },
                                sealedKey: sealed, openID: openID, signature: signed)
        }
        try await until(20, "the shell") { session.isLive || !session.phase.isOpen }
        XCTAssertTrue(session.isLive, "the node took the signed open: \(session.phase)")
        let opened = Date().timeIntervalSince(started)

        session.send(Data("echo pane-e2e-$((40+2))\r".utf8))
        try await until(10, "the shell's answer") { String(decoding: got, as: UTF8.self).contains("pane-e2e-42") }
        session.send(Data("exit\r".utf8))
        try await until(10, "the shell to exit") { !session.phase.isOpen }
        XCTAssertTrue(session.ended, "a shell's exit is an end, which on_exit follows: \(session.phase)")
        print(String(format: "TERMINAL LIVE ok: signed open live in %.0f ms, typed, exited (%@)", opened * 1000,
                     "\(session.phase)"))
    }
}
