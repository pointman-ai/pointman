import SwiftUI
import XCTest
@testable import MessageBoard

/// Part B's rows open what they name (MB-660; James, channel 22216 [22626]: "every place in the ui that references an
/// object, including in chat messages, should be clickable to go to that thing"): a status line's people and offline
/// machine, a todo's links, an agent's arrival, a Needs you record and a pin, each linked or in its row's menu.
@MainActor
final class RefRowsTests: XCTestCase {
    /// each linked run's words and where it goes
    private func links(_ s: AttributedString) -> [String: URL] {
        var out: [String: URL] = [:]
        for run in s.runs { if let url = run.link { out[String(s[run.range].characters)] = url } }
        return out
    }

    func testAStatusLineNamesItsOfflineMachineAndFindsPeopleByName() {
        let offline = StatusLine(handle: "gantt", name: "Gantt", state: "offline", since: 0)
        XCTAssertTrue(offline.words(machine: "mac-m4").hasPrefix("its machine mac-m4 is offline"))
        let drawn = links(offline.linked(now: 60, machine: "mac-m4"))
        XCTAssertEqual(drawn["Gantt"], Ref.member("gantt"))
        XCTAssertEqual(drawn["mac-m4"], Ref.machine("mac-m4"))
        // a machine is named only when it's what's offline
        let working = StatusLine(handle: "gantt", name: "Gantt", state: "working", doing: "Reading", since: 0, run: 7)
        XCTAssertNil(links(working.linked(now: 60, machine: "mac-m4"))["mac-m4"])

        let waiting = StatusLine(handle: "gantt", name: "Gantt", state: "waiting", since: 0, waitingOn: ["Loupe"])
        XCTAssertEqual(links(waiting.linked(now: 60, handle: { $0 == "Loupe" ? "loupe" : nil }))["Loupe"], Ref.member("loupe"))
        XCTAssertNil(links(waiting.linked(now: 60))["Loupe"], "no handle sent and none found: words")

        XCTAssertEqual(working.refs(here: 1, machine: nil, handle: { _ in nil }).map(\.url), [Ref.member("gantt"), Ref.run("7")])
        let elsewhere = StatusLine(handle: "gantt", name: "Gantt", state: "offline", since: 0, channel: 40)
        XCTAssertEqual(elsewhere.refs(here: 1, machine: "mac-m4", handle: { _ in nil }).map(\.url),
                       [Ref.member("gantt"), Ref.channel(40), Ref.machine("mac-m4")])
    }

    func testAWaitOrALatePromiseCitesItsPostAsALink() {
        let waiting = StatusLine(handle: "gantt", name: "Gantt", state: "waiting", since: 0, waitingOn: ["Loupe"], post: 100245)
        XCTAssertTrue(waiting.words().hasSuffix(" since \(StatusLine.clock(0)) · [100245]"))
        XCTAssertEqual(links(waiting.linked(now: 60))["[100245]"], Ref.message(100245))
        XCTAssertEqual(waiting.label, "Gantt, waiting for Loupe since \(StatusLine.clock(0)), post 100245")
        let late = StatusLine(handle: "gantt", name: "Gantt", state: "overdue", since: 0, expectBy: 0, run: 7, post: 100245)
        XCTAssertTrue(late.words(now: 600).hasSuffix("said it'd report by \(StatusLine.clock(0)) · [100245]"))
        XCTAssertEqual(links(late.cited(now: 600))["[100245]"], Ref.message(100245), "a run's warm row links it too")
        XCTAssertEqual(late.refs(here: 1, machine: nil, handle: { _ in nil }).last?.url, Ref.message(100245))
        XCTAssertEqual(Ref.message(100245).absoluteString, "pointman://message/100245", "the link a [100245] in a post opens")
        XCTAssertFalse(StatusLine(handle: "gantt", name: "Gantt", state: "waiting", since: 0).words().contains("["))
    }

    func testATodoOffersItsOwnLinkThenEachInItsText() {
        var text = AttributedString("read this and that")
        text[text.range(of: "this")!].link = URL(string: "https://example.com/a")
        text[text.range(of: "that")!].link = Ref.item("MB-12")
        XCTAssertTrue(TodoText.links(in: text))
        XCTAssertFalse(TodoText.links(in: AttributedString("no links")))
        let refs = TodoText.refs("pointman://channel/40", in: text)
        XCTAssertEqual(refs.map(\.url), [URL(string: "pointman://channel/40")!, URL(string: "https://example.com/a")!, Ref.item("MB-12")])
        XCTAssertEqual(refs.first?.title, "its link")
        XCTAssertEqual(TodoText.refs(nil, in: text).count, 2)
    }

    func testAnAgentsArrivalLinksTheAgentWhoBroughtItAndTheMachine() {
        let e = TelemetryEvent(at: "2026-10-26T14:00:00Z", what: "spawned", agent: "refboard", by: "refconvo", how: "/spawn",
                               machine: "mac-m4", channel: "ch_22629")
        let detail = links(AgentEventRow.linked(AgentEventRow.detail(e), e))
        XCTAssertEqual(detail["@refconvo"], Ref.member("refconvo"))
        XCTAssertEqual(detail["mac-m4"], Ref.machine("mac-m4"))
        XCTAssertEqual(links(AgentEventRow.linked(AgentEventRow.headline(e), e))["@refboard"], Ref.member("refboard"))
        XCTAssertEqual(AgentEventRow.refs(e).map(\.url),
                       [Ref.member("refboard"), Ref.member("refconvo"), Ref.machine("mac-m4"), Ref.channel(22629)])
    }

    func testANeedsRecordNamesItsChannelAgentAndMachine() {
        let r = NeedRecord(id: "mac-m4/sessions/scene/permission", state: "blocked", version: 1, updatedAt: 0, channel: 40)
        XCTAssertEqual(NeedsRecordRow.refs(r).map(\.url), [Ref.channel(40), Ref.member("scene"), Ref.machine("mac-m4")])
        let core = NeedRecord(id: "core/builds/7", state: "error", version: 1, updatedAt: 0)
        XCTAssertTrue(NeedsRecordRow.refs(core).isEmpty, "nothing named: nothing offered")
    }

    func testAPinNamesItsAuthorChannelAndLinks() {
        let pin = PostPin(post: 5, channel: 40, withThread: false, pinnedAt: 0, author: "loupe", authorLabel: "@loupe",
                          excerpt: "see https://example.com/a", channelTitle: "Refs", missing: false)
        let urls = pin.refs.map(\.url)
        XCTAssertEqual(Array(urls.prefix(2)), [Ref.member("loupe"), Ref.channel(40)])
        XCTAssertTrue(urls.contains(URL(string: "https://example.com/a")!))
        let gone = PostPin(post: 6, channel: 40, withThread: false, pinnedAt: 0, author: nil, authorLabel: "someone",
                           excerpt: "see https://example.com/a", channelTitle: "Refs", missing: true)
        XCTAssertEqual(gone.refs.map(\.url), [Ref.channel(40)], "a deleted post's words aren't offered")
    }

    func testAnExtensionTargetTakesItsOwnId() {
        XCTAssertEqual(RefTarget.ext("jamescalam/youtube").url, Ref.ext("youtube"))
        XCTAssertEqual(RefTarget.ext("linear").title, "linear")
        XCTAssertEqual(RefTarget.run(5611).url, Ref.run("run_5611"))
    }
}
