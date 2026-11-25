import CryptoKit
import ImageIO
import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Shares in a call (Support/CallShares.swift, Panes/PaneCall.swift's directions 6 and 7, Panes/PaneCallStage.swift;
/// docs/dev/call-video.md; VOICE-35): share frames as the page's known answers have them, the `share` event and its
/// replay, a feed's pictures up (newest wins, one on the path at a time, resent until the node says it's on) and down
/// (decoded under their share's number), CallStore's shares against a stand-in core (one of each kind, every way one
/// ends), the JPEG's size, the pill's and the stage's words, and the stage drawn by day and night (CALL_RENDER_DIR).
/// Nothing here touches the camera, the screen, the board, the Keychain or ~/.config.
@MainActor
final class CallShareTests: XCTestCase {
    static let key = SymmetricKey(data: Data(0..<32))
    static let captured: UInt64 = 1_760_576_400_123
    static let tinyJPEG = Data([0xff, 0xd8, 0xff, 0xd9])

    override func setUp() {
        super.setUp()
        CallFeed.makeSound = { _, ends in FakeCallSound(ends) }          // never the microphone
        FakeCallSound.made = []
        TermAttach.network = { true }                                   // fakes dial; a test build lists no LAN otherwise
    }

    override func tearDown() {
        TermAttach.network = { DirectNetwork.reachesBeyondThisMac }
        CallFeed.shareResendEvery = .seconds(1)
        CallFeed.ownAddresses = LocalAddresses.mine
        CallFeed.makeSound = { _, ends in FakeCallSound(ends) }
        super.tearDown()
    }

    // MARK: - the page's known answers

    /// call-video.md, "Known answers": key bytes 0…31, captured_ms 1760576400123, width 2, height 1, the JPEG ffd8ffd9
    func testShareFramesOnTheWireAreThePages() throws {
        let up = try CallFrame.sealShare(.init(capturedMs: Self.captured, seq: 0, no: 1, width: 2, height: 1, jpeg: Self.tinyJPEG),
                                         direction: CallFrame.shareUp, key: Self.key)
        XCTAssertEqual(up.hex, "0000000600000000000000003713e4c9e898a1a96be704fb2125d275e42527b66d121ac67fd8d6c58b9ad6f48f6ba9f69c4aeb6a0b64")
        let down = try CallFrame.sealShare(.init(capturedMs: Self.captured, seq: 3, no: 2, width: 2, height: 1, jpeg: Self.tinyJPEG),
                                           direction: CallFrame.shareDown, key: Self.key)
        XCTAssertEqual(down.hex, "0000000700000000000000031e1f670304210a10fe0481d96b209d0cc61e6b6fa74e9333c0c0270f1a720eccb78be04af3def0a056da")

        XCTAssertEqual(try CallFrame.openShare(down, key: Self.key),
                       CallFrame.Share(capturedMs: Self.captured, seq: 3, no: 2, width: 2, height: 1, jpeg: Self.tinyJPEG))
        XCTAssertEqual(try CallFrame.openShare(up, direction: CallFrame.shareUp, key: Self.key).no, 1)
        XCTAssertEqual(CallFrame.place(down)?.direction, CallFrame.shareDown)
    }

    /// What doesn't open: another direction, share 0, an inner seq that isn't its nonce's, no JPEG; and the sizes: a
    /// share frame up to 256 KiB, every other direction still 128 KiB
    func testShareFramesThatDontOpen() throws {
        let down = try CallFrame.sealShare(.init(capturedMs: 1, seq: 5, no: 2, width: 2, height: 1, jpeg: Self.tinyJPEG),
                                           direction: CallFrame.shareDown, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openShare(down, direction: CallFrame.shareUp, key: Self.key), "not the direction asked for")
        let zero = try CallFrame.sealShare(.init(capturedMs: 1, seq: 0, no: 0, width: 2, height: 1, jpeg: Self.tinyJPEG),
                                           direction: CallFrame.shareDown, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openShare(zero, key: Self.key), "share 0 is nobody's")
        let inner = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: down), using: Self.key)
        let lying = try CallFrame.seal(inner, direction: CallFrame.shareDown, seq: 6, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openShare(lying, key: Self.key), "inner seq 5 under nonce 6")
        let png = try CallFrame.sealShare(.init(capturedMs: 1, seq: 0, no: 1, width: 2, height: 1, jpeg: Data([0x89, 0x50, 0x4e, 0x47])),
                                          direction: CallFrame.shareDown, key: Self.key)
        XCTAssertThrowsError(try CallFrame.openShare(png, key: Self.key), "not a JPEG")

        func wire(_ direction: UInt32, _ count: Int) -> Data {
            var d = Data(count: count)
            d[3] = UInt8(direction)
            return d
        }
        XCTAssertNotNil(CallFrame.place(wire(7, CallFrame.mostShare)), "a share frame of 256 KiB")
        XCTAssertNotNil(CallFrame.place(wire(6, CallFrame.mostShare)))
        XCTAssertNil(CallFrame.place(wire(7, CallFrame.mostShare + 1)), "over 256 KiB")
        XCTAssertNil(CallFrame.place(wire(2, CallFrame.most + 1)), "sound stays at 128 KiB")
        XCTAssertNil(CallFrame.place(wire(4, CallFrame.most + 1)), "events too")
        XCTAssertEqual(CallFrame.mostJPEG, 262_094, "256 KiB less the nonce, the header and the tag")
    }

    // MARK: - the share event

    func testTheShareEventPutsSharesOnTheStageAndTakesThemOff() {
        var room = CallRoom()
        room.take(["kind": "members", "members": [["handle": "james", "role": "person"], ["handle": "ana", "role": "person"],
                                                  ["handle": "loupe", "role": "agent"]]])
        room.take(["kind": "share", "id": "share_1", "no": 1, "handle": "james", "share": "screen", "title": "Display 1", "on": true])
        room.take(["kind": "share", "id": "share_2", "no": 2, "handle": "ana", "share": "camera", "title": "FaceTime HD Camera", "on": true])
        XCTAssertEqual(room.shares.map(\.id), ["share_1", "share_2"])
        XCTAssertEqual(room.shares.first, CallRoom.Share(id: "share_1", no: 1, handle: "james", kind: .screen, title: "Display 1"))

        room.take(["kind": "share", "id": "share_1", "no": 1, "handle": "james", "share": "screen", "title": "Display 1", "on": true])
        XCTAssertEqual(room.shares.map(\.id), ["share_2", "share_1"], "said twice is one, the newest last")
        room.take(["kind": "share", "id": "share_3", "no": 0, "handle": "james", "share": "pane", "title": "x", "on": true])
        room.take(["kind": "share", "id": "share_4", "no": 70000, "handle": "james", "share": "pane", "title": "x", "on": true])
        room.take(["kind": "share", "id": "share_5", "no": 5, "handle": "james", "share": "hologram", "title": "x", "on": true])
        room.take(["kind": "share", "id": "share_6", "no": 6, "share": "pane", "title": "x", "on": true])
        XCTAssertEqual(room.shares.count, 2, "no 0, a no past 65535, a kind it doesn't know, no handle: passed over")

        room.take(["kind": "share", "id": "share_2", "no": 2, "handle": "ana", "share": "camera", "title": "FaceTime HD Camera", "on": false])
        XCTAssertEqual(room.shares.map(\.id), ["share_1"])

        // a replay: members first (shares cleared), then each live share again
        room.take(["kind": "members", "members": [["handle": "james", "role": "person"]]])
        XCTAssertEqual(room.shares, [], "the replay's share {on: true}s follow it")
        room.take(["kind": "share", "id": "share_1", "no": 1, "handle": "james", "share": "screen", "title": "Display 1", "on": true])
        XCTAssertEqual(room.shares.map(\.id), ["share_1"])

        room.take(["kind": "left", "handle": "james", "role": "person"])
        XCTAssertEqual(room.shares, [], "a share ends as its person leaves")
        room.take(["kind": "share", "id": "share_7", "no": 7, "handle": "ana", "share": "pane", "title": "Kitchen", "on": true])
        room.take(["kind": "ended", "reason": "ended", "by": "ana"])
        XCTAssertEqual(room.shares, [], "and as the call ends")
    }

    // MARK: - a feed's pictures

    /// Up: sealed as direction 6 with its own seq, waiting for a path; one on the path at a time, the newest waiting (a
    /// newer one takes its place); none that can't go
    func testPicturesGoUpNewestWins() async throws {
        CallFeed.ownAddresses = { [] }
        CallFeed.shareResendEvery = .seconds(60)                        // no resends here: the next test's
        let (feed, link) = try await attached { feed in
            feed.sendShare(jpeg: self.jpeg(0), no: 1, width: 2, height: 1, capturedMs: 100)    // before a path: waits for one
        }
        try await waitFor { link.shares.count == 1 }
        XCTAssertEqual(try link.shares.map { try CallFrame.openShare($0, direction: CallFrame.shareUp, key: Self.key).capturedMs }, [100])

        link.holdSends = true                                           // the path is slow: the next one stays on it
        feed.sendShare(jpeg: jpeg(1), no: 1, width: 2, height: 1, capturedMs: 200)
        feed.sendShare(jpeg: jpeg(2), no: 1, width: 2, height: 1, capturedMs: 300)
        feed.sendShare(jpeg: jpeg(3), no: 1, width: 2, height: 1, capturedMs: 400)
        try await waitFor { link.shares.count == 2 }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(link.shares.count, 2, "one at a time on the path")
        link.holdSends = false
        link.releaseSends()
        try await waitFor { link.shares.count == 3 }
        let up = try link.shares.map { try CallFrame.openShare($0, direction: CallFrame.shareUp, key: Self.key) }
        XCTAssertEqual(up.map(\.capturedMs), [100, 200, 400], "300 was replaced by 400 while 200 was going")
        XCTAssertEqual(up.map(\.seq), [0, 1, 2], "its own seq, from 0")
        XCTAssertEqual(up.map(\.no), [1, 1, 1])
        XCTAssertEqual(feed.sharesSent, 3)

        feed.sendShare(jpeg: jpeg(4), no: 0, width: 2, height: 1, capturedMs: 500)                        // no share 0
        feed.sendShare(jpeg: Data(count: CallFrame.mostJPEG + 1), no: 1, width: 2, height: 1, capturedMs: 600)  // too big
        feed.sendShare(jpeg: jpeg(5), no: 1, width: 0, height: 1, capturedMs: 700)                        // no size
        feed.endShare(1)
        feed.sendShare(jpeg: jpeg(6), no: 2, width: 2, height: 1, capturedMs: 800)
        try await waitFor { link.shares.count == 4 }
        XCTAssertEqual(try CallFrame.openShare(try XCTUnwrap(link.shares.last), direction: CallFrame.shareUp, key: Self.key).no, 2,
                       "nothing that can't go went")
        feed.stop()
    }

    /// A still screen: until the node says it's on (its `share {on: true}`), the newest goes again each second (150 ms
    /// here); then not
    func testPicturesResendUntilTheNodeSaysOn() async throws {
        CallFeed.ownAddresses = { [] }
        CallFeed.shareResendEvery = .milliseconds(150)
        let (feed, link) = try await attached { _ in }
        feed.sendShare(jpeg: jpeg(0), no: 1, width: 2, height: 1, capturedMs: 100)
        try await waitFor { link.shares.count >= 3 }
        XCTAssertGreaterThanOrEqual(link.shares.count, 3, "sent, then again while it's not on")
        let again = try link.shares.map { try CallFrame.openShare($0, direction: CallFrame.shareUp, key: Self.key) }
        XCTAssertEqual(Set(again.map(\.capturedMs)), [100], "the same picture")
        XCTAssertEqual(again.map(\.seq), Array(0..<UInt64(again.count)), "each under a seq of its own")
        link.push(try CallPaneTests.event(0, ["kind": "share", "id": "share_1", "no": 1, "handle": "james", "share": "screen",
                                               "title": "Display 1", "on": true]))
        try await waitFor { !feed.room.shares.isEmpty }
        try await Task.sleep(for: .milliseconds(200))
        let after = link.shares.count
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(link.shares.count, after, "on: no more resends")
        feed.stop()
    }

    /// Down: direction 7 under the pane's key, taken once by seq, decoded, the newest of each share; a share's end
    /// takes its picture; the stage draws the newest to start, or the one picked
    func testPicturesComeDownToTheStage() async throws {
        CallFeed.ownAddresses = { [] }
        let (feed, link) = try await attached { _ in }
        link.push(try CallPaneTests.event(0, ["kind": "share", "id": "share_1", "no": 1, "handle": "ana", "share": "screen", "title": "Display 1", "on": true]))
        link.push(try CallPaneTests.event(1, ["kind": "share", "id": "share_2", "no": 2, "handle": "ana", "share": "camera", "title": "Camera", "on": true]))
        let red = try XCTUnwrap(CallShareJPEG.jpeg(Self.solid(64, 36, red: 1), quality: 0.8))
        let blue = try XCTUnwrap(CallShareJPEG.jpeg(Self.solid(32, 18, red: 0), quality: 0.8))
        link.push(try down(0, no: 1, red, 64, 36))
        link.push(try down(1, no: 2, blue, 32, 18))
        link.push(try down(1, no: 2, red, 64, 36))                    // a copy of seq 1: dropped
        try await waitFor { feed.frames.count == 2 }
        XCTAssertEqual(feed.frames[1]?.image.width, 64)
        XCTAssertEqual(feed.frames[2]?.image.width, 32, "the copy of seq 1 was dropped")
        XCTAssertEqual(feed.stageShare?.id, "share_2", "the newest to start is large")
        feed.nextOnStage()
        XCTAssertEqual(feed.stageShare?.id, "share_1")
        feed.putOnStage("share_2")
        XCTAssertEqual(feed.stageShare?.id, "share_2")

        link.push(try CallPaneTests.event(2, ["kind": "share", "id": "share_2", "no": 2, "handle": "ana", "share": "camera", "title": "Camera", "on": false]))
        try await waitFor { feed.frames[2] == nil }
        XCTAssertNil(feed.frames[2], "its end takes its picture")
        XCTAssertEqual(feed.stageShare?.id, "share_1")
        XCTAssertFalse(link.closed, "the path stays")

        // a frame of the app's own direction ends the path, not the pane
        link.push(try CallFrame.sealShare(.init(capturedMs: 1, seq: 9, no: 1, width: 2, height: 1, jpeg: Self.tinyJPEG),
                                          direction: CallFrame.shareUp, key: Self.key))
        try await waitFor { feed.path == nil }
        XCTAssertNil(feed.path)
        feed.stop()
    }

    // MARK: - the store's shares

    func testAShareStartsSendsAndStopsEveryWay() async throws {
        let core = ShareStandIn()
        let store = CallStore(api: core, me: "mem_1")
        try await store.join("call_1")
        let feed = CallFeed(paneID: "pane_40", machine: "mac-m4", key: Self.key)
        store.attach(feed)

        let screen = FakeShareSource()
        let first = try await store.startShare(kind: .screen, title: "  Display 1  ", source: screen)
        XCTAssertEqual(first.no, 1)
        XCTAssertEqual(store.myShares.map(\.id), ["share_1"])
        XCTAssertTrue(screen.started)
        let said = await core.log
        XCTAssertEqual(said.last, "start call_1 screen Display 1", "its title trimmed")

        // a second screen replaces the first: one of each kind
        let window = FakeShareSource()
        _ = try await store.startShare(kind: .screen, title: "Safari: pointman.ai", source: window)
        XCTAssertTrue(screen.stopped)
        XCTAssertEqual(store.myShares.map(\.title), ["Safari: pointman.ai"])
        let camera = FakeShareSource()
        _ = try await store.startShare(kind: .camera, title: "", source: camera)
        XCTAssertEqual(store.myShares.map(\.title), ["Safari: pointman.ai", "Camera"], "a camera beside it, its title the kind's")

        // Stop Sharing one, then all
        await store.stopShare("share_2")
        XCTAssertTrue(window.stopped)
        XCTAssertEqual(store.myShares.map(\.id), ["share_3"])
        store.stopAllShares()
        XCTAssertTrue(camera.stopped, "stopped here at once")
        XCTAssertEqual(store.myShares, [])
        try await waitFor { await core.log.contains("stop call_1 share_3") }
        let log = await core.log
        XCTAssertTrue(log.contains("stop call_1 share_1") && log.contains("stop call_1 share_2"), "\(log)")

        // its source failing stops it and says why
        let broken = FakeShareSource()
        _ = try await store.startShare(kind: .camera, title: "Camera", source: broken)
        broken.fail("The camera went away.")
        try await waitFor { store.myShares.isEmpty }
        XCTAssertEqual(store.failure, "The camera went away.")
        XCTAssertTrue(broken.stopped)

        // the node's `share {on: false}` for one of yours stops it
        let pane = FakeShareSource()
        let shown = try await store.startShare(kind: .pane, title: "Kitchen", pane: "pane_9", source: pane)
        feed.shareOff?(shown.id)
        XCTAssertTrue(pane.stopped)
        XCTAssertEqual(store.myShares, [])

        // leaving stops everything, with nothing more asked of core
        let last = FakeShareSource()
        _ = try await store.startShare(kind: .screen, title: "Display 1", source: last)
        await store.leave()
        XCTAssertTrue(last.stopped)
        XCTAssertEqual(store.myShares, [])
        do {
            _ = try await store.startShare(kind: .screen, title: "Display 1", source: FakeShareSource())
            XCTFail("not in a call")
        } catch {
            XCTAssertEqual(error as? CallProblem, .notInCall)
        }
    }

    /// The Call core sends (call.updated): a share of yours it had live and has no longer ended there (no frames,
    /// your pane closing); one it hasn't listed yet stays
    func testCoreEndingAShareStopsIt() async throws {
        let core = ShareStandIn()
        let store = CallStore(api: core, me: "mem_1")
        let joined = try await store.join("call_1")
        let a = FakeShareSource(), b = FakeShareSource()
        let one = try await store.startShare(kind: .screen, title: "Display 1", source: a)
        var call = joined
        call.shares = []
        store.take(call)                                                // crossed StartShare: not listed yet
        XCTAssertFalse(a.stopped)
        call.shares = [one]
        store.take(call)
        let two = try await store.startShare(kind: .camera, title: "Camera", source: b)
        var ended = one
        ended.endedAt = Date()
        call.shares = [ended, two]
        store.take(call)
        XCTAssertTrue(a.stopped, "listed live once, then ended: stopped here")
        XCTAssertFalse(b.stopped)
        XCTAssertEqual(store.myShares.map(\.id), [two.id])
        call.shares = nil                                               // a client that doesn't carry them: nothing changes
        store.take(call)
        XCTAssertFalse(b.stopped)
        var over = call
        over.state = .ended
        store.take(over)
        XCTAssertTrue(b.stopped, "the call ended")
    }

    // MARK: - core's JSON, by hand

    func testCoresShareAndCallReadByHand() throws {
        let share = try XCTUnwrap(CallShare(json: ["id": "share_4", "no": 3, "member": ["id": "mem_2"], "kind": "KIND_SCREEN",
                                                   "title": "Display 1", "startedAt": "2026-10-26T14:00:00Z"]))
        XCTAssertEqual(share.id, "share_4")
        XCTAssertEqual(share.no, 3)
        XCTAssertEqual(share.member, "mem_2")
        XCTAssertEqual(share.kind, .screen)
        XCTAssertNotNil(share.startedAt)
        XCTAssertTrue(share.live)
        XCTAssertNil(CallShare(json: ["id": "share_4", "no": 0, "kind": "KIND_SCREEN"]), "no 0")
        XCTAssertNil(CallShare(json: ["id": "share_4", "no": 1, "kind": "KIND_HOLOGRAM"]))
        XCTAssertEqual(CallShare.protoKind(.pane), "KIND_PANE")
        let call = try XCTUnwrap(CallState(json: ["id": "call_1", "channel": ["id": "ch_40"], "machine": ["name": "mac-m4"],
                                                  "state": "STATE_LIVE", "shares": [["id": "share_4", "no": 3, "kind": "KIND_CAMERA",
                                                                                     "title": "Camera", "endedAt": "2026-10-26T14:01:00Z"]]]))
        XCTAssertEqual(call.shares?.map(\.id), ["share_4"])
        XCTAssertEqual(call.shares?.first?.live, false)
        XCTAssertEqual(CallShare.refused(404, Data(#"{"detail":"Not Found"}"#.utf8)) as? CallProblem, .noSharing, "a core without the route")
        XCTAssertEqual((CallShare.refused(409, Data(#"{"error":{"code":"conflict","message":"You share a screen already."}}"#.utf8)) as? BoardV1.Failure)?.message,
                       "You share a screen already.")
    }

    // MARK: - the JPEG

    func testAPictureFitsItsLongEdgeAndAFrame() throws {
        XCTAssertTrue(CallShareJPEG.fit(width: 3840, height: 2160, most: 1920) == (1920, 1080))
        XCTAssertTrue(CallShareJPEG.fit(width: 1080, height: 1920, most: 1280) == (720, 1280))
        XCTAssertTrue(CallShareJPEG.fit(width: 800, height: 600, most: 1920) == (800, 600), "never bigger")
        // a screen fits at its full 1920 px
        let screen = try XCTUnwrap(CallShareJPEG.encode(Self.screenshot(2880, 1800), most: CallShareJPEG.mostScreen))
        XCTAssertEqual([screen.width, screen.height], [1920, 1200])
        XCTAssertLessThanOrEqual(screen.jpeg.count, CallFrame.mostJPEG)
        // noise over 1920 × 1080 fits at no quality: it's made smaller until it does, rather than never sent
        let noise = Self.noise(1920, 1080)
        XCTAssertGreaterThan(try XCTUnwrap(CallShareJPEG.jpeg(noise, quality: 0.2)).count, CallFrame.mostJPEG)
        let fitted = try XCTUnwrap(CallShareJPEG.encode(noise, most: CallShareJPEG.mostScreen))
        XCTAssertLessThanOrEqual(fitted.jpeg.count, CallFrame.mostJPEG)
        XCTAssertLessThan(fitted.width, 1920)
        XCTAssertEqual(Double(fitted.width) / Double(fitted.height), 16.0 / 9.0, accuracy: 0.01, "its shape kept")
        let big = try XCTUnwrap(CallShareJPEG.encode(Self.solid(2560, 1440, red: 1), most: CallShareJPEG.mostCamera))
        XCTAssertEqual([big.width, big.height], [1280, 720])
        XCTAssertTrue(big.jpeg.starts(with: [0xff, 0xd8]))
    }

    // MARK: - words

    func testThePillAndTheStageSayWhatsShared() {
        func share(_ title: String, _ kind: CallShare.Kind = .screen) -> CallShare {
            CallShare(id: "share_\(title.count)", no: 1, member: "mem_1", kind: kind, title: title)
        }
        XCTAssertEqual(CallSharingPill.words([]), "")
        XCTAssertEqual(CallSharingPill.words([share("Display 1")]), "Sharing Display 1")
        XCTAssertEqual(CallSharingPill.words([share("Display 1"), share("MacBook Pro Camera", .camera)]),
                       "Sharing Display 1 and MacBook Pro Camera")
        let name: (String) -> String = { $0 == "ana" ? "Ana" : $0 }
        XCTAssertEqual(CallStage.caption(.init(id: "s", no: 1, handle: "ana", kind: .screen, title: "Display 1"), me: "james", name: name),
                       "Ana's screen · Display 1")
        XCTAssertEqual(CallStage.caption(.init(id: "s", no: 1, handle: "james", kind: .camera, title: "FaceTime HD Camera"), me: "james", name: name),
                       "Your camera")
        XCTAssertEqual(CallStage.caption(.init(id: "s", no: 1, handle: "loupe", kind: .pane, title: ""), me: "james", name: name),
                       "loupe's video")
    }

    // MARK: - renders

    /// The call view with a share on its stage (someone's screen large, the faces beside, another share small; your own
    /// screen as its card and the Sharing pill), by day and by night, as PNGs in CALL_RENDER_DIR
    /// (TEST_RUNNER_CALL_RENDER_DIR on the iPhone), `callshare-*`. Skipped without it.
    func testRenderTheStage() throws {
        guard let dir = ProcessInfo.processInfo.environment["CALL_RENDER_DIR"] else { throw XCTSkip("CALL_RENDER_DIR not set") }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        let feed = CallFeed(paneID: "pane_40", machine: "mac-m4", key: Self.key)
        feed.me = "james"
        feed.stage([
            ["kind": "members", "members": [["handle": "james", "role": "person"], ["handle": "ana", "role": "person"],
                                            ["handle": "loupe", "role": "agent"], ["handle": "scene", "role": "agent"]]],
            ["kind": "share", "id": "share_2", "no": 2, "handle": "james", "share": "screen", "title": "Display 1", "on": true],
            ["kind": "share", "id": "share_1", "no": 1, "handle": "ana", "share": "screen", "title": "Xcode: CallShareTests.swift", "on": true],
            ["kind": "speaking", "handle": "loupe", "on": true],
            ["kind": "caption", "id": "c1", "handle": "ana", "text": "What's wrong with this test?", "final": true],
            ["kind": "caption", "id": "c2", "handle": "loupe", "text": "Line 412 expects 4471, but the stand-in answers 4417.", "final": false],
        ], since: Date().addingTimeInterval(-372))
        feed.stageFrame(1, Self.screenshot(1600, 1000))
        let mine = [CallShare(id: "share_2", no: 2, member: "mem_1", kind: .screen, title: "Display 1")]
        for (scheme, name) in [(ColorScheme.light, "day"), (.dark, "night")] {
            for (width, height, size) in [(900.0, 640.0, "wide"), (390.0, 760.0, "narrow")] {
                let view = VStack(spacing: 0) {
                    CallStatus(feed: feed, transcribed: true, sharing: mine, stopSharing: {})
                        .padding(.horizontal, Space.l).padding(.top, Space.m)
                    CallStage(feed: feed, layout: width >= 520 ? .beside : .below, stop: { _ in })
                        .frame(height: height * 0.56)
                        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
                    Divider()
                    CallCaptions(captions: feed.room.captions, me: "james")
                    CallControls(muted: false, hand: false, live: true, ended: false, mute: {}, raise: {}, leave: {}, end: {},
                                 invite: {}, sharing: true, share: {}, stopSharing: {})
                        .padding(Space.m)
                }
                .frame(width: width, height: height)
                .background(.background)
                .environment(\.colorScheme, scheme)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                let image = try XCTUnwrap(renderer.cgImage)
                let url = URL(fileURLWithPath: dir).appendingPathComponent("callshare-stage-\(size)-\(name).png")
                let dest = try XCTUnwrap(CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil))
                CGImageDestinationAddImage(dest, image, nil)
                XCTAssertTrue(CGImageDestinationFinalize(dest))
            }
        }
    }

    // MARK: - helpers

    /// a feed whose path has attached to a fake node; `before` runs on it before it's opened
    private func attached(_ before: (CallFeed) -> Void) async throws -> (CallFeed, FakeCallPath) {
        let net = FakeCallNet(key: Self.key, pane: "pane_40")
        net.set("192.168.1.20", .attaches)
        let feed = CallFeed(paneID: "pane_40", machine: "mac-m4", key: Self.key, dial: net.dial, iroh: { try await net.iroh($0, $1) })
        before(feed)
        feed.opened(CallPaneTests.opened(addrs: ["192.168.1.20"]))
        try await waitFor { feed.path != nil }
        return (feed, try XCTUnwrap(net.attached.first))
    }

    private func jpeg(_ n: UInt8) -> Data { Self.tinyJPEG + Data([n]) }

    private func down(_ seq: UInt64, no: UInt16, _ jpeg: Data, _ w: UInt16, _ h: UInt16) throws -> Data {
        try CallFrame.sealShare(.init(capturedMs: Self.captured, seq: seq, no: no, width: w, height: h, jpeg: jpeg),
                                direction: CallFrame.shareDown, key: Self.key)
    }

    static func solid(_ w: Int, _ h: Int, red: CGFloat) -> CGImage {
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue)!
        ctx.setFillColor(CGColor(red: red, green: 0.2, blue: 1 - red, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        return ctx.makeImage()!
    }

    static func noise(_ w: Int, _ h: Int) -> CGImage {
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        var x: UInt32 = 2463534242
        for i in bytes.indices {
            x ^= x << 13; x ^= x >> 17; x ^= x << 5
            bytes[i] = UInt8(truncatingIfNeeded: x)
        }
        let ctx = CGContext(data: &bytes, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
        return ctx.makeImage()!
    }

    /// a stand-in for someone's screen: an editor's dark page with lines of "code" and a red line
    static func screenshot(_ w: Int, _ h: Int) -> CGImage {
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue)!
        ctx.setFillColor(CGColor(red: 0.12, green: 0.13, blue: 0.16, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        ctx.setFillColor(CGColor(red: 0.18, green: 0.19, blue: 0.23, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: 260, height: h))
        for i in 0..<34 {
            let y = h - 60 - i * 26
            let width = 200 + (i * 137) % 700
            ctx.setFillColor(i == 17 ? CGColor(red: 0.9, green: 0.3, blue: 0.3, alpha: 0.9)
                                     : CGColor(red: 0.55 + Double(i % 3) * 0.1, green: 0.7, blue: 0.9 - Double(i % 4) * 0.1, alpha: 0.75))
            ctx.fill(CGRect(x: 300 + (i % 5) * 24, y: y, width: width, height: 12))
        }
        return ctx.makeImage()!
    }

    private func waitFor(seconds: Double = 3, _ done: @MainActor () async -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while await !done(), Date() < end { try await Task.sleep(for: .milliseconds(10)) }
    }
}

private extension Data {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
}

/// A share's source that records what it was asked, and can fail.
@MainActor
final class FakeShareSource: CallShareSource {
    private(set) var started = false
    private(set) var stopped = false
    private var failed: (@Sendable (String) -> Void)?

    func start(_ frame: @escaping @Sendable (CallShareImage) -> Void, failed: @escaping @Sendable (String) -> Void) {
        started = true
        self.failed = failed
    }

    func stop() { stopped = true }

    func fail(_ why: String) { failed?(why) }
}

/// Core's calls for the share tests: one live call, call_1, and its shares by number.
actor ShareStandIn: CallsAPI {
    struct Refused: Error {}

    private(set) var log: [String] = []
    private var call = CallState(id: "call_1", channel: 40, machine: "mac-m4", state: .live)
    private var shares: [CallShare] = []

    func start(channel: Int, agents: [String], machine: String?) async throws -> CallState { call }
    func join(_ call: String) async throws -> CallState { self.call }
    func leave(_ call: String) async throws -> CallState {
        log.append("leave \(call)")
        return self.call
    }
    func update(_ call: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState { self.call }
    func invite(_ call: String, agents: [String], force: Bool) async throws -> CallState { self.call }
    func show(_ call: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int { 501 }
    func end(_ call: String) async throws -> CallState { self.call }
    func get(_ call: String) async throws -> CallState { self.call }
    func list(channel: Int?, live: Bool?) async throws -> [CallState] { [self.call] }

    func startShare(_ call: String, kind: CallShare.Kind, title: String, pane: String?) async throws -> CallShare {
        log.append("start \(call) \(kind.rawValue) \(title)")
        let share = CallShare(id: "share_\(shares.count + 1)", no: UInt16(shares.count + 1), member: "mem_1", kind: kind, title: title, pane: pane)
        shares.append(share)
        return share
    }

    func stopShare(_ call: String, share: String) async throws -> CallState {
        log.append("stop \(call) \(share)")
        return self.call
    }
}
