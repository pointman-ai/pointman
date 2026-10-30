import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The stream's frames as the apps read and write them (TYPES-12): every case in proto/fixtures/stream, the cases core,
/// the node and every app check, decodes into the generated `Frame` with nothing lost, and each one an app sends is
/// what the app's own code writes. A case's `typed` is the wire.
final class StreamFrameTests: XCTestCase {
    struct Case {
        let file: String
        let name: String
        let from: String
        let typed: Any
        let today: Any?
    }

    /// proto/fixtures/stream, as the test bundle carries it: never from the checkout, which on a Mac in ~/Documents asks
    /// for access (MB-740).
    static func cases() throws -> [Case] {
        let fixtures = try XCTUnwrap(Bundle(for: StreamFrameTests.self).url(forResource: "fixtures", withExtension: nil),
                                     "no fixtures/ in the test bundle")
        let folder = fixtures.appending(path: "stream")
        let files = try FileManager.default.contentsOfDirectory(atPath: folder.path).filter { $0.hasSuffix(".json") }.sorted()
        return try files.flatMap { file -> [Case] in
            let doc = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(contentsOf: folder.appending(path: file))) as? [String: Any])
            let frames = try XCTUnwrap(doc["frames"] as? [[String: Any]], file)
            return try frames.map { f in
                Case(file: file, name: try XCTUnwrap(f["name"] as? String), from: f["from"] as? String ?? "",
                     typed: try XCTUnwrap(f["typed"], "\(file): no typed"), today: f["today"])
            }
        }
    }

    /// protobuf's JSON compared as protobuf reads it: a default (false, 0, "0", "", an empty list) is the same as one
    /// left out, a number is a number however it's written, and a time is its instant however many fraction digits
    /// it has. An empty object stays: it's how a oneof's empty message (reattach, resend) is set.
    static func canonical(_ v: Any) -> Any {
        switch v {
        case let d as [String: Any]:
            var out: [String: Any] = [:]
            for (k, x) in d {
                let c = canonical(x)
                if isDefault(c) { continue }
                out[k] = c
            }
            return out
        case let a as [Any]:
            return a.map(canonical)
        case let s as String:
            if s.count >= 20, s.dropFirst(4).first == "-", s.dropFirst(10).first == "T", let t = ProtoDates.parse(s) {
                return (t.timeIntervalSince1970 * 1000).rounded()           // to the millisecond, as core writes them
            }
            return s
        default:
            return v
        }
    }

    private static func isDefault(_ v: Any) -> Bool {
        switch v {
        case let n as NSNumber: return n.doubleValue == 0
        case let s as String: return s.isEmpty || s == "0"
        case let a as [Any]: return a.isEmpty
        default: return false
        }
    }

    private func json(_ frame: Frame) throws -> Any {
        try JSONSerialization.jsonObject(with: try XCTUnwrap(StreamFrames.data(frame)))
    }

    private func assertWire(_ frame: Frame, is typed: Any, _ what: String, file: StaticString = #filePath, line: UInt = #line) throws {
        let got = Self.canonical(try json(frame)) as? NSDictionary
        let want = Self.canonical(typed) as? NSDictionary
        XCTAssertEqual(got, want, what, file: file, line: line)
    }

    func testEveryCaseDecodesWithNothingLost() throws {
        let cases = try Self.cases()
        XCTAssertGreaterThan(cases.count, 60, "the fixtures were found")
        for c in cases {
            let wire = try JSONSerialization.data(withJSONObject: c.typed)
            let frame = try XCTUnwrap(StreamFrames.frame(wire), "\(c.file) · \(c.name): didn't decode")
            let kinds = try XCTUnwrap(try json(frame) as? [String: Any]).keys
            XCTAssertEqual(kinds.count, 1, "\(c.file) · \(c.name): one kind set, \(kinds.sorted())")
            try assertWire(frame, is: c.typed, "\(c.file) · \(c.name): written back as it came")
        }
    }

    /// A kind, an op or a field this app doesn't know reads as unset and is skipped, never refused.
    func testWhatThisAppDoesntKnowIsSkipped() throws {
        let unknown = try XCTUnwrap(StreamFrames.frame(Data(#"{"somethingNew": {"x": 1}}"#.utf8)))
        XCTAssertEqual(unknown, Frame(), "a kind it doesn't know: none set")
        let op = try XCTUnwrap(StreamFrames.frame(Data(#"{"termCtl": {"terminal": {"id": "term_7"}, "spin": {"fast": true}}}"#.utf8)))
        XCTAssertEqual(op.termCtl, .init(terminal: .init("term_7")), "an op it doesn't know: the control with none set")
        let field = try XCTUnwrap(StreamFrames.frame(Data(#"{"term": {"terminal": {"id": "term_7"}, "seq": "3", "data": "AA==", "colour": "red"}}"#.utf8)))
        XCTAssertEqual(StreamFrames.number(field.term?.seq), 3)
        XCTAssertNil(StreamFrames.frame(Data("not json".utf8)))
    }

    /// What the app writes for the terminal's frames it sends, as the fixtures have them.
    @MainActor
    func testWhatTheAppSendsForATerminal() throws {
        let cases = try Self.cases().filter { $0.from == "app" }
        func typed(_ file: String, _ name: String) throws -> Any {
            try XCTUnwrap(cases.first { $0.file == file && $0.name == name }, "\(file) · \(name)").typed
        }
        try assertWire(StreamFrames.hello(app: "Mac", version: "2.1"), is: typed("hello.json", "app from now"), "hello")
        try assertWire(TermFrame.term("term_7", seq: 0, data: "q83vASNFZ4mrze8BI0VniQ=="), is: typed("term.json", "app to node"), "term")
        try assertWire(TermFrame.control("term_7", try XCTUnwrap(TermControl.resize(cols: 100, rows: 30).ctl)),
                       is: typed("term_ctl.json", "resize"), "resize")
        try assertWire(TermFrame.control("term_7", try XCTUnwrap(TermControl.keys(true).ctl)), is: typed("term_ctl.json", "keys"), "keys")
        try assertWire(TermFrame.close("term_7", "closed in the app"), is: typed("term_ctl.json", "close"), "close")
        try assertWire(TermFrame.control("term_7", .init(reattach: .init())), is: typed("term_ctl.json", "reattach"), "reattach")
        XCTAssertNil(TermControl.driver(handle: "scene", until: 1, mode: .type).ctl, "a driver goes only sealed")
    }

    /// The terminal's frames from the node and core, read as the session reads them.
    func testWhatATerminalReads() throws {
        let cases = try Self.cases()
        func frame(_ file: String, _ name: String) throws -> Frame {
            let c = try XCTUnwrap(cases.first { $0.file == file && $0.name == name }, "\(file) · \(name)")
            return try XCTUnwrap(StreamFrames.frame(try JSONSerialization.data(withJSONObject: c.typed)))
        }
        let term = try frame("term.json", "node to app")
        XCTAssertEqual(StreamFrames.number(term.term?.seq), 41)
        XCTAssertEqual(StreamFrames.number(try frame("term.json", "app to node").term?.seq), 0, "seq 0 is left out")
        let opened = try XCTUnwrap(try frame("term_ctl.json", "opened").termCtl?.opened)
        XCTAssertEqual(opened.cols, 100)
        XCTAssertEqual(DirectInfo(opened.direct), DirectInfo(port: 7431, addrs: ["192.168.1.20", "fe80::1%en0"], iroh: "k3jd8s2l",
                                                              relay: "https://euw1-1.relay.iroh.network/"))
        XCTAssertEqual(DirectInfo(try frame("term_ctl.json", "direct where").termCtl?.direct?.direct)?.iroh, "k3jd8s2l")
        XCTAssertNil(DirectInfo(try frame("term_ctl.json", "direct").termCtl?.direct?.direct), "only `on`: nowhere new")
        let driver = try XCTUnwrap(try frame("term_ctl.json", "driver").termCtl?.driver)
        XCTAssertEqual(driver.agent?.name, "scene")
        XCTAssertEqual(driver.until, Date(timeIntervalSince1970: 1791043600))
        XCTAssertEqual(BoardV1.word(driver.mode, "DRIVER_MODE_"), "type")
        XCTAssertNil(try frame("term_ctl.json", "driver: nobody").termCtl?.driver?.agent)
        XCTAssertEqual(try frame("term_ctl.json", "resumed").termCtl?.resumed?.epoch, 2)
        XCTAssertNotNil(try frame("term_ctl.json", "away").termCtl?.away)
        XCTAssertEqual(try frame("welcome.json", "app").appWelcome?.keepsShells, true)
    }

    /// Core turns down a hello it can't take in the stream's shape from before the switch, so an app from before can
    /// say why too: its words are what this app shows. A frame in today's shape is no refusal.
    func testAHelloTurnedDownIsReadInTheOldShape() throws {
        let error = try XCTUnwrap(try Self.cases().first { $0.file == "error.json" })
        let old = try JSONSerialization.data(withJSONObject: try XCTUnwrap(error.today))
        XCTAssertEqual(StreamFrames.refusal(old), "core speaks protocol [1]; say hello with one of them")
        let update = Data(#"{"t": "error", "error": "Pointman needs an update to talk to this server."}"#.utf8)
        XCTAssertEqual(StreamFrames.refusal(update), "Pointman needs an update to talk to this server.")
        XCTAssertNil(StreamFrames.refusal(try JSONSerialization.data(withJSONObject: error.typed)), "the typed error isn't the old one")
        XCTAssertNil(StreamFrames.refusal(Data(#"{"t": "welcome"}"#.utf8)))
    }
}
