import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a pane follows its node's frames (panes.md, "Frames"): seq, set, patch by id,
/// refused, the node away, and inputs only while it's live.
@MainActor
final class PaneSessionTests: XCTestCase {
    final class Sent: PaneLink {
        var frames: [[String: Any]] = []
        func send(_ frame: [String: Any]) { frames.append(frame) }
    }

    static let blocks: JSONValue = .array([.object(["type": .string("text"), "id": .string("t"), "markdown": .string("one")])])

    func open(_ link: Sent, away: Bool = false) -> PaneSession {
        PaneSession(PaneOpened(id: away ? nil : "pane_12", extension: "github", machine: "mac-m4", state: away ? "away" : "opening",
                               snapshot: away ? .init(format: .blocks, title: "PR 42", asOf: "2025-10-09T08:53:20Z", blocks: Self.blocks) : nil),
                    link: link)
    }

    func testOpenedThenSetDrawsAndTakesInput() {
        let link = Sent()
        let pane = open(link)
        XCTAssertEqual(pane.phase, .opening)
        pane.send(.tap(block: "approve"))
        XCTAssertTrue(link.frames.isEmpty, "no input before the node says opened")
        pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "blocks", "title": "PR 42"])
        pane.receive(["t": "pane", "id": "pane_12", "seq": 0, "op": "set", "blocks": [["type": "text", "id": "t", "markdown": "one"]]])
        XCTAssertEqual(pane.phase, .live)
        XCTAssertEqual(pane.format, .blocks)
        XCTAssertEqual(pane.title, "PR 42")
        XCTAssertEqual(pane.content, Self.blocks)
        pane.send(.tap(block: "approve"))
        pane.send(.select(block: "tabs", value: "files"))
        XCTAssertEqual(link.frames.count, 2)
        XCTAssertEqual(link.frames[0]["op"] as? String, "input")
        XCTAssertEqual(link.frames[0]["seq"] as? UInt64, 0)
        XCTAssertEqual(link.frames[1]["seq"] as? UInt64, 1)
        XCTAssertEqual((link.frames[1]["event"] as? [String: Any])?["kind"] as? String, "select")
    }

    func testOldSeqAndOtherPanesAreDropped() {
        let pane = open(Sent())
        pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "blocks"])
        pane.receive(["t": "pane", "id": "pane_12", "seq": 3, "op": "set", "blocks": [["type": "empty", "id": "e", "title": "new"]]])
        let after = pane.content
        pane.receive(["t": "pane", "id": "pane_12", "seq": 3, "op": "set", "blocks": [["type": "empty", "id": "e", "title": "repeat"]]])
        pane.receive(["t": "pane", "id": "pane_12", "seq": 2, "op": "set", "blocks": [["type": "empty", "id": "e", "title": "old"]]])
        pane.receive(["t": "pane", "id": "pane_13", "seq": 9, "op": "set", "blocks": [["type": "empty", "id": "e", "title": "not mine"]]])
        XCTAssertEqual(pane.content, after)
    }

    func testRefusedSnapsBack() {
        let pane = open(Sent())
        pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "board"])
        let before = pane.revision
        pane.receive(["t": "pane", "id": "pane_12", "seq": 0, "op": "refused", "input": 5, "reason": "Linear decides when parents close"])
        XCTAssertEqual(pane.refusal, "Linear decides when parents close")
        XCTAssertGreaterThan(pane.revision, before)
    }

    func testAwayShowsTheSnapshotUntilOpenedAgain() {
        let link = Sent()
        let pane = open(link, away: true)
        XCTAssertEqual(pane.phase, .away(asOf: Date(timeIntervalSince1970: 1_760_000_000)))
        XCTAssertTrue(pane.unopened)
        XCTAssertEqual(pane.content, Self.blocks, "drawn at once from core's snapshot")
        XCTAssertEqual(pane.title, "PR 42")
        pane.send(.tap(block: "approve"))
        pane.close()
        XCTAssertTrue(link.frames.isEmpty, "nothing to send for a pane core couldn't open")
    }

    /// CreatePane's answer: states and formats as words, who opened it from `linked`, the snapshot's typed blocks as
    /// today's block dicts.
    func testTheOpensAnswerAsCoreSendsIt() throws {
        let json = #"{"pane":{"id":{"value":"pane_7"},"extension":"github","open":"view","machine":{"value":"mac-m4"},"state":"STATE_OPEN","format":"PANE_FORMAT_BLOCKS","title":"PR 42","openedBy":{"value":"mem_1"},"openedAt":"2026-10-08T15:40:00.123Z","snapshot":{"format":"PANE_FORMAT_BLOCKS","title":"PR 42","asOf":"2026-10-08T15:39:59.500Z","blocks":[{"name":"t","text":{"markdown":"one"}}]}},"linked":{"members":[{"id":{"value":"mem_1"},"handle":"james"}]}}"#
        let got = try BoardV1.protoDecoder.decode(Components.Schemas.CreatePaneResponse.self, from: Data(json.utf8))
        let opened = PaneOpened(try XCTUnwrap(got.pane), linked: Linked(got.linked))
        XCTAssertEqual(opened.openedBy, "james")
        XCTAssertEqual(opened.machine, "mac-m4")
        XCTAssertEqual(opened.format, .blocks)
        let pane = PaneSession(opened, link: nil)
        XCTAssertEqual(pane.id, "pane_7")
        XCTAssertEqual(pane.phase, .live)
        XCTAssertEqual(pane.content, Self.blocks)
        XCTAssertEqual(pane.asOf, PaneTime.date("2026-10-08T15:39:59.500Z"))
        XCTAssertNotNil(PaneTime.date("2026-10-08T15:39:59Z"))
    }

    func testNodeGoneKeepsBlocksButClosesPages() {
        let blocks = open(Sent())
        blocks.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "blocks"])
        blocks.receive(["t": "pane", "id": "pane_12", "seq": 0, "op": "set", "blocks": [["type": "text", "id": "t", "markdown": "one"]]])
        blocks.receive(["t": "pane_ctl", "id": "pane_12", "op": "closed", "reason": "node_gone", "as_of": "2025-10-09T08:55:00Z"])
        XCTAssertEqual(blocks.phase, .away(asOf: Date(timeIntervalSince1970: 1_760_000_100)))
        XCTAssertNotNil(blocks.content)

        let page = open(Sent())
        page.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "page"])
        page.receive(["t": "pane_ctl", "id": "pane_12", "op": "closed", "reason": "node_gone"])
        XCTAssertEqual(page.phase, .closed("The machine's node went offline."))
    }

    func testCloseSaysSoOnce() {
        let link = Sent()
        let pane = open(link)
        pane.close()
        pane.close()
        XCTAssertEqual(link.frames.count, 1)
        XCTAssertEqual(link.frames[0]["t"] as? String, "pane_ctl")
        XCTAssertEqual(link.frames[0]["op"] as? String, "close")
    }

    func testJSONBothWays() {
        let any: [String: Any] = ["a": [1, true, "x", NSNull()], "b": ["c": 2.5]]
        let value = PaneJSON.value(any)
        XCTAssertEqual(value, .object(["a": .array([.number(1), .bool(true), .string("x"), .null]), "b": .object(["c": .number(2.5)])]))
        XCTAssertEqual(PaneJSON.value(PaneJSON.any(value!)), value)
    }

    func testAPagesFileComesInParts() async throws {
        let link = Sent()
        let pane = open(link)
        pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "page", "path": "index.html"])
        XCTAssertEqual(pane.pagePath, "index.html")
        async let file = pane.get("big.bin")
        try await Task.sleep(for: .milliseconds(20))
        let ask = try XCTUnwrap(link.frames.last)
        XCTAssertEqual(ask["op"] as? String, "get")
        XCTAssertEqual(ask["path"] as? String, "big.bin")
        let req = try XCTUnwrap(ask["req"] as? Int)
        pane.receive(["t": "pane", "id": "pane_12", "seq": 0, "op": "file", "req": req, "path": "big.bin", "status": 200,
                      "type": "application/octet-stream", "data": Data([1, 2]).base64EncodedString(), "part": 0, "last": false])
        pane.receive(["t": "pane", "id": "pane_12", "seq": 1, "op": "file", "req": req, "path": "big.bin",
                      "data": Data([3]).base64EncodedString(), "part": 1, "last": true])
        let got = try await file
        XCTAssertEqual(got, PaneSession.File(status: 200, type: "application/octet-stream", data: Data([1, 2, 3])))
    }

    func testAFileStillComingFailsWhenThePaneCloses() async {
        let pane = open(Sent())
        pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "page", "path": "index.html"])
        async let file = pane.get("index.html")
        try? await Task.sleep(for: .milliseconds(20))
        pane.close()
        do { _ = try await file; XCTFail("should fail") } catch {}
    }

    /// Which closes open again (core's passing reasons) and which stay shut (the extension's, this app's).
    func testWhichClosesReopen() {
        for (code, reopens) in [("gone", true), ("idle", true), ("too long", true), ("no node took it", true), ("stopped", false)] {
            let pane = open(Sent())
            pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "page"])
            pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "closed", "reason": code])
            XCTAssertEqual(pane.reopens, reopens, code)
        }
        let mine = open(Sent())
        mine.close()
        XCTAssertFalse(mine.reopens, "one this app closed")
        XCTAssertEqual(PaneSession.reason("idle"), "Closed after 30 minutes with nothing done in it.")
    }

    /// The stream came up after the node's `opened`: the content's set still makes it live.
    func testASetWhileOpeningMakesItLive() {
        let link = Sent()
        let pane = open(link)
        pane.resend()
        XCTAssertEqual(link.frames.last?["op"] as? String, "resend", "asks even before it knows its format")
        pane.receive(["t": "pane", "id": "pane_12", "seq": 0, "op": "set", "board": ["items": []]])
        XCTAssertEqual(pane.phase, .live)
        XCTAssertEqual(pane.format, .board)
    }

    /// Numbers past what an Int holds in a node's frames are left out, not trapped on (iobugs, thread 7376):
    /// a seq of 1e20, and a file's req and status.
    func testNumbersTooBigInFramesAreLeftOut() {
        let pane = open(Sent())
        pane.receive(["t": "pane_ctl", "id": "pane_12", "op": "opened", "format": "blocks"])
        let before = pane.content
        pane.receive(["t": "pane", "id": "pane_12", "seq": 1e20, "op": "set", "blocks": [["type": "empty", "id": "e", "title": "huge"]]])
        XCTAssertEqual(pane.content, before, "a seq past UInt64 isn't one")
        pane.receive(["t": "pane", "id": "pane_12", "seq": 1, "op": "file", "req": 1e20, "status": 1e20, "data": "", "last": true])
        XCTAssertNil(TermFrame.seq(["seq": 1e20]))
        XCTAssertNil(TermFrame.seq(["seq": -1.0]))
        XCTAssertEqual(TermFrame.seq(["seq": 7.0]), 7)
    }
}
