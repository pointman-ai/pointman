import CryptoKit
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Terminals from the apps (MB-265; Support/Terminals.swift, Support/QuestionCard.swift): frames and
/// the sealed key as the node reads them (vectors made with core's own vault.py and `cryptography`),
/// the keys a key bar sends, and a terminal opened against a fake stream playing core and the node.
/// Compiled into the Mac's tests too.
final class TerminalTests: XCTestCase {
    /// bytes 0…31: the key the vectors below were made with
    static let key = SymmetricKey(data: Data(0..<32))

    // MARK: - frames and the seal, as the node has them

    /// ChaCha20-Poly1305, nonce = BE u32 direction ‖ BE u64 seq, base64 of ciphertext ‖ tag, no AAD:
    /// Python's `ChaCha20Poly1305(key).encrypt(struct.pack(">IQ", d, seq), data, None)`.
    func testFramesAreTheNodes() throws {
        let cipher = TermCipher(key: Self.key)
        XCTAssertEqual(try cipher.open("LY+yKQO3QIi5ghspqmiHi0Cs5XPcnCg=", seq: 5), Data("hello\r\n".utf8))
        XCTAssertEqual(try cipher.seal(Data("ls\r".utf8), seq: 7), "RDUYskrQPiLeoESrx2QoGM9ndA==")
        XCTAssertThrowsError(try cipher.open("LY+yKQO3QIi5ghspqmiHi0Cs5XPcnCg=", seq: 6), "another seq is another nonce")
        XCTAssertThrowsError(try cipher.open("LY+yKQO3QIi5ghspqmiHi0Cs5XPcnCg=", seq: 5, direction: TermCipher.fromApp),
                             "a frame can't be sent back the other way")
        XCTAssertEqual(Array(try TermCipher.nonce(direction: 1, seq: 5).withUnsafeBytes { Data($0) }),
                       [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 5])
    }

    /// The machine's key in the vectors: X25519 from the bytes 100…131.
    static let machine = try! Curve25519.KeyAgreement.PrivateKey(rawRepresentation: Data(100..<132))

