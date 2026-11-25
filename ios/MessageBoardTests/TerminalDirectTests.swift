import CryptoKit
import IrohLib
import Network
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Direct paths and resume (Support/TerminalDirect.swift; docs/dev/terminals.md, "Direct paths" and
/// "Resume"; channel 6653): the attach as the node checks it (vectors from Python's hmac and hashlib), the
/// race, a bad proof, frames in seq order across paths, acks, falling back to core and attaching again, a
/// resume's epochs, all against fake listeners; and attaches over a real WebSocket on 127.0.0.1. Nothing
/// here reaches the board, the Keychain or ~/.config. Compiled into the Mac's tests too.
@MainActor
final class TerminalDirectTests: XCTestCase {
    static let key = SymmetricKey(data: Data(0..<32))

    // These dial fakes, so the race lists the LAN addresses and iroh; a build under test lists none otherwise (MB-788).
    override func setUp() async throws {
        try await super.setUp()
        TermAttach.network = { true }
    }

    override func tearDown() async throws {
        TermAttach.network = { DirectNetwork.reachesBeyondThisMac }
        try await super.tearDown()
    }

    // MARK: - the attach, as the node has it

    /// HKDF-SHA256(key, no salt, "pointman-term-attach-v1"), and HMAC-SHA256 of "app" ‖ node's challenge ‖
    /// id and "node" ‖ app's challenge ‖ id: Python's `hmac.new(prk, info + b"\x01", sha256)` and
    /// `hmac.new(attach, b"app" + nc + b"term_7", sha256)`.
    func testTheAttachKeyAndProofs() {
        let attach = TermAttach.key(Self.key)
        XCTAssertEqual(attach.withUnsafeBytes { Data($0) }.hex,
                       "1f6ab9acca5a6b5324d249810f9c8deb64c7e608eab42c40729f9ee8f105b829")
        let nodeChallenge = Data(16..<32), appChallenge = Data(32..<48)
        XCTAssertEqual(TermAttach.proof("app", challenge: nodeChallenge, id: "term_7", key: attach).base64EncodedString(),
                       "Zi0RXUpb8jYL01vGcdLAuzvwmCdHH0XT8JrasYH8nSQ=")
        XCTAssertEqual(TermAttach.proof("node", challenge: appChallenge, id: "term_7", key: attach).base64EncodedString(),
                       "EswOh7/9FeNjkzlFLRgAph/BvS9ztUbSsPXrRDbVmzg=")
        let good = Data(base64Encoded: "EswOh7/9FeNjkzlFLRgAph/BvS9ztUbSsPXrRDbVmzg=")!
        XCTAssertTrue(TermAttach.verify(good, "node", challenge: appChallenge, id: "term_7", key: attach))
        XCTAssertFalse(TermAttach.verify(good, "node", challenge: appChallenge, id: "term_8", key: attach), "another terminal's")
        XCTAssertFalse(TermAttach.verify(good, "app", challenge: appChallenge, id: "term_7", key: attach), "the other side's")
        XCTAssertNotEqual(attach.withUnsafeBytes { Data($0) }, Data(0..<32), "never the frames' key")
        XCTAssertEqual(TermAttach.challenge().count, 16)
    }

    func testWhereTheNodeSaysItIs() throws {
        let info = try XCTUnwrap(DirectInfo(.init(addrs: ["192.168.1.20", "fd7a::1", "evil.example", "fe80::1%en0"], port: 7744)))
        XCTAssertEqual(info.port, 7744)
        XCTAssertEqual(info.lan.map(\.absoluteString), ["ws://192.168.1.20:7744/term", "ws://[fd7a::1]:7744/term"],
                       "addresses only: no names, no zones")
        #if os(macOS)
        XCTAssertEqual(info.loopback(mine: ["192.168.1.20"])?.absoluteString, "ws://127.0.0.1:7744/term", "the machine is this Mac")
        XCTAssertNil(info.loopback(mine: ["192.168.1.30"]), "another machine's terminal doesn't knock here first")
        XCTAssertNotNil(DirectInfo(port: 7744, addrs: []).loopback(mine: []), "named none: it may be this one")
        #else
        XCTAssertNil(info.loopback(mine: ["192.168.1.20"]), "no node listens on a phone")
        #endif
        XCTAssertTrue(LocalAddresses.mine().contains("127.0.0.1"), "this device's own addresses")
        XCTAssertNil(DirectInfo(nil), "none: frames stay with core")
        XCTAssertNil(DirectInfo(.init(addrs: ["10.0.0.2"], port: 70000)))
        let many = try XCTUnwrap(DirectInfo(.init(addrs: (1...12).map { "10.0.0.\($0)" }, port: 7744)))
        XCTAssertEqual(many.addrs.count, 8)
        // iroh alone, with the listener off or its port taken (channel 6653 [7003]): no 127.0.0.1, no home address
        let irohOnly = try XCTUnwrap(DirectInfo(.init(iroh: "1c37f66e", relay: "https://relay.example/")))
        XCTAssertNil(irohOnly.port)
        XCTAssertEqual(irohOnly.iroh, "1c37f66e")
        XCTAssertNil(irohOnly.loopback(mine: []))
        XCTAssertTrue(irohOnly.lan.isEmpty)
        XCTAssertNil(DirectInfo(.init(relay: "https://relay.example/")), "neither a port nor iroh")
        XCTAssertNil(DirectInfo(.init(iroh: "1c37f66e", port: 0)), "a port that isn't one")
        XCTAssertEqual(TermPath.thisMac.label, "this Mac")
        XCTAssertEqual(TermPath.home.label, "home")
        XCTAssertEqual(TermPath.core.label, "via core")
    }

    // MARK: - in order, whichever path

    func testFramesInSeqOrder() {
        var order = SeqOrder<String>()
        XCTAssertEqual(order.offer(0, "a"), ["a"])
        XCTAssertEqual(order.offer(0, "a again"), [], "at or below the last: a copy")
        XCTAssertEqual(order.offer(2, "c"), [], "above the next: held")
        XCTAssertEqual(order.offer(3, "d"), [])
        XCTAssertTrue(order.holding)
        XCTAssertEqual(order.offer(1, "b"), ["b", "c", "d"], "the gap filled from the other path")
        XCTAssertFalse(order.holding)
        XCTAssertEqual(order.offer(5, "f"), [])
        XCTAssertEqual(order.offer(7, "h"), [])
        XCTAssertEqual(order.skipGap(), ["f"], "after the hold: on past the gap")
        XCTAssertEqual(order.skipGap(), ["h"])
        XCTAssertEqual(order.offer(6, "g"), [], "too late: below the last now")
        XCTAssertEqual(order.last, 7)
        XCTAssertEqual(order.skipped, 2)
        var first = SeqOrder<String>()
        XCTAssertEqual(first.offer(1, "b"), [], "the first is 0")
        XCTAssertEqual(first.offer(0, "a"), ["a", "b"])
    }

    func testWhatsUnacked() {
        var unacked = Unacked()
        let start = Date()
        for seq in 0..<3 { unacked.add(UInt64(seq), TermFrame.term("term_7", seq: UInt64(seq), data: "abcd"), at: start + Double(seq)) }
        XCTAssertEqual(unacked.bytes, 12)
        unacked.acked(through: 1)
        XCTAssertEqual(unacked.frames.map(\.seq), [2])
        XCTAssertEqual(unacked.oldest, start + 2)
        XCTAssertEqual(unacked.takeAll().count, 1)
        XCTAssertNil(unacked.oldest)
        for seq in 0...Unacked.mostFrames { unacked.add(UInt64(seq), TermFrame.term("term_7", seq: UInt64(seq), data: "")) }
        XCTAssertTrue(unacked.full, "past 1,024 frames the path counts as dead")
        var big = Unacked()
        big.add(0, TermFrame.term("term_7", seq: 0, data: String(repeating: "x", count: Unacked.mostBytes + 1)))
        XCTAssertTrue(big.full, "past 1 MiB too")
    }

    // MARK: - a terminal against fake listeners

    /// This Mac's listener first; elsewhere the machine's addresses together, the first that attaches
    /// kept and the rest closed. Typed frames then go on the path, not through core.
    func testItAttachesAndTypesOnThePath() async throws {
        TerminalSession.ownAddresses = { ["fd7a::1"] }                    // the terminal's machine is this one
        defer { TerminalSession.ownAddresses = LocalAddresses.mine }
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches(after: .milliseconds(300)))   // slower: loses the race, then closed
        net.set("fd7a::1", .attaches())
        #if os(macOS)
        net.set("127.0.0.1", .attaches())
        let expected = TermPath.thisMac
        #else
        let expected = TermPath.home
        #endif
        let (session, wire) = try await open(net, addrs: ["192.168.1.20", "fd7a::1"])
        try await waitFor { session.path == expected }
        XCTAssertEqual(session.path, expected)
        XCTAssertTrue(TerminalLiveBanner.line(session, now: Date()).contains(" · \(expected.label) · "), "the header says which way")
        let link = try XCTUnwrap(net.attached.first)
        #if os(macOS)
        XCTAssertEqual(net.dialed.map(\.host), ["127.0.0.1"], "this Mac first: the addresses aren't needed")
        #else
        XCTAssertEqual(Set(net.dialed.map(\.host)), ["192.168.1.20", "fd7a::1"], "tried together")
        XCTAssertEqual(link.host, "fd7a::1")
        try await waitFor { net.dialed.first { $0.host == "192.168.1.20" }?.closed == true }
        XCTAssertEqual(net.dialed.first { $0.host == "192.168.1.20" }?.closed, true, "the slower one let go")
        #endif

        let before = wire.sent.count
        session.send(Data("ls\r".utf8))
        let typed = try XCTUnwrap(link.sent.last { $0["t"] as? String == "term" })
        XCTAssertEqual(try TermCipher(key: Self.key).open(typed["data"] as! String, seq: 0, direction: TermCipher.fromApp), Data("ls\r".utf8))
        XCTAssertEqual(wire.sent.count, before, "nothing through core")
        session.resized(cols: 100, rows: 30)
        XCTAssertNotNil(link.sent.last { $0["op"] as? String == "resize" }, "controls on the path too")
        session.close()
        XCTAssertNotNil(wire.sent.last { $0.termCtl?.close != nil }, "core hears the close, to record it")
    }

    /// A node that can't prove it holds the key isn't trusted with a frame: they stay with core.
    func testABadProofIsntTrusted() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches(proof: false))
        net.set("127.0.0.1", .attaches(proof: false))
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        try await waitFor { net.dialed.allSatisfy(\.closed) && !net.dialed.isEmpty }
        XCTAssertTrue(net.dialed.allSatisfy(\.closed), "closed without a frame on it")
        XCTAssertTrue(net.dialed.allSatisfy { $0.sent.allSatisfy { $0["t"] as? String == "term_attach" } })
        XCTAssertEqual(session.path, .core)
        session.send(Data("x".utf8))
        XCTAssertNotNil(wire.sent.last { $0.term != nil }, "through core")
        session.close()
    }

    /// The node's frames come on the path and through core both: taken once each, in seq order, a copy
    /// dropped and one in flight through core waited for. Acks go on the path, never through core.
    func testTheNodesFramesInOrderAcrossPaths() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        net.set("127.0.0.1", .attaches())
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        var shown = Data()
        session.output = { shown.append($0) }
        try await waitFor { session.path != .core }
        let link = try XCTUnwrap(net.attached.first)
        let node = TermCipher(key: Self.key)
        func frame(_ seq: UInt64, _ text: String) throws -> [String: Any] {
            ["t": "term", "id": "term_7", "seq": seq, "data": try node.seal(Data(text.utf8), seq: seq, direction: TermCipher.fromNode)]
        }
        func throughCore(_ seq: UInt64, _ text: String) throws -> Frame {
            TermFrame.term("term_7", seq: seq, data: try node.seal(Data(text.utf8), seq: seq, direction: TermCipher.fromNode))
        }
        wire.push(try throughCore(0, "a"))               // through core before the switch
        try await waitFor { shown == Data("a".utf8) }
        link.push(try frame(2, "c"))                     // the path's first, before core's 1 arrives
        link.push(try frame(3, "d"))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(shown, Data("a".utf8), "held for the gap")
        wire.push(try throughCore(1, "b"))
        try await waitFor { shown == Data("abcd".utf8) }
        wire.push(try throughCore(3, "d"))               // a copy: dropped
        link.push(try frame(4, "e"))
        try await waitFor { shown == Data("abcde".utf8) }
        XCTAssertEqual(shown, Data("abcde".utf8))
        try await waitFor { link.sent.last { $0["t"] as? String == "term_ack" }?["seq"] as? UInt64 == 4 }
        XCTAssertEqual(link.sent.last { $0["t"] as? String == "term_ack" }?["seq"] as? UInt64, 4, "the highest taken in order")
        session.close()
    }

    /// A gap that doesn't fill within the hold is carried past, through core alone too.
    func testAGapIsCarriedPast() async throws {
        TerminalSession.gapHold = .milliseconds(80)
        defer { TerminalSession.gapHold = .seconds(2) }
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        let (session, wire) = try await open(net, addrs: [])
        var shown = Data()
        session.output = { shown.append($0) }
        let node = TermCipher(key: Self.key)
        for (seq, text) in [(0, "a"), (2, "c"), (2, "c")] as [(UInt64, String)] {
            wire.push(TermFrame.term("term_7", seq: seq, data: try node.seal(Data(text.utf8), seq: seq, direction: 1)))
        }
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertEqual(shown, Data("a".utf8))
        XCTAssertEqual(session.lost, 0)
        try await waitFor { shown == Data("ac".utf8) }
        XCTAssertEqual(shown, Data("ac".utf8))
        XCTAssertTrue(session.isOpen)
        // said, and the shell redraws: one row smaller and back, since its own size again signals nothing
        XCTAssertEqual(session.lost, 1)
        XCTAssertTrue(TerminalLiveBanner.line(session, now: Date()).contains("some output was lost"))
        let resizes = wire.sent.compactMap(\.termCtl?.resize).map { [$0.cols, $0.rows] }
        XCTAssertEqual(resizes, [[80, 23], [80, 24]])
        session.close()
    }

    /// The path drops: what the node hadn't acked goes again through core, before anything new, and the
    /// app attaches again. A stall (no ack for too long) counts as a drop.
    func testFallingBackAndAttachingAgain() async throws {
        TerminalSession.stall = 0.3
        defer { TerminalSession.stall = 5 }
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        net.set("127.0.0.1", .attaches())
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        try await waitFor { session.path != .core }
        let first = try XCTUnwrap(net.attached.first)
        session.send(Data("a".utf8))
        session.send(Data("b".utf8))
        first.push(["t": "term_ack", "id": "term_7", "seq": 0])   // the node took "a"
        try await Task.sleep(for: .milliseconds(30))
        first.drop()
        try await waitFor { session.path == .core }
        XCTAssertEqual(session.path, .core)
        session.send(Data("c".utf8))
        let core = wire.sent.filter { $0.term != nil }
        XCTAssertEqual(core.compactMap { StreamFrames.number($0.term?.seq) }, [1, 2], "the unacked again, then the new")

        try await waitFor({ net.attached.count == 2 }, seconds: 3)   // again after 1 s
        let second = try XCTUnwrap(net.attached.last)
        XCTAssertFalse(second === first)
        XCTAssertNotEqual(session.path, .core)
        session.send(Data("d".utf8))
        XCTAssertEqual(second.sent.last { $0["t"] as? String == "term" }.flatMap { DirectLine.seq($0) }, 3)

        // no ack for longer than the stall: dropped, and "d" goes again through core
        try await waitFor({ session.path == .core }, seconds: 3)
        XCTAssertEqual(session.path, .core)
        XCTAssertTrue(second.closed)
        XCTAssertEqual(wire.sent.filter { $0.term != nil }.compactMap { StreamFrames.number($0.term?.seq) }, [1, 2, 3])
        session.close()
    }

    /// While half the window (512 frames) is unacked, what's sent next waits for acks, in order, so fast
    /// sending can't push a healthy path past the cap. A drop sends the unacked, then what waited, through core.
    func testSendsWaitWhileHalfTheWindowIsUnacked() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        net.set("127.0.0.1", .attaches())
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        try await waitFor { session.path != .core }
        let link = try XCTUnwrap(net.attached.first)
        let half = Unacked.mostFrames / 2
        for _ in 0..<(half + 2) { session.send(Data("x".utf8)) }
        session.resized(cols: 90, rows: 30)
        func onPath() -> [UInt64] { link.sent.filter { $0["t"] as? String == "term" }.compactMap { DirectLine.seq($0) } }
        XCTAssertEqual(onPath().count, half, "the rest wait")
        XCTAssertNil(link.sent.last { $0["op"] as? String == "resize" }, "a control waits its turn behind them")
        link.push(["t": "term_ack", "id": "term_7", "seq": 0])
        try await waitFor { onPath().count == half + 1 }
        XCTAssertEqual(onPath().last, UInt64(half), "one acked, one more goes")
        link.drop()
        try await waitFor { session.path == .core }
        let core = wire.sent.filter { $0.term != nil || $0.termCtl?.resize != nil }
        XCTAssertEqual(core.filter { $0.term != nil }.compactMap { StreamFrames.number($0.term?.seq) }, Array(1...UInt64(half + 1)),
                       "unacked, then what waited")
        XCTAssertNotNil(core.last?.termCtl?.resize, "in the order they were sent")
        session.close()
    }

    /// `term_ctl direct {on: false}` comes through core, so it can arrive after this app attached again:
    /// it never drops a path, which goes by its own signals.
    func testALateDirectOffKeepsThePath() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        net.set("127.0.0.1", .attaches())
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        try await waitFor { session.path != .core }
        wire.push(TermFrame.control("term_7", .init(direct: .init(on: true))))
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertNotEqual(session.path, .core)
        wire.push(TermFrame.control("term_7", .init(direct: .init(on: false))))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNotEqual(session.path, .core)
        XCTAssertFalse(try XCTUnwrap(net.attached.first).closed)
        session.close()
    }

    /// The path drops while core's stream is coming back: what goes again through core waits for it, in order.
    func testResentFramesWaitForCoresStream() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        let first = FakeStream(), second = FakeStream()
        var dials = 0
        let session = TerminalSession(.shell(on: "mac-m4", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial)
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { dials += 1; return dials == 1 ? first : second }, open: { _ in "term_7" },
                            sealedKey: try session.sealedKey(to: TerminalTests.pub))
        first.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(addrs: ["192.168.1.20"], port: 7744), rows: 24))))
        try await waitFor { session.path != .core }
        let link = try XCTUnwrap(net.attached.first)
        session.send(Data("a".utf8))
        session.send(Data("b".utf8))
        first.close()                                   // core's stream drops; it comes back after 1 s
        try await Task.sleep(for: .milliseconds(50))
        link.drop()
        try await waitFor { session.path == .core }
        session.send(Data("c".utf8))
        XCTAssertTrue(first.sent.filter { $0.term != nil }.isEmpty, "not into a stream that's gone")
        try await waitFor({ second.sent.filter { $0.term != nil }.count == 3 }, seconds: 3)
        XCTAssertEqual(second.sent.filter { $0.term != nil }.compactMap { StreamFrames.number($0.term?.seq) }, [0, 1, 2])
        XCTAssertEqual(session.reconnected, 1)
        session.close()
    }

    /// The stall counts from the last ack that took something off: a slow path that keeps acking stays,
    /// and an ack above what was sent (forged on the way) moves nothing.
    func testASlowPathThatAcksStays() async throws {
        TerminalSession.stall = 0.4
        defer { TerminalSession.stall = 5 }
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        let (session, _) = try await open(net, addrs: ["192.168.1.20"])
        try await waitFor { session.path != .core }
        let link = try XCTUnwrap(net.attached.first)
        for _ in 0..<6 { session.send(Data("x".utf8)) }
        link.push(["t": "term_ack", "id": "term_7", "seq": 99])             // more than was sent: ignored
        for seq in 0..<5 {                                                  // one at a time, the oldest older than the stall
            try await Task.sleep(for: .milliseconds(300))
            link.push(["t": "term_ack", "id": "term_7", "seq": seq])
        }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertNotEqual(session.path, .core, "slow, not dead")
        XCTAssertFalse(link.closed)
        try await waitFor({ session.path == .core }, seconds: 3)            // then the acks stop: dead
        XCTAssertEqual(session.path, .core)
        session.close()
    }

    /// The cleartext around a path's frames can be forged on the network: a frame that doesn't open drops
    /// that path, not the terminal, and the node's controls come through core only.
    func testWhatsForgedOnAPathDropsOnlyThePath() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        var shown = Data()
        session.output = { shown.append($0) }
        try await waitFor { session.path != .core }
        let link = try XCTUnwrap(net.attached.first)
        link.push(["t": "term_ctl", "id": "term_7", "op": "closed", "reason": "forged"])
        link.push(["t": "term", "id": "term_7", "seq": 0, "data": try TermCipher().seal(Data("forged".utf8), seq: 0, direction: 1)])
        try await waitFor { session.path == .core }
        XCTAssertEqual(session.path, .core)
        XCTAssertTrue(link.closed)
        XCTAssertTrue(session.isOpen, "the terminal stays, through core")
        XCTAssertEqual(shown, Data())
        wire.push(TermFrame.term("term_7", seq: 0, data: try TermCipher(key: Self.key).seal(Data("real".utf8), seq: 0, direction: 1)))
        try await waitFor { shown == Data("real".utf8) }
        XCTAssertEqual(shown, Data("real".utf8))
        session.close()
    }

    /// When a path attaches while core's stream is coming back, what was queued for core goes on the path
    /// first, before anything new, and is kept for a resend.
    func testQueuedForCoreGoesFirstOnAPath() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        let first = FakeStream()
        var dials = 0
        let session = TerminalSession(.shell(on: "mac-m4", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial)
        session.resized(cols: 80, rows: 24)
        await session.start(socket: {
            dials += 1
            if dials > 1 { try await Task.sleep(for: .seconds(30)) }      // core stays away for this test
            return first
        }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        first.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(addrs: ["192.168.1.20"], port: 7744), rows: 24))))
        try await waitFor { session.isLive }
        first.close()
        try await Task.sleep(for: .milliseconds(50))
        session.send(Data("a".utf8))
        session.send(Data("b".utf8))
        net.set("192.168.1.20", .attaches())                               // the retry, 1 s on, attaches
        try await waitFor({ session.path != .core }, seconds: 3)
        let link = try XCTUnwrap(net.attached.first)
        session.send(Data("c".utf8))
        XCTAssertEqual(link.sent.filter { $0["t"] as? String == "term" }.compactMap { DirectLine.seq($0) }, [0, 1, 2])
        link.drop()                                                         // none acked: all three go again
        try await waitFor { session.path == .core }
        session.close()
    }

    // MARK: - a real WebSocket on 127.0.0.1

    /// DirectSocket and the attach against a listener on this machine's loopback, as the node's is.
    func testAttachingOverARealWebSocket() async throws {
        let node = try LoopbackNode(key: TermAttach.key(Self.key), terminal: "term_7")
        defer { node.stop() }
        let port: UInt16
        do { port = try await node.ready() } catch let error as NWError where error == .posix(.EPERM) {
            // the Mac app's sandbox may connect but not listen, and its tests run inside it: the iOS run covers this
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        let url = try XCTUnwrap(DirectInfo(port: Int(port), addrs: []).url("127.0.0.1"))
        let won = await TermAttach.first([(url, .thisMac)], id: "term_7", key: TermAttach.key(Self.key), timeout: .seconds(3)) {
            DirectSocket(url: $0)
        }
        let path = try XCTUnwrap(won, "attached")
        XCTAssertEqual(path.path, .thisMac)
        path.socket.send(["t": "term", "id": "term_7", "seq": 0, "data": "AAAA"])
        let echo = try await path.socket.receive()
        XCTAssertEqual(echo["t"] as? String, "term_ack", "the node took a frame on it")
        path.socket.close()

        let wrong = await TermAttach.first([(url, .thisMac)], id: "term_9", key: TermAttach.key(Self.key), timeout: .seconds(2)) {
            DirectSocket(url: $0)
        }
        XCTAssertNil(wrong, "a terminal it doesn't have: closed without a word")
    }

    /// A path that hears nothing at all (no frame, ack or pong) for the silence ends, though it never closed;
    /// one whose node answers the pings stays.
    func testASilentPathEnds() async throws {
        DirectSocket.pingEvery = .milliseconds(100)
        DirectSocket.silence = 0.5
        defer { DirectSocket.pingEvery = .seconds(5); DirectSocket.silence = 15 }
        for pongs in [false, true] {
            let node = try LoopbackNode(key: TermAttach.key(Self.key), terminal: "term_7", pongs: pongs)
            defer { node.stop() }
            let port: UInt16
            do { port = try await node.ready() } catch let error as NWError where error == .posix(.EPERM) {
                throw XCTSkip("This test host can't listen on 127.0.0.1.")
            }
            let url = try XCTUnwrap(DirectInfo(port: Int(port), addrs: []).url("127.0.0.1"))
            let won = await TermAttach.first([(url, .thisMac)], id: "term_7", key: TermAttach.key(Self.key), timeout: .seconds(3)) {
                DirectSocket(url: $0)
            }
            let socket = try XCTUnwrap(won?.socket)
            let start = Date()
            let ended = Task { do { _ = try await socket.receive() } catch {}; return Date().timeIntervalSince(start) }
            let quiet = Task { try await Task.sleep(for: .seconds(1.5)); socket.close() }  // our own end of the wait
            let after = await ended.value
            quiet.cancel()
            XCTAssertEqual(after < 1.4, !pongs, pongs ? "pongs are something heard" : "silent past 0.5 s: ended")
            socket.close()
        }
    }

    /// The stream to core that stops answering (a phone's network gone, a wake) is ended within its pong time,
    /// so the terminal reconnects rather than looking live with typing going nowhere; one that answers stays
    /// (James, 6653 [7829]). Its `welcome` says whether core keeps shells.
    func testADeadStreamToCoreIsFound() async throws {
        StreamSocket.pingEvery = .milliseconds(100)
        StreamSocket.pongWithin = .milliseconds(300)
        defer { StreamSocket.pingEvery = .seconds(5); StreamSocket.pongWithin = .seconds(5) }
        for pongs in [false, true] {
            let core = try LoopbackCore(pongs: pongs)
            defer { core.stop() }
            let port: UInt16
            do { port = try await core.ready() } catch let error as NWError where error == .posix(.EPERM) {
                throw XCTSkip("This test host can't listen on 127.0.0.1.")
            }
            let socket = try await StreamSocket.connect(API(baseURL: URL(string: "http://127.0.0.1:\(port)")!, token: "t"), app: "Mac")
            XCTAssertTrue(socket.keepsShells)
            let start = Date()
            let ended = Task { do { _ = try await socket.receive() } catch {}; return Date().timeIntervalSince(start) }
            let quiet = Task { try await Task.sleep(for: .seconds(1.5)); socket.close() }  // our own end of the wait
            let after = await ended.value
            quiet.cancel()
            XCTAssertEqual(after < 1.2, !pongs, pongs ? "pongs keep it" : "no pong within 0.3 s: ended")
            socket.close()
        }
    }

    /// A core that can't take this app's hello says why in the stream's old shape, then closes with 4400: the app
    /// shows its words and doesn't try again on its own.
    func testAHelloCoreTurnsDownSaysWhy() async throws {
        let words = "Pointman needs an update to talk to this server."
        let core = try LoopbackCore(pongs: true, refusal: words)
        defer { core.stop() }
        let port: UInt16
        do { port = try await core.ready() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        do {
            _ = try await StreamSocket.connect(API(baseURL: URL(string: "http://127.0.0.1:\(port)")!, token: "t"), app: "iPhone")
            XCTFail("welcomed")
        } catch let refused as StreamRefused {
            XCTAssertEqual(refused.message, words)
            XCTAssertEqual(StreamSocket.words(refused), words, "as core said it")
        }
    }

    // MARK: - iroh (phase 2)

    /// iroh goes beside the home addresses, with longer to attach: away from home, the addresses don't answer
    /// and iroh does. The header says "via relay" until iroh punches through, then "direct".
    func testIrohAwayFromHome() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("iroh:node-abc", .attaches())                              // 192.168.1.20 refuses: not home
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial,
                                      iroh: { try await net.iroh($0, $1, delay: .milliseconds(200)) })
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(addrs: ["192.168.1.20"], iroh: "node-abc", port: 7744,
                                                                                         relay: "https://relay.example/"), rows: 24))))
        try await waitFor { session.path == .relayed }
        XCTAssertEqual(session.path, .relayed)
        XCTAssertTrue(TerminalLiveBanner.line(session, now: Date()).contains("via relay"))
        let link = try XCTUnwrap(net.attached.first as? FakeIrohPath)
        XCTAssertEqual(link.relay, "https://relay.example/", "dialled by its ID and relay")
        session.send(Data("ls\r".utf8))
        XCTAssertNotNil(link.sent.last { $0["t"] as? String == "term" }, "typing goes on iroh")
        link.relayed = false
        try await waitFor({ session.path == .peer }, seconds: 3)
        XCTAssertEqual(session.path, .peer)
        XCTAssertEqual(TermPath.peer.label, "direct")
        session.close()
    }

    /// The node's listener is off (or its port taken): `direct` has only iroh, and that's all that's tried.
    func testIrohOnly() async throws {
        TerminalSession.ownAddresses = { ["192.168.1.20"] }               // even on the node's own Mac
        defer { TerminalSession.ownAddresses = LocalAddresses.mine }
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("iroh:node-abc", .attaches())
        net.set("127.0.0.1", .attaches())
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "studio", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial,
                                      iroh: { try await net.iroh($0, $1) })
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(iroh: "node-abc", relay: "https://relay.example/"),
                                                                  rows: 24))))
        try await waitFor { session.path == .relayed }
        XCTAssertEqual(session.path, .relayed)
        XCTAssertEqual(net.dialed.map(\.host), ["iroh:node-abc"], "no listener to knock on")
        session.close()
    }

    /// iroh comes up after `opened`, which carries only the listener (ttydirect, 7347 [7527]): away from
    /// home that doesn't answer, and the `direct` control that follows with iroh is tried at once, not after
    /// the wait between tries (2 s by then).
    func testIrohThatComesUpLater() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("iroh:node-abc", .attaches())                              // 192.168.1.20 refuses: not home
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial,
                                      iroh: { try await net.iroh($0, $1) })
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(addrs: ["192.168.1.20"], port: 7744), rows: 24))))
        try await waitFor({ net.dialed.count == 2 }, seconds: 3)            // refused, and again after 1 s
        XCTAssertEqual(session.path, .core)
        wire.push(TermFrame.control("term_7", .init(direct: .init(direct: .init(addrs: ["192.168.1.20"], iroh: "node-abc", port: 7744,
                                                                                 relay: "https://relay.example/")))))
        try await waitFor({ session.path == .relayed }, seconds: 1.5)
        XCTAssertEqual(session.path, .relayed)
        XCTAssertEqual(session.direct?.iroh, "node-abc", "in place of what opened said")
        XCTAssertEqual((net.attached.first as? FakeIrohPath)?.relay, "https://relay.example/")
        session.close()
    }

    /// `opened` with no `direct` at all (the listener off, iroh not up yet): nothing to try until the node
    /// says where it is. A `direct` control that only says a path attached, or has neither, changes nothing.
    func testWhereItIsAfterAnOpenedWithout() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("iroh:node-abc", .attaches())
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial,
                                      iroh: { try await net.iroh($0, $1) })
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, rows: 24))))
        wire.push(TermFrame.control("term_7", .init(direct: .init(on: false))))
        wire.push(TermFrame.control("term_7", .init(direct: .init(direct: .init(addrs: ["192.168.1.20"])))))
        try await waitFor { session.isLive }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(session.direct)
        XCTAssertTrue(net.dialed.isEmpty)
        wire.push(TermFrame.control("term_7", .init(direct: .init(direct: .init(iroh: "node-abc", relay: "https://relay.example/"), on: false))))
        try await waitFor { session.path == .relayed }
        XCTAssertEqual(session.path, .relayed)
        XCTAssertEqual(net.dialed.map(\.host), ["iroh:node-abc"])
        session.close()
    }

    /// An attached path stays when iroh comes up after it: nothing else is tried while it's there, and the
    /// next try after it drops goes by what the node said last.
    func testALaterDirectKeepsTheAttachedPath() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        net.set("iroh:node-abc", .attaches())
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial,
                                      iroh: { try await net.iroh($0, $1, delay: .milliseconds(300)) })
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(addrs: ["192.168.1.20"], port: 7744), rows: 24))))
        try await waitFor { session.path == .home }
        let home = try XCTUnwrap(net.attached.first)
        wire.push(TermFrame.control("term_7", .init(direct: .init(direct: .init(addrs: ["192.168.1.20"], iroh: "node-abc", port: 7744), on: true))))
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(session.path, .home)
        XCTAssertFalse(home.closed)
        XCTAssertEqual(session.direct?.iroh, "node-abc")
        XCTAssertEqual(net.dialed.map(\.host), ["192.168.1.20"], "nothing else tried while it's attached")
        home.drop()
        try await waitFor({ net.dialed.contains { $0.host == "iroh:node-abc" } }, seconds: 3)
        XCTAssertTrue(net.dialed.contains { $0.host == "iroh:node-abc" }, "the next try has iroh beside home")
        session.close()
    }

    /// At home the address usually wins the race; iroh, slower to connect, is let go.
    func testHomeBeatsIroh() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        net.set("iroh:node-abc", .attaches())
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "nixos", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial,
                                      iroh: { try await net.iroh($0, $1, delay: .milliseconds(300)) })
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: .init(addrs: ["192.168.1.20"], iroh: "node-abc", port: 7744),
                                                                  rows: 24))))
        try await waitFor { session.path == .home }
        XCTAssertEqual(session.path, .home)
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(net.dialed.filter { $0.host == "iroh:node-abc" }.allSatisfy(\.closed), "iroh opened late: closed")
        XCTAssertEqual(session.path, .home)
        session.close()
    }

    /// A place whose open never comes back (an iroh connect that hangs) ends at its deadline, and the race
    /// with it, rather than waiting on it.
    func testAnOpenThatHangsEndsAtItsDeadline() async throws {
        let start = Date()
        let won = await TermAttach.first([TermAttach.Place(path: .relayed, timeout: .milliseconds(300)) {
            try await Task.sleep(for: .seconds(30))
            return FakePath(host: "iroh:node-abc", node: .refuses, key: TermAttach.key(Self.key), terminal: "term_7")
        }], id: "term_7", key: TermAttach.key(Self.key))
        XCTAssertNil(won)
        XCTAssertLessThan(Date().timeIntervalSince(start), 2)
    }

    /// The real thing on this machine: two iroh endpoints with no relay, a node accepting on
    /// `pointman/term/1`, and the app's IrohLink attaching over the stream after its empty first line. Both
    /// bound as IrohPaths binds the app's, n0's nothing: the Minimal preset, a key of its own, no relay listed.
    func testIrohForReal() async throws {
        #if os(macOS)
        throw XCTSkip("A real iroh endpoint is a UDP bind past loopback: macOS asks to find devices on local networks (MB-788)")
        #endif
        func endpoint(_ alpns: [Data]) async throws -> Endpoint {
            let builder = EndpointBuilder()
            builder.applyMinimal()
            builder.relayMode(mode: try IrohPaths.mode([]))
            try builder.secretKey(bytes: IrohPaths.newKey().bytes)
            builder.alpns(alpns: alpns)
            return try await builder.bind()
        }
        let node: Endpoint
        do { node = try await endpoint([IrohPaths.alpn]) } catch where "\(error)".contains("Operation not permitted") {
            // the Mac app's sandbox, without network.server, can't bind iroh's UDP socket (channel 6653): the iOS run covers this
            throw XCTSkip("This test host can't bind a UDP socket.")
        }
        let app = try await endpoint([])
        let key = TermAttach.key(Self.key)
        // the node's connection and stream, open until the test ends, as a node keeps them: when the half
        // below returned, they went, closing the connection before the app had read the ack (iobugs)
        final class Kept: @unchecked Sendable { var objects: [AnyObject] = [] }
        let kept = Kept()
        let serving = Task { () -> String in                                 // the node's half, as the doc has it
            guard let incoming = await node.acceptNext() else { return "no connection" }
            let connection = try await incoming.accept().connect()
            let stream = try await connection.acceptBi()
            let (recv, send) = (stream.recv(), stream.send())
            kept.objects = [connection, stream, recv, send]
            var buffer = Data()
            func line() async throws -> Data {
                while true {
                    if let end = buffer.firstIndex(of: 0x0A) {
                        let out = buffer[buffer.startIndex..<end]
                        buffer.removeSubrange(buffer.startIndex...end)
                        return Data(out)
                    }
                    buffer.append(try await recv.read(sizeLimit: 65536))
                }
            }
            func say(_ json: [String: Any]) async throws {
                try await send.writeAll(buf: try JSONSerialization.data(withJSONObject: json) + Data("\n".utf8))
            }
            guard try await line().isEmpty else { return "no empty first line" }
            let challenge = TermAttach.challenge()
            try await say(["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()])
            let attach = try JSONSerialization.jsonObject(with: try await line()) as? [String: Any] ?? [:]
            guard let proof = (attach["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
                  TermAttach.verify(proof, "app", challenge: challenge, id: "term_7", key: key),
                  let theirs = (attach["challenge"] as? String).flatMap({ Data(base64Encoded: $0) }) else { return "bad attach" }
            try await say(["t": "term_attached", "id": "term_7",
                           "proof": TermAttach.proof("node", challenge: theirs, id: "term_7", key: key).base64EncodedString()])
            let frame = try JSONSerialization.jsonObject(with: try await line()) as? [String: Any] ?? [:]
            try await say(["t": "term_ack", "id": "term_7", "seq": DirectLine.seq(frame) ?? 99])
            return "ok"
        }
        let addresses = node.boundSockets().map { $0.replacingOccurrences(of: "0.0.0.0", with: "127.0.0.1")
                                                    .replacingOccurrences(of: "[::]", with: "[::1]") }
        let addr = EndpointAddr(id: node.id(), relayUrl: nil, addresses: addresses)
        let won = await TermAttach.first([TermAttach.Place(path: .relayed, timeout: .seconds(8)) {
            try await IrohLink.open(app, to: addr)
        }], id: "term_7", key: key)
        let link = try XCTUnwrap(won?.socket, "attached over iroh")
        XCTAssertFalse((link as? RelayAware)?.relayed ?? true, "on this machine it's direct")
        link.send(["t": "term", "id": "term_7", "seq": 0, "data": "AAAA"])
        let ack = try await link.receive()
        XCTAssertEqual(ack["t"] as? String, "term_ack")
        XCTAssertEqual(DirectLine.seq(ack), 0)
        let said = try await serving.value
        XCTAssertEqual(said, "ok")
        link.close()
        kept.objects = []
        try? await node.close()
        try? await app.close()
    }

    // MARK: - our relays (docs/dev/relays.md; PFE-34)

    /// Core's list becomes the URLs iroh binds with: https ones, each once. A QUIC port that isn't iroh's own
    /// 7842 is logged (the app can't ask on another), and none or 7842 aren't.
    func testCoresListBecomesTheRelayURLs() throws {
        var warned: [String] = []
        let urls = IrohRelay.urls([IrohRelay(url: "https://sin1.relay.pointman.network/", quicPort: 7842),
                                   IrohRelay(url: "https://fra1.relay.pointman.network/"),
                                   IrohRelay(url: "https://sin1.relay.pointman.network/", quicPort: 7842),
                                   IrohRelay(url: "http://plain.invalid/"),
                                   IrohRelay(url: "https://odd.relay.pointman.network/", quicPort: 3478)]) { warned.append($0) }
        XCTAssertEqual(urls, ["https://sin1.relay.pointman.network/", "https://fra1.relay.pointman.network/",
                              "https://odd.relay.pointman.network/"])
        XCTAssertEqual(warned.count, 2)
        XCTAssertTrue(warned[0].contains("isn't https"))
        XCTAssertTrue(warned[1].contains("3478") && warned[1].contains("7842"), warned[1])
        XCTAssertNoThrow(try IrohPaths.mode(urls), "iroh takes them as its relays")
        XCTAssertNoThrow(try IrohPaths.mode([]), "none: relays off")
        XCTAssertThrowsError(try IrohPaths.mode(["not a url"]))
    }

    /// The endpoint's ID is made before it's bound, as core takes it (64 lowercase hex), and it's the ID iroh
    /// reads back from that string and gives the key.
    func testTheEndpointIDIsTheKeysAsCoreTakesIt() throws {
        let made = IrohPaths.newKey()
        XCTAssertEqual(made.bytes.count, 32)
        XCTAssertTrue(made.id.count == 64 && made.id.allSatisfy { "0123456789abcdef".contains($0) }, made.id)
        let key = try SecretKey.fromBytes(bytes: made.bytes)
        XCTAssertEqual(try EndpointId.fromString(s: made.id).toBytes(), key.public().toBytes())
        XCTAssertNotEqual(IrohPaths.newKey().id, made.id, "a fresh one each time")
    }

    /// Its ID is registered first, then it's bound on the relays core answered with (with that ID's key), and
    /// only then does it dial: a relay refuses an ID core doesn't have. A second dial goes straight on.
    func testItRegistersBeforeItBindsAndDials() async throws {
        let fake = FakeRelayHome()
        fake.answers = [.success([IrohRelay(url: "https://a.invalid/", quicPort: 7842)])]
        _ = try await fake.dial()
        XCTAssertEqual(fake.events, ["register abab", "bind https://a.invalid/", "open https://a.invalid/"])
        XCTAssertEqual(fake.keys, [fake.key.bytes], "bound with the key whose ID was registered")
        XCTAssertNil(fake.home.problem)
        _ = try await fake.dial()
        XCTAssertEqual(fake.events.suffix(1), ["open https://a.invalid/"], "registered and bound already")
    }

    /// Two dials at once register and bind once.
    func testDialsAtOnceRegisterOnce() async throws {
        let fake = FakeRelayHome()
        fake.answers = [.success([IrohRelay(url: "https://a.invalid/")])]
        async let one = fake.dial()
        async let two = fake.dial()
        _ = try await (one, two)
        XCTAssertEqual(fake.events.filter { $0.hasPrefix("register") || $0.hasPrefix("bind") }, ["register abab", "bind https://a.invalid/"])
    }

    /// While it's bound it's registered again every 6 h, and 5 min after one that failed; a dial more than 6 h
    /// after the last registers again before it opens.
    func testItRegistersAgainEverySixHours() async throws {
        let fake = FakeRelayHome()
        let a = [IrohRelay(url: "https://a.invalid/")]
        fake.answers = [.success(a), .success(a), .failure(BoardV1.Failure(status: 503, code: "http_503", message: "Core answered 503.")),
                        .success(a)]
        fake.sleepsLeft = 3
        _ = try await fake.dial()
        try await waitFor({ fake.registered == 4 }, seconds: 5)
        XCTAssertEqual(fake.registered, 4)
        XCTAssertEqual(Array(fake.sleeps.prefix(4)), [.seconds(6 * 3600), .seconds(6 * 3600), .seconds(300), .seconds(6 * 3600)])

        let quiet = FakeRelayHome()                                          // its refresher asleep for good
        quiet.answers = [.success(a), .success(a)]
        _ = try await quiet.dial()
        quiet.offset += .seconds(5 * 3600)
        _ = try await quiet.dial()
        XCTAssertEqual(quiet.registered, 1, "5 h: not yet")
        quiet.offset += .seconds(3600)
        _ = try await quiet.dial()
        XCTAssertEqual(quiet.events.suffix(2), ["register abab", "open https://a.invalid/"], "6 h: again, before it opens")
    }

    /// A new list waits for the next bind: while a stream is open on the endpoint it stays as it was (never
    /// mid-terminal); once none is, the next dial closes it and binds on the new list, with the same key.
    func testANewListWaitsForTheNextBind() async throws {
        let fake = FakeRelayHome()
        fake.answers = [.success([IrohRelay(url: "https://a.invalid/")]),
                        .success([IrohRelay(url: "https://a.invalid/"), IrohRelay(url: "https://b.invalid/")])]
        let first = try await fake.dial()
        fake.offset += .seconds(6 * 3600)
        let second = try await fake.dial()
        XCTAssertEqual(fake.home.relays, ["https://a.invalid/", "https://b.invalid/"], "heard")
        XCTAssertEqual(fake.events.suffix(2), ["register abab", "open https://a.invalid/"], "a terminal's open on it: kept")
        first.isOpen = false
        second.isOpen = false
        _ = try await fake.dial()
        XCTAssertEqual(fake.events.suffix(3), ["close https://a.invalid/", "bind https://a.invalid/,https://b.invalid/",
                                               "open https://a.invalid/,https://b.invalid/"])
        XCTAssertEqual(fake.keys, [fake.key.bytes, fake.key.bytes], "the ID core has")
    }

    /// No relays listed: nothing's bound, and the dial says so in words, as do the few a terminal's line shows.
    func testAnEmptyListMeansNoRelay() async throws {
        let fake = FakeRelayHome()
        fake.answers = [.success([])]
        do {
            _ = try await fake.dial()
            XCTFail("no relay to dial through")
        } catch {
            XCTAssertEqual(LoadFailure(error).message, "This board lists no relays, so a machine is reached only on its own network.")
        }
        XCTAssertEqual(fake.events, ["register abab"])
        XCTAssertEqual(fake.home.problem, "no relays on this board")
    }

    /// Core refusing the registration (a 4xx, its reason in its envelope): nothing's bound or dialed, and the
    /// reason is core's sentence, not the client's error chain. Asked as this device: its token, its workspace.
    func testARefusedRegisterIsShownCleanly() async throws {
        let asked = Locked<[String]>([])
        let v1 = BoardV1(base: URL(string: "https://relays.invalid")!, token: "mb_device", transport: StubTransport { method, path, headers in
            asked.withLock { $0.append("\(method) \(path) \(headers["authorization"] ?? "")") }
            return (403, Data(#"{"error": {"code": "forbidden", "message": "this token isn't a device's: pair the app first"}}"#.utf8))
        })
        let fake = FakeRelayHome()
        fake.home.register = { try await v1.relays(endpoint: $0, in: "ws_1") }
        do {
            _ = try await fake.dial()
            XCTFail("refused")
        } catch {
            XCTAssertEqual(LoadFailure(error).message, "this token isn't a device's: pair the app first")
        }
        XCTAssertEqual(asked.withLock { $0 }, ["POST \(Typed.path("/relays:register")) Bearer mb_device"])
        XCTAssertEqual(fake.events, [], "nothing bound, nothing dialed")
        XCTAssertEqual(fake.home.problem, "no relay: this token isn't a device's: pair the app first")
    }

    /// Core's answer read as the list: URLs and QUIC ports, none for null.
    func testCoresAnswerIsTheList() async throws {
        let v1 = BoardV1(base: URL(string: "https://relays.invalid")!, token: "mb_device", transport: StubTransport { _, _, _ in
            (200, Data(#"{"relays": [{"url": "https://sin1.relay.pointman.network/", "quicPort": 7842}, {"url": "https://x.invalid/"}]}"#.utf8))
        })
        let relays = try await v1.relays(endpoint: String(repeating: "ab", count: 32), in: "ws_1")
        XCTAssertEqual(relays, [IrohRelay(url: "https://sin1.relay.pointman.network/", quicPort: 7842), IrohRelay(url: "https://x.invalid/")])
    }

    // MARK: - resume (docs/dev/terminals.md, "Resume")

    /// Epoch n's key is HKDF-SHA256(terminal key, no salt, "pointman-term-epoch-v1" ‖ n as BE u32), and a
    /// path's attach key comes from the epoch's: the node's vectors (ttydirect, channel 6653 [6739]).
    func testEpochKeys() {
        let base = TermCipher(key: SymmetricKey(data: Data(repeating: 9, count: 32)))
        func hex(_ c: TermCipher) -> String { c.raw.map { String(format: "%02x", $0) }.joined() }
        XCTAssertEqual(hex(base.epoch(0)), hex(base), "epoch 0 is the terminal's key")
        XCTAssertEqual(hex(base.epoch(1)), "09f407ba72fbe37969293c0c5b86af4a6fe4bd12dd75c2245343ddd95c213ec2")
        XCTAssertEqual(hex(base.epoch(2)), "cfb53a099f9afd3cf9c205b41af1310c6638e657f9c435bcaabe1710dc347ff3")
        XCTAssertEqual(TermAttach.key(base.epoch(1).key).withUnsafeBytes { Data($0) }.hex,
                       "edc3022b2bcf5186007ebf991d908a25d3af674bd6daac12104c43e877304005")
    }

    /// Its node goes: the terminal waits, says so, and sends nothing (typing waits). It's claimed under epoch
    /// 1: that epoch's key and counts from 0 both ways, what was typed goes, a frame still in flight under
    /// the last epoch is dropped rather than closing it, and the clock keeps its start.
    func testAwayThenResumed() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        let (session, wire) = try await open(net, addrs: [])
        var shown = Data()
        session.output = { shown.append($0) }
        let node = TermCipher(key: Self.key)
        wire.push(TermFrame.term("term_7", seq: 0, data: try node.seal(Data("a".utf8), seq: 0, direction: 1)))
        try await waitFor { shown == Data("a".utf8) }
        let started = session.openedAt
        session.send(Data("1".utf8))                                       // seq 0 under epoch 0

        wire.push(TermFrame.control("term_7", .init(away: .init())))
        try await waitFor { session.phase == .away }
        XCTAssertEqual(session.phase, .away)
        XCTAssertTrue(session.isOpen)
        XCTAssertTrue(TerminalLiveBanner.line(session, now: Date()).contains("mac-m4 is away"))
        let before = wire.sent.count
        session.send(Data("x".utf8))
        session.resized(cols: 90, rows: 30)
        XCTAssertEqual(wire.sent.count, before, "nothing sent while it's away")

        wire.push(TermFrame.control("term_7", .init(resumed: .init(epoch: 1))))
        try await waitFor { session.isLive }
        XCTAssertEqual(session.epoch, 1)
        XCTAssertEqual(session.openedAt, started, "the same terminal, the same clock")
        let after = Array(wire.sent.dropFirst(before))
        XCTAssertNotNil(after.first?.termCtl?.resize, "the size it has now, which may have changed")
        XCTAssertEqual(after.first?.termCtl?.resize?.cols, 90)
        let typed = try XCTUnwrap(after.first { $0.term != nil })
        XCTAssertEqual(StreamFrames.number(typed.term?.seq), 0, "counts from 0 again")
        XCTAssertEqual(try node.epoch(1).open(typed.term!.data!, seq: 0, direction: TermCipher.fromApp), Data("x".utf8),
                       "sealed under the epoch's key")

        wire.push(TermFrame.term("term_7", seq: 1, data: try node.seal(Data("old".utf8), seq: 1, direction: 1)))
        wire.push(TermFrame.term("term_7", seq: 0, data: try node.epoch(1).seal(Data("b".utf8), seq: 0, direction: 1)))
        try await waitFor { shown == Data("ab".utf8) }
        XCTAssertEqual(shown, Data("ab".utf8), "the last epoch's frame dropped, the new one's taken")
        XCTAssertTrue(session.isOpen)
        XCTAssertEqual(session.handoff()?["epoch"] as? UInt32, 1, "your own terminal app hears which epoch")
        XCTAssertEqual(session.handoff()?["key"] as? String, Self.key.withUnsafeBytes { Data($0) }.base64EncodedString(),
                       "and gets the terminal's key, which each epoch's comes from")
        session.close()
    }

    /// Away before it was open, it's still opening once resumed; the node's output then makes it live.
    func testAwayWhileOpening() async throws {
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "mac-m4", in: nil), cipher: TermCipher(key: Self.key))
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        XCTAssertEqual(session.phase, .opening)
        wire.push(TermFrame.control("term_7", .init(away: .init())))
        try await waitFor { session.phase == .away }
        wire.push(TermFrame.control("term_7", .init(resumed: .init(epoch: 2))))
        try await waitFor { session.phase == .opening }
        XCTAssertEqual(session.phase, .opening)
        wire.push(TermFrame.term("term_7", seq: 0, data: try TermCipher(key: Self.key).epoch(2).seal(Data("$ ".utf8), seq: 0, direction: 1)))
        try await waitFor { session.isLive }
        XCTAssertTrue(session.isLive)
        session.close()
    }

    /// A path from before goes with its epoch: away drops it without sending its unacked again (the node
    /// counts from 0 when it's back), and once resumed the app attaches again with the epoch's attach key.
    func testResumeAttachesAgainUnderTheEpoch() async throws {
        let net = FakeNetwork(key: TermAttach.key(Self.key), terminal: "term_7")
        net.set("192.168.1.20", .attaches())
        let (session, wire) = try await open(net, addrs: ["192.168.1.20"])
        try await waitFor { session.path != .core }
        let first = try XCTUnwrap(net.attached.first)
        session.send(Data("a".utf8))                                       // unacked on the path
        wire.push(TermFrame.control("term_7", .init(away: .init())))
        try await waitFor { session.path == .core }
        XCTAssertTrue(first.closed)
        XCTAssertTrue(wire.sent.filter { $0.term != nil }.isEmpty, "the last epoch's frames aren't sent again")
        net.key = TermAttach.key(TermCipher(key: Self.key).epoch(1).key)
        wire.push(TermFrame.control("term_7", .init(resumed: .init(epoch: 1))))
        try await waitFor { net.attached.count == 2 }
        let second = try XCTUnwrap(net.attached.last)
        try await waitFor { session.path != .core }
        session.send(Data("y".utf8))
        let typed = try XCTUnwrap(second.sent.last { $0["t"] as? String == "term" })
        XCTAssertEqual(DirectLine.seq(typed), 0)
        XCTAssertEqual(try TermCipher(key: Self.key).epoch(1).open(typed["data"] as! String, seq: 0, direction: TermCipher.fromApp), Data("y".utf8))
        session.close()
    }

    // MARK: - helpers

    private func open(_ net: FakeNetwork, addrs: [String]) async throws -> (TerminalSession, FakeStream) {
        let wire = FakeStream()
        let session = TerminalSession(.shell(on: "mac-m4", in: nil), cipher: TermCipher(key: Self.key), dial: net.dial)
        session.resized(cols: 80, rows: 24)
        await session.start(socket: { wire }, open: { _ in "term_7" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        let direct: Components.Schemas.DirectPath? = !addrs.isEmpty || net.has("127.0.0.1") ? .init(addrs: addrs, port: 7744) : nil
        wire.push(TermFrame.control("term_7", .init(opened: .init(cols: 80, direct: direct, rows: 24))))
        try await waitFor { session.isLive }
        return (session, wire)
    }

    private func waitFor(_ done: @MainActor () -> Bool, seconds: Double = 2) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }

    // MB-788: a harness dials 127.0.0.1 and core only; the shipped app is unchanged.
    func testOnlyTheSignedPointmanAppReachesBeyondThisMac() {
        let team = "ABCDE12345"
        XCTAssertTrue(DirectNetwork.usesTheNetwork(bundle: PairedBoard.macApp, underTests: false, team: team), "Pointman")
        XCTAssertTrue(DirectNetwork.usesTheNetwork(bundle: PairedBoard.macDev, underTests: false, team: team), "its Debug build")
        XCTAssertFalse(DirectNetwork.usesTheNetwork(bundle: PairedBoard.macApp, underTests: true, team: team), "tests, any id")
        XCTAssertFalse(DirectNetwork.usesTheNetwork(bundle: PairedBoard.macApp, underTests: false, team: nil), "ad hoc")
        XCTAssertFalse(DirectNetwork.usesTheNetwork(bundle: PairedBoard.macApp, underTests: false, team: ""), "ad hoc")
        XCTAssertFalse(DirectNetwork.usesTheNetwork(bundle: "ai.aurelio.keyssmoke.app.56ddbb2c", underTests: false, team: team), "keys-smoke")
        XCTAssertFalse(DirectNetwork.usesTheNetwork(bundle: "ai.aurelio.renderbench.app.1234", underTests: false, team: team), "the bench")
        XCTAssertFalse(DirectNetwork.usesTheNetwork(bundle: nil, underTests: false, team: team))
        #if os(macOS)
        XCTAssertFalse(DirectNetwork.reachesBeyondThisMac, "this test host")
        #endif
    }

    func testAHarnessDialsLoopbackAddressesOnly() {
        XCTAssertTrue(DirectInfo.isLoopback("127.0.0.1"))
        XCTAssertTrue(DirectInfo.isLoopback("[::1]"))
        XCTAssertFalse(DirectInfo.isLoopback("192.168.1.20"))
        XCTAssertFalse(DirectInfo.isLoopback("fd7a::1"))
    }

    #if os(macOS)
    func testATestBuildListsNoLanPlaceUnlessATestSaysSo() {
        TermAttach.network = { DirectNetwork.reachesBeyondThisMac }
        XCTAssertFalse(TermAttach.network(), "fails closed under tests")
        TermAttach.network = { true }
    }
    #endif

    func testRaceWithoutTheNetworkTriesNeitherALanAddressNorIroh() async {
        let dialed = NSLock()
        nonisolated(unsafe) var hosts: [String] = []
        let info = DirectInfo(port: 7744, addrs: ["192.168.1.20", "fd7a::1"], iroh: "ab", relay: nil)
        let won = await TermAttach.race(info, id: "term_1", key: TermAttach.key(Self.key), mine: [], dial: { url in
            dialed.withLock { hosts.append(url.host ?? "") }
            return FakePath(host: url.host ?? "", node: .refuses, key: Self.key, terminal: "term_1")
        }, iroh: { _, _ in
            dialed.withLock { hosts.append("iroh") }
            throw TerminalProblem("no")
        }, network: false)
        XCTAssertNil(won)
        XCTAssertEqual(dialed.withLock { hosts }, [], "nothing dialed beyond this Mac")
    }

}

private extension Data {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
}

/// IrohPaths' home with stand-ins: what core answers each registration with, in turn (none left: no relays),
/// everything that happened in order, a clock the test moves, and sleeps that move it (the next past
/// `sleepsLeft` waits for good). Its key's ID is "abab…".
@MainActor
final class FakeRelayHome {
    final class Bound {
        let relays: [String]
        init(_ relays: [String]) { self.relays = relays }
    }

    final class User: IrohUser {
        var isOpen = true
    }

    let key = (bytes: Data(repeating: 7, count: 32), id: String(repeating: "ab", count: 32))
    var answers: [Result<[IrohRelay], Error>] = []
    var events: [String] = []
    var keys: [Data] = []
    var registered = 0
    var offset = Duration.zero
    var sleeps: [Duration] = []
    var sleepsLeft = 0
    private let start = ContinuousClock.now

    lazy var home: IrohHome<Bound> = {
        let home = IrohHome<Bound>(bind: { key, relays in await self.bind(key, relays) }, close: { await self.close($0) },
                                   newKey: { self.key }, now: { self.start + self.offset }, sleep: { try await self.sleep($0) })
        home.register = { try await self.register($0) }
        return home
    }()

    func dial() async throws -> User {
        try await home.dial { bound in
            events.append("open \(bound.relays.joined(separator: ","))")
            return User()
        }
    }

    private func register(_ id: String) async throws -> [IrohRelay] {
        events.append("register \(id.prefix(4))")
        registered += 1
        return answers.isEmpty ? [] : try answers.removeFirst().get()
    }

    private func bind(_ key: Data, _ relays: [String]) -> Bound {
        events.append("bind \(relays.joined(separator: ","))")
        keys.append(key)
        return Bound(relays)
    }

    private func close(_ bound: Bound) {
        events.append("close \(bound.relays.joined(separator: ","))")
    }

    private func sleep(_ wait: Duration) async throws {
        sleeps.append(wait)
        guard sleepsLeft > 0 else { return try await Task.sleep(for: .seconds(3600)) }
        sleepsLeft -= 1
        offset += wait
    }
}

/// The places a test's node can be reached, by address: each dial makes a FakePath playing that
/// address's listener. An address with none refuses at once, as a port nothing listens on does.
final class FakeNetwork: @unchecked Sendable {
    private let lock = NSLock()
    private var nodes: [String: FakePath.Node] = [:]
    private var paths: [FakePath] = []
    private var _key: SymmetricKey
    let terminal: String

    init(key: SymmetricKey, terminal: String) {
        _key = key
        self.terminal = terminal
    }

    /// the attach key its listeners check (a resume's epoch changes it)
    var key: SymmetricKey {
        get { lock.withLock { _key } }
        set { lock.withLock { _key = newValue } }
    }

    func set(_ host: String, _ node: FakePath.Node) { lock.withLock { nodes[host] = node } }
    func has(_ host: String) -> Bool { lock.withLock { nodes[host] != nil } }
    var dialed: [FakePath] { lock.withLock { paths } }
    var attached: [FakePath] { dialed.filter(\.attached) }

    func dial(_ url: URL) -> TermSocket {
        let host = url.host ?? ""
        let path = FakePath(host: host, node: lock.withLock { nodes[host] } ?? .refuses, key: key, terminal: terminal)
        lock.withLock { paths.append(path) }
        return path
    }

    /// iroh, by node ID: `set("iroh:<id>", …)` says how it answers, after `delay` (a relay takes a moment)
    func iroh(_ node: String, _ relay: String?, delay: Duration = .zero) async throws -> TermSocket {
        if delay > .zero { try await Task.sleep(for: delay) }
        let path = FakeIrohPath(host: "iroh:" + node, node: lock.withLock { nodes["iroh:" + node] } ?? .refuses,
                                key: key, terminal: terminal)
        path.relay = relay
        lock.withLock { paths.append(path) }
        return path
    }
}

/// An iroh stream as a test plays it: relayed until it says it punched through.
final class FakeIrohPath: FakePath, RelayAware, @unchecked Sendable {
    private let flag = NSLock()
    private var _relayed = true
    var relay: String?
    var relayed: Bool {
        get { flag.withLock { _relayed } }
        set { flag.withLock { _relayed = newValue } }
    }
}

/// The app's end of one connection to a fake listener: the node's half of the attach as the doc has
/// it, then frames both ways (`push` is the node sending, `sent` what the app sent).
class FakePath: TermSocket, @unchecked Sendable {
    enum Node {
        case refuses
        case attaches(proof: Bool = true, after: Duration = .zero)
    }

    let host: String
    private let node: Node
    private let key: SymmetricKey
    private let terminal: String
    private let challenge = TermAttach.challenge()
    private let lock = NSLock()
    private var inbox: [[String: Any]] = []
    private var waiting: CheckedContinuation<[String: Any], Error>?
    private var _sent: [[String: Any]] = []
    private var _closed = false
    private var _attached = false

    init(host: String, node: Node, key: SymmetricKey, terminal: String) {
        self.host = host
        self.node = node
        self.key = key
        self.terminal = terminal
        switch node {
        case .refuses: _closed = true
        case .attaches: inbox = [["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()]]
        }
    }

    var sent: [[String: Any]] { lock.withLock { _sent } }
    var closed: Bool { lock.withLock { _closed } }
    var attached: Bool { lock.withLock { _attached } }

    func send(_ frame: [String: Any]) {
        lock.withLock { _sent.append(frame) }
        guard frame["t"] as? String == "term_attach", case .attaches(let good, let after) = node else { return }
        guard frame["id"] as? String == terminal,
              let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
              TermAttach.verify(proof, "app", challenge: challenge, id: terminal, key: key),
              let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
        else { close(); return }
        let mine = good ? TermAttach.proof("node", challenge: theirs, id: terminal, key: key) : Data(repeating: 7, count: 32)
        let reply: [String: Any] = ["t": "term_attached", "id": terminal, "proof": mine.base64EncodedString()]
        Task {
            if after > .zero { try? await Task.sleep(for: after) }
            lock.withLock { if !_closed { _attached = good } }
            push(reply)
        }
    }

    func push(_ frame: [String: Any]) {
        lock.lock()
        guard !_closed else { lock.unlock(); return }
        if let waiting {
            self.waiting = nil
            lock.unlock()
            waiting.resume(returning: frame)
        } else {
            inbox.append(frame)
            lock.unlock()
        }
    }

    func receive() async throws -> [String: Any] {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<[String: Any], Error>) in
            lock.lock()
            if !inbox.isEmpty {
                let frame = inbox.removeFirst()
                lock.unlock()
                cont.resume(returning: frame)
            } else if _closed {
                lock.unlock()
                cont.resume(throwing: URLError(.networkConnectionLost))
            } else {
                waiting = cont
                lock.unlock()
            }
        }
    }

    func close() {
        lock.lock()
        _closed = true
        let waiting = waiting
        self.waiting = nil
        lock.unlock()
        waiting?.resume(throwing: URLError(.networkConnectionLost))
    }

    /// the path goes under the app (Wi-Fi, the node's restart)
    func drop() { close() }
}

/// A WebSocket listener on 127.0.0.1 playing the node's: hello, the attach, then a term_ack for each frame.
final class LoopbackNode: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "loopback-node")
    private let key: SymmetricKey
    private let terminal: String

    /// pongs: false for a node that goes silent
    init(key: SymmetricKey, terminal: String, pongs: Bool = true) throws {
        self.key = key
        self.terminal = terminal
        let parameters = NWParameters.tcp
        let websocket = NWProtocolWebSocket.Options()
        websocket.autoReplyPing = pongs
        parameters.defaultProtocolStack.applicationProtocols.insert(websocket, at: 0)
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in self?.take(connection) }
    }

    func ready() async throws -> UInt16 {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<UInt16, Error>) in
            listener.stateUpdateHandler = { [listener] state in       // once: it's let go after either
                switch state {
                case .ready: listener.stateUpdateHandler = nil; cont.resume(returning: listener.port?.rawValue ?? 0)
                case .failed(let error): listener.stateUpdateHandler = nil; cont.resume(throwing: error)
                default: break
                }
            }
            listener.start(queue: queue)
        }
    }

    func stop() { listener.cancel() }

    private func take(_ connection: NWConnection) {
        connection.start(queue: queue)
        let challenge = TermAttach.challenge()
        send(["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()], on: connection)
        read(connection, challenge: challenge, attached: false)
    }

    private func read(_ connection: NWConnection, challenge: Data, attached: Bool) {
        connection.receiveMessage { [weak self] data, context, _, error in
            let meta = context?.protocolMetadata(definition: NWProtocolWebSocket.definition) as? NWProtocolWebSocket.Metadata
            if error == nil, let meta, meta.opcode != .text, meta.opcode != .binary {     // a ping, pong or close
                if meta.opcode != .close { self?.read(connection, challenge: challenge, attached: attached) }
                return
            }
            guard let self, error == nil, let data,
                  let frame = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { connection.cancel(); return }
            if !attached {
                guard frame["t"] as? String == "term_attach", frame["id"] as? String == self.terminal,
                      let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
                      TermAttach.verify(proof, "app", challenge: challenge, id: self.terminal, key: self.key),
                      let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
                else { connection.cancel(); return }
                let mine = TermAttach.proof("node", challenge: theirs, id: self.terminal, key: self.key)
                self.send(["t": "term_attached", "id": self.terminal, "proof": mine.base64EncodedString()], on: connection)
                self.read(connection, challenge: challenge, attached: true)
            } else {
                if frame["t"] as? String == "term", let seq = DirectLine.seq(frame) {
                    self.send(["t": "term_ack", "id": self.terminal, "seq": seq], on: connection)
                }
                self.read(connection, challenge: challenge, attached: true)
            }
        }
    }

    private func send(_ frame: [String: Any], on connection: NWConnection) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        let message = NWProtocolWebSocket.Metadata(opcode: .text)
        let context = NWConnection.ContentContext(identifier: "frame", metadata: [message])
        connection.send(content: data, contentContext: context, isComplete: true, completion: .idempotent)
    }
}

/// A WebSocket listener on 127.0.0.1 playing core's stream: `welcome` (keeping shells) to the app's hello,
/// then nothing; `pongs: false` for a link that has died without a word.
final class LoopbackCore: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "loopback-core")
    /// what a core that can't take this app's hello says, in the stream's shape from before the switch, then it closes
    /// with 4400; nil welcomes it
    private let refusal: String?

    init(pongs: Bool, refusal: String? = nil) throws {
        self.refusal = refusal
        let parameters = NWParameters.tcp
        let websocket = NWProtocolWebSocket.Options()
        websocket.autoReplyPing = pongs
        parameters.defaultProtocolStack.applicationProtocols.insert(websocket, at: 0)
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in self?.take(connection) }
    }

    func ready() async throws -> UInt16 {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<UInt16, Error>) in
            listener.stateUpdateHandler = { [listener] state in
                switch state {
                case .ready: listener.stateUpdateHandler = nil; cont.resume(returning: listener.port?.rawValue ?? 0)
                case .failed(let error): listener.stateUpdateHandler = nil; cont.resume(throwing: error)
                default: break
                }
            }
            listener.start(queue: queue)
        }
    }

    func stop() { listener.cancel() }

    private func take(_ connection: NWConnection) {
        connection.start(queue: queue)
        read(connection)
    }

    private func read(_ connection: NWConnection) {
        connection.receiveMessage { [weak self] data, context, _, error in
            guard let self, error == nil else { return }
            let meta = context?.protocolMetadata(definition: NWProtocolWebSocket.definition) as? NWProtocolWebSocket.Metadata
            if meta?.opcode == .close { return }
            if meta?.opcode == .text, let data, let hello = StreamFrames.frame(data)?.appHello, hello._protocol == 2 {
                if let refusal = self.refusal {
                    self.send(["t": "error", "error": refusal], on: connection)
                    let close = NWProtocolWebSocket.Metadata(opcode: .close)
                    close.closeCode = .privateCode(4400)
                    connection.send(content: nil, contentContext: .init(identifier: "close", metadata: [close]), isComplete: true,
                                    completion: .idempotent)
                    return
                }
                self.send(["appWelcome": ["protocol": 2, "app": hello.app ?? "", "keepsShells": true]], on: connection)
            }
            self.read(connection)
        }
    }

    private func send(_ frame: [String: Any], on connection: NWConnection) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        let message = NWProtocolWebSocket.Metadata(opcode: .text)
        let context = NWConnection.ContentContext(identifier: "frame", metadata: [message])
        connection.send(content: data, contentContext: context, isComplete: true, completion: .idempotent)
    }
}
