import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Panes (MB-342): a pane follows its node's frames (panes.md, "Frames"; stream.proto's, PaneFrames): seq, set,
/// edits by name, refused, the node away, and inputs only while it's live.
@MainActor
final class PaneSessionTests: XCTestCase {
    final class Sent: PaneLink {
        var frames: [Frame] = []
        func send(_ frame: Frame) { frames.append(frame) }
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
        pane.receive(PaneFrames.opened("pane_12", "blocks", ["title": "PR 42"]))
        pane.receive(PaneFrames.set("pane_12", seq: 0, blocks: [PaneFrames.text("t", "one")]))
        XCTAssertEqual(pane.phase, .live)
        XCTAssertEqual(pane.format, .blocks)
        XCTAssertEqual(pane.title, "PR 42")
        XCTAssertEqual(pane.content, Self.blocks, "drawn as today's blocks")
        XCTAssertEqual(pane.typed?.blocks?.first?.name, "t", "kept as the node sent it")
        pane.send(.tap(block: "approve"))
        pane.send(.select(block: "tabs", value: "files"))
        XCTAssertEqual(link.frames.count, 2)
        XCTAssertEqual(link.frames[0].pane?.input?.kind, "tap")
        XCTAssertNil(link.frames[0].pane?.seq, "seq 0 is left out")
        XCTAssertEqual(link.frames[1].pane?.seq, "1")
        XCTAssertEqual(link.frames[1].pane?.input?.kind, "select")
        XCTAssertEqual(link.frames[1].pane?.pane?.id, "pane_12")
    }

    func testOldSeqAndOtherPanesAreDropped() {
        let pane = open(Sent())
        pane.receive(PaneFrames.opened("pane_12", "blocks"))
        func empty(_ title: String) -> [[String: Any]] { [["name": "e", "empty": ["title": title]]] }
        pane.receive(PaneFrames.set("pane_12", seq: 3, blocks: empty("new")))
        let after = pane.content
        pane.receive(PaneFrames.set("pane_12", seq: 3, blocks: empty("repeat")))
        pane.receive(PaneFrames.set("pane_12", seq: 2, blocks: empty("old")))
        pane.receive(PaneFrames.set("pane_13", seq: 9, blocks: empty("not mine")))
        XCTAssertEqual(pane.content, after)
    }

    func testRefusedSnapsBack() {
        let pane = open(Sent())
        pane.receive(PaneFrames.opened("pane_12", "board"))
        let before = pane.revision
        pane.receive(PaneFrames.pane("pane_12", seq: 0, "refused", ["input": "5", "reason": "Linear decides when parents close"]))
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
        let json = #"{"pane":{"id":"pane_7","extension":{"id":"github"},"open":"view","machine":{"name":"mac-m4"},"state":"STATE_OPEN","format":"PANE_FORMAT_BLOCKS","title":"PR 42","openedBy":{"id":"mem_1"},"openedAt":"2026-10-08T15:40:00.123Z","snapshot":{"format":"PANE_FORMAT_BLOCKS","title":"PR 42","asOf":"2026-10-08T15:39:59.500Z","blocks":[{"name":"t","text":{"markdown":"one"}}]}},"linked":{"members":[{"id":"mem_1","handle":"james"}]}}"#
        let got = try BoardV1.decode(Components.Schemas.CreatePaneResponse.self, from: Data(json.utf8))
        let opened = PaneOpened(try XCTUnwrap(got.pane), linked: Linked(got.linked))
        XCTAssertEqual(opened.openedBy, "james")
        XCTAssertEqual(opened.machine, "mac-m4")
        XCTAssertEqual(opened.format, .blocks)
        let pane = PaneSession(opened, link: nil)
        XCTAssertEqual(pane.id, "pane_7")
        XCTAssertEqual(pane.phase, .live)
        XCTAssertEqual(pane.content, Self.blocks)
        XCTAssertEqual(pane.typed, .init(blocks: [.init(name: "t", text: .init(markdown: "one"))]), "the base for the node's edits")
        XCTAssertEqual(pane.asOf, PaneTime.date("2026-10-08T15:39:59.500Z"))
        XCTAssertNotNil(PaneTime.date("2026-10-08T15:39:59Z"))
    }

