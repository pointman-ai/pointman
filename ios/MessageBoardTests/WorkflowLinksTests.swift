import SwiftUI
import XCTest
@testable import MessageBoard

/// Workflows as references (MB-657): a workflow's id or link in a post reads as its pill, with what it is now (On or Off, a
/// draft waiting, its last run), from a Linked's summary or the Workflows list, and an older core's answers still show the
/// words as written; its link opens the Workflows list's editor on it, a run's on its Log. Renders of the chip in each
/// state, by day and night, go to WORKFLOW_CHIP_RENDER_DIR (TEST_RUNNER_WORKFLOW_CHIP_RENDER_DIR); without it, skipped.
@MainActor
final class WorkflowLinksTests: XCTestCase {
    override func setUp() {
        WorkflowStates.shared.reset()
    }

    override func tearDown() {
        WorkflowStates.shared.reset()
    }

    // MARK: links and routes

    func testLinksNameAWorkflowByIdOrNameAndARun() {
        XCTAssertEqual(WorkflowRefs.link(URL(string: "pointman://workflow/flow_12")!), .init(workflow: "flow_12"))
        XCTAssertEqual(WorkflowRefs.link(URL(string: "pointman://workflow/canary")!), .init(workflow: "canary"))
        XCTAssertEqual(WorkflowRefs.link(URL(string: "pointman://workflow/flow_12?run=flowrun_3")!), .init(workflow: "flow_12", run: 3))
        XCTAssertEqual(WorkflowRefs.link(URL(string: "messageboard://workflow/flow_12?run=7")!), .init(workflow: "flow_12", run: 7))
        XCTAssertEqual(WorkflowRefs.link(URL(string: "pointman://workflow/flow_12?run=flowrun_0")!), .init(workflow: "flow_12"),
                       "no run 0: the workflow alone")
        XCTAssertNil(WorkflowRefs.link(URL(string: "pointman://workflow/")!))
        XCTAssertNil(WorkflowRefs.link(URL(string: "pointman://item/MB-12")!))
        XCTAssertNil(WorkflowRefs.link(URL(string: "https://pointman.ai/workflow/flow_12")!))

        XCTAssertEqual(WorkflowRefs.url("flow_12").absoluteString, "pointman://workflow/flow_12")
        XCTAssertEqual(WorkflowRefs.url("flow_12", run: 3).absoluteString, "pointman://workflow/flow_12?run=flowrun_3")
    }

    func testTheirLinksAreRoutes() {
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://workflow/flow_12")!), .workflow("flow_12"))
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://workflow/canary?run=flowrun_3")!), .workflow("canary", run: 3))
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://item/MB-12")!), .item("MB-12"), "the others as before")
    }

    // MARK: the finder

    func testIdsAndAddressesInTextBecomeLinks() {
        XCTAssertEqual(WorkflowRefs.linkify("Switched flow_12 on."),
                       "Switched [flow_12](pointman://workflow/flow_12) on.")
        XCTAssertEqual(WorkflowRefs.linkify("Its log: pointman://workflow/flow_12?run=flowrun_9."),
                       "Its log: [flow_12 · run 9](pointman://workflow/flow_12?run=flowrun_9).")
        XCTAssertEqual(WorkflowRefs.linkify("pointman://workflow/canary"), "[canary](pointman://workflow/canary)")
        XCTAssertEqual(WorkflowRefs.linkify("(pointman://workflow/flow_4 runs now)"),
                       "([flow_4](pointman://workflow/flow_4) runs now)", "in brackets too")
        // left alone: code, a link already, a word or path with it inside, a run nobody said whose it is
        for text in ["`flow_12`", "[the canary](pointman://workflow/flow_12)", "my_flow_12", "src/flow_12", "flow_0",
                     "flowrun_5", "workflow_runs", "https://example.com/flow_12"] {
            XCTAssertEqual(WorkflowRefs.linkify(text), text, text)
        }
        XCTAssertEqual(WorkflowRefs.linkify("flowrun_5 failed", run: { $0 == 5 ? "flow_12" : nil }),
                       "[flowrun_5](pointman://workflow/flow_12?run=flowrun_5) failed", "a run whose workflow a Linked gave")
    }

    func testPreviewsShortenTheirAddresses() {
        XCTAssertEqual(PostLinks.shorten("Failed: pointman://workflow/flow_12?run=flowrun_9."), "Failed: flow_12 · run 9.")
        XCTAssertEqual(PostLinks.shorten("see [it](pointman://workflow/flow_12)"), "see [it](pointman://workflow/flow_12)",
                       "a link's own words stay as they are")
    }

