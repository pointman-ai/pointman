import CryptoKit
import SwiftUI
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
        // the node's own known answers (node/src/terminals.rs): "ls -la\r" as an app's frame 5 under a key of
        // 32 nines, and the zero key's tag of nothing (the empty keepalive)
        XCTAssertEqual(try TermCipher(key: SymmetricKey(data: Data(repeating: 9, count: 32))).seal(Data("ls -la\r".utf8), seq: 5),
                       "IyoYiro8KQvvsor3Pz6BdOFsIi7uBGo=")
        XCTAssertEqual(try TermCipher(key: SymmetricKey(data: Data(count: 32))).seal(Data(), seq: 0),
                       Data([0x4e, 0xb9, 0x72, 0xc9, 0xa8, 0xfb, 0x3a, 0x1b, 0x38, 0x2b, 0xb4, 0xd3, 0x6f, 0x5f, 0xfa, 0xd1]).base64EncodedString())
    }

    /// The machine's key in the vectors: X25519 from the bytes 100…131.
    static let machine = try! Curve25519.KeyAgreement.PrivateKey(rawRepresentation: Data(100..<132))
    static var pub: String { machine.publicKey.rawRepresentation.base64EncodedString() }

    /// The vault's v1 open (vault.py `unseal`, pointman_vault's), in a domain: its HKDF info and the
    /// associated data. The vault's own is "messageboard secret v1" and the secret's number.
    static func unseal(_ sealed: String, info: String, context: String) throws -> Data {
        let raw = try XCTUnwrap(Data(base64Encoded: sealed))
        let eph = raw.prefix(32), box = raw.dropFirst(32)
        let shared = try machine.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: eph))
        let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(eph) + machine.publicKey.rawRepresentation,
                                                 sharedInfo: Data(info.utf8), outputByteCount: 32)
        return try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: box), using: key, authenticating: Data(context.utf8))
    }

    /// The node's `unseal_terminal_key(sealed, key, machine, kind)` (channel 2800 [3956])
    static func unsealTerminalKey(_ sealed: String, machine: String, kind: String) throws -> Data {
        try unseal(sealed, info: "pointman terminal v1", context: "\(machine)\n\(kind)")
    }

    /// The vault's own v1, as the open above has it: it opens vault.py's `seal(key, pub, 0)`.
    func testTheOpenIsTheVaults() throws {
        XCTAssertEqual(Self.machine.publicKey.rawRepresentation.base64EncodedString(), "fZwkMWU5glwYluV/KBl3Rnk85gy+461H2p0HuF+lXio=")
        let fromVaultPy = "3/d4l4tZuq5Hv7Em9Dfkr6/Lq50ST3Fmw2VazxFi/EEEYjNkfNEWpAI+bJRpp2D5mHpyk7XYCtBY3WqECJv63KJUoQ/50kd90e3XlMPlts7ACDPy5VV7kFgaTxw="
        XCTAssertEqual(try Self.unseal(fromVaultPy, info: "messageboard secret v1", context: "0"), Data(0..<32))
    }

    /// main's vault.py `unseal_terminal_key(v, key, "studio", "session")` opens this same vector
    /// The key goes sealed in its own domain (the review's B1): HKDF info "pointman terminal v1", what
    /// it's for ("studio\nsession") as associated data, 92 bytes. The vector is Python's
    /// `cryptography` with a fixed ephemeral key (bytes 200…231) and nonce (0…11).
    func testTheKeyIsSealedInItsOwnDomain() throws {
        let fromPython = "TVuribBzPZ2Nzs8E8yHJC3Ybd2WmvbK92/rT56vfH2YAAQIDBAUGBwgJCgu3MFWfDIUQEGvbvg44/B1t/GM8C+Osu9Ju1DNZiOWzq6/FRlnxts8qlm8m6mAlOaE="
        XCTAssertEqual(try Self.unsealTerminalKey(fromPython, machine: "studio", kind: "session"), Data(0..<32))

        let cipher = TermCipher()
        let sealed = try cipher.sealed(to: Self.pub, for: .session("scene", on: "studio"))
        XCTAssertEqual(Data(base64Encoded: sealed)?.count, 92, "core checks for 92 bytes: ephemeral key, nonce, key, tag")
        XCTAssertEqual(try Self.unsealTerminalKey(sealed, machine: "studio", kind: "session"), cipher.raw)
        XCTAssertThrowsError(try Self.unsealTerminalKey(sealed, machine: "studio", kind: "shell"), "a session's key opens no shell")
        XCTAssertThrowsError(try Self.unsealTerminalKey(sealed, machine: "nixos", kind: "session"), "nor on another machine")
        XCTAssertThrowsError(try Self.unseal(sealed, info: "messageboard secret v1", context: "0"), "nor as a vault secret")
        XCTAssertNotEqual(TermCipher().raw, cipher.raw, "a fresh key every time")
    }

    // MARK: - the key bar

    /// Each key bar key is Ghostty's own key, which it encodes as the program asked (ESC O A in vim and less).
    func testKeys() {
        XCTAssertEqual(TermKey.allCases.map { String(describing: $0.ghostty) },
                       ["escape", "tab", "arrowUp", "arrowDown", "arrowLeft", "arrowRight"])
    }

    func testReasons() {
        XCTAssertEqual(TermFrame.reason("idle"), "Closed after 15 minutes with nothing typed or shown.")
        XCTAssertEqual(TermFrame.reason("node gone"), "The machine's node went offline.")
        XCTAssertEqual(TermFrame.reason(nil), "It closed.")
        XCTAssertEqual(TermFrame.reason("the pane went away"), "The pane went away.")
        XCTAssertEqual(TermFrame.reason("the shell exited (127)"), "The shell exited (127).", "as the node says it")
        XCTAssertTrue(TermFrame.clean("the shell exited (0)"))
        XCTAssertFalse(TermFrame.clean("the shell exited (1)") || TermFrame.clean("the shell exited") || TermFrame.clean(nil))
    }

    func testTargets() {
        XCTAssertEqual(TerminalTarget.session("scene", on: "mac-m4").title, "@scene's session on mac-m4")
        XCTAssertEqual(TerminalTarget.shell(on: "nixos", in: " ~/Documents ").title, "Shell on nixos · ~/Documents")
        XCTAssertNil(TerminalTarget.shell(on: "nixos", in: "  ").folder, "empty: home")
        XCTAssertEqual(TerminalTarget.shell(on: "nixos", in: "~/x", command: "nvim .").title, "nvim . on nixos · ~/x")
        XCTAssertNil(TerminalTarget.shell(on: "nixos", in: nil, command: "").command, "empty: a prompt")
        XCTAssertNotEqual(TerminalTarget.shell(on: "nixos", in: "~/x", command: "nvim .").id, TerminalTarget.shell(on: "nixos", in: "~/x").id)
        XCTAssertEqual(TerminalTarget.shell(on: "nixos", in: "~/x").id, "shell|nixos||~/x", "a plain shell's as before")
    }

    // MARK: - a terminal against a fake stream

    @MainActor
    func testASessionWatchesThenTakesTheKeys() async throws {
        let wire = FakeStream()
        let node = TermCipher(key: Self.key)
        let session = TerminalSession(.session("scene", on: "mac-m4"), cipher: TermCipher(key: Self.key))
        var asked: TerminalRequest?
        var shown = Data()
        session.output = { shown.append($0) }
        session.resized(cols: 100, rows: 30)
        XCTAssertFalse(session.keysOn, "a session opens read-only")

        await session.start(socket: { wire }, open: { request in
            asked = request
            // the node answers before core's reply reaches the app: kept until the id is known
            wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 120, rows: 40))))
            wire.push(TermFrame.term("term_7", seq: 0, data: try node.seal(Data("snapshot".utf8), seq: 0, direction: 1)))
            wire.push(TermFrame.term("term_other", seq: 0, data: "AAAA"))           // someone else's: ignored
            try await Task.sleep(for: .milliseconds(50))
            return "term_7"
        }, sealedKey: try session.sealedKey(to: Self.pub))

        let request = try XCTUnwrap(asked)
        XCTAssertEqual(request.target.handle, "scene")
        XCTAssertEqual(request.cols, 100, "opened at the view's size")
        XCTAssertEqual(try Self.unsealTerminalKey(request.sealedKey, machine: "mac-m4", kind: "session"), Self.key.withUnsafeBytes { Data($0) })
        XCTAssertEqual(session.phase, .live)
        XCTAssertEqual(session.paneSize, TerminalSession.Size(cols: 120, rows: 40), "drawn at the pane's size")
        XCTAssertEqual(shown, Data("snapshot".utf8))

        session.send(Data("x".utf8))
        session.resized(cols: 90, rows: 20)
        XCTAssertTrue(wire.sent.isEmpty, "read-only: no keys, and a session's pane keeps its size")

        session.takeKeys()
        session.send(Data("y\r".utf8))
        session.send(Data("n".utf8))
        let keys = try XCTUnwrap(wire.sent.first { $0.termCtl?.keys != nil })
        XCTAssertEqual(keys.termCtl?.keys?.on, true)
        let typed = wire.sent.filter { $0.term != nil }
        XCTAssertEqual(typed.compactMap { StreamFrames.number($0.term?.seq) }, [0, 1], "in order, from 0")
        XCTAssertEqual(try node.open(typed[0].term!.data!, seq: 0, direction: TermCipher.fromApp), Data("y\r".utf8))

        wire.push(TermFrame.term("term_7", seq: 1, data: try node.seal(Data(" more".utf8), seq: 1, direction: 1)))
        try await waitFor { shown == Data("snapshot more".utf8) }
        XCTAssertEqual(shown, Data("snapshot more".utf8))

        wire.push(TermFrame.close("term_7", "idle"))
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
        await session.start(socket: { wire }, open: { _ in "term_8" }, sealedKey: try session.sealedKey(to: Self.pub))
        XCTAssertEqual(session.phase, .opening)
        wire.push(TermFrame.control("term_8", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        let first = try XCTUnwrap(wire.sent.first { $0.term != nil })
        XCTAssertEqual(try TermCipher(key: Self.key).open(first.term!.data!, seq: 0, direction: 0), Data("ls\r".utf8))

        session.resized(cols: 60, rows: 20)
        let resize = try XCTUnwrap(wire.sent.first { $0.termCtl?.resize != nil })
        XCTAssertEqual(resize.termCtl?.resize?.cols, 60)
        XCTAssertNil(session.paneSize)

        wire.push(TermFrame.term("term_8", seq: 0, data: try TermCipher().seal(Data("forged".utf8), seq: 0, direction: 1)))
        try await waitFor { !session.isOpen }
        XCTAssertEqual(session.phase, .closed("A frame didn't open with this terminal's key, so it was closed."))
    }

    /// Each side's seq counts from 0, and frames are taken in that order whichever path they came by
    /// (direct paths, channel 6653): a copy is dropped, and one above the next waits for the gap to fill,
    /// then is taken anyway after the hold. None of it closes the terminal.
    @MainActor
    func testFramesAreTakenInSeqOrder() async throws {
        TerminalSession.gapHold = .milliseconds(80)
        defer { TerminalSession.gapHold = .seconds(2) }
        for (seqs, early, taken) in [([0, 0], 1, 1), ([0, 2], 1, 2), ([1], 0, 1), ([1, 0], 2, 2)] as [([UInt64], Int, Int)] {
            let wire = FakeStream()
            let node = TermCipher(key: Self.key)
            let session = TerminalSession(.session("scene", on: "studio"), cipher: TermCipher(key: Self.key))
            session.resized(cols: 80, rows: 24)
            await session.start(socket: { wire }, open: { _ in "term_9" }, sealedKey: try session.sealedKey(to: Self.pub))
            for seq in seqs { wire.push(TermFrame.term("term_9", seq: seq, data: try node.seal(Data("x".utf8), seq: seq, direction: 1))) }
            try await Task.sleep(for: .milliseconds(30))
            XCTAssertEqual(session.bytesIn, early, "before the hold: \(seqs)")
            try await waitFor { session.bytesIn == taken }
            XCTAssertEqual(session.bytesIn, taken, "after it: \(seqs)")
            XCTAssertTrue(session.isOpen, "\(seqs)")
            session.close()
        }
    }

    /// While its view is on screen, an empty sealed frame every beat: the node's idle clock counts only
    /// frames from the app that open (channel 2800 [3954]).
    @MainActor
    func testAWatchedTerminalSaysItsStillThere() async throws {
        TerminalSession.beat = .milliseconds(40)
        defer { TerminalSession.beat = .seconds(300) }
        let wire = FakeStream()
        let session = TerminalSession(.session("scene", on: "studio"), cipher: TermCipher(key: Self.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_10" }, sealedKey: try session.sealedKey(to: Self.pub))
        wire.push(TermFrame.control("term_10", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        try await Task.sleep(for: .milliseconds(120))
        XCTAssertTrue(wire.sent.filter { $0.term != nil }.isEmpty, "not on screen: nothing")
        session.onScreen = true
        try await waitFor { wire.sent.contains { $0.term != nil } }
        let beat = try XCTUnwrap(wire.sent.first { $0.term != nil })
        XCTAssertEqual(StreamFrames.number(beat.term?.seq), 0)
        XCTAssertEqual(try TermCipher(key: Self.key).open(beat.term!.data!, seq: 0, direction: 0), Data(), "empty, and read-only all the same")
        session.close()
    }

    @MainActor
    func testCoreTurningItDown() async throws {
        let session = TerminalSession(.shell(on: "nixos", in: nil))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { FakeStream() }, open: { _ in
            throw BoardV1.Failure(status: 409, code: "conflict", message: "nixos has no node on the stream that takes terminals.")
        }, sealedKey: try session.sealedKey(to: Self.pub))
        XCTAssertEqual(session.phase, .closed("nixos has no node on the stream that takes terminals."))
    }

    // MARK: - signed (MB-274)

    /// A signed terminal's frames start with a tag: 0x00 keystrokes, 0x01 a control as JSON; empty is
    /// still the keepalive. Keys, resize and close go sealed (channel 2800 [4007], [4047]).
    @MainActor
    func testASignedTerminalSealsItsControls() async throws {
        let wire = FakeStream()
        let node = TermCipher(key: Self.key)
        let session = TerminalSession(.session("scene", on: "studio"), cipher: TermCipher(key: Self.key), signed: true)
        session.resized(cols: 80, rows: 24)
        let signature = SignedRequest(device: "4269-8894-31E3-1319", payload: "{}", signature: "c2ln")
        var asked: TerminalRequest?
        await session.start(socket: { wire }, open: { asked = $0; return "term_11" },
                            sealedKey: try session.sealedKey(to: Self.pub), openID: "open_abcdefghijklmnop", signature: signature)
        XCTAssertEqual(asked?.openID, "open_abcdefghijklmnop")
        XCTAssertEqual(asked?.signed, signature)
        wire.push(TermFrame.control("term_11", .init(opened: .init(cols: 100, rows: 30))))
        try await waitFor { session.isLive }

        session.takeKeys()
        session.send(Data("y".utf8))
        session.close()
        let sealed = wire.sent.filter { $0.term != nil }
        let plain = try sealed.map { try node.open($0.term!.data!, seq: StreamFrames.number($0.term?.seq) ?? 99, direction: 0) }
        XCTAssertEqual(sealed.compactMap { StreamFrames.number($0.term?.seq) }, [0, 1, 2])
        XCTAssertEqual(plain[0].first, TerminalSession.controlTag)
        XCTAssertEqual(try JSONSerialization.jsonObject(with: plain[0].dropFirst()) as? NSDictionary, ["op": "keys", "on": true])
        XCTAssertEqual(plain[1], Data([0x00]) + Data("y".utf8), "keystrokes after their tag")
        XCTAssertEqual(try JSONSerialization.jsonObject(with: plain[2].dropFirst()) as? NSDictionary, ["op": "close", "reason": "app"])
        XCTAssertFalse(wire.sent.contains { $0.termCtl?.keys != nil },
                       "no plaintext keys: core drops them for a signed terminal")
        XCTAssertTrue(wire.sent.contains { $0.termCtl?.close != nil },
                      "the plaintext close too, for core to record it")
        XCTAssertEqual(session.bytesOut, 1, "only what was typed counts")
    }

    /// The open's payload, as the node checks it against the job.
    func testTheOpenPayload() throws {
        let sealed = "3/d4l4tZuq5Hv7Em9Dfkr6/Lq50ST3Fmw2VazxFi/EEEYjNkfNEWpAI+bJRpp2D5mHpyk7XYCtBY3WqECJv63KJUoQ/50kd90e3XlMPlts7ACDPy5VV7kFgaTxw="
        XCTAssertEqual(TerminalSigning.sealedKeySHA256(sealed), "caf48619a6932f636a72e5523aba5ac37e7fea3bb9b4b2f8056d5f51e422293c",
                       "over the 92 bytes, not the base64")
        let session = try TerminalSigning.openPayload(.session("scene", on: "studio"), ws: "ws_1", sealedKey: sealed,
                                                      openID: "open_1234567890abcdef", now: Date(timeIntervalSince1970: 1791340800), nonce: "n")
        XCTAssertEqual(session, #"{"folder":null,"handle":"scene","kind":"session","machine":"studio","nonce":"n","op":"terminal.open","open_id":"open_1234567890abcdef","sealed_key_sha256":"caf48619a6932f636a72e5523aba5ac37e7fea3bb9b4b2f8056d5f51e422293c","ts":1791340800,"ws":"ws_1"}"#)
        let shell = try TerminalSigning.openPayload(.shell(on: "nixos", in: "~/x"), ws: "ws_1", sealedKey: sealed, openID: "o", nonce: "n")
        XCTAssertTrue(shell.contains(#""folder":"~/x""#) && shell.contains(#""handle":null"#))
        XCTAssertFalse(session.contains("thread") || shell.contains("thread"), "an agent has one session: no thread (1018 [5655])")
        let answer = try TerminalSigning.answerPayload(question: "q_12", pane: "w1:p2", key: "1", machine: "studio", ws: "ws_1",
                                                       now: Date(timeIntervalSince1970: 1791340800), nonce: "n")
        XCTAssertEqual(answer, #"{"key":"1","machine":"studio","nonce":"n","op":"session.answer","pane":"w1:p2","question":"q_12","ts":1791340800,"ws":"ws_1"}"#)
        let id = TerminalSigning.openID()
        XCTAssertNotNil(id.wholeMatch(of: /[A-Za-z0-9_-]{16,64}/), id)
    }

    /// TYPES-28: since TYPES-20 a target keeps its machine by id (`machine_1`); the open signs its name and seals the key
    /// for it, as the node checks and opens them with its own name. mac-m4's node refused a calls panel signed for
    /// `machine_1` ("signed is for another machine, not mac-m4").
    func testAnOpenForAMachineKeptByIdSignsAndSealsForItsName() throws {
        defer { MachineNames.shared.forget() }      // machine_1 is studio only here
        MachineNames.shared.learn(id: "machine_1", name: "studio")
        let sealed = "3/d4l4tZuq5Hv7Em9Dfkr6/Lq50ST3Fmw2VazxFi/EEEYjNkfNEWpAI+bJRpp2D5mHpyk7XYCtBY3WqECJv63KJUoQ/50kd90e3XlMPlts7ACDPy5VV7kFgaTxw="
        let open = try TerminalSigning.openPayload(.session("scene", on: "machine_1"), ws: "ws_1", sealedKey: sealed,
                                                   openID: "open_1234567890abcdef", now: Date(timeIntervalSince1970: 1791340800), nonce: "n")
        XCTAssertEqual(open, #"{"folder":null,"handle":"scene","kind":"session","machine":"studio","nonce":"n","op":"terminal.open","open_id":"open_1234567890abcdef","sealed_key_sha256":"caf48619a6932f636a72e5523aba5ac37e7fea3bb9b4b2f8056d5f51e422293c","ts":1791340800,"ws":"ws_1"}"#)
        let call = try TerminalSigning.callOpenPayload(call: "call_3", target: [:], machine: "machine_1", ws: "ws_1",
                                                       sealedKey: sealed, openID: "o", nonce: "n")
        XCTAssertTrue(call.contains(#""machine":"studio""#) && !call.contains("machine_1"), call)

        let cipher = TermCipher()
        let key = try cipher.sealed(to: Self.pub, for: .session("scene", on: "machine_1"))
        XCTAssertEqual(try Self.unsealTerminalKey(key, machine: "studio", kind: "session"), cipher.raw)
    }

    // MARK: - a shell that starts a program (EXT-16)

    /// The line goes in the payload beside the folder, and in the body exactly as signed; a shell without one
    /// signs byte for byte as before and sends none, so core and the node see no change.
    func testAShellsCommandIsSignedAndSent() throws {
        let sealed = "3/d4l4tZuq5Hv7Em9Dfkr6/Lq50ST3Fmw2VazxFi/EEEYjNkfNEWpAI+bJRpp2D5mHpyk7XYCtBY3WqECJv63KJUoQ/50kd90e3XlMPlts7ACDPy5VV7kFgaTxw="
        let at = Date(timeIntervalSince1970: 1791340800)
        let plain = try TerminalSigning.openPayload(.shell(on: "nixos", in: "~/x"), ws: "ws_1", sealedKey: sealed, openID: "o", now: at, nonce: "n")
        XCTAssertEqual(plain, #"{"folder":"~/x","handle":null,"kind":"shell","machine":"nixos","nonce":"n","op":"terminal.open","open_id":"o","sealed_key_sha256":"caf48619a6932f636a72e5523aba5ac37e7fea3bb9b4b2f8056d5f51e422293c","ts":1791340800,"ws":"ws_1"}"#)
        let nvim = TerminalTarget.shell(on: "nixos", in: "~/x", command: "nvim .")
        let payload = try TerminalSigning.openPayload(nvim, ws: "ws_1", sealedKey: sealed, openID: "o", now: at, nonce: "n")
        XCTAssertEqual(payload, #"{"command":"nvim .","folder":"~/x","handle":null,"kind":"shell","machine":"nixos","nonce":"n","op":"terminal.open","open_id":"o","sealed_key_sha256":"caf48619a6932f636a72e5523aba5ac37e7fea3bb9b4b2f8056d5f51e422293c","ts":1791340800,"ws":"ws_1"}"#)

        // quotes, slashes and accents: the payload reads back as the very line the body sends
        let line = #"cd "a b" && nvim ~/x/é.md"#
        let odd = TerminalTarget.shell(on: "nixos", in: nil, command: line)
        let signed = try TerminalSigning.openPayload(odd, ws: "ws_1", sealedKey: sealed, openID: "o", now: at, nonce: "n")
        XCTAssertEqual((try JSONSerialization.jsonObject(with: Data(signed.utf8)) as? [String: Any])?["command"] as? String, line)

        func body(_ target: TerminalTarget) throws -> [String: Any] {
            let r = TerminalRequest(target: target, cols: 80, rows: 24, sealedKey: sealed, openID: "o",
                                    signed: SignedRequest(device: "d", payload: "p", signature: "s"))
            let data = try JSONEncoder().encode(BoardV1.newTerminal(r))
            return try XCTUnwrap(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        }
        XCTAssertEqual(try body(nvim)["command"] as? String, "nvim .")
        XCTAssertEqual(try body(odd)["command"] as? String, line, "as signed")
        XCTAssertEqual(try body(nvim)["folder"] as? String, "~/x")
        XCTAssertFalse(try body(.shell(on: "nixos", in: "~/x")).keys.contains("command"), "none: the key's left out")

        // a session never starts one: neither signed nor sent, whatever it was given
        let session = TerminalTarget(kind: .session, machine: "studio", handle: "scene", command: "nvim .")
        XCTAssertFalse(try TerminalSigning.openPayload(session, ws: "ws_1", sealedKey: sealed, openID: "o", nonce: "n").contains("command"))
        XCTAssertFalse(try body(session).keys.contains("command"))
    }

    /// An agent's pane as core's open_pane writes it, `command` inside `terminal`: the app opens that line, writes
    /// the pane back as it came, and its title says what it starts.
    @MainActor
    func testAPanesCommandComesFromTheLayout() {
        let core = PaneLayout.Spec(["kind": .string("terminal"),
                                    "terminal": .object(["kind": .string("shell"), "machine": .string("studio"),
                                                         "folder": .string("~/x"), "command": .string("nvim ."),
                                                         "driver": .string("termprog")]),
                                    "ref": .string("ref_cmd"), "opened_by": .string("termprog")])
        let target = PanelLayoutBridge.terminalTarget(core)
        XCTAssertEqual(target?.command, "nvim .")
        XCTAssertEqual(target?.title, "nvim . on studio · ~/x")
        XCTAssertEqual(PanelLayoutBridge.terminalSpec(target!, keeping: core), core, "back to core as it came")
        XCTAssertEqual(PanelLayoutBridge.terminalTarget(PanelLayoutBridge.terminalSpec(.shell(on: "studio", in: "~/x")))?.command, nil)
        #if os(macOS)
        XCTAssertEqual(PanelTitles.title(PanelContent(kind: .terminal, pane: core), model: AppModel()), "nvim . · studio",
                       "the panel's header, before it's open too")
        #else
        XCTAssertEqual(TileTitles.title(PanelContent(kind: .terminal, pane: core), model: AppModel()), "nvim . on studio")
        #endif
    }

    /// The node closes the terminal when its program exits: a clean exit is an end, which on_exit follows; a failed
    /// one stays, saying why as the node did, else a mistyped line would close its pane unseen. A plain shell's
    /// exit is an end whatever its code, as before.
    @MainActor
    func testAProgramThatFailsStaysToSayWhy() async throws {
        let cases: [(command: String?, reason: String, ended: Bool, shown: String)] = [
            ("nvim .", "the shell exited (0)", true, "The shell exited (0)."),
            ("nvim .", "the shell exited (127)", false, "The shell exited (127)."),
            ("nvim .", "the shell exited", false, "The shell exited."),
            (nil, "the shell exited (1)", true, "The shell exited (1)."),
        ]
        for c in cases {
            let wire = FakeStream()
            let session = TerminalSession(.shell(on: "nixos", in: "~/x", command: c.command), cipher: TermCipher(key: Self.key))
            session.resized(cols: 80, rows: 24)
            await session.start(socket: { wire }, open: { _ in "term_9" }, sealedKey: try session.sealedKey(to: Self.pub))
            wire.push(TermFrame.control("term_9", .init(opened: .init(cols: 80, rows: 24))))
            try await waitFor { session.isLive }
            wire.push(TermFrame.control("term_9", .init(closed: .init(reason: c.reason))))
            try await waitFor { !session.isOpen }
            XCTAssertEqual(session.phase, .closed(c.shown), c.reason)
            XCTAssertEqual(session.ended, c.ended, "\(c.command ?? "a prompt"): \(c.reason)")
        }
    }

    // MARK: - agents in your shells (Panel Control, channel 7347 [7363], [7374])

    /// An agent's pane asks for a shell to type in: the open signs who and until when, in typing mode, and
    /// the request carries the grant and the pane's ref (routing, never signed). A layout's pane says it
    /// back as the app writes it.
    @MainActor
    func testAnAgentsShellOpensWithItsGrant() async throws {
        let sealed = "3/d4l4tZuq5Hv7Em9Dfkr6/Lq50ST3Fmw2VazxFi/EEEYjNkfNEWpAI+bJRpp2D5mHpyk7XYCtBY3WqECJv63KJUoQ/50kd90e3XlMPlts7ACDPy5VV7kFgaTxw="
        let target = TerminalTarget.shell(on: "nixos", in: "~/x", driver: "panels", paneRef: "ref_1")
        let payload = try TerminalSigning.openPayload(target, ws: "ws_1", sealedKey: sealed, openID: "o", driverUntil: 1791344400,
                                                      now: Date(timeIntervalSince1970: 1791340800), nonce: "n")
        XCTAssertTrue(payload.contains(#""driver":"panels","driver_mode":"type","driver_until":1791344400"#), payload)
        XCTAssertFalse(payload.contains("ref"), "the ref routes; it isn't signed")
        let plain = try TerminalSigning.openPayload(.shell(on: "nixos", in: "~/x"), ws: "ws_1", sealedKey: sealed, openID: "o", nonce: "n")
        XCTAssertFalse(plain.contains("driver"), "a shell nobody asked for signs as before")

        let spec = PanelLayoutBridge.terminalSpec(target)
        XCTAssertEqual(PanelLayoutBridge.terminalTarget(spec), target, "the layout says it back")
        XCTAssertEqual(PanelLayoutBridge.terminalTarget(PaneLayout.Spec([
            "kind": .string("terminal"),
            "terminal": .object(["kind": .string("shell"), "machine": .string("nixos"), "folder": .string("~/x"),
                                 "driver": .string("panels")]), "ref": .string("ref_9")]))?.driver, "panels")

        let wire = FakeStream()
        let session = TerminalSession(target, cipher: TermCipher(key: Self.key), signed: true)
        session.resized(cols: 80, rows: 24)
        var asked: TerminalRequest?
        let until = TerminalDriver.until(from: Date())
        await session.start(socket: { wire }, open: { asked = $0; return "term_12" }, sealedKey: sealed, openID: "o",
                            signature: SignedRequest(device: "d", payload: payload, signature: "s"), driverUntil: until)
        XCTAssertEqual(asked?.driverUntil, until)
        XCTAssertEqual(asked?.target.paneRef, "ref_1")
        XCTAssertEqual(session.driver?.handle, "panels", "shown at once, until the node says otherwise")
        XCTAssertEqual(session.driver?.mode, .type)
        XCTAssertLessThanOrEqual(TerminalDriver.until(100 * 3600, from: Date(timeIntervalSince1970: 0)), 8 * 3600, "8 hours at most")
        session.close()
    }

    /// The pane's ref sits beside `terminal`, where core's tools look for it (docs/dev/agent-terminals.md): an
    /// agent's pane as core's open_pane writes it opens with core's own ref, and goes back with it, and with who
    /// opened it; written inside `terminal`, core never found the shell (panels, 7347 [7852]).
    func testAPanesRefSitsBesideItsTerminal() {
        let core = PaneLayout.Spec(["kind": .string("terminal"),
                                    "terminal": .object(["kind": .string("shell"), "machine": .string("mac-m4"),
                                                         "folder": .string("~/Documents/message-board"), "driver": .string("panels")]),
                                    "ref": .string("Q2xr9fKz0aBc"), "opened_by": .string("panels")])
        let target = PanelLayoutBridge.terminalTarget(core)
        XCTAssertEqual(target?.paneRef, "Q2xr9fKz0aBc", "core's ref, not one of the app's")
        XCTAssertEqual(target?.refForOpen().paneRef, "Q2xr9fKz0aBc", "an agent's pane opens with it")
        let back = PanelLayoutBridge.terminalSpec(target!, keeping: core)
        XCTAssertEqual(back, core, "back to core as it came")
        guard case .object(let t)? = PanelLayoutBridge.terminalSpec(target!).raw["terminal"] else { return XCTFail() }
        XCTAssertNil(t["ref"], "never inside `terminal`")
        let other = PanelLayoutBridge.terminalSpec(.shell(on: "nixos", in: nil, paneRef: "ref_0123456789abcdef"), keeping: core)
        XCTAssertNil(other.raw["opened_by"], "another terminal in that panel isn't the agent's")
        XCTAssertEqual(other.raw["ref"], .string("ref_0123456789abcdef"))
    }

    /// Let @x read or type, and Take back: sealed controls, so core can't grant one; the node's word on who's
    /// in (set, renewed, gone) is what the banner shows. Only a signed shell can be handed over.
    @MainActor
    func testHandingAShellToAnAgentAndBack() async throws {
        let wire = FakeStream()
        let node = TermCipher(key: Self.key)
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key), signed: true)
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_13" }, sealedKey: try session.sealedKey(to: Self.pub))
        wire.push(TermFrame.control("term_13", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        XCTAssertTrue(session.canHandOver)
        XCTAssertNil(session.driver)

        session.hand(to: "panels", .read)
        XCTAssertEqual(session.driver?.words, "@panels is reading")
        session.takeBack()
        XCTAssertNil(session.driver)
        let sealed = wire.sent.filter { $0.term != nil }
        let controls = try sealed.map { try node.open($0.term!.data!, seq: StreamFrames.number($0.term?.seq)!, direction: 0) }
        XCTAssertTrue(controls.allSatisfy { $0.first == TerminalSession.controlTag })
        let grant = try XCTUnwrap(try JSONSerialization.jsonObject(with: controls[0].dropFirst()) as? [String: Any])
        XCTAssertEqual(grant["op"] as? String, "driver")
        XCTAssertEqual(grant["handle"] as? String, "panels")
        XCTAssertEqual(grant["mode"] as? String, "read")
        XCTAssertEqual((grant["until"] as? Int).map { abs($0 - Int(Date().timeIntervalSince1970) - 3600) <= 5 }, true, "an hour")
        let back = try XCTUnwrap(try JSONSerialization.jsonObject(with: controls[1].dropFirst()) as? [String: Any])
        XCTAssertTrue(back["handle"] is NSNull, "null takes it back")
        XCTAssertFalse(wire.sent.contains { $0.termCtl?.driver != nil }, "never in the clear")

        wire.push(TermFrame.control("term_13", .init(driver: .init(agent: .init(id: "mem_9", name: "panels"), mode: "DRIVER_MODE_TYPE",
                                                                    until: Date(timeIntervalSince1970: 1791344400)))))
        try await waitFor { session.driver != nil }
        XCTAssertEqual(session.driver, TerminalDriver(handle: "panels", until: Date(timeIntervalSince1970: 1791344400), mode: .type))
        XCTAssertEqual(session.driver?.words, "@panels is typing")
        wire.push(TermFrame.control("term_13", .init(driver: .init())))
        try await waitFor { session.driver == nil }
        XCTAssertNil(session.driver, "it ran out, or was taken back elsewhere")
        session.close()

        let wire2 = FakeStream()
        let unsigned = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key))
        unsigned.resized(cols: 80, rows: 24)
        await unsigned.start(socket: { wire2 }, open: { _ in "term_14" }, sealedKey: try unsigned.sealedKey(to: Self.pub))
        wire2.push(TermFrame.control("term_14", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { unsigned.isLive }
        XCTAssertTrue(unsigned.isLive)
        XCTAssertFalse(unsigned.canHandOver, "a grant needs a sealed control")
        unsigned.close()
    }

    /// An agent's pane opens by itself once (by its ref), and a pane nobody asked to type in never does.
    @MainActor
    func testAnAgentsPaneOpensOnce() {
        let asked = TerminalTarget.shell(on: "nixos", in: nil, driver: "panels", paneRef: "ref_once_\(UUID().uuidString)")
        XCTAssertTrue(AgentShells.claim(asked))
        XCTAssertFalse(AgentShells.claim(asked), "closed or failed: not again by itself")
        XCTAssertFalse(AgentShells.claim(.shell(on: "nixos", in: nil)))
        XCTAssertFalse(AgentShells.claim(.session("panels", on: "nixos")))
        XCTAssertNotNil(TerminalTarget.newRef().wholeMatch(of: /ref_[0-9a-f]{16}/))
    }

    // MARK: - several terminals, and the same shell again (James, 6653 [7829])

    /// A shell you open yourself sends a new ref each time, so a frozen one still holding the old ref in core
    /// can't turn the next down; an agent's pane keeps its own; a session has none.
    func testEachOpenOfYourOwnShellHasANewRef() {
        let mine = TerminalTarget.shell(on: "mac-m4", in: nil, paneRef: "ref_old")
        XCTAssertNotEqual(mine.refForOpen().paneRef, "ref_old")
        XCTAssertNotNil(mine.refForOpen().paneRef?.wholeMatch(of: /ref_[0-9a-f]{16}/))
        XCTAssertEqual(TerminalTarget.shell(on: "mac-m4", in: nil, driver: "panels", paneRef: "ref_agent").refForOpen().paneRef,
                       "ref_agent", "two devices sharing a layout open an agent's pane once")
        XCTAssertNotNil(TerminalTarget.shell(on: "mac-m4", in: nil, driver: "panels").refForOpen().paneRef)
        XCTAssertNil(TerminalTarget.session("panels", on: "mac-m4").refForOpen().paneRef)
    }

    #if os(iOS)
    /// Several terminals on one iPhone or iPad keep a Ghostty view each, since the screen lives in the surface:
    /// switching to another in the sheet and back gives the same view (the same bytes), and a terminal done
    /// with lets its view go (loupe, 6653 [7842]).
    @MainActor
    func testEachTerminalKeepsItsOwnView() {
        let model = AppModel()
        let a = TerminalSession(.shell(on: "nixos", in: nil)), b = TerminalSession(.shell(on: "mac-m4", in: nil))
        model.terminals = [a, b]
        let first = TerminalViewCache.view(for: a)
        XCTAssertTrue(first.new)
        XCTAssertTrue(TerminalViewCache.view(for: b).new, "the other terminal gets its own")
        let back = TerminalViewCache.view(for: a)
        XCTAssertFalse(back.new)
        XCTAssertTrue(back.view === first.view)
        XCTAssertTrue(back.view.bytes === first.view.bytes, "what the node sent meanwhile is still on it")
        model.dismissTerminal(a)
        XCTAssertTrue(TerminalViewCache.view(for: a).new, "a terminal done with lets its view go")
        XCTAssertFalse(TerminalViewCache.view(for: b).new)
        TerminalViewCache.forget(a.id)
        TerminalViewCache.forget(b.id)
    }
    #endif

    /// A shell you opened takes the keys as it opens; one an agent's pane opened by itself waits for a click
    /// or tap, so a reply being typed doesn't go into it; a session waits for Take the keys.
    func testOnlyYourOwnShellTakesTheKeysAsItOpens() {
        XCTAssertTrue(TerminalTarget.shell(on: "mac-m4", in: nil).takesKeysOnOpen)
        XCTAssertFalse(TerminalTarget.shell(on: "mac-m4", in: nil, driver: "panels", paneRef: "Q2xr9fKz0aBc").takesKeysOnOpen)
        XCTAssertFalse(TerminalTarget.session("panels", on: "mac-m4").takesKeysOnOpen)
    }

    /// Back in the foreground, a terminal asks at once whether its stream is still there (a suspended socket
    /// can look open and be dead); away less than core's 30 s, it stays open.
    @MainActor
    func testComingBackChecksTheStream() async throws {
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_20" }, sealedKey: try session.sealedKey(to: Self.pub))
        wire.push(TermFrame.control("term_20", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        session.wentAway()
        session.cameBack()
        try await waitFor { wire.checks == 1 }
        XCTAssertEqual(wire.checks, 1)
        XCTAssertTrue(session.isLive)
        session.close()
    }

    /// Core keeps a shell (its `welcome` says so): a long time away doesn't close it, and when the stream comes
    /// back after a drop the app asks for the same shell again, holds what's typed until the node's `resumed`,
    /// resets the screen for the snapshot that follows, and sends what waited from 0 under the new epoch.
    @MainActor
    func testAKeptShellReattachesWhenTheStreamIsBack() async throws {
        TerminalSession.awayLimit = 0
        defer { TerminalSession.awayLimit = 25 }
        let first = FakeStream(), second = FakeStream()
        first.keepsShells = true
        second.keepsShells = true
        var streams = [first, second]
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key))
        var shown = Data()
        session.output = { shown += $0 }
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { streams.removeFirst() }, open: { _ in "term_21" }, sealedKey: try session.sealedKey(to: Self.pub))
        first.push(TermFrame.control("term_21", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        session.wentAway()
        session.cameBack()
        try await waitFor { first.checks == 1 }
        XCTAssertTrue(session.isLive, "kept: not closed for being away")

        first.close()                                                   // the stream drops; back after 1 s
        try await waitFor({ second.sent.contains { $0.termCtl?.reattach != nil } }, seconds: 4)
        let ask = try XCTUnwrap(second.sent.first { $0.termCtl?.reattach != nil })
        XCTAssertEqual(ask.termCtl?.terminal?.id, "term_21")
        session.send(Data("ls\r".utf8))
        XCTAssertFalse(second.sent.contains { $0.term != nil }, "typing waits for the node's word")

        second.push(TermFrame.control("term_21", .init(resumed: .init(epoch: 1, screen: true))))
        try await waitFor { second.sent.contains { $0.term != nil } }
        XCTAssertEqual(shown, Data("\u{1b}c".utf8), "the emulator reset, for the snapshot")
        let typed = try XCTUnwrap(second.sent.first { $0.term != nil })
        XCTAssertEqual(StreamFrames.number(typed.term?.seq), 0, "counts from 0 in the new epoch")
        XCTAssertEqual(try TermCipher(key: Self.key).epoch(1).open(typed.term!.data!, seq: 0, direction: TermCipher.fromApp),
                       Data("ls\r".utf8))
        session.close()
    }

    /// Core no longer has it (it closed while this device was away): the terminal says so, rather than
    /// looking live with typing going nowhere.
    @MainActor
    func testATerminalCoreNoLongerHasSaysSo() async throws {
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_22" }, sealedKey: try session.sealedKey(to: Self.pub))
        wire.push(TermFrame.control("term_22", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        wire.push(TermFrame.control("term_22", .init(closed: .init(reason: "gone"))))
        try await waitFor { !session.isOpen }
        guard case .closed(let why) = session.phase else { return XCTFail("still open") }
        XCTAssertEqual(why, "It closed while this device was away.")
    }

    /// The stream comes back to a core that turns this app down (it needs an update): the terminal says core's words
    /// and stops, rather than asking again every few seconds.
    @MainActor
    func testARefusedStreamIsNotAskedAgain() async throws {
        let wire = FakeStream()
        var dials = 0
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: {
            dials += 1
            if dials == 1 { return wire }
            throw StreamRefused(message: "Pointman needs an update to talk to this server.")
        }, open: { _ in "term_23" }, sealedKey: try session.sealedKey(to: Self.pub))
        wire.push(TermFrame.control("term_23", .init(opened: .init(cols: 80, rows: 24))))
        try await waitFor { session.isLive }
        wire.close()                                                    // dropped; back after 1 s, and turned down
        try await waitFor({ !session.isOpen }, seconds: 4)
        XCTAssertEqual(session.phase, .closed("Pointman needs an update to talk to this server."))
        try await Task.sleep(for: .seconds(3.5))
        XCTAssertEqual(dials, 2, "asked once more, not again")
    }

    /// A closed terminal offers the commands its reason names, to copy (4841 [5169]): the node's words for
    /// a device it doesn't trust yet (node/src/signed.rs `untrusted`).
    func testTheFixToCopy() {
        let why = "mac-m4 doesn't trust this device (293E-1A2B-3C4D-5E6F) yet: approve it from iPhone in the app (Settings › Devices), or run `pointman devices add 293E-1A2B-3C4D-5E6F` on mac-m4"
        XCTAssertEqual(TerminalClosedReason.commands(in: why), ["pointman devices add 293E-1A2B-3C4D-5E6F"])
        XCTAssertEqual(TerminalClosedReason.commands(in: "nixos trusts no device yet: run `pointman init` or `pointman devices add AB` on nixos"),
                       ["pointman init", "pointman devices add AB"])
        XCTAssertEqual(TerminalClosedReason.commands(in: "The terminal ended."), [])
        XCTAssertEqual(TerminalClosedReason.commands(in: "a `stray"), [], "an unclosed backtick names nothing")
    }

    /// A closed reason is text, not Markdown: a node's or core's words can't put a link on the terminal (MB-1120).
    func testTheReasonIsTextNotMarkdown() {
        let shown = TerminalClosedReason.styled("tap [here](https://evil.example) or https://evil.example, then run `pointman init`")
        XCTAssertEqual(String(shown.characters), "tap [here](https://evil.example) or https://evil.example, then run pointman init")
        XCTAssertTrue(shown.runs.allSatisfy { $0.link == nil }, "no link, written or bare")
        XCTAssertEqual(shown.runs.filter { $0.inlinePresentationIntent == .code }.map { String(shown[$0.range].characters) },
                       ["pointman init"], "only the command is drawn as code")
        XCTAssertEqual(String(TerminalClosedReason.styled("a `stray").characters), "a `stray", "an unclosed backtick stays as typed")
    }

    /// The app seals only to a machine key the person confirmed here (S4): approved in Settings, or
    /// checked the first time; core can't swap in a key of its own.
    func testOnlyConfirmedMachineKeys() {
        let saved = MachineTrust.all()
        defer { MachineTrust.save(saved) }
        MachineTrust.forgetAll()
        XCTAssertEqual(MachineTrust.fingerprint(ofKey: Self.pub), "7574-198E-FEE4-9ADE", "vault.py's fingerprint")
        XCTAssertNil(MachineTrust.fingerprint(ofKey: "c2hvcnQ="), "not a 32-byte key")
        XCTAssertFalse(MachineTrust.isTrusted("7574-198E-FEE4-9ADE", for: "studio"))
        MachineTrust.trust("7574198efee49ade", for: "studio")
        XCTAssertTrue(MachineTrust.isTrusted("7574-198E-FEE4-9ADE", for: "studio"), "compared as core compares them")
        XCTAssertFalse(MachineTrust.isTrusted("7574-198E-FEE4-9ADE", for: "nixos"), "per machine")
        XCTAssertFalse(MachineTrust.isTrusted("0000-198E-FEE4-9ADE", for: "studio"))
        XCTAssertTrue(MachineTrust.same("7574198efee49ade", "7574-198E-FEE4-9ADE"))
        XCTAssertNil(UserDefaults.standard.object(forKey: "trustedMachineKeys"), "in the Keychain, not where agents can write")
    }

    /// TYPES-29: the key list names a machine by id since TYPES-20, and a shell opened from the machines list names it
    /// by hostname; it's the same machine, so its approved key is found ("mac-m4's vault key isn't approved yet" was
    /// all a shell on mac-m4 or nixos got). A key the person confirmed under its name before still counts.
    func testAShellNamedByHostnameFindsTheKeyListedById() {
        let saved = MachineTrust.all()
        defer { MachineTrust.save(saved); MachineNames.shared.forget() }
        MachineTrust.forgetAll()
        MachineNames.shared.learn(id: "machine_1", name: "studio")     // as machineKeys learns it from {id, name}
        let keys = [MachineKey(machine: "machine_2", status: "approved", fingerprint: "", approvedFingerprint: nil, sentAt: 0,
                               approvedAt: nil, approvedBy: nil, key: "other"),
                    MachineKey(machine: "machine_1", status: "approved", fingerprint: "7574-198E-FEE4-9ADE",
                               approvedFingerprint: nil, sentAt: 0, approvedAt: nil, approvedBy: nil, key: Self.pub)]
        XCTAssertEqual(MachineKey.listed("studio", in: keys)?.key, Self.pub, "by hostname")
        XCTAssertEqual(MachineKey.listed("machine_1", in: keys)?.key, Self.pub, "by id")
        XCTAssertNil(MachineKey.listed("nixos", in: keys), "a machine with no key listed")
        MachineTrust.trust("7574-198E-FEE4-9ADE", for: "studio")       // approved under its name, before TYPES-20
        XCTAssertTrue(MachineTrust.isTrusted("7574-198E-FEE4-9ADE", forIdOrName: "machine_1"))
        XCTAssertFalse(MachineTrust.isTrusted("0000-198E-FEE4-9ADE", forIdOrName: "machine_1"), "only that key")
    }

    // MARK: - the question card's data

    func testAQuestionComesWithItsPost() throws {
        let post = try BoardV1.decode(V1Models.TypedPost.self, from: Data(#"""
        {"id": "post_3850", "channel": {"id": "ch_868"}, "author": {"id": "mem_4"}, "createdAt": "2026-10-07T10:00:00Z",
         "blocks": [{"ask": {"asker": {"id": "mem_4"}, "state": "STATE_ANSWERED",
                             "question": {"id": "q_12", "kind": "KIND_PERMISSION", "machine": {"name": "mac-m4"},
                                          "text": "Bash command\n  rm -rf build\nDo you want to proceed?",
                                          "options": [{"key": "1", "label": "Yes"}, {"key": "3", "label": "No"}]},
                             "answer": {"by": {"id": "mem_1"}, "text": "1", "at": "2026-10-07T10:01:00Z"}}}]}
        """#.utf8))
        let linked = try BoardV1.decode(Components.Schemas.Linked.self, from: Data(#"""
        {"members": [{"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON"},
                     {"id": "mem_4", "handle": "scene", "name": "Scene", "kind": "KIND_AGENT"}],
         "channels": [{"id": "ch_868", "kind": "KIND_CHANNEL", "name": "Architecture"}]}
        """#.utf8))
        let m = try XCTUnwrap(V1Models.message(post, activity: nil, linked: Linked(linked)))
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
final class FakeStream: CoreSocket {
    private(set) var sent: [Frame] = []
    /// what its welcome said, as StreamSocket keeps it
    var keepsShells = false
    /// times asked whether it's still there
    private(set) var checks = 0

    func check(within: Duration) async -> Bool {
        checks += 1
        return !closed
    }
    private var inbox: [Frame] = []
    private var waiting: CheckedContinuation<Frame, Error>?
    private var closed = false

    func send(_ frame: Frame) { sent.append(frame) }

    func push(_ frame: Frame) {
        if let waiting {
            self.waiting = nil
            waiting.resume(returning: frame)
        } else {
            inbox.append(frame)
        }
    }

    func receive() async throws -> Frame {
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

/// How see-through panes and terminals are, and whose colours a terminal has (`app.panes.opacity`,
/// `app.panes.terminal.opacity` and `.theme`; James, channel 5827 [6494]). Compiled into the Mac's tests too.
@MainActor
final class PaneLookTests: XCTestCase {
    func testTheSettingsAndTheirDefaults() throws {
        let none = AppConfig()
        XCTAssertEqual(none.panesOpacity, 1)
        XCTAssertEqual(none.terminalOpacity, 1)
        XCTAssertEqual(none.terminalTheme, "auto")

        let json = #"""
        {"version": 2, "values": {"app.panes.opacity": 0.6, "app.panes.terminal.opacity": 0.45,
         "app.panes.terminal.theme": "miami"}}
        """#
        let set = try JSONDecoder().decode(AppConfig.self, from: Data(json.utf8))
        XCTAssertEqual(set.panesOpacity, 0.6)
        XCTAssertEqual(set.terminalOpacity, 0.45)
        XCTAssertEqual(set.terminalTheme, "miami")

        // null (core's "back to the default") and anything that isn't a number are 1; out of range is kept to 0.1–1
        func opacity(_ v: JSONValue) -> (Double, Double) {
            let c = AppConfig(values: [AppConfig.opacityKey: v, AppConfig.terminalOpacityKey: v])
            return (c.panesOpacity, c.terminalOpacity)
        }
        XCTAssertTrue(opacity(.null) == (1, 1))
        XCTAssertTrue(opacity(.string("0.5")) == (1, 1))
        XCTAssertTrue(opacity(.number(0)) == (0.1, 0.1))
        XCTAssertTrue(opacity(.number(-3)) == (0.1, 0.1))
        XCTAssertTrue(opacity(.number(0.05)) == (0.1, 0.1))
        XCTAssertTrue(opacity(.number(7)) == (1, 1))
        XCTAssertEqual(AppConfig(values: [AppConfig.terminalThemeKey: .null]).terminalTheme, "auto")
        XCTAssertEqual(AppConfig(values: [AppConfig.terminalThemeKey: .string("")]).terminalTheme, "auto")
        XCTAssertEqual(AppConfig(values: [AppConfig.terminalThemeKey: .number(3)]).terminalTheme, "auto")
    }

    func testWhichColoursATerminalHas() throws {
        let themes = ThemeRegistry(cache: nil)
        let showing = TerminalPalette(background: ThemeColor(r: 1, g: 2, b: 3), foreground: ThemeColor(r: 200, g: 200, b: 200),
                                      cursor: ThemeColor(r: 9, g: 9, b: 9), selection: ThemeColor(r: 50, g: 50, b: 50))
        func palette(_ id: String) -> TerminalPalette? { ActiveLook.terminal(id, in: themes) { showing } }

        XCTAssertEqual(palette("auto"), showing, "auto: the theme showing's")
        let miami = try XCTUnwrap(themes.theme("miami")?.terminal, "Miami has terminal colours of its own")
        XCTAssertEqual(palette("miami"), miami)
        XCTAssertEqual(miami.background, ThemeColor(r: 0x07, g: 0x14, b: 0x28))
        XCTAssertNil(try XCTUnwrap(themes.theme("dawn")).terminal)
        XCTAssertNil(palette("dawn"), "a theme with no [terminal]: today's dark terminal")
        XCTAssertEqual(palette("no-such-theme"), showing, "an id the app doesn't know: auto")
        XCTAssertEqual(palette(""), showing)

        // as a terminal draws it from your settings
        let look = TerminalLook.of(AppConfig(values: [AppConfig.terminalThemeKey: .string("miami"),
                                                      AppConfig.terminalOpacityKey: .number(0.6)]), .dark)
        XCTAssertEqual(look.palette, ThemeRegistry.shared.theme("miami")?.terminal)
        XCTAssertEqual(look.opacity, 0.6)
        XCTAssertTrue(look.seeThrough)
        let unset = TerminalLook.of(nil, .dark)
        XCTAssertEqual(unset.palette, ActiveLook.shared.terminal(.dark))
        XCTAssertEqual(unset.opacity, 1)
        XCTAssertFalse(unset.seeThrough)
    }

    func testThePickerAndTheSteps() {
        let choices = PaneLooks.terminalThemes(ThemeRegistry(cache: nil))
        XCTAssertEqual(choices.first, PaneLooks.Choice(id: "auto", name: "Automatic"))
        let rest = Array(choices.dropFirst())
        XCTAssertTrue(rest.contains { $0.id == "miami" })
        XCTAssertFalse(rest.contains { $0.id == "dawn" }, "only themes with terminal colours of their own")
        XCTAssertEqual(rest.map { $0.name.lowercased() }, rest.map { $0.name.lowercased() }.sorted(), "by name")

        XCTAssertEqual(PaneLooks.stepped(0.6, by: 1), 0.65)
        XCTAssertEqual(PaneLooks.stepped(0.6, by: -2), 0.5)
        XCTAssertEqual(PaneLooks.stepped(1, by: 1), 1)
        XCTAssertEqual(PaneLooks.stepped(0.12, by: -1), 0.1)
        XCTAssertEqual(PaneLooks.stepped(0.6000000000000001, by: 0), 0.6)
        XCTAssertEqual(PaneLooks.stepped(0.437, by: 0), 0.44, "whole percents")
    }

    /// A pane's own sky at its opacity, the skies of what's in it left out: one see-through sky, not several.
    func testAPanesSkyIsTheOneSkyInIt() throws {
        let inside = ZStack {
            PaneSky(opacity: 0.5)
            SkyBackground().environment(\.paneSky, 0.5)                 // what's in the pane, its own sky
            PaneBackdrop(style: .sky).environment(\.paneSky, 0.5)
        }
        XCTAssertEqual(Double(try alpha(inside)), 0.5 * 255, accuracy: 3)
        XCTAssertEqual(try alpha(SkyBackground()), 255, "anywhere else, as it's always been")
        XCTAssertEqual(try alpha(PaneSky(opacity: 1)), 255)
    }

    /// A terminal's look as Ghostty's config has it: today's dark terminal and Ghostty's own 16 with no theme,
    /// a theme's colours and 16, its see-through selection as it comes out over the background (the config
    /// takes no alpha), and the opacity, the sky showing through.
    func testATerminalsLookIsGhosttysConfig() throws {
        let plain = TerminalLook(palette: nil, opacity: 1).ghostty.rendered.split(separator: "\n").map(String.init)
        XCTAssertTrue(plain.contains("background = #0e1015"), "\(plain)")
        XCTAssertTrue(plain.contains("foreground = #e6e6e6"))
        XCTAssertTrue(plain.contains("background-opacity = 1"))
        XCTAssertFalse(plain.contains { $0.hasPrefix("palette =") || $0.hasPrefix("selection-background") }, "Ghostty's own")

        let colours = (0..<16).map { try? XCTUnwrap(ThemeColor(String(format: "#%02X0000", $0 * 16))) }.compactMap { $0 }
        let palette = TerminalPalette(background: try XCTUnwrap(ThemeColor("#000000")), foreground: try XCTUnwrap(ThemeColor("#E8E9EC")),
                                      cursor: try XCTUnwrap(ThemeColor("#FF2E97")), selection: try XCTUnwrap(ThemeColor("#FF2E9740")),
                                      palette: colours)
        let themed = TerminalLook(palette: palette, opacity: 0.6).ghostty.rendered.split(separator: "\n").map(String.init)
        XCTAssertTrue(themed.contains("background = #000000"), "\(themed)")
        XCTAssertTrue(themed.contains("foreground = #e8e9ec"))
        XCTAssertTrue(themed.contains("cursor-color = #ff2e97"))
        XCTAssertTrue(themed.contains("selection-background = #400c26"), "a quarter of #FF2E97 over black")
        XCTAssertTrue(themed.contains("palette = 1=#100000"))
        XCTAssertEqual(themed.filter { $0.hasPrefix("palette =") }.count, 16)
        XCTAssertTrue(themed.contains("background-opacity = 0.6"))
    }

    /// The middle pixel's alpha of a view drawn on nothing.
    private func alpha(_ view: some View) throws -> UInt8 {
        let renderer = ImageRenderer(content: view.frame(width: 40, height: 40))
        renderer.scale = 1
        return alpha(try XCTUnwrap(renderer.cgImage), x: 20, y: 20)
    }

    private func alpha(_ image: CGImage, x: Int, y: Int) -> UInt8 {
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        bytes.withUnsafeMutableBytes { raw in
            CGContext(data: raw.baseAddress, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: image.width * 4,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?
                .draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        }
        return bytes[(y * image.width + x) * 4 + 3]
    }
}