    func testNodeGoneKeepsBlocksButClosesPages() {
        let blocks = open(Sent())
        blocks.receive(PaneFrames.opened("pane_12", "blocks"))
        blocks.receive(PaneFrames.set("pane_12", seq: 0, blocks: [PaneFrames.text("t", "one")]))
        blocks.receive(PaneFrames.ctl("pane_12", "closed", ["reason": "node_gone", "asOf": "2025-10-09T08:55:00Z"]))
        XCTAssertEqual(blocks.phase, .away(asOf: Date(timeIntervalSince1970: 1_760_000_100)))
        XCTAssertNotNil(blocks.content)

        let page = open(Sent())
        page.receive(PaneFrames.opened("pane_12", "page"))
        page.receive(PaneFrames.ctl("pane_12", "closed", ["reason": "node_gone"]))
        XCTAssertEqual(page.phase, .closed("The machine's node went offline."))
    }

    func testCloseSaysSoOnce() {
        let link = Sent()
        let pane = open(link)
        pane.close()
        pane.close()
        XCTAssertEqual(link.frames.count, 1)
        XCTAssertEqual(link.frames[0].paneCtl?.close?.reason, "closed")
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
        pane.receive(PaneFrames.opened("pane_12", "page", ["path": "index.html"]))
        XCTAssertEqual(pane.pagePath, "index.html")
        async let file = pane.get("big.bin")
        try await Task.sleep(for: .milliseconds(20))
        let ask = try XCTUnwrap(link.frames.last?.paneCtl?.get)
        XCTAssertEqual(ask.path, "big.bin")
        let req = try XCTUnwrap(ask.req)
        pane.receive(PaneFrames.pane("pane_12", seq: 0, "file", ["req": req, "path": "big.bin", "status": 200,
                                                                   "contentType": "application/octet-stream",
                                                                   "data": Data([1, 2]).base64EncodedString(), "more": true]))
        pane.receive(PaneFrames.pane("pane_12", seq: 1, "file", ["req": req, "path": "big.bin", "part": "1",
                                                                   "data": Data([3]).base64EncodedString()]))
        let got = try await file
        XCTAssertEqual(got, PaneSession.File(status: 200, type: "application/octet-stream", data: Data([1, 2, 3])))
    }