    func testAPostsTextDrawsThemAsPills() {
        let attributed = MessageText.attributed("Canary flow_12 failed, see pointman://workflow/flow_12?run=flowrun_3")
        XCTAssertTrue(PillText.has(attributed))
        XCTAssertEqual(WorkflowRefs.links(in: attributed).map(\.absoluteString),
                       ["pointman://workflow/flow_12", "pointman://workflow/flow_12?run=flowrun_3"])
        XCTAssertFalse(PillText.has(MessageText.attributed("No workflow here, MB-12 maybe")))
    }

    // MARK: both shapes

    /// A newer core: ObjectId.workflow on a text's ref, the workflow and its run in Linked, which every pill then shows.
    func testLinkedsWorkflowSummariesAreWhatPillsShow() async throws {
        let linked = try BoardV1.decode(Components.Schemas.Linked.self, from: Data(#"""
        {"workflows": [{"id": {"value": "flow_12"}, "name": "canary", "title": "Canary", "on": true, "draft": true,
                        "lastRun": "STATE_FAILED", "lastRunAt": "2026-10-26T14:00:00Z"}],
         "workflowRuns": [{"id": {"value": "flowrun_3"}, "workflow": {"value": "flow_12"}, "title": "Canary",
                           "state": "STATE_RUNNING", "at": "2026-10-26T14:05:00Z"},
                         {"id": {"value": "flowrun_8"}, "workflow": {"value": "flow_20"}, "title": "Nightly digest",
                          "state": "STATE_WAITING", "at": "2026-10-26T14:06:00Z"}]}
        """#.utf8))
        let l = Linked(linked)
        XCTAssertEqual(l.workflow(.init(value: "flow_12"))?.title, "Canary")
        XCTAssertEqual(l.workflowRuns["flowrun_3"]?.workflow?.value, "flow_12")
        let ref = try BoardV1.decode(Components.Schemas.TextRef.self, from: Data(#"""
        {"start": 7, "end": 14, "written": "flow_12", "object": {"workflow": {"value": "flow_12"}}, "state": "STATE_OPEN"}
        """#.utf8))
        XCTAssertEqual(ref.object?.workflow?.value, "flow_12")

        try await until { WorkflowStates.shared.look("flow_12") != nil }      // Linked's init tells the store
        let look = try XCTUnwrap(WorkflowStates.shared.look(for: URL(string: "pointman://workflow/flow_12")!))
        XCTAssertEqual(look, WorkflowLook(id: "flow_12", name: "canary", title: "Canary", on: true, draft: true, lastRun: "failed",
                                          lastRunAt: look.lastRunAt))
        XCTAssertEqual(WorkflowStates.shared.look("canary")?.id, "flow_12", "by its name too")
        XCTAssertEqual(WorkflowStates.shared.look(for: URL(string: "pointman://workflow/flow_12?run=flowrun_3")!)?.lastRun, "running",
                       "a run's link shows that run")
        XCTAssertEqual(WorkflowStates.workflow(ofRun: 3), "flow_12")
        // a run whose workflow's summary didn't come: its own title and state, neither on nor off (loupe, 22629 [22747])
        let run = try XCTUnwrap(WorkflowStates.shared.look(for: URL(string: "pointman://workflow/flow_20?run=flowrun_8")!))
        XCTAssertEqual(run.title, "Nightly digest")
        XCTAssertEqual(run.lastRun, "waiting")
        XCTAssertEqual(run.tone, "workflow")
        XCTAssertNil(run.stateWord, "neither on nor off")
        XCTAssertEqual(run.words, "last run waiting")
        XCTAssertNil(WorkflowStates.shared.look(for: URL(string: "pointman://workflow/flow_20")!), "the workflow alone: not known")
    }

    func testATitleElseItsName() throws {
        let s = try BoardV1.decode(Components.Schemas.WorkflowSummary.self,
                                   from: Data(#"{"id": {"value": "flow_4"}, "name": "ci-failed", "title": "", "on": false}"#.utf8))
        XCTAssertEqual(WorkflowLook(s)?.title, "ci-failed")
        XCTAssertEqual(WorkflowLook(s)?.stateWord, "off")
    }

    /// An older core: a text's ref with no object, no summaries. The written id still links, and its pill shows it as
    /// written until the list says more.
    func testAnOlderCoresAnswersStillShowTheWords() throws {
        let ref = try BoardV1.decode(Components.Schemas.TextRef.self, from: Data(#"""
        {"start": 7, "end": 14, "written": "flow_12", "state": "STATE_OPEN"}
        """#.utf8))
        XCTAssertNil(ref.object?.workflow)
        XCTAssertEqual(ref.written, "flow_12")
        let l = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Data(#"{"members": []}"#.utf8)))
        XCTAssertTrue(l.workflows.isEmpty)
        XCTAssertNil(WorkflowStates.shared.look(for: URL(string: "pointman://workflow/flow_12")!))
        let attributed = MessageText.attributed("Canary is flow_12")
        XCTAssertEqual(String(attributed.characters), "Canary is flow_12", "the words as written")
        XCTAssertEqual(WorkflowRefs.links(in: attributed).map(\.absoluteString), ["pointman://workflow/flow_12"])
    }

    func testTheListsRowsAreLearnedByIdAndName() {
        let rows = [BoardV1.WorkflowListed(name: "canary", title: "Canary", on: true, trigger: "canary", revision: 3, liveRevision: 2,
                                           lastRun: "done", lastRunAt: 1_793_000_000, id: "flow_12"),
                    BoardV1.WorkflowListed(name: "ci-failed", title: "CI failed", on: false, trigger: "webhook", revision: 1)]
        WorkflowStates.shared.learn(rows.map(WorkflowLook.init))
        XCTAssertEqual(WorkflowStates.shared.look("flow_12")?.name, "canary")
        XCTAssertEqual(WorkflowStates.shared.look("canary")?.draft, true, "revision 3 waits beside 2")
        XCTAssertEqual(WorkflowStates.shared.look("ci-failed")?.on, false)
        XCTAssertNil(WorkflowStates.shared.look("ci-failed")?.id, "an older core's row has no id")
    }

    // MARK: what it shows

    func testItsStateInMarksAndWords() {
        var look = WorkflowLook(id: "flow_12", name: "canary", title: "Canary", on: true)
        XCTAssertEqual(look.tone, "open")
        XCTAssertNil(look.run)
        XCTAssertEqual(look.words, "on")
        look.lastRun = "done"
        XCTAssertEqual(look.run?.icon, "checkmark")
        look.lastRun = "failed"
        XCTAssertEqual(look.run?.icon, "xmark")
        XCTAssertEqual(look.run?.tone, "closed")
        look.lastRun = "running"
        XCTAssertEqual(look.run?.spins, true)
        look.lastRun = "queued"
        XCTAssertEqual(look.run?.spins, true)
        look.lastRun = "waiting"
        XCTAssertEqual(look.run?.icon, "hourglass")
        look.on = false
        look.draft = true
        look.lastRun = "failed"
        XCTAssertEqual(look.tone, "off")
        XCTAssertEqual(look.words, "off, draft waiting, last run failed")
    }

    // MARK: the Log

    func testALogsLinesOpenWhatTheyName() {
        let line = WorkflowLogLinks.linked(Workflows.stepLine("posted post 1234 and woke @scene"))
        let links = line.runs.compactMap { run in run.link.map { ($0.absoluteString, String(line[run.range].characters)) } }
        XCTAssertEqual(links.map(\.0), ["pointman://message/1234", "pointman://member/scene"])
        XCTAssertEqual(links.first?.1, "post 1234")
        let waiting = WorkflowRun(id: 3, state: "waiting", startedAt: 0, waiting: .object(["ask": .string("post_77"), "step": .string("ask_1")]))
        XCTAssertEqual(waiting.waitingPost, 77)
        XCTAssertNil(WorkflowRun(id: 4, state: "done", startedAt: 0).waitingPost)
    }

    // MARK: Needs you

    func testANeedsYouRecordFromAWorkflowNamesIt() {
        func record(_ id: String, app: String? = "workflows") -> NeedRecord {
            NeedRecord(id: id, state: "error", app: app, version: 1, updatedAt: 0)
        }
        XCTAssertEqual(WorkflowRefs.workflow(of: record("workflows/canary")), "canary", "a failed run")
        XCTAssertEqual(WorkflowRefs.workflow(of: record("workflows/canary/draft")), "canary", "an agent's draft")
        XCTAssertNil(WorkflowRefs.workflow(of: record("agents/scene/ask")))
        XCTAssertNil(WorkflowRefs.workflow(of: record("workflows/canary", app: "claude-code")), "another program's")
        // core sends no node for its own cards: "workflows" isn't a machine (MB-677)
        XCTAssertNil(record("workflows/canary").machine)
        XCTAssertNil(record("workflows/canary/draft", app: nil).machine)
        XCTAssertTrue(NeedsRecordRow.refs(record("workflows/canary")).isEmpty, "its chip opens it; nothing else named")
        XCTAssertEqual(record("workflows/canary", app: "claude-code").machine, "workflows", "another program's, on a machine of that name")
    }

    // MARK: opening

    func testALinksAskOpensTheEditorOnItsRun() async throws {
        WorkflowStates.shared.learn([WorkflowLook(id: "flow_12", name: "canary", title: "Canary", on: true)])
        WorkflowStates.shared.asked = .init(workflow: "flow_12", run: 3)
        let taken = await WorkflowStates.shared.take(nil)
        let editor = try XCTUnwrap(taken)
        XCTAssertEqual(editor.name, "canary")
        XCTAssertEqual(editor.page, .log)
        XCTAssertEqual(editor.runShown, 3)
        XCTAssertNil(WorkflowStates.shared.asked, "taken once")
        let again = await WorkflowStates.shared.take(nil)
        XCTAssertNil(again)

        WorkflowStates.shared.asked = .init(workflow: "canary")
        let takenByName = await WorkflowStates.shared.take(nil)
        let byName = try XCTUnwrap(takenByName)
        XCTAssertEqual(byName.page, .make)

        var said: String?
        WorkflowStates.shared.asked = .init(workflow: "flow_99")
        let gone = await WorkflowStates.shared.take(nil) { said = $0 }
        XCTAssertNil(gone)
        XCTAssertEqual(said, "That workflow isn't here, or isn't yours to see")
    }

    // MARK: renders

    /// The chip in each state, alone and in a post's text, by day and by night.
    func testRenderTheChips() async throws {
        guard let dir = ProcessInfo.processInfo.environment["WORKFLOW_CHIP_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("WORKFLOW_CHIP_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let states: [(String, WorkflowLook?)] = [
            ("Not known yet", nil),
            ("On", WorkflowLook(id: "flow_1", name: "canary", title: "Canary", on: true)),
            ("On, passed", WorkflowLook(id: "flow_2", name: "deploy", title: "Deploy core", on: true, lastRun: "done")),
            ("On, failed", WorkflowLook(id: "flow_3", name: "ci-failed", title: "CI failed", on: true, lastRun: "failed")),
            ("On, running", WorkflowLook(id: "flow_4", name: "nightly", title: "Nightly digest", on: true, lastRun: "running")),
            ("On, waiting", WorkflowLook(id: "flow_5", name: "triage", title: "Triage", on: true, lastRun: "waiting")),
            ("On, draft waiting", WorkflowLook(id: "flow_6", name: "standup", title: "Standup", on: true, draft: true, lastRun: "done")),
            ("Off", WorkflowLook(id: "flow_7", name: "stripe", title: "Stripe refunds", on: false)),
            ("Off, failed", WorkflowLook(id: "flow_8", name: "old", title: "Old webhook", on: false, lastRun: "failed")),
        ]
        WorkflowStates.shared.learn(states.compactMap(\.1))
        let text = "flow_1 is on, flow_3 failed again (pointman://workflow/flow_4 runs now) and flow_7 is off; "
            + "flow_6 has a draft waiting, and [the old one](pointman://workflow/flow_8) can go. flow_99 isn't known yet."
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for (scheme, name) in [(ColorScheme.light, "light"), (.dark, "dark")] {
            let view = VStack(alignment: .leading, spacing: Space.m) {
                ForEach(Array(states.enumerated()), id: \.offset) { _, s in
                    HStack {
                        Text(s.0).font(.caption).foregroundStyle(.secondary).frame(width: 110, alignment: .leading)
                        WorkflowChip(look: s.1, written: s.1?.name ?? "flow_99", url: WorkflowRefs.url(s.1?.id ?? "flow_99"))
                    }
                }
                Divider()
                Text("In a post").font(.caption).foregroundStyle(.secondary)
                LivePillText(attributed: MessageText.attributed(text))
            }
            .padding(Space.l)
            .frame(width: 380, alignment: .topLeading)
            .background(scheme == .dark ? Color.black : Color.white)
            .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 3
            let url = dir.appendingPathComponent("\(device)-workflow-chips-\(name).png")
            try XCTUnwrap(renderer.uiImage?.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    private func until(_ done: () -> Bool) async throws {
        for _ in 0..<50 where !done() { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(done())
    }
}
