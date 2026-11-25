import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The engagement log's one helper (Support/Engagements.swift; channel 9495): a visit's seconds leave out the time
/// the app was behind or in the background and the screen covered, each open gets one close, a note says where a
/// visit came from, and the end seen is said. On a clock the tests move and a core that records what it's sent.
/// Compiled into the Mac's tests too.
@MainActor
final class EngagementsTests: XCTestCase {
    private var now: TimeInterval = 0
    private var sent: [Engagements.Call] = []
    /// opens core takes (else it answers nil, as when the open failed), and how many it's had
    private var answers = true
    private var opens = 0

    private func log() -> Engagements {
        Engagements(send: { [unowned self] call in
            sent.append(call)
            guard case .open = call else { return nil }
            opens += 1
            return answers ? "eng_\(opens)" : nil
        }, clock: { [unowned self] in now })
    }

    private var closes: [Engagements.Call] { sent.filter { if case .close = $0 { true } else { false } } }

    func testDwellLeavesOutTimeAwayAndCovered() async {
        let log = log()
        log.note(.channel(7), .list)
        let visit = log.open("thr_7")
        now = 10; log.pause(true)              // the Mac app behind another for 100 s
        now = 110; log.pause(false)
        now = 115; log.hide(visit)              // covered (a file of its own on top) for 85 s
        now = 200; log.show(visit)
        now = 205; log.close(visit)
        await log.sent()
        XCTAssertEqual(sent, [.open(subject: "thr_7", from: .init(source: .list)),
                              .close(id: "eng_1", dwell: 20, readToEnd: false)])
    }

    func testBackgroundClosesAndBackOpensAgain() async {
        let log = log()
        log.note(.channel(3), .push)
        let visit = log.open("thr_3")
        now = 12; log.wentAway()                // closed at once: the app may not come back
        await log.sent()
        XCTAssertEqual(closes, [.close(id: "eng_1", dwell: 12, readToEnd: false)])
        now = 500; log.cameBack()               // still on screen: a new visit, back to the app rather than sent to it
        now = 503; log.close(visit)
        await log.sent()
        XCTAssertEqual(sent, [.open(subject: "thr_3", from: .init(source: .push)),
                              .close(id: "eng_1", dwell: 12, readToEnd: false),
                              .open(subject: "thr_3", from: .other),
                              .close(id: "eng_2", dwell: 3, readToEnd: false)])
    }

    func testOneClosePerOpen() async {
        let log = log()
        let visit = log.open("thr_1")
        now = 4
        log.close(visit)
        log.close(visit)                        // the screen's keeper and a replacement both closing it
        log.wentAway()
        log.cameBack()                          // over: it doesn't open again
        log.show(visit)
        await log.sent()
        XCTAssertEqual(sent, [.open(subject: "thr_1", from: .other), .close(id: "eng_1", dwell: 4, readToEnd: false)])

        sent = []                               // covered when the app went: closed once, and not again when it goes
        let covered = log.open("item_9")
        log.hide(covered)
        log.wentAway()
        log.cameBack()
        log.close(covered)
        await log.sent()
        XCTAssertEqual(sent.count, 2)
        XCTAssertEqual(closes.count, 1)
    }

    func testCoveredWhileAwayOpensWhenShown() async {
        let log = log()
        log.note(.channel(2), .search, query: "render queue")
        let visit = log.open("thr_2")
        log.hide(visit)
        log.wentAway()
        log.cameBack()                          // not on screen: nothing yet
        await log.sent()
        XCTAssertEqual(sent.count, 2)
        now = 50; log.show(visit)               // back on screen: its new visit, its search's words not counted twice
        now = 58; log.close(visit)
        await log.sent()
        XCTAssertEqual(sent.suffix(2), [.open(subject: "thr_2", from: .other), .close(id: "eng_2", dwell: 8, readToEnd: false)])
    }

    func testNotesSayWhereFrom() async {
        let log = log()
        log.note(.channel(5, focus: 40), .search, query: "  deploy logs ")
        log.note(.item("MB-14"), .mention, query: "dropped: not a search")
        log.note(.oldChannel(2), .list)            // not a visit's
        log.note(.channel(6), .link)
        _ = log.open("thr_5")
        _ = log.open("MB-14")
        _ = log.open("thr_5")                   // a note's taken once
        now = Engagements.noteFor + 1
        _ = log.open("thr_6")                   // too long ago: not from there
        await log.sent()
        XCTAssertEqual(sent, [.open(subject: "thr_5", from: .init(source: .search, query: "deploy logs")),
                              .open(subject: "MB-14", from: .init(source: .mention)),
                              .open(subject: "thr_5", from: .other),
                              .open(subject: "thr_6", from: .other)])
    }

    func testRowsOfferWhereFrom() async {
        let log = log()
        log.offer(.channel(11), .search, query: "gpu")      // rows on screen: a search's, a channel's
        log.offer(.channel(12), .list)
        log.offer(.channel(13), .list)
        log.note(.channel(12), .link)                        // a note says better than a row
        _ = log.open("thr_11")
        _ = log.open("thr_12")
        _ = log.open("thr_11")                              // taken once (back on screen, the row offers again)
        log.withdraw(.channel(13))                           // its row went before the channel came on screen
        now = Engagements.offerFor - 0.5
        _ = log.open("thr_13")
        log.offer(.channel(14), .list)
        log.withdraw(.channel(14))
        now += Engagements.offerFor + 1                     // gone too long: not from there
        _ = log.open("thr_14")
        await log.sent()
        XCTAssertEqual(sent, [.open(subject: "thr_11", from: .init(source: .search, query: "gpu")),
                              .open(subject: "thr_12", from: .init(source: .link)),
                              .open(subject: "thr_11", from: .other),
                              .open(subject: "thr_13", from: .init(source: .list)),
                              .open(subject: "thr_14", from: .other)])
    }

    func testReadToEnd() async {
        let log = log()
        let visit = log.open("thr_8")
        log.atEnd(visit, true)
        log.atEnd(visit, false)                 // seen once is enough
        log.wentAway()
        await log.sent()
        log.cameBack()                          // its new visit hasn't seen the end (it's not on screen now)
        log.close(visit)
        await log.sent()
        XCTAssertEqual(closes, [.close(id: "eng_1", dwell: 0, readToEnd: true), .close(id: "eng_2", dwell: 0, readToEnd: false)])
    }

    func testFailedOpenSendsNoClose() async {
        answers = false
        let log = log()
        let visit = log.open("thr_4")
        now = 30
        log.close(visit)
        await log.sent()
        XCTAssertEqual(sent, [.open(subject: "thr_4", from: .other)])   // nothing to close, and never asked again
    }
}