    /// The vault's v1 open (vault.py `unseal`, mb_vault's), in a domain: its HKDF info and the
    /// associated data. The vault's own is "messageboard secret v1" and the secret's number.
    static func unseal(_ sealed: String, info: String, context: String) throws -> Data {
        let raw = try XCTUnwrap(Data(base64Encoded: sealed))
        let eph = raw.prefix(32), box = raw.dropFirst(32)
        let shared = try machine.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: eph))
        let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(eph) + machine.publicKey.rawRepresentation,
                                                 sharedInfo: Data(info.utf8), outputByteCount: 32)
        return try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: box), using: key, authenticating: Data(context.utf8))
    }

    /// The node's `unseal_terminal_key(sealed, key, machine, kind)` (thread 2800 [3956])
    static func unsealTerminalKey(_ sealed: String, machine: String, kind: String) throws -> Data {
        try unseal(sealed, info: "pointman terminal v1", context: "\(machine)\n\(kind)")
    }

    /// The vault's own v1, as the open above has it: it opens vault.py's `seal(key, pub, 0)`.
    func testTheOpenIsTheVaults() throws {
        XCTAssertEqual(Self.machine.publicKey.rawRepresentation.base64EncodedString(), "fZwkMWU5glwYluV/KBl3Rnk85gy+461H2p0HuF+lXio=")
        let fromVaultPy = "3/d4l4tZuq5Hv7Em9Dfkr6/Lq50ST3Fmw2VazxFi/EEEYjNkfNEWpAI+bJRpp2D5mHpyk7XYCtBY3WqECJv63KJUoQ/50kd90e3XlMPlts7ACDPy5VV7kFgaTxw="
        XCTAssertEqual(try Self.unseal(fromVaultPy, info: "messageboard secret v1", context: "0"), Data(0..<32))
    }

    /// The key goes sealed in its own domain (the review's B1): HKDF info "pointman terminal v1", what
    /// it's for ("studio\nsession") as associated data, 92 bytes. The vector is Python's
    /// `cryptography` with a fixed ephemeral key (bytes 200…231) and nonce (0…11).
    func testTheKeyIsSealedInItsOwnDomain() throws {
        let fromPython = "TVuribBzPZ2Nzs8E8yHJC3Ybd2WmvbK92/rT56vfH2YAAQIDBAUGBwgJCgu3MFWfDIUQEGvbvg44/B1t/GM8C+Osu9Ju1DNZiOWzq6/FRlnxts8qlm8m6mAlOaE="
        XCTAssertEqual(try Self.unsealTerminalKey(fromPython, machine: "studio", kind: "session"), Data(0..<32))

        let cipher = TermCipher()
        let sealed = try cipher.sealed(to: Self.machine.publicKey.rawRepresentation.base64EncodedString(),
                                       for: .session("scene", on: "studio", thread: 1))
        XCTAssertEqual(Data(base64Encoded: sealed)?.count, 92, "core checks for 92 bytes: ephemeral key, nonce, key, tag")
        XCTAssertEqual(try Self.unsealTerminalKey(sealed, machine: "studio", kind: "session"), cipher.raw)
        XCTAssertThrowsError(try Self.unsealTerminalKey(sealed, machine: "studio", kind: "shell"), "a session's key opens no shell")
        XCTAssertThrowsError(try Self.unsealTerminalKey(sealed, machine: "nixos", kind: "session"), "nor on another machine")
        XCTAssertThrowsError(try Self.unseal(sealed, info: "messageboard secret v1", context: "0"), "nor as a vault secret")
        XCTAssertNotEqual(TermCipher().raw, cipher.raw, "a fresh key every time")
    }

    // MARK: - the key bar

    func testKeys() {
        XCTAssertEqual(TermKey.esc.bytes(applicationCursor: false), [0x1b])
        XCTAssertEqual(TermKey.tab.bytes(applicationCursor: true), [0x09])
        XCTAssertEqual(TermKey.up.bytes(applicationCursor: false), Array("\u{1b}[A".utf8))
        XCTAssertEqual(TermKey.up.bytes(applicationCursor: true), Array("\u{1b}OA".utf8), "vim and less ask for these")
        XCTAssertEqual(TermKey.left.bytes(applicationCursor: false), Array("\u{1b}[D".utf8))
        XCTAssertEqual(TermKey.control(UInt8(ascii: "c")), 3)
        XCTAssertEqual(TermKey.control(UInt8(ascii: "C")), 3)
        XCTAssertEqual(TermKey.control(UInt8(ascii: "[")), 0x1b)
        XCTAssertEqual(TermKey.control(UInt8(ascii: "1")), UInt8(ascii: "1"), "not a control key: as it is")
    }

    func testReasons() {
        XCTAssertEqual(TermFrame.reason("idle"), "Closed after 15 minutes with nothing typed or shown.")
        XCTAssertEqual(TermFrame.reason("node gone"), "The machine's node went offline.")
        XCTAssertEqual(TermFrame.reason(nil), "It closed.")
        XCTAssertEqual(TermFrame.reason("the pane went away"), "The pane went away.")
    }

    func testTargets() {
        XCTAssertEqual(TerminalTarget.session("scene", on: "mac-m4", thread: 868).title, "@scene's session on mac-m4")
        XCTAssertEqual(TerminalTarget.shell(on: "nixos", in: " ~/Documents ").title, "Shell on nixos · ~/Documents")
        XCTAssertNil(TerminalTarget.shell(on: "nixos", in: "  ").folder, "empty: home")
    }

    // MARK: - a terminal against a fake stream

    @MainActor
    func testASessionWatchesThenTakesTheKeys() async throws {
        let wire = FakeStream()
        let node = TermCipher(key: Self.key)
        let session = TerminalSession(.session("scene", on: "mac-m4", thread: 868), cipher: TermCipher(key: Self.key))
        var asked: TerminalRequest?
        var shown = Data()
        session.output = { shown.append($0) }
        session.resized(cols: 100, rows: 30)
        XCTAssertFalse(session.keysOn, "a session opens read-only")

        await session.start(socket: { wire }, open: { request in
            asked = request
            // the node answers before core's reply reaches the app: kept until the id is known
            wire.push(["t": "term_ctl", "id": "term_7", "op": "opened", "cols": 120, "rows": 40])
            wire.push(["t": "term", "id": "term_7", "seq": 0, "data": try node.seal(Data("snapshot".utf8), seq: 0, direction: 1)])
            wire.push(["t": "term", "id": "term_other", "seq": 0, "data": "AAAA"])      // someone else's: ignored
            try await Task.sleep(for: .milliseconds(50))
            return "term_7"
        }, machineKey: Self.machine.publicKey.rawRepresentation.base64EncodedString())

        let request = try XCTUnwrap(asked)
        XCTAssertEqual(request.target.handle, "scene")
        XCTAssertEqual(request.cols, 100, "opened at the view's size")
        XCTAssertEqual(try Self.unsealTerminalKey(request.sealedKey, machine: "mac-m4", kind: "session"), Self.key.withUnsafeBytes { Data($0) })
        XCTAssertEqual(session.phase, .live)
        XCTAssertEqual(session.paneSize, TerminalSession.Size(cols: 120, rows: 40), "drawn at the pane's size")
        XCTAssertEqual(shown, Data("snapshot".utf8))

        session.send(Data("x".utf8))
        session.resized(cols: 90, rows: 20)
        XCTAssertTrue(wire.sent.filter { $0["t"] as? String != "hello" }.isEmpty, "read-only: no keys, and a session's pane keeps its size")

        session.takeKeys()
        session.send(Data("y\r".utf8))
        session.send(Data("n".utf8))
        let keys = try XCTUnwrap(wire.sent.first { $0["op"] as? String == "keys" })
        XCTAssertEqual(keys["on"] as? Bool, true)
        let typed = wire.sent.filter { $0["t"] as? String == "term" }
        XCTAssertEqual(typed.compactMap { $0["seq"] as? UInt64 }, [0, 1], "in order, from 0")
        XCTAssertEqual(try node.open(typed[0]["data"] as! String, seq: 0, direction: TermCipher.fromApp), Data("y\r".utf8))

        wire.push(["t": "term", "id": "term_7", "seq": 1, "data": try node.seal(Data(" more".utf8), seq: 1, direction: 1)])
        try await waitFor { shown == Data("snapshot more".utf8) }
        XCTAssertEqual(shown, Data("snapshot more".utf8))

        wire.push(["t": "term_ctl", "id": "term_7", "op": "close", "reason": "idle"])
        try await waitFor { !session.isOpen }
        XCTAssertEqual(session.phase, .closed("Closed after 15 minutes with nothing typed or shown."))
    }

    @MainActor
    func testAShellFollowsTheViewAndClosesOnABadFrame() async throws {
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: "~/Documents"), cipher: TermCipher(key: Self.key))
        XCTAssertTrue(session.keysOn, "a shell takes keys from the start")
        session.resized(cols: 80, rows: 24)
        session.send(Data("ls\r".utf8))                         // typed before it's open: sent once it is
        await session.start(socket: { wire }, open: { _ in "term_8" }, machineKey: Self.machine.publicKey.rawRepresentation.base64EncodedString())
        XCTAssertEqual(session.phase, .opening)
        wire.push(["t": "term_ctl", "id": "term_8", "op": "opened", "cols": 80, "rows": 24])
        try await waitFor { session.isLive }
        let first = try XCTUnwrap(wire.sent.first { $0["t"] as? String == "term" })
        XCTAssertEqual(try TermCipher(key: Self.key).open(first["data"] as! String, seq: 0, direction: 0), Data("ls\r".utf8))

        session.resized(cols: 60, rows: 20)
        let resize = try XCTUnwrap(wire.sent.first { $0["op"] as? String == "resize" })
        XCTAssertEqual(resize["cols"] as? Int, 60)
        XCTAssertNil(session.paneSize)

        wire.push(["t": "term", "id": "term_8", "seq": 0, "data": try TermCipher().seal(Data("forged".utf8), seq: 0, direction: 1)])
        try await waitFor { !session.isOpen }
        XCTAssertEqual(session.phase, .closed("A frame didn't open with this terminal's key, so it was closed."))
    }

    /// Each side's seq is exactly the last plus 1, from 0: a frame that comes twice, or one missing, closes it.
    @MainActor
    func testASeqThatIsntTheNextCloses() async throws {
        for (seqs, last) in [([0, 0], 0), ([0, 2], 0), ([1], nil)] as [([UInt64], UInt64?)] {
            let wire = FakeStream()
            let node = TermCipher(key: Self.key)
            let session = TerminalSession(.session("scene", on: "studio", thread: nil), cipher: TermCipher(key: Self.key))
            session.resized(cols: 80, rows: 24)
            await session.start(socket: { wire }, open: { _ in "term_9" }, machineKey: Self.machine.publicKey.rawRepresentation.base64EncodedString())
            for seq in seqs { wire.push(["t": "term", "id": "term_9", "seq": seq, "data": try node.seal(Data("x".utf8), seq: seq, direction: 1)]) }
            try await waitFor { !session.isOpen }
            XCTAssertEqual(session.phase, .closed("Some of what the node sent went missing or came twice, so it was closed."), "\(seqs)")
            XCTAssertEqual(session.bytesIn, last == nil ? 0 : 1)
        }
    }

    /// While its view is on screen, an empty sealed frame every beat: the node's idle clock counts only
    /// frames from the app that open (thread 2800 [3954]).
    @MainActor
    func testAWatchedTerminalSaysItsStillThere() async throws {
        TerminalSession.beat = .milliseconds(40)
        defer { TerminalSession.beat = .seconds(300) }
        let wire = FakeStream()
        let session = TerminalSession(.session("scene", on: "studio", thread: nil), cipher: TermCipher(key: Self.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_10" }, machineKey: Self.machine.publicKey.rawRepresentation.base64EncodedString())
        wire.push(["t": "term_ctl", "id": "term_10", "op": "opened", "cols": 80, "rows": 24])
        try await waitFor { session.isLive }
        try await Task.sleep(for: .milliseconds(120))
        XCTAssertTrue(wire.sent.filter { $0["t"] as? String == "term" }.isEmpty, "not on screen: nothing")
        session.onScreen = true
        try await waitFor { wire.sent.contains { $0["t"] as? String == "term" } }
        let beat = try XCTUnwrap(wire.sent.first { $0["t"] as? String == "term" })
        XCTAssertEqual(beat["seq"] as? UInt64, 0)
        XCTAssertEqual(try TermCipher(key: Self.key).open(beat["data"] as! String, seq: 0, direction: 0), Data(), "empty, and read-only all the same")
        session.close()
    }

    @MainActor
    func testCoreTurningItDown() async {
        let session = TerminalSession(.shell(on: "nixos", in: nil))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { FakeStream() }, open: { _ in
            throw BoardV1.Failure(status: 409, code: "conflict", message: "nixos has no node on the stream that takes terminals.")
        }, machineKey: Self.machine.publicKey.rawRepresentation.base64EncodedString())
        XCTAssertEqual(session.phase, .closed("nixos has no node on the stream that takes terminals."))
    }

    // MARK: - the question card's data

    func testAQuestionComesWithItsPost() throws {
        let json = """
        {"id": "post_3850", "thread": "thr_868", "channel": "ch_5", "kind": "question",
         "author": {"id": "mem_4", "handle": "scene", "name": "Scene", "kind": "agent"},
         "text": "```\\nBash command\\n```", "created_at": "2026-10-07T10:00:00Z", "machine": "mac-m4",
         "question": {"id": "q_12", "text": "Bash command\\n  rm -rf build\\nDo you want to proceed?", "kind": "permission",
                      "options": [{"key": "1", "label": "Yes"}, {"key": "3", "label": "No"}],
                      "state": "answered", "answered_by": "james", "answer": "1", "answered_at": "2026-10-07T10:01:00Z"}}
        """
        let post = try JSONDecoder().decode(BoardV1.Post.self, from: Data(json.utf8))
        let m = try XCTUnwrap(V1Models.message(post))
        let q = try XCTUnwrap(m.question)
        XCTAssertEqual(q.id, "q_12")
        XCTAssertTrue(q.isPermission)
        XCTAssertFalse(q.isOpen)
        XCTAssertEqual(q.chosen?.label, "Yes")
        XCTAssertEqual(q.answeredBy, "james")
        XCTAssertNotNil(q.answeredAt)
    }

    // MARK: -

    private func waitFor(_ done: @MainActor () -> Bool, seconds: Double = 2) async throws {
        let end = Date().addingTimeInterval(seconds)
        while await !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }
}

/// The stream as a test plays it: what the app sent, and frames pushed to it as core and the node.
final class FakeStream: TermSocket {
    private(set) var sent: [[String: Any]] = []
    private var inbox: [[String: Any]] = []
    private var waiting: CheckedContinuation<[String: Any], Error>?
    private var closed = false

    func send(_ frame: [String: Any]) { sent.append(frame) }

    func push(_ frame: [String: Any]) {
        if let waiting {
            self.waiting = nil
            waiting.resume(returning: frame)
        } else {
            inbox.append(frame)
        }
    }

    func receive() async throws -> [String: Any] {
        if closed { throw URLError(.networkConnectionLost) }
        if !inbox.isEmpty { return inbox.removeFirst() }
        return try await withCheckedThrowingContinuation { waiting = $0 }
    }

    func close() {
        closed = true
        waiting?.resume(throwing: URLError(.cancelled))
        waiting = nil
    }
}
