import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The panes' frames against stream.proto's fixtures (proto/fixtures/stream: pane, pane_ctl, panes_held; StreamFrameTests
/// decodes every case): each frame an app sends is what the panes' own code writes, compared as protobuf reads JSON
/// (StreamFrameTests.canonical), and each one from the node or core reads as a pane takes it.
@MainActor
final class PaneFramesTests: XCTestCase {
    final class Sent: PaneLink {
        var frames: [Frame] = []
        func send(_ frame: Frame) { frames.append(frame) }
    }

    static func cases(_ file: String) throws -> [StreamFrameTests.Case] {
        try StreamFrameTests.cases().filter { $0.file == file }
    }

    static func typed(_ file: String, _ name: String) throws -> Any {
        try XCTUnwrap(try cases(file).first { $0.name == name }, "\(file) · \(name)").typed
    }

    static func frame(_ file: String, _ name: String) throws -> Frame {
        try XCTUnwrap(StreamFrames.frame(try JSONSerialization.data(withJSONObject: try typed(file, name))), "\(file) · \(name)")
    }

    private func assertWire(_ frame: Frame?, is typed: Any, _ what: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let got = StreamFrameTests.canonical(PaneFrames.json(try XCTUnwrap(frame, what, file: file, line: line))) as? NSDictionary
        XCTAssertEqual(got, StreamFrameTests.canonical(typed) as? NSDictionary, what, file: file, line: line)
    }

    /// A live blocks pane, pane_12, on `link`.
    private func live(_ link: Sent, format: String = "blocks") -> PaneSession {
        let pane = PaneSession(PaneOpened(id: "pane_12", extension: "github", machine: "mac-m4", state: "opening"), link: link)
        pane.receive(PaneFrames.opened("pane_12", format))
        return pane
    }

    /// Every frame the fixtures have an app send, from the panes' own code.
    func testWhatTheAppSendsForAPane() async throws {
        XCTAssertEqual(try Self.cases("pane.json").filter { $0.from == "app" }.map(\.name), ["input", "input: a board's move"])

        let link = Sent()
        let pane = live(link)
        for _ in 0..<6 { pane.send(.scrollEnd(block: "more")) }
        pane.send(.tap(block: "approve"))
        try assertWire(link.frames.last, is: try Self.typed("pane.json", "input"), "a tap, seq 6")
        pane.send(.move(item: "ENG-1", to: "Done"))
        try assertWire(link.frames.last, is: try Self.typed("pane.json", "input: a board's move"), "a board's move, seq 7")

        pane.resend()
        try assertWire(link.frames.last, is: try Self.typed("pane_ctl.json", "resend"), "resend")
        let page = live(link, format: "page")
        async let first = page.get("index.html")
        try await Task.sleep(for: .milliseconds(20))
        async let second = page.get("assets/app.js")
        try await Task.sleep(for: .milliseconds(20))
        try assertWire(link.frames.last, is: try Self.typed("pane_ctl.json", "get"), "get, the second ask")
        page.close()
        _ = try? await first
        _ = try? await second
        try assertWire(link.frames.last, is: try Self.typed("pane_ctl.json", "close"), "close")

        // the apps know what's in front by channel, item and agent: a place in a file (path, line, end) is an editor's
        let context = PaneContext(channel: "thr_4159", item: "MB-321", agent: "@scene")
        pane.context(context)
        var editors = try XCTUnwrap(try Self.typed("pane_ctl.json", "context") as? [String: Any])
        var ctl = try XCTUnwrap(editors["paneCtl"] as? [String: Any]), said = try XCTUnwrap(ctl["context"] as? [String: Any])
        var looked = try XCTUnwrap(said["context"] as? [String: Any])
        for key in ["path", "line", "end"] { XCTAssertNotNil(looked.removeValue(forKey: key), key) }
        said["context"] = looked
        ctl["context"] = said
        editors["paneCtl"] = ctl
        try assertWire(link.frames.last, is: editors, "context")
        pane.context(PaneContext())
        XCTAssertEqual(PaneFrames.json(try XCTUnwrap(link.frames.last)) as NSDictionary,
                       ["paneCtl": ["pane": ["id": "pane_12"], "context": [:]]] as NSDictionary, "looking at nothing: none said")
    }

    /// panes_held, from the hub: the ids it holds, and none as no field at all.
    func testWhatTheHubSaysItHolds() async throws {
        let socket = PaneHubTests.FakeSocket(), none = PaneHubTests.FakeSocket()
        defer { [socket, none].forEach { $0.close() } }                     // its reader ends, and the hub with it
        let first = PaneRequest(ext: "github", open: "view", target: .object(["n": .number(1)]))
        let hub = PaneHub(connect: { socket }, open: { r in
            if r == first { try await Task.sleep(for: .milliseconds(100)) }       // answers after the second
            return PaneOpened(id: r == first ? "pane_12" : "pane_159", extension: r.ext, machine: "mac-m4", state: "open")
        })
        async let one = hub.open(first)
        async let two = hub.open(PaneRequest(ext: "github", open: "view", target: .object(["n": .number(2)])))
        let slots = try await [one, two]
        XCTAssertEqual(socket.sent.filter { $0.panesHeld != nil }.count, 1, "said once, when no open was out")
        try assertWire(socket.sent.first { $0.panesHeld != nil }, is: try Self.typed("panes_held.json", "panes_held"), "both")
        slots.forEach(hub.close)

        let away = PaneHub(connect: { none }, open: { r in PaneOpened(extension: r.ext, state: "away") })
        let slot = try await away.open(PaneRequest(ext: "github", open: "view", target: .object([:])))
        let held = try XCTUnwrap(none.sent.first { $0.panesHeld != nil })
        try assertWire(held, is: try Self.typed("panes_held.json", "none"), "none")
        XCTAssertEqual(PaneFrames.json(held) as NSDictionary, ["panesHeld": [:]] as NSDictionary, "no empty list on the wire")
        away.close(slot)                                                     // its retry stops with no pane waiting
    }

    /// The node's and core's frames, as a pane takes them.
    func testWhatAPaneReads() throws {
        let link = Sent()
        let pane = live(link)
        pane.receive(try Self.frame("pane.json", "set typed blocks"))
        XCTAssertEqual(pane.content, .array([
            .object(["type": .string("heading"), "id": .string("h"), "text": .string("PR 42"), "level": .number(2)]),
            .object(["type": .string("stack"), "id": .string("s"), "children": .array([
                .object(["type": .string("text"), "id": .string("why"), "markdown": .string("Fixes the **keeper**.")])])])]))
        pane.receive(try Self.frame("pane.json", "edit blocks"))
        XCTAssertEqual(pane.content, .array([
            .object(["type": .string("text"), "id": .string("h"), "markdown": .string("PR 42 · merged")]),
            .object(["type": .string("text"), "id": .string("note"), "markdown": .string("Shipped.")]),
            .object(["type": .string("text"), "id": .string("why"), "markdown": .string("Fixes the **keeper**.")])]),
                       "replaced, inserted after h, moved after note, its stack removed")
        XCTAssertFalse(pane.stale)
        pane.receive(try Self.frame("pane.json", "edit items"))
        XCTAssertTrue(pane.stale, "no table t here: dropped whole, and asked again")
        XCTAssertNotNil(link.frames.last?.paneCtl?.resend)
        let refused = live(Sent())
        refused.receive(try Self.frame("pane.json", "refused"))
        XCTAssertEqual(refused.refusal, "Linear decides when parents close")

        let board = live(Sent(), format: "board")
        board.receive(try Self.frame("pane.json", "set board"))
        XCTAssertEqual(PaneBoard(try XCTUnwrap(board.content))?.raw["ENG-1"]?["title"], .string("Keeper"), "the board as it came")

        let page = live(Sent(), format: "blocks")
        page.receive(try Self.frame("pane_ctl.json", "opened page"))
        XCTAssertEqual(page.format, .page)
        XCTAssertEqual(page.pagePath, "index.html")
        XCTAssertEqual(page.title, "Rota")
        page.receive(try Self.frame("pane_ctl.json", "title"))
        XCTAssertEqual(page.title, "PR 42 · merged")
        page.receive(try Self.frame("pane_ctl.json", "closed"))
        XCTAssertEqual(page.phase, .closed(PaneSession.reason("the extension stopped")))

        let video = try XCTUnwrap(try Self.frame("pane_ctl.json", "opened video").paneCtl?.opened)
        XCTAssertEqual(VideoInfo(video.video), VideoInfo(codec: "mjpeg", width: 1920, height: 1080, fps: 30), "opus sound isn't played")
        XCTAssertEqual(DirectInfo(video.direct)?.port, 7431)
        let call = live(Sent())
        call.receive(try Self.frame("pane_ctl.json", "opened call"))
        XCTAssertEqual(call.format, .call, "a call's format, which the call view draws (VOICE-10)")
        let opened = try XCTUnwrap(try Self.frame("pane_ctl.json", "opened call").paneCtl?.opened)
        XCTAssertEqual(CallInfo(opened.call), CallInfo(down: .init(rate: 48000), up: .init(rate: 16000)), "Opus down at 48 kHz, up at 16")
        XCTAssertEqual(DirectInfo(opened.direct)?.iroh, "k3jd8s2l")

        let away = live(Sent())
        away.receive(try Self.frame("pane.json", "set typed blocks"))
        away.receive(try Self.frame("pane_ctl.json", "closed from core, as of"))
        XCTAssertEqual(away.phase, .away(asOf: ProtoDates.parse("2026-10-24T00:37:46.042Z")))

        let control = PaneControl()
        control.controlled(try XCTUnwrap(try Self.frame("pane_ctl.json", "controlled").paneCtl?.controlled),
                           now: Date(timeIntervalSince1970: 1791040000))
        XCTAssertEqual(control.grant?.person, "james")
        XCTAssertEqual(control.grant?.device, "macbook-pro", "the device as core names it")
        XCTAssertEqual(control.grant?.until, Date(timeIntervalSince1970: 1791043600))
        control.controlled(try XCTUnwrap(try Self.frame("pane_ctl.json", "controlled: nobody").paneCtl?.controlled))
        XCTAssertNil(control.grant)
        XCTAssertEqual(control.problem, "control is off")
        XCTAssertNil(DirectInfo(try Self.frame("pane_ctl.json", "direct").paneCtl?.direct?.direct), "only `on`: nowhere new")
    }
}