    /// EXT-220: a page's `message`s wait in order while it loads (at most 64, the oldest going), then go straight on.
    func testAPagesMessagesWaitForItToLoadThenGoInOrder() throws {
        let pane = open(Sent())
        pane.receive(PaneFrames.opened("pane_12", "page", ["path": "index.html"]))
        for n in 0..<70 {
            pane.receive(PaneFrames.pane("pane_12", seq: UInt64(n), "message", ["data": ["type": "add", "n": n]]))
        }
        XCTAssertEqual(pane.pageInbox.waiting.count, 64)
        var got: [Int] = []
        pane.pageInbox.loaded { got.append((($0 as? [String: Any])?["n"] as? Int) ?? -1) }
        XCTAssertEqual(got, Array(6..<70))                              // the oldest 6 went, the rest in order
        XCTAssertTrue(pane.pageInbox.waiting.isEmpty)
        pane.receive(PaneFrames.pane("pane_12", seq: 70, "message", ["data": "cleared"]))
        pane.receive(PaneFrames.pane("pane_12", seq: 71, "message", [:]))
        XCTAssertEqual(got.count, 66)                                   // straight on once loaded
        pane.pageInbox.unloaded()                                       // loading again: they wait
        pane.receive(PaneFrames.pane("pane_12", seq: 72, "message", ["data": [1, 2]]))
        XCTAssertEqual(got.count, 66)
        XCTAssertEqual(pane.pageInbox.waiting.first as? [Int], [1, 2])
        XCTAssertEqual(PanePageInbox.dispatch, #"window.dispatchEvent(new CustomEvent("pointman", {detail: detail}));"#)

        let blocks = open(Sent())                                       // a blocks pane has no page: nothing waits
        blocks.receive(PaneFrames.opened("pane_12", "blocks"))
        blocks.receive(PaneFrames.pane("pane_12", seq: 0, "message", ["data": "x"]))
        XCTAssertTrue(blocks.pageInbox.waiting.isEmpty)
    }

    func testAFileStillComingFailsWhenThePaneCloses() async {
        let pane = open(Sent())
        pane.receive(PaneFrames.opened("pane_12", "page", ["path": "index.html"]))
        async let file = pane.get("index.html")
        try? await Task.sleep(for: .milliseconds(20))
        pane.close()
        do { _ = try await file; XCTFail("should fail") } catch {}
    }

    /// Which closes open again (core's passing reasons) and which stay shut (the extension's, this app's).
    func testWhichClosesReopen() {
        for (code, reopens) in [("gone", true), ("idle", true), ("too long", true), ("no node took it", true), ("stopped", false)] {
            let pane = open(Sent())
            pane.receive(PaneFrames.opened("pane_12", "page"))
            pane.receive(PaneFrames.ctl("pane_12", "closed", ["reason": code]))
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
        XCTAssertNotNil(link.frames.last?.paneCtl?.resend, "asks even before it knows its format")
        pane.receive(PaneFrames.set("pane_12", seq: 0, board: ["items": []]))
        XCTAssertEqual(pane.phase, .live)
        XCTAssertEqual(pane.format, .board)
        XCTAssertEqual(pane.content, .object(["items": .array([])]), "a board drawn as it came")
    }

    /// Numbers past what the app keeps in a node's frames are left out, not trapped on (iobugs, channel 7376): a seq or a
    /// file's req past a UInt64 isn't one, and a status past an Int32 doesn't read as a frame at all.
    func testNumbersTooBigInFramesAreLeftOut() {
        let pane = open(Sent())
        pane.receive(PaneFrames.opened("pane_12", "blocks"))
        let before = pane.content
        let huge = "100000000000000000000"
        pane.receive(PaneFrames.frame(["pane": ["id": "pane_12", "seq": huge, "set": ["blocks": [PaneFrames.text("e", "huge")]]]]))
        XCTAssertEqual(pane.content, before, "a seq past UInt64 isn't one")
        pane.receive(PaneFrames.pane("pane_12", seq: 1, "file", ["req": huge, "status": 200]))
        XCTAssertNil(StreamFrames.frame(Data(#"{"pane": {"id": "pane_12", "seq": "2", "file": {"req": "1", "status": 1e20}}}"#.utf8)))
        XCTAssertNil(StreamFrames.number(huge))
        XCTAssertNil(StreamFrames.number("-1"))
        XCTAssertEqual(StreamFrames.number("7"), 7)
    }

    // MARK: - edits

    func live(_ link: Sent, _ blocks: [[String: Any]]) -> PaneSession {
        let pane = open(link)
        pane.receive(PaneFrames.opened("pane_12", "blocks"))
        pane.receive(PaneFrames.set("pane_12", seq: 0, blocks: blocks))
        return pane
    }

    /// An edit applies to the content as the node sent it, by block name, and the pane draws the result.
    func testAnEditChangesWhatItNames() {
        let link = Sent()
        let pane = live(link, [PaneFrames.text("a", "A"), PaneFrames.text("b", "B")])
        let before = pane.revision
        pane.receive(PaneFrames.edit("pane_12", seq: 1, [["replace": ["block": PaneFrames.text("b", "B2")]], ["remove": "a"]]))
        XCTAssertEqual(pane.content, .array([.object(["type": .string("text"), "id": .string("b"), "markdown": .string("B2")])]))
        XCTAssertGreaterThan(pane.revision, before)
        XCTAssertFalse(pane.stale)
        XCTAssertTrue(link.frames.isEmpty, "nothing to ask for")
    }

    /// One that can't apply is dropped whole, and the pane asks for its whole content again (as a bad patch was).
    func testAnEditThatCantApplyIsDroppedAndAsksAgain() {
        let link = Sent()
        let pane = live(link, [PaneFrames.text("a", "A")])
        let before = pane.content
        pane.receive(PaneFrames.edit("pane_12", seq: 1, [["remove": "a"], ["replace": ["block": PaneFrames.text("nope", "x")]]]))
        XCTAssertEqual(pane.content, before, "all or none: the remove before it is dropped too")
        XCTAssertTrue(pane.stale)
        XCTAssertNotNil(link.frames.last?.paneCtl?.resend)
        pane.receive(PaneFrames.set("pane_12", seq: 2, blocks: [PaneFrames.text("a", "again")]))
        XCTAssertFalse(pane.stale, "the node's set puts it right")
    }

    /// What this device kept (PaneMemory) is only drawn: an edit on it can't apply, so the pane asks for the content.
    func testAnEditWithNothingTypedToApplyToAsksAgain() {
        let link = Sent()
        let pane = PaneSession(PaneOpened(id: "pane_12", extension: "github", machine: "mac-m4", state: "open",
                                          snapshot: .init(format: .blocks, title: "PR 42", blocks: Self.blocks)), link: link)
        pane.receive(PaneFrames.edit("pane_12", seq: 1, [["remove": "t"]]))
        XCTAssertEqual(pane.content, Self.blocks)
        XCTAssertTrue(pane.stale)
        XCTAssertNotNil(link.frames.last?.paneCtl?.resend)
    }

    /// Core turned the stream down: the pane closes with its words, and isn't one to open again.
    func testARefusedStreamClosesWithItsWords() {
        let pane = live(Sent(), [PaneFrames.text("a", "A")])
        pane.refuse("Pointman needs an update to talk to this server.")
        XCTAssertEqual(pane.phase, .closed("Pointman needs an update to talk to this server."))
        XCTAssertFalse(pane.reopens)
        XCTAssertNotNil(pane.content, "what it showed stays, under the words")
    }

    /// A pane refused before it showed anything says why in its middle, with Close, instead of "Opening…" (MB-686: a
    /// kept Screen pane asking for `view`, which Screen had renamed `live`, said "Opening screen…" for days on the
    /// iPad, its panel without a bar). One that showed something keeps it, with why under it.
    func testARefusedOpenSaysWhyInsteadOfOpening() {
        let pane = open(Sent())
        XCTAssertNil(PaneView.failure(pane), "still opening")
        pane.refuse("\"view\" isn't one of screen's panes.")
        XCTAssertEqual(PaneView.failure(pane), "\"view\" isn't one of screen's panes.")

        let gone = open(Sent())
        gone.receive(PaneFrames.ctl("pane_12", "closed", ["reason": "node_gone"]))
        XCTAssertEqual(PaneView.failure(gone), "The machine's node went offline.", "closed before it opened")

        let page = open(Sent())
        page.receive(PaneFrames.opened("pane_12", "page"))
        page.receive(PaneFrames.ctl("pane_12", "closed", ["reason": "node_gone"]))
        XCTAssertEqual(PaneView.failure(page), "The machine's node went offline.", "a page with no file yet showed nothing")

        let shown = open(Sent())
        shown.receive(PaneFrames.opened("pane_12", "blocks"))
        shown.receive(PaneFrames.set("pane_12", seq: 0, blocks: [PaneFrames.text("t", "one")]))
        shown.close()
        XCTAssertNil(PaneView.failure(shown), "what it showed stays, with why under it")
    }

    /// The refused pane as a panel draws it, with Close, by day and by night, as PNGs in PANEFAIL_RENDER_DIR
    /// (TEST_RUNNER_PANEFAIL_RENDER_DIR on the iPad), `panefail-*`. Skipped without it.
    func testRenders() async throws {
        guard let dir = ProcessInfo.processInfo.environment["PANEFAIL_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("PANEFAIL_RENDER_DIR not set")
        }
        let pane = PaneSession(PaneOpened(id: "pane_12", extension: "screen", open: "view", machine: "nixos", state: "opening"), link: Sent())
        pane.refuse("\"view\" isn't one of screen's panes.")
        let view = PaneView(pane: pane).environment(\.paneLeave, {}).environment(AppModel())
        for dark in [false, true] {
            try await render(dir, "panefail-refused-\(dark ? "night" : "day")", view, size: CGSize(width: 760, height: 300), dark: dark)
        }
    }

    #if os(iOS)
    private func render<V: View>(_ dir: URL, _ name: String, _ view: V, size: CGSize, dark: Bool) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: size)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = dark ? .dark : .light
        window.rootViewController = UIHostingController(rootView: view.frame(width: size.width, height: size.height)
            .background(Color(uiColor: .systemBackground)).ignoresSafeArea())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(700))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let url = dir.appendingPathComponent("ipad-\(name).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }
    #else
    private func render<V: View>(_ dir: URL, _ name: String, _ view: V, size: CGSize, dark: Bool) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height)
            .background(Color(nsColor: .windowBackgroundColor)))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(700))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let url = dir.appendingPathComponent("mac-\(name).png")
        try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
        print("render:", url.path)
    }
    #endif
}
