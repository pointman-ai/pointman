import CryptoKit
import ImageIO
import Network
import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Video panes (Panes/PaneVideo.swift; docs/dev/video.md; #extensions "Cam", channel 11576): a frame on the
/// wire and the attach as the node has them (vidnode's known answers, node/src/video.rs on vidnode/video,
/// from Python's cryptography), the key sealed as a terminal's with kind `video`, the signed open, and a
/// feed against fake paths and a real WebSocket on 127.0.0.1: the newest frame wins, hints, no path, a
/// forged frame, iroh's pings. Nothing here reaches the board, the Keychain or ~/.config.
@MainActor
final class VideoPaneTests: XCTestCase {
    static let key = SymmetricKey(data: Data(0..<32))

    override func setUp() {
        super.setUp()
        TermAttach.network = { true }                                   // fakes dial; a test build lists no LAN otherwise
    }

    override func tearDown() {
        TermAttach.network = { DirectNetwork.reachesBeyondThisMac }
        VideoFeed.noPathAfter = .seconds(10)
        VideoFeed.pingEvery = 5
        VideoFeed.silence = 15
        VideoFeed.hintSettle = .milliseconds(400)
        VideoFeed.ownAddresses = LocalAddresses.mine
        super.tearDown()
    }

    // MARK: - as the node has them

    /// nonce (BE u32 1 ‖ BE u64 seq) ‖ ciphertext ‖ tag, sealing captured_ms, seq, width, height and the JPEG
    func testAFrameOnTheWireIsTheNodes() throws {
        let frame = VideoFrame.Opened(capturedMs: 1_760_576_400_123, seq: 7, width: 1280, height: 720, jpeg: Data([0xff, 0xd8, 0xff, 0xd9]))
        let wire = try VideoFrame.seal(frame, key: Self.key)
        XCTAssertEqual(wire.hex, "000000010000000000000007ebfcddef10ccd315b795d6653f48fd5617973d7c440d760e9a89ce6b9ee3bbaa0e0f168d40124bfe",
                       "vidnode's known answer")
        XCTAssertEqual(VideoFrame.seq(wire), 7, "read from the nonce, before any crypto")
        XCTAssertEqual(try VideoFrame.open(wire, key: Self.key), frame)

        var fromApp = wire
        fromApp[3] = 0
        XCTAssertNil(VideoFrame.seq(fromApp), "only the node's direction")
        XCTAssertThrowsError(try VideoFrame.open(fromApp, key: Self.key))
        var tampered = wire
        tampered[tampered.count - 1] ^= 1
        XCTAssertThrowsError(try VideoFrame.open(tampered, key: Self.key), "a tag that doesn't check")
        var moved = wire
        moved[11] = 9
        XCTAssertThrowsError(try VideoFrame.open(moved, key: Self.key), "a seq changed in the clear doesn't open")
        XCTAssertThrowsError(try VideoFrame.open(wire, key: SymmetricKey(size: .bits256)), "another pane's key")

        // the inner seq has to be the nonce's: sealed under seq 8's nonce, saying 7 inside
        let inner = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: wire), using: Self.key)
        let lying = try ChaChaPoly.seal(inner, using: Self.key, nonce: try TermCipher.nonce(direction: 1, seq: 8)).combined
        XCTAssertEqual(VideoFrame.seq(lying), 8)
        XCTAssertThrowsError(try VideoFrame.open(lying, key: Self.key), "inner seq 7 under nonce 8")

        XCTAssertNil(VideoFrame.seq(Data([0, 0, 0, 1] + [UInt8](repeating: 0, count: 40))), "too short for a header and a tag")
        XCTAssertNil(VideoFrame.seq(Data([0, 0, 0, 1]) + Data(count: VideoFrame.most)), "past 4 MiB on the wire")
    }

    /// HKDF-SHA256(key, no salt, "pointman-video-attach-v1"), then the terminals' proofs with the pane's id
    func testTheAttachIsAVideoPanesOwn() {
        let attach = TermAttach.key(Self.key, .video)
        XCTAssertEqual(attach.withUnsafeBytes { Data($0) }.hex, "b46a5827981dd50a2d78a7106f7817700b6ed3b0404b0e33f751779ca3bb2662")
        XCTAssertNotEqual(attach, TermAttach.key(Self.key), "a terminal's is another")
        XCTAssertEqual(TermAttach.proof("app", challenge: Data(16..<32), id: "pane_31", key: attach).base64EncodedString(),
                       "9fBCl7AeN4bh4ukPztTMp8v3lzPqKrSQ8CeG4SoKk90=")
        XCTAssertEqual(TermAttach.proof("node", challenge: Data(32..<48), id: "pane_31", key: attach).base64EncodedString(),
                       "YoDhlcc086VOrJmvIaqzrLJpZdoMfC1HT5Dzq/15pGA=")
        let info = DirectInfo(port: 7744, addrs: ["192.168.1.20", "fd7a::1"])
        XCTAssertEqual(info.lan(.video).map(\.absoluteString), ["ws://192.168.1.20:7744/video", "ws://[fd7a::1]:7744/video"])
        XCTAssertEqual(info.lan.map(\.absoluteString), ["ws://192.168.1.20:7744/term", "ws://[fd7a::1]:7744/term"], "terminals' unchanged")
        #if os(macOS)
        XCTAssertEqual(info.loopback(mine: ["fd7a::1"], .video)?.absoluteString, "ws://127.0.0.1:7744/video")
        #endif
        XCTAssertEqual(DirectKind.video.alpn, Data("pointman/video/1".utf8))
        XCTAssertEqual(IrohPaths.alpn, Data("pointman/term/1".utf8))
    }

    /// Sealed exactly as a terminal's key, kind `video` (channel 11576 [11655]): the node's
    /// `unseal_terminal_key(sealed, key, machine, "video")` opens it, and nothing else does.
    func testTheKeyIsSealedAsATerminalsWithKindVideo() throws {
        let sealed = try TermCipher(key: Self.key).sealed(to: TerminalTests.pub, machine: "mac-m4", kind: "video")
        XCTAssertEqual(Data(base64Encoded: sealed)?.count, 92)
        XCTAssertEqual(try TerminalTests.unsealTerminalKey(sealed, machine: "mac-m4", kind: "video"), Data(0..<32))
        XCTAssertThrowsError(try TerminalTests.unsealTerminalKey(sealed, machine: "mac-m4", kind: "shell"), "never a terminal's")
        XCTAssertThrowsError(try TerminalTests.unsealTerminalKey(sealed, machine: "nixos", kind: "video"), "another machine's")
        XCTAssertThrowsError(try TerminalTests.unseal(sealed, info: "messageboard secret v1", context: "0"), "never in the vault's domain")
    }

    /// The §3 envelope's payload: sorted keys, no spaces, `target` as the object sent
    func testTheOpenIsSigned() throws {
        let sealed = Data(repeating: 1, count: 92).base64EncodedString()
        let payload = try TerminalSigning.paneOpenPayload(ext: "cam", open: "live", target: ["device": "0"], machine: "mac-m4",
                                                          ws: "ws_1", sealedKey: sealed, openID: "AAECAwQFBgcICQoLDA0ODxAR",
                                                          now: Date(timeIntervalSince1970: 1_791_800_000),
                                                          nonce: "000102030405060708090a0b0c0d0e0f")
        XCTAssertEqual(payload, #"{"extension":"cam","machine":"mac-m4","nonce":"000102030405060708090a0b0c0d0e0f","op":"pane.open","open":"live","open_id":"AAECAwQFBgcICQoLDA0ODxAR","sealed_key_sha256":"8681f4a931cc91f7bd66ac8ae2ae8b228782c22a0740bf45890e681f8bb0cef2","target":{"device":"0"},"ts":1791800000,"ws":"ws_1"}"#)
        let none = try TerminalSigning.paneOpenPayload(ext: "cam", open: "live", target: [:], machine: "mac-m4", ws: "ws_1",
                                                       sealedKey: sealed, openID: "x", now: Date(timeIntervalSince1970: 0), nonce: "n")
        XCTAssertTrue(none.contains(#""target":{}"#), "no target: {}")
    }

    /// The list says which panes are video, and which machines run each extension
    func testTheListSaysWhichPanesAreVideo() throws {
        let json = #"""
        {"extensions": [
          {"id": "cam", "name": "Cam", "version": "0.1.0", "panes": [{"id": "live", "title": "Camera", "format": "FORMAT_VIDEO", "opens": ["OPENS_MENU", "OPENS_COMMAND"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"id": "node_2"}, "machine": {"name": "nixos"}, "via": "VIA_STREAM", "state": "running"}, {"node": {"id": "node_1"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}, {"node": {"id": "node_3"}, "machine": {"name": "studio"}, "via": "VIA_STREAM", "state": "off"}]},
          {"id": "rota", "name": "Rota", "version": "0.10.0", "panes": [{"id": "board", "title": "Rota board", "format": "FORMAT_BLOCKS", "opens": ["OPENS_MENU"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"id": "node_1"}, "via": "VIA_STREAM", "state": "running"}]}]}
        """#
        let list = try Typed.extensions(json)
        let before = (ExtensionPanes.onLink, ExtensionPanes.menu, ExtensionPanes.formats, ExtensionPanes.running)
        defer { (ExtensionPanes.onLink, ExtensionPanes.menu, ExtensionPanes.formats, ExtensionPanes.running) = before }
        ExtensionPanes.learn(from: list)
        XCTAssertEqual(ExtensionPanes.format("cam", "live"), .video)
        XCTAssertEqual(ExtensionPanes.format("rota", "board"), .blocks)
        XCTAssertNil(ExtensionPanes.format("cam", "other"))
        XCTAssertEqual(ExtensionPanes.running["cam"], ["mac-m4", "nixos"], "running ones only")
        XCTAssertEqual(ExtensionPanes.machine(for: "cam"), "mac-m4")
        XCTAssertEqual(ExtensionPanes.menu.map(\.id), ExtensionPanes.core.map(\.id) + ["cam/live", "rota/board"], "a running node with no machine named still lists")
    }

    // MARK: - opening one

    /// Screen as James's iPad had it (channel 11576 [12421]): kept here as not video, so it went plain and core
    /// refused it. The list learned again says video, so it opens as video, and from then on at once.
    func testAStaleFormatOpensAsVideoWhenThePlainOpenFails() async throws {
        let restore = Self.keepPanes()
        defer { restore() }
        ExtensionPanes.formats = ["screen/live": "blocks"]
        let r = PaneRequest(ext: "screen", open: "live", target: .object([:]))
        var asked: [String] = []
        func open() async throws -> PaneOpened {
            try await AppModel.openPane(r, list: {
                asked.append("list")
                return try Self.screen(format: "video")
            }, plain: {
                asked.append("plain")
                throw APIError.http(422, "machine: a video pane's key is sealed to one machine: name it")
            }, video: {
                asked.append("video")
                return PaneOpened(id: "pane_451", extension: "screen", open: "live", machine: "mac-m4", format: .video)
            })
        }
        let opened = try await open()
        XCTAssertEqual(opened.id, "pane_451")
        XCTAssertEqual(asked, ["plain", "list", "video"])
        XCTAssertEqual(ExtensionPanes.format("screen", "live"), .video, "learned for next time")
        asked = []
        _ = try await open()
        XCTAssertEqual(asked, ["video"])
    }

    /// A format the app doesn't know and can't learn says why, rather than going plain
    func testAFormatThatCantBeLearnedSaysWhy() async throws {
        let restore = Self.keepPanes()
        defer { restore() }
        ExtensionPanes.formats = [:]
        var asked: [String] = []
        do {
            _ = try await AppModel.openPane(PaneRequest(ext: "screen", open: "live", target: .object([:])), list: {
                asked.append("list")
                throw URLError(.timedOut)
            }, plain: {
                asked.append("plain")
                return PaneOpened(id: "pane_1", extension: "screen")
            }, video: {
                asked.append("video")
                return PaneOpened(id: "pane_2", extension: "screen")
            })
            XCTFail("opened")
        } catch let e as TerminalProblem {
            XCTAssertEqual(e.message, "Couldn't tell whether it's a video pane: The board isn't answering.")
        }
        XCTAssertEqual(asked, ["list"])
    }

    /// A pane that isn't video keeps its own failure: the list learned again once, or not at all when it was just
    /// learned; and so does one whose list doesn't come the second time
    func testAPlainPanesFailureStands() async throws {
        let restore = Self.keepPanes()
        defer { restore() }
        for (kept, listed, expected) in [(true, true, ["plain", "list"]), (true, false, ["plain", "list"]), (false, true, ["list", "plain"])] {
            ExtensionPanes.formats = kept ? ["screen/live": "blocks"] : [:]
            var asked: [String] = []
            do {
                _ = try await AppModel.openPane(PaneRequest(ext: "screen", open: "live", target: .object([:])), list: {
                    asked.append("list")
                    guard listed else { throw URLError(.timedOut) }
                    return try Self.screen(format: "blocks")
                }, plain: {
                    asked.append("plain")
                    throw APIError.http(404, "No node runs screen now.")
                }, video: {
                    asked.append("video")
                    return PaneOpened(id: "pane_2", extension: "screen")
                })
                XCTFail("opened")
            } catch APIError.http(let status, _) {
                XCTAssertEqual(status, 404, "core's own")
            }
            XCTAssertEqual(asked, expected)
        }
    }

    /// screen's extensions list, its live pane in `format`
    private static func screen(format: String) throws -> [BoardV1.Extension] {
        let json = """
        {"extensions": [
          {"id": "screen", "name": "Screen", "version": "0.1.0", "panes": [{"id": "live", "title": "Screen", "format": "FORMAT_\(format.uppercased())", "opens": ["OPENS_MENU"]}], "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"id": "node_1"}, "machine": {"name": "mac-m4"}, "via": "VIA_STREAM", "state": "running"}]}]}
        """
        return try Typed.extensions(json)
    }

    /// What ExtensionPanes holds, and keeps in UserDefaults, put back after a test
    private static func keepPanes() -> () -> Void {
        let before = (ExtensionPanes.onLink, ExtensionPanes.menu, ExtensionPanes.formats, ExtensionPanes.running)
        let keys = ["extensionLinkPanes", "extensionMenuPanes", "extensionPaneFormats", "extensionMachines"]
        let saved = keys.map { UserDefaults.standard.object(forKey: $0) }
        return {
            (ExtensionPanes.onLink, ExtensionPanes.menu, ExtensionPanes.formats, ExtensionPanes.running) = before
            for (key, value) in zip(keys, saved) { UserDefaults.standard.set(value, forKey: key) }
        }
    }

    // MARK: - a pane's session

    func testTheSessionCarriesTheFeed() throws {
        var opened = PaneOpened(id: "pane_31", extension: "cam", open: "live", machine: "mac-m4", state: "opening")
        opened.video = VideoKey(raw: Data(0..<32), machine: "mac-m4")
        let pane = PaneSession(opened, request: PaneRequest(ext: "cam", open: "live", target: .object([:])), link: nil)
        XCTAssertEqual(pane.format, .video)
        let feed = try XCTUnwrap(pane.video)
        XCTAssertEqual(feed.line, "connecting…")
        pane.receive(PaneFrames.opened("pane_31", "video", ["title": "MacBook Pro Camera",
                                                             "video": ["codec": "mjpeg", "width": 1280, "height": 720, "fps": 15]]))
        XCTAssertEqual(pane.title, "MacBook Pro Camera")
        XCTAssertEqual(feed.info, VideoInfo(width: 1280, height: 720, fps: 15))
        XCTAssertEqual(pane.phase, .live)
        pane.receive(PaneFrames.ctl("pane_31", "closed", ["reason": "no_viewer"]))
        XCTAssertTrue(pane.reopens, "shown again, it opens again and keeps looking for a path")

        let plain = PaneSession(PaneOpened(id: "pane_9", extension: "rota", state: "opening", format: .blocks), link: nil)
        XCTAssertNil(plain.video, "only a video pane this app opened has a feed")
    }

    // MARK: - the feed

    func testItAttachesAndDrawsOnlyTheNewest() async throws {
        VideoFeed.ownAddresses = { [] }                                // another machine: no 127.0.0.1
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("192.168.1.20", .attaches())
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        XCTAssertEqual(feed.path, .home)
        XCTAssertEqual(net.dialed.map(\.url), ["ws://192.168.1.20:7744/video"])
        let link = try XCTUnwrap(net.attached.first)
        XCTAssertEqual(link.sent.first?["t"] as? String, "video_attach")

        link.push(try Self.wire(seq: 0, width: 32))
        try await waitFor { feed.shown?.seq == 0 }
        XCTAssertEqual(feed.image?.width, 32)
        link.push(try Self.wire(seq: 3, width: 48))
        link.push(try Self.wire(seq: 2, width: 16))                     // older: dropped unopened
        link.push(try Self.wire(seq: 3, width: 16))                     // a copy
        try await waitFor { feed.shown?.seq == 3 }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(feed.shown?.seq, 3, "an older frame never draws over a newer")
        XCTAssertEqual(feed.image?.width, 48)
        try await waitFor(seconds: 2.5) { feed.rate.age != nil }
        XCTAssertTrue(feed.line.hasPrefix("direct · "), feed.line)
        XCTAssertTrue(feed.line.contains(" fps"), feed.line)

        feed.stop()
        XCTAssertTrue(link.closed, "the pane closed: its path goes")
    }

    func testHintsGoOnThePath() async throws {
        VideoFeed.ownAddresses = { [] }
        VideoFeed.hintSettle = .milliseconds(50)
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("192.168.1.20", .attaches())
        let feed = feed(net)
        feed.want(width: 2400, visible: true)                         // before any path: kept for it
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        let link = try XCTUnwrap(net.attached.first)
        var hints: [[String: Any]] { link.sent.filter { $0["t"] as? String == "video_ctl" } }
        try await waitFor { hints.count == 1 }
        XCTAssertEqual(hints.last?["op"] as? String, "hint")
        XCTAssertEqual(hints.last?["id"] as? String, "pane_31")
        XCTAssertEqual(hints.last?["max_fps"] as? Int, 15, "the extension's own rate")
        XCTAssertEqual(hints.last?["max_width"] as? Int, 1280, "no wider than it sends")

        feed.want(width: 700, visible: true)
        feed.want(width: 640, visible: true)                          // a drag: only where it settles
        try await waitFor { hints.count == 2 }
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(hints.count, 2)
        XCTAssertEqual(hints.last?["max_width"] as? Int, 640)

        feed.want(width: 640, visible: false)                         // out of sight: at once
        XCTAssertEqual(hints.count, 3)
        XCTAssertEqual(hints.last?["max_fps"] as? Int, 0, "paused")
        feed.want(width: 640, visible: false)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(hints.count, 3, "nothing new: nothing sent")
        XCTAssertEqual(net.core, 0, "never through core")
        feed.stop()
    }

    func testNoDirectPathSaysSoAndKeepsTrying() async throws {
        VideoFeed.ownAddresses = { [] }
        VideoFeed.noPathAfter = .milliseconds(200)
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("192.168.1.20", .refuses)
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.noPath }
        XCTAssertEqual(feed.line, "No direct path to mac-m4")
        net.set("192.168.1.20", .attaches())
        try await waitFor(seconds: 6) { feed.path != nil }               // tried again after 1, 2, 4 s
        XCTAssertFalse(feed.noPath)
        XCTAssertGreaterThan(net.dialed.count, 1)
        feed.stop()
    }

    /// iroh up later (`pane_ctl direct`): tried at once, not after the wait between tries
    func testALaterDirectIsTriedAtOnce() async throws {
        VideoFeed.ownAddresses = { [] }
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        let feed = feed(net)
        feed.opened(Self.opened(["video": ["codec": "mjpeg", "width": 640, "height": 360, "fps": 10]]))     // no `direct` yet
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertNil(feed.path)
        net.set("iroh:n1", .attaches())
        feed.reachable(Self.direct(["direct": ["iroh": "n1", "relay": "https://relay.example/"]]))
        try await waitFor { feed.path != nil }
        XCTAssertEqual(feed.path, .relayed)
        XCTAssertTrue(feed.line.hasPrefix("via relay · "), feed.line)
        feed.reachable(Self.direct(["on": true]))                                                    // only `on`: nothing changes
        XCTAssertEqual(net.dialed.count, 1)
        feed.stop()
    }

    /// What doesn't open (forged on the way) drops that path, not the pane, and its seq isn't taken
    func testAFrameThatDoesntOpenDropsOnlyThePath() async throws {
        VideoFeed.ownAddresses = { [] }
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("192.168.1.20", .attaches())
        let feed = feed(net)
        feed.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        let first = try XCTUnwrap(net.attached.first)
        var forged = try Self.wire(seq: 900)
        forged[forged.count - 3] ^= 0x40
        first.push(forged)
        try await waitFor { first.closed }
        XCTAssertNil(feed.path)
        try await waitFor(seconds: 3) { net.attached.count == 2 }      // attached again
        let second = net.attached[1]
        second.push(try Self.wire(seq: 1))
        try await waitFor { feed.shown?.seq == 1 }
        XCTAssertEqual(feed.shown?.seq, 1, "the forged 900 wasn't taken as the last")
        feed.stop()
    }

    /// iroh doesn't ping itself: the app sends `{"t": "ping"}`, an empty frame is the answer, and a path
    /// that hears nothing for `silence` goes
    func testIrohPingsAndASilentPathGoes() async throws {
        VideoFeed.ownAddresses = { [] }
        VideoFeed.pingEvery = 0.1
        VideoFeed.silence = 2.5
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("iroh:n1", .attaches())
        let feed = feed(net)
        feed.opened(Self.opened(addrs: [], iroh: "n1"))
        try await waitFor { feed.path != nil }
        let link = try XCTUnwrap(net.attached.first)
        try await waitFor(seconds: 3) { link.sent.contains { $0["t"] as? String == "ping" } }
        for _ in 0..<3 {                                               // answered: it stays
            link.push(Data())
            try await Task.sleep(for: .seconds(1))
        }
        XCTAssertFalse(link.closed, "a pong is heard")
        XCTAssertNil(feed.shown, "and draws nothing")
        try await waitFor(seconds: 5) { link.closed }                  // then silence
        XCTAssertTrue(link.closed, "nothing heard: the path goes")
        feed.stop()
    }

    /// Over a real WebSocket on 127.0.0.1: the node's hello, the attach, then binary frames
    func testOverARealWebSocket() async throws {
        let node = try LoopbackVideoNode(key: Self.key, pane: "pane_31")
        let port = try await node.ready()
        defer { node.stop() }
        VideoFeed.ownAddresses = { [] }
        let feed = VideoFeed(paneID: "pane_31", machine: "mac-m4", key: Self.key)
        feed.opened(Self.opened(["video": ["codec": "mjpeg", "width": 64, "height": 36, "fps": 15],
                                 "direct": ["port": Int(port), "addrs": ["127.0.0.1"]]]))
        try await waitFor(seconds: 5) { feed.path != nil }
        XCTAssertEqual(feed.path, .home)
        node.send(try Self.wire(seq: 4, width: 64))
        try await waitFor(seconds: 3) { feed.shown?.seq == 4 }
        XCTAssertEqual(feed.image?.width, 64)
        feed.want(width: 300, visible: true)
        try await waitFor(seconds: 3) { node.heard.contains { $0["t"] as? String == "video_ctl" } }
        XCTAssertEqual(node.heard.last?["max_width"] as? Int, 64)
        feed.stop()
    }

    #if os(iOS)
    /// On a phone, as PNGs in VIDEO_SHOTS_DIR (TEST_RUNNER_VIDEO_SHOTS_DIR), skipped without it: the test pattern drawn
    /// aspect-fit under its header's line, and "No direct path" when nothing answers.
    func testDrawnOnAPhone() async throws {
        guard let dir = ProcessInfo.processInfo.environment["VIDEO_SHOTS_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("VIDEO_SHOTS_DIR not set")
        }
        VideoFeed.ownAddresses = { [] }
        VideoFeed.noPathAfter = .milliseconds(300)
        let net = FakeVideoNet(key: TermAttach.key(Self.key, .video), pane: "pane_31")
        net.set("192.168.1.20", .attaches())
        let live = feed(net)
        live.opened(Self.opened(addrs: ["192.168.1.20"]))
        try await waitFor { live.path != nil }
        let link = try XCTUnwrap(net.attached.first)
        for seq in 0..<20 {
            link.push(try VideoFrame.seal(VideoFrame.Opened(capturedMs: UInt64(Date().timeIntervalSince1970 * 1000), seq: UInt64(seq),
                                                            width: 1280, height: 720, jpeg: Self.pattern(seq)), key: Self.key))
            try await Task.sleep(for: .milliseconds(66))
        }
        try await waitFor(seconds: 3) { live.rate.fps > 0 }
        try await shoot(live, "ios-video-pane", dir)
        let away = VideoFeed(paneID: "pane_32", machine: "mac-m4", key: Self.key, dial: net.dial, iroh: { try await net.iroh($0, $1) })
        away.opened(Self.opened(addrs: ["10.9.9.9"]))
        try await waitFor { away.noPath }
        try await shoot(away, "ios-video-no-path", dir)
        live.stop()
        away.stop()
    }

    private func shoot(_ feed: VideoFeed, _ name: String, _ dir: URL) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = .dark
        let pane = PaneSession(PaneOpened(id: feed.paneID, extension: "cam", open: "live", machine: "mac-m4", state: "open",
                                          format: .video, title: "Test pattern"), link: nil)
        window.rootViewController = UIHostingController(rootView: VStack(spacing: 0) {
            VStack(spacing: 2) {                                    // a tile's bar: its title, and the subtitle VideoFeed.line gives it
                Text("Test pattern").font(.headline)
                Text(feed.line).font(.caption).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity).padding(.vertical, 8).background(.bar)
            PaneVideoView(pane: pane, feed: feed).frame(height: 320)
            Spacer()
        }.environment(AppModel()))
        window.makeKeyAndVisible()
        try await Task.sleep(for: .seconds(1.2))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        window.isHidden = true
        let url = dir.appendingPathComponent("\(name).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }

    /// colour bars, a moving block and the frame's number, as a JPEG
    static func pattern(_ n: Int) -> Data {
        let size = CGSize(width: 1280, height: 720)
        let image = UIGraphicsImageRenderer(size: size, format: { let f = UIGraphicsImageRendererFormat(); f.scale = 1; return f }()).image { c in
            let bars: [UIColor] = [.init(white: 0.75, alpha: 1), .init(red: 0.75, green: 0.75, blue: 0, alpha: 1),
                                   .init(red: 0, green: 0.75, blue: 0.75, alpha: 1), .init(red: 0, green: 0.75, blue: 0, alpha: 1),
                                   .init(red: 0.75, green: 0, blue: 0.75, alpha: 1), .init(red: 0.75, green: 0, blue: 0, alpha: 1),
                                   .init(red: 0, green: 0, blue: 0.75, alpha: 1)]
            let w = size.width / CGFloat(bars.count)
            for (i, colour) in bars.enumerated() {
                colour.setFill()
                c.fill(CGRect(x: CGFloat(i) * w, y: 0, width: w + 1, height: size.height * 0.75))
            }
            UIColor(white: 0.08, alpha: 1).setFill()
            c.fill(CGRect(x: 0, y: size.height * 0.75, width: size.width, height: size.height * 0.25))
            UIColor.white.setFill()
            c.fill(CGRect(x: CGFloat(n % 20) / 20 * (size.width - 90), y: size.height * 0.8, width: 90, height: 90))
            ("Pointman test pattern · frame \(n)" as NSString).draw(at: CGPoint(x: 50, y: 40), withAttributes: [
                .font: UIFont.monospacedSystemFont(ofSize: 44, weight: .bold), .foregroundColor: UIColor.black])
        }
        return image.jpegData(compressionQuality: 0.8) ?? Data()
    }
    #endif

    // MARK: - helpers

    private func feed(_ net: FakeVideoNet) -> VideoFeed {
        VideoFeed(paneID: "pane_31", machine: "mac-m4", key: Self.key, dial: net.dial, iroh: { try await net.iroh($0, $1) })
    }

    /// the node's `opened` for a video pane: a test pattern, reached on `addrs` (port 7744) or iroh, with `audio` if any
    static func opened(addrs: [String], iroh: String? = nil, audio: [String: Any]? = nil) -> Components.Schemas.PaneCtlFrameOpened {
        var direct: [String: Any] = [:]
        if !addrs.isEmpty { direct = ["port": 7744, "addrs": addrs] }
        if let iroh { direct["iroh"] = iroh; direct["relay"] = "https://relay.example/" }
        var video: [String: Any] = ["codec": "mjpeg", "width": 1280, "height": 720, "fps": 15]
        if let audio { video["audio"] = audio }
        var said: [String: Any] = ["title": "Test pattern", "video": video]
        if !direct.isEmpty { said["direct"] = direct }
        return opened(said)
    }

    /// `opened` in video, saying `json` (stream.proto's PaneCtlFrame.Opened)
    static func opened(_ json: [String: Any]) -> Components.Schemas.PaneCtlFrameOpened {
        PaneFrames.opened("pane_31", "video", json).paneCtl?.opened ?? .init()
    }

    /// `direct`, saying `json`
    static func direct(_ json: [String: Any]) -> Components.Schemas.PaneCtlFrameDirect {
        PaneFrames.ctl("pane_31", "direct", json).paneCtl?.direct ?? .init()
    }

    /// a sealed frame with a real JPEG of that width (16:9)
    static func wire(seq: UInt64, width: Int = 32) throws -> Data {
        let height = max(1, width * 9 / 16)
        return try VideoFrame.seal(VideoFrame.Opened(capturedMs: UInt64(Date().timeIntervalSince1970 * 1000), seq: seq,
                                                     width: width, height: height, jpeg: jpeg(width, height)), key: key)
    }

    static func jpeg(_ width: Int, _ height: Int) -> Data {
        let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        context?.setFillColor(CGColor(red: 0.2, green: 0.6, blue: 0.9, alpha: 1))
        context?.fill(CGRect(x: 0, y: 0, width: width, height: height))
        let out = NSMutableData()
        guard let image = context?.makeImage(),
              let destination = CGImageDestinationCreateWithData(out, "public.jpeg" as CFString, 1, nil) else { return Data() }
        CGImageDestinationAddImage(destination, image, nil)
        CGImageDestinationFinalize(destination)
        return out as Data
    }

    private func waitFor(seconds: Double = 2, _ done: @MainActor () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }
}

private extension Data {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
}

/// The places a test's node can be reached: each dial makes a FakeVideoPath answering as that place does.
final class FakeVideoNet: @unchecked Sendable {
    private let lock = NSLock()
    private var nodes: [String: FakeVideoPath.Node] = [:]
    private var paths: [FakeVideoPath] = []
    let key: SymmetricKey
    let pane: String
    /// frames that went through core (none should)
    var core = 0

    init(key: SymmetricKey, pane: String) {
        self.key = key
        self.pane = pane
    }

    func set(_ host: String, _ node: FakeVideoPath.Node) { lock.withLock { nodes[host] = node } }
    var dialed: [FakeVideoPath] { lock.withLock { paths } }
    var attached: [FakeVideoPath] { dialed.filter(\.attached) }

    func dial(_ url: URL) -> TermSocket {
        let path = FakeVideoPath(url: url.absoluteString, node: lock.withLock { nodes[url.host ?? ""] } ?? .refuses, key: key,
                                 pane: pane, pingsItself: true)
        lock.withLock { paths.append(path) }
        return path
    }

    func iroh(_ node: String, _ relay: String?) async throws -> TermSocket {
        let path = FakeVideoIroh(url: "iroh:" + node, node: lock.withLock { nodes["iroh:" + node] } ?? .refuses, key: key,
                                 pane: pane, pingsItself: false)
        lock.withLock { paths.append(path) }
        return path
    }
}

final class FakeVideoIroh: FakeVideoPath, RelayAware, @unchecked Sendable {
    var relayed: Bool { true }
}

/// The app's end of one connection to a fake node: its half of the attach, then frames pushed to the app.
class FakeVideoPath: FrameSocket, @unchecked Sendable {
    enum Node {
        case refuses
        case attaches(proof: Bool = true)
    }

    let url: String
    let pingsItself: Bool
    private let node: Node
    private let key: SymmetricKey
    private let pane: String
    private let challenge = TermAttach.challenge()
    private let lock = NSLock()
    private var lines: [[String: Any]] = []
    private var frames: [Data] = []
    private var waitingLine: CheckedContinuation<[String: Any], Error>?
    private var waitingFrame: CheckedContinuation<Data, Error>?
    private var _sent: [[String: Any]] = []
    private var _closed = false
    private var _attached = false

    init(url: String, node: Node, key: SymmetricKey, pane: String, pingsItself: Bool) {
        self.url = url
        self.node = node
        self.key = key
        self.pane = pane
        self.pingsItself = pingsItself
        switch node {
        case .refuses: _closed = true
        case .attaches: lines = [["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()]]
        }
    }

    var sent: [[String: Any]] { lock.withLock { _sent } }
    var closed: Bool { lock.withLock { _closed } }
    var attached: Bool { lock.withLock { _attached } }

    func send(_ frame: [String: Any]) {
        lock.withLock { _sent.append(frame) }
        guard frame["t"] as? String == "video_attach", case .attaches(let good) = node else { return }
        guard frame["id"] as? String == pane,
              let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
              TermAttach.verify(proof, "app", challenge: challenge, id: pane, key: key),
              let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
        else { close(); return }
        let mine = good ? TermAttach.proof("node", challenge: theirs, id: pane, key: key) : Data(repeating: 7, count: 32)
        lock.withLock { if !_closed { _attached = good } }
        pushLine(["t": "video_attached", "id": pane, "proof": mine.base64EncodedString()])
    }

    private func pushLine(_ line: [String: Any]) {
        lock.lock()
        if let waiting = waitingLine {
            waitingLine = nil
            lock.unlock()
            waiting.resume(returning: line)
        } else {
            lines.append(line)
            lock.unlock()
        }
    }

    /// the node sends a frame (an empty one is iroh's pong)
    func push(_ frame: Data) {
        lock.lock()
        guard !_closed else { lock.unlock(); return }
        if let waiting = waitingFrame {
            waitingFrame = nil
            lock.unlock()
            waiting.resume(returning: frame)
        } else {
            frames.append(frame)
            lock.unlock()
        }
    }

    func receive() async throws -> [String: Any] {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<[String: Any], Error>) in
            lock.lock()
            if !lines.isEmpty {
                let line = lines.removeFirst()
                lock.unlock()
                cont.resume(returning: line)
            } else if _closed {
                lock.unlock()
                cont.resume(throwing: URLError(.networkConnectionLost))
            } else {
                waitingLine = cont
                lock.unlock()
            }
        }
    }

    func receiveFrame() async throws -> Data {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Data, Error>) in
            lock.lock()
            if !frames.isEmpty {
                let frame = frames.removeFirst()
                lock.unlock()
                cont.resume(returning: frame)
            } else if _closed {
                lock.unlock()
                cont.resume(throwing: URLError(.networkConnectionLost))
            } else {
                waitingFrame = cont
                lock.unlock()
            }
        }
    }

    func close() {
        lock.lock()
        _closed = true
        let line = waitingLine, frame = waitingFrame
        waitingLine = nil
        waitingFrame = nil
        lock.unlock()
        line?.resume(throwing: URLError(.networkConnectionLost))
        frame?.resume(throwing: URLError(.networkConnectionLost))
    }
}

/// A WebSocket listener on 127.0.0.1 playing the node's: hello, the video attach, then binary frames
/// (`send`) and what the app said after attaching (`heard`).
final class LoopbackVideoNode: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "loopback-video-node")
    private let attachKey: SymmetricKey
    private let pane: String
    private let lock = NSLock()
    private var connection: NWConnection?
    private var _heard: [[String: Any]] = []

    init(key: SymmetricKey, pane: String) throws {
        attachKey = TermAttach.key(key, .video)
        self.pane = pane
        let parameters = NWParameters.tcp
        let websocket = NWProtocolWebSocket.Options()
        websocket.autoReplyPing = true
        parameters.defaultProtocolStack.applicationProtocols.insert(websocket, at: 0)
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { [weak self] connection in self?.take(connection) }
    }

    var heard: [[String: Any]] { lock.withLock { _heard } }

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

    func stop() {
        listener.cancel()
        lock.withLock { connection }?.cancel()
    }

    /// a frame to the attached app, as one binary message
    func send(_ wire: Data) {
        guard let connection = lock.withLock({ connection }) else { return }
        let context = NWConnection.ContentContext(identifier: "frame", metadata: [NWProtocolWebSocket.Metadata(opcode: .binary)])
        connection.send(content: wire, contentContext: context, isComplete: true, completion: .idempotent)
    }

    private func take(_ connection: NWConnection) {
        connection.start(queue: queue)
        let challenge = TermAttach.challenge()
        text(["t": "hello", "v": 1, "challenge": challenge.base64EncodedString()], on: connection)
        read(connection, challenge: challenge, attached: false)
    }

    private func read(_ connection: NWConnection, challenge: Data, attached: Bool) {
        connection.receiveMessage { [weak self] data, context, _, error in
            let meta = context?.protocolMetadata(definition: NWProtocolWebSocket.definition) as? NWProtocolWebSocket.Metadata
            if error == nil, let meta, meta.opcode != .text, meta.opcode != .binary {
                if meta.opcode != .close { self?.read(connection, challenge: challenge, attached: attached) }
                return
            }
            guard let self, error == nil, let data,
                  let frame = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { connection.cancel(); return }
            if attached {
                self.lock.withLock { self._heard.append(frame) }
            } else {
                guard frame["t"] as? String == "video_attach", frame["id"] as? String == self.pane,
                      let proof = (frame["proof"] as? String).flatMap({ Data(base64Encoded: $0) }),
                      TermAttach.verify(proof, "app", challenge: challenge, id: self.pane, key: self.attachKey),
                      let theirs = (frame["challenge"] as? String).flatMap({ Data(base64Encoded: $0) })
                else { connection.cancel(); return }
                let mine = TermAttach.proof("node", challenge: theirs, id: self.pane, key: self.attachKey)
                self.text(["t": "video_attached", "id": self.pane, "proof": mine.base64EncodedString()], on: connection)
                self.lock.withLock { self.connection = connection }
            }
            self.read(connection, challenge: challenge, attached: true)
        }
    }

    private func text(_ frame: [String: Any], on connection: NWConnection) {
        guard let data = try? JSONSerialization.data(withJSONObject: frame) else { return }
        let context = NWConnection.ContentContext(identifier: "text", metadata: [NWProtocolWebSocket.Metadata(opcode: .text)])
        connection.send(content: data, contentContext: context, isComplete: true, completion: .idempotent)
    }
}
