import SwiftUI
import XCTest
@testable import MessageBoard

/// Every reference on a task opens its object (MB-610; James, channel 2141 [18715]): each kind's link is the one the app
/// opens, a task's references come in its card's order with where each stands, a done or missing one still opens and
/// says so, and the status chip names what it opens. Renders of the iPhone's card and a board's cards go to
/// REFCARDS_RENDER_DIR (TEST_RUNNER_REFCARDS_RENDER_DIR); without it, skipped.
@MainActor
final class RefCardsTests: XCTestCase {
    // MARK: links

    func testEachRefGivesTheLinkTheAppOpens() {
        XCTAssertEqual(Ref.item("MB-12").absoluteString, "pointman://item/MB-12")
        XCTAssertEqual(AppModel.route(for: Ref.item("MB-12")), .item("MB-12"))
        XCTAssertEqual(AppModel.route(for: Ref.item("item_40")), .item("item_40"))          // a parent, by its id
        XCTAssertEqual(Ref.member("@Shipwright").absoluteString, "pointman://member/shipwright")
        XCTAssertEqual(AppModel.route(for: Ref.member("shipwright")), .profile("shipwright"))
        XCTAssertEqual(Ref.post(1170, channel: 40).absoluteString, "pointman://channel/40?post=1170")
        XCTAssertEqual(AppModel.route(for: Ref.post(1170, channel: 40)), .channel(40, focus: 1170))
        XCTAssertEqual(AppModel.route(for: Ref.channel(40)), .channel(40, focus: nil))
        XCTAssertEqual(AppModel.route(for: Ref.asset(12)), .asset(12, seek: nil, version: nil))
        // an id that isn't one path segment stays one, so it still opens what it names
        XCTAssertEqual(AppModel.route(for: Ref.item("A B/C")), .item("A B/C"))
    }

    /// Every kind in the interface (channel 22629 [22754]) has its exact address, and each opens its own route (MB-660).
    func testEveryKindHasItsAddressAndRoute() {
        let cases: [(URL, String, Route)] = [
            (Ref.project("MB"), "pointman://project/MB", .project("MB")),
            (Ref.machine("mac-m4"), "pointman://machine/mac-m4", .machine("mac-m4")),
            (Ref.run("5611"), "pointman://run/run_5611", .run("run_5611")),
            (Ref.run("run_5611"), "pointman://run/run_5611", .run("run_5611")),
            (Ref.ext("youtube"), "pointman://extension/youtube", .ext("youtube")),
            (Ref.pane("pane_7"), "pointman://pane/pane_7", .pane("pane_7")),
            (Ref.workflow("flow_12"), "pointman://workflow/flow_12", .workflow("flow_12")),
            (Ref.workflow("flow_12", run: 3), "pointman://workflow/flow_12?run=flowrun_3", .workflow("flow_12", run: 3)),
            (Ref.call("call_5"), "pointman://call/call_5", .call("call_5")),
            (Ref.job("9"), "pointman://job/job_9", .job("job_9")),
            (Ref.approval("apr_4"), "pointman://approval/apr_4", .approval("apr_4")),
            (Ref.needs("workflows/canary/draft"), "pointman://needs/workflows/canary/draft", .needs("workflows/canary/draft")),
            (Ref.terminal("term_42"), "pointman://terminal/term_42", .terminal("term_42")),
            (Ref.secret("github-token"), "pointman://secret/github-token", .secret("github-token")),
            (Ref.secret("2024"), "pointman://secret/2024", .secret("2024")),      // a numeric name stays a name
            (Ref.channel(3), "pointman://channel/3", .channel(3)),
            (Ref.post(32233, channel: 2800), "pointman://channel/2800?post=32233", .channel(2800, focus: 32233)),
            (Ref.thread(32206, channel: 2800), "pointman://channel/2800?thread=32206", .thread(2800, root: 32206)),
            (Ref.thread(32206, channel: 2800, post: 32233), "pointman://channel/2800?thread=32206&post=32233", .thread(2800, root: 32206, focus: 32233)),
        ]
        for (url, address, route) in cases {
            XCTAssertEqual(url.absoluteString, address)
            XCTAssertEqual(AppModel.route(for: url), route, address)
        }
        // a project's filter rides with its link, as the app holds the ids
        let filtered = Ref.project("MB", milestone: "milestone_3", label: "ios")
        XCTAssertEqual(filtered.absoluteString, "pointman://project/MB?milestone=milestone_3&label=ios")
        XCTAssertEqual(AppModel.route(for: filtered), .project("MB", filter: ProjectFilter(milestone: "milestone_3", label: "ios")))
        XCTAssertEqual(AppModel.route(for: Ref.project("MB", sprint: "sprint_2")), .project("MB", filter: ProjectFilter(sprint: "sprint_2")))
        // a post alone, as agents write it (MB-1250): the same as …/message/146274
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://post/146274")!), .post(146274))
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://post/post_146274")!), .post(146274))
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://message/146274")!), .post(146274))
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://post/latest")!))
        XCTAssertEqual(RefKind(URL(string: "pointman://post/146274")!), .post)
        // the old addresses went, with no alias
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://node/mac-m4")!))
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://machine/")!))
        XCTAssertNil(AppModel.route(for: URL(string: "pointman://thread/2800")!), "core rewrote every thread link (MB-822)")
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://message/32233")!), .post(32233), "a post by its number alone: core says where it is")
    }

    /// Each link's kind, glyph and name; anything else isn't one.
    func testEachLinkSaysItsKind() {
        XCTAssertEqual(RefKind(Ref.machine("mac-m4")), .machine)
        XCTAssertEqual(RefKind(Ref.post(1170, channel: 40)), .post)
        XCTAssertEqual(RefKind(Ref.channel(40)), .channel)
        XCTAssertEqual(RefKind(Ref.workflow("flow_12", run: 3)), .workflowRun)
        XCTAssertEqual(RefKind(Ref.ext("youtube")), .ext)
        XCTAssertEqual(RefKind(URL(string: "messageboard://message/9")!), .post)
        XCTAssertNil(RefKind(URL(string: "https://github.com/pointman-ai/pointman")!))
        XCTAssertNil(RefKind(URL(string: "pointman://settings/keys")!))
        XCTAssertEqual(RefKind.ext.name, "Extension")
        XCTAssertEqual(RefKind.machine.name, "Machine")
        XCTAssertEqual(RefTargets.symbol(Ref.machine("mac-m4")), "desktopcomputer")
        XCTAssertEqual(RefTargets.symbol(URL(string: "https://example.com")!), "safari")
    }

    /// A state reads in the interface's words, from core's enum or the app's own, with its tint, and says itself unless
    /// it's what the kind is anyway.
    func testAStateReadsInTheInterfacesWords() {
        XCTAssertEqual(RefLook(.ext, "YouTube", state: "STATE_UPDATE_WAITING").state, "update waiting")
        XCTAssertEqual(RefLook(.ext, "YouTube", state: "STATE_UNSPECIFIED").state, nil)
        XCTAssertEqual(RefLook(.workflow, "Canary", state: "On").state, "on")
        XCTAssertEqual(RefLook(.secret, "github-token", state: "not_shared_with_you").state, "not shared with you")
        XCTAssertEqual(RefLook(.machine, "mac-m4", state: "online").tone, "open")
        XCTAssertEqual(RefLook(.run, "run_5", state: "running").tone, "pending")
        XCTAssertEqual(RefLook(.job, "job_9", state: "failed").tone, "closed")
        XCTAssertEqual(RefLook(.machine, "mac-m4", state: "asleep").tone, "off")
        XCTAssertNil(RefLook(.machine, "mac-m4").tone, "a state not known yet: the accent, no word")
        XCTAssertFalse(RefLook(.machine, "mac-m4").says)
        XCTAssertFalse(RefLook(.project, "MB", state: "open").says)
        XCTAssertFalse(RefLook(.secret, "github-token", state: "stored").says)
        XCTAssertTrue(RefLook(.project, "MB", state: "archived").says)
        XCTAssertEqual(RefLook(.machine, "mac-m4", state: "online").words, "Machine mac-m4, online")
        let target = RefTarget(RefLook(.run, "Fix the build", state: "STATE_RUNNING"), Ref.run("5"))
        XCTAssertEqual([target.title, target.symbol, target.state], ["Fix the build", "play.circle", "running"])
    }

    /// What the app holds says what each is now: a machine from its nodes, a workflow from its list, an extension from the
    /// workspace's; one it doesn't know, its label alone.
    func testTheModelSaysWhatEachIsNow() {
        let model = AppModel()
        XCTAssertNil(model.look(machine: "mac-m4").state, "before Machines has loaded")
        model.nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                       NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: false)]
        XCTAssertEqual(model.look(machine: "mac-m4").state, "online")
        XCTAssertEqual(model.look(machine: "nixos").state, "offline")
        XCTAssertEqual(model.look(machine: "air").state, "gone", "a hostname no machine has now (TYPES-20)")
        XCTAssertNil(model.look(terminal: "term_42").state, "only the app that opened a terminal knows it")
        XCTAssertEqual(model.look(call: "call_5").label, "call_5")
        XCTAssertEqual(model.look(Ref.machine("nixos"), label: "nixos")?.state, "offline")
        XCTAssertEqual(model.look(Ref.job("9"), label: "job_9"), RefLook(.job, "job_9"))
        XCTAssertNil(model.look(URL(string: "https://example.com")!, label: "x"))
        let targets = model.withStates([RefTarget("mac-m4", Ref.machine("mac-m4")), RefTarget("@loupe", Ref.member("loupe"))])
        XCTAssertEqual(targets.map(\.state), ["online", nil])
        WorkflowStates.shared.reset()
        WorkflowStates.shared.learn([WorkflowLook(id: "flow_12", name: "canary", title: "Canary", on: true, draft: true,
                                                  lastRun: "failed")])
        let flow = model.look(workflow: "flow_12")
        XCTAssertEqual([flow.label, flow.state], ["Canary", "on"])
        XCTAssertEqual(flow.marks.map(\.words), ["draft waiting", "failed"])
        WorkflowStates.shared.reset()
    }

    /// A project link's filter is asked of its board; a plain one asks for the whole board again.
    func testAProjectsLinkAsksItsBoardForItsFilter() {
        let model = AppModel()
        model.open(.project("MB", filter: ProjectFilter(milestone: "milestone_3")))
        XCTAssertEqual(ProjectFilter.asked["MB"], ProjectFilter(milestone: "milestone_3"))
        model.open(.project("MB"))
        XCTAssertNil(ProjectFilter.asked["MB"])
        XCTAssertNil(ProjectFilter([URLQueryItem(name: "milestone", value: "")]), "an empty filter is none")
    }

    /// Core's references in a post's text become links before the apps' passes (MB-660): a machine, a run, a project and
    /// a task each to its address, with core's state; people, channels, code and links already written stay the apps'.
    func testCoresReferencesLinkAPostsText() throws {
        func ref(_ start: Int, _ written: String, _ object: [String: Any], state: String = "STATE_OPEN") throws -> Components.Schemas.TextRef {
            try BoardV1.decode(Components.Schemas.TextRef.self, from: Typed.json(
                ["start": start, "end": start + (written as NSString).length, "written": written, "object": object, "state": state]))
        }
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json([
            "tasks": [["id": "task_660", "ref": "MB-660", "title": "Apps"]],
            "projects": [["id": "proj_1", "key": "MB", "title": "Message board"]]])))
        let text = "Built on mac-m4 by run_5611 for MB, see MB-660, @loupe and `mac-m4`."
        let refs = PostRefs.of([
            try ref(9, "mac-m4", ["machine": ["name": "mac-m4"]]),
            try ref(19, "run_5611", ["run": ["id": "run_5611"]]),
            try ref(32, "MB", ["project": ["id": "proj_1"]]),
            try ref(40, "MB-660", ["task": ["id": "task_660"]], state: "STATE_DONE"),
            try ref(48, "@loupe", ["member": ["id": "mem_290"]]),
            try ref(60, "mac-m4", ["machine": ["name": "mac-m4"]]),                       // in code: left alone
            try ref(0, "Built", ["task": ["id": "task_9"]], state: "STATE_NO_ACCESS"),   // not yours: words only
        ], block: nil, linked: linked)
        XCTAssertEqual(refs.map(\.url.absoluteString), ["pointman://machine/mac-m4", "pointman://run/run_5611", "pointman://project/MB",
                                                        "pointman://item/MB-660", "pointman://machine/mac-m4"])
        XCTAssertEqual(refs[3].look.state, "done")
        XCTAssertEqual(PostRefs.linkify(text, refs),
                       "Built on [mac-m4](pointman://machine/mac-m4) by [run_5611](pointman://run/run_5611) for "
                       + "[MB](pointman://project/MB), see [MB-660](pointman://item/MB-660), @loupe and `mac-m4`.")
        // words an edit changed since core read them are left to the apps' passes
        XCTAssertEqual(PostRefs.linkify("Built on mac-m5", [refs[0]]), "Built on mac-m5")
        // drawn: the machine's link opens it, and it's a pill with its state
        PostRefs.note(refs, for: text)
        let attributed = MessageText.attributed(text)
        let urls = attributed.runs[\.link].compactMap { url, _ in url?.absoluteString }
        XCTAssertTrue(urls.contains("pointman://machine/mac-m4"))
        XCTAssertTrue(urls.contains("pointman://run/run_5611"))
        XCTAssertTrue(PillText.has(attributed))
        PostRefs.note([], for: text)
    }

    /// MB-659's kinds: each by its proto id, with its summary's state in the interface's words; a secret by its name.
    func testMB659KindsLinkWithTheirState() throws {
        defer { MachineNames.shared.forget() }       // machine_7 is nixos only here
        func ref(_ written: String, _ object: [String: Any]) throws -> Components.Schemas.TextRef {
            try BoardV1.decode(Components.Schemas.TextRef.self, from: Typed.json(
                ["start": 0, "end": (written as NSString).length, "written": written, "object": object, "state": "STATE_OPEN"]))
        }
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json([
            "extensions": [["id": "youtube", "name": "YouTube", "state": "STATE_READY", "update": "0.4.1"]],
            "calls": [["id": "call_5", "state": "STATE_LIVE", "members": [["id": "mem_1"], ["id": "mem_2"]]]],
            "jobs": [["id": "job_9", "kind": "youtube.upload", "state": "STATE_CANCELLED"]],
            "approvals": [["id": "apr_4", "summary": "Run deploy.sh", "state": "STATE_PENDING"]],
            "needRecords": [["id": "workflows/canary/draft", "title": "Canary's draft", "state": "STATE_BLOCKED"]],
            "secrets": [["id": "secret_4", "name": "github-token", "shared": false]],
            "machines": [["id": "machine_7", "name": "nixos", "online": false]],
            "runs": [["id": "run_5611", "state": "STATE_CANCELLING"]],
            "projects": [["id": "proj_2", "key": "OLD", "archived": true]]])))
        let refs = PostRefs.of([
            try ref("youtube", ["extension": ["id": "youtube"]]),
            try ref("call_5", ["call": ["id": "call_5"]]),
            try ref("job_9", ["job": ["id": "job_9"]]),
            try ref("apr_4", ["approval": ["id": "apr_4"]]),
            try ref("the draft", ["needRecord": ["id": "workflows/canary/draft"]]),
            try ref("github-token", ["secret": ["id": "secret_4", "name": "github-token"]]),
            try ref("nixos", ["machine": ["id": "machine_7", "name": "nixos"]]),
            try ref("run_5611", ["run": ["id": "run_5611"]]),
            try ref("OLD", ["project": ["id": "proj_2"]]),
        ], block: nil, linked: linked)
        XCTAssertEqual(refs.map(\.url.absoluteString), [
            "pointman://extension/youtube", "pointman://call/call_5", "pointman://job/job_9", "pointman://approval/apr_4",
            "pointman://needs/workflows/canary/draft", "pointman://secret/github-token", "pointman://machine/machine_7",
            "pointman://run/run_5611", "pointman://project/OLD"])
        XCTAssertEqual(refs.map(\.look.label), ["YouTube", "Call · 2 in", "youtube.upload", "Run deploy.sh", "Canary's draft",
                                                "github-token", "nixos", "run_5611", "OLD"])
        XCTAssertEqual(refs.map(\.look.state), ["update waiting", "live", "stopped", "waiting", "open", "not shared with you",
                                                "offline", "stopping", "archived"])
    }

    /// A board link pasted bare reads as what it names, for every kind (BoardLinks); a secret's pointer stays its chip.
    func testABareBoardLinkReadsAsItsName() {
        XCTAssertEqual(BoardLinks.label("pointman://machine/mac-m4"), "mac-m4")
        XCTAssertEqual(BoardLinks.label("pointman://run/run_5611"), "run_5611")
        XCTAssertEqual(BoardLinks.label("pointman://project/MB?milestone=milestone_3"), "MB")
        XCTAssertEqual(BoardLinks.label("pointman://item/MB-660"), "MB-660")
        XCTAssertEqual(BoardLinks.label("pointman://needs/workflows/canary/draft"), "Needs you · draft")
        XCTAssertEqual(BoardLinks.linkify("on pointman://machine/mac-m4."), "on [↗ mac-m4](pointman://machine/mac-m4).")
        XCTAssertEqual(BoardLinks.linkify("pointman://secret/github-token"), "pointman://secret/github-token")
    }

    /// The state chip, each kind in each of its states, by day and by night (MB-660), to REFCARDS_RENDER_DIR.
    func testRenderRefChips() throws {
        guard let dir = ProcessInfo.processInfo.environment["REFCARDS_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("REFCARDS_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let rows: [(String, [RefLook])] = [
            ("project", [RefLook(.project, "MB", state: "open"), RefLook(.project, "OLD", state: "archived")]),
            ("machine", ["online", "asleep", "offline", "updating"].map { RefLook(.machine, "mac-m4", state: $0) }),
            ("run", ["running", "waiting", "done", "failed", "stopped"].map { RefLook(.run, "Fix the build", state: $0) }),
            ("extension", ["on", "off", "update waiting", "not installed"].map { RefLook(.ext, "YouTube", state: $0) }),
            ("pane", ["open", "closed"].map { RefLook(.pane, "Trace", state: $0) }),
            ("workflow", [RefLook(.workflow, "Canary", state: "on"),
                          RefLook(.workflow, "Canary", state: "off"),
                          RefLook(WorkflowLook(id: "flow_12", title: "Canary", on: true, draft: true, lastRun: "done"))]),
            ("workflow run", ["queued", "running", "waiting", "done", "failed"].map { RefLook(.workflowRun, "Canary · run 3", state: $0) }),
            ("call", [RefLook(.call, "Call · 3 in", state: "live"), RefLook(.call, "Call", state: "ended"),
                      RefLook(.call, "Call", state: "missed")]),
            ("job", ["queued", "running", "done", "failed"].map { RefLook(.job, "youtube.upload", state: $0) }),
            ("approval", ["waiting", "approved", "denied", "expired"].map { RefLook(.approval, "Run deploy.sh", state: $0) }),
            ("needs", ["open", "done", "dismissed"].map { RefLook(.needs, "Canary's draft", state: $0) }),
            ("terminal", ["live", "ended", "on another device"].map { RefLook(.terminal, "zsh on mac-m4", state: $0) }),
            ("secret", ["stored", "not shared with you", "missing"].map { RefLook(.secret, "github-token", state: $0) }),
            ("no state yet", [RefLook(.machine, "nixos"), RefLook(.task, "MB-660"), RefLook(.member, "@loupe")]),
        ]
        for (scheme, name) in [(ColorScheme.light, "light"), (.dark, "dark")] {
            let view = VStack(alignment: .leading, spacing: 10) {
                ForEach(rows, id: \.0) { kind, looks in
                    HStack(spacing: 6) {
                        Text(kind).font(.caption).foregroundStyle(.secondary).frame(width: 84, alignment: .leading)
                        ForEach(Array(looks.enumerated()), id: \.offset) { _, look in RefChip(look, url: Ref.machine("x")) }
                    }
                }
                HStack(spacing: 6) {
                    Text("small").font(.caption).foregroundStyle(.secondary).frame(width: 84, alignment: .leading)
                    RefChip(RefLook(.machine, "mac-m4", state: "online"), small: true)
                    RefChip(RefLook(.run, "Fix the build", state: "failed"), small: true)
                    RefChip(RefLook(.task, "MB-660", state: "open"), small: true)
                }
            }
            .padding(16)
            .frame(width: 900, alignment: .topLeading)
            .background(scheme == .dark ? Color.black : Color.white)
            .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let url = dir.appendingPathComponent("ref-chips-\(name).png")
            try XCTUnwrap(renderer.uiImage?.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    // MARK: a task's references

    func testATasksReferencesComeInItsCardsOrderEachWithItsLink() throws {
        let epic = try Self.epic(Typed.epic(40, "Voice calls with agents", ref: "VOICE-1", project: 10))
        let agc = try Self.task(Typed.task(69, "Live clients", ref: "AGC-69", project: 11))
        let card = try Self.task(Typed.task(6, "Live agent sessions", ref: "VOICE-6", project: 10,
                                            work: ["needs": [Typed.id("task", 69), Typed.id("task", 999)],
                                                   "owner": Typed.id("mem", 4), "doers": [Typed.id("mem", 4)],
                                                   "reviewers": [Typed.id("mem", 5), Typed.id("mem", 4)],
                                                   "body": "Only clients flagged live (AGC-69) can join. Moved from MB-563.",
                                                   "links": ["https://github.com/pointman-ai/pointman/pull/42"]],
                                            extra: ["epic": Typed.id("epic", 40)]),
                                 linked: Self.voiceLinked)
        let known = [epic, agc]
        let refs = TaskReferences.of(card, find: { r in known.first { $0.id == r || $0.ref == r } }, missing: ["MB-999"],
                                     name: { $0 == "shipwright" ? "Shipwright" : nil }, keys: ["VOICE", "AGC", "MB"])
        XCTAssertEqual(refs.map { "\($0.role) \($0.name)" }, [
            "Needs AGC-69", "Needs item_999", "Under VOICE-1", "In its words MB-563",  // AGC-69 in its words is a Need already
            "Owner @boardsmith", "Reviewer @shipwright", "Link pointman #42",           // the owner once, though doing and reviewing it
        ])
        XCTAssertEqual(refs.map { $0.url?.absoluteString }, [
            "pointman://item/AGC-69", nil, "pointman://item/VOICE-1", "pointman://item/MB-563",
            "pointman://member/boardsmith", "pointman://member/shipwright", "https://github.com/pointman-ai/pointman/pull/42",
        ])
        // item_999 has no summary: another workspace's, not yours to see (TYPES-11: /v1 said what was written, SEC-4)
        XCTAssertEqual(refs.map(\.standing), [.open, .noAccess, .open, .unknown, .open, .open, .open])
        XCTAssertEqual(refs[0].note, "Live clients · Todo")
        XCTAssertEqual(refs[5].title, "Shipwright")
    }

    /// A ref core hasn't for you is still a link to its card (which says it isn't there), and its row says so.
    func testAMissingRefStillOpensAndSaysSo() throws {
        let card = try Self.task(Typed.task(6, "Live agent sessions", ref: "VOICE-6", work: ["body": "Needs MB-999 first."]))
        let ref = try XCTUnwrap(TaskReferences.of(card, missing: ["MB-999"], keys: ["MB"]).first)
        XCTAssertEqual(ref.standing, .missing)
        XCTAssertEqual(ref.url.flatMap(AppModel.route(for:)), .item("MB-999"))
        XCTAssertEqual(ref.note, "Not found: deleted, or not yours to see")
        let row = ReferencePicker.row(ref)
        XCTAssertEqual(row.title, "MB-999")
        XCTAssertEqual(row.detail, "In its words · not found")
        XCTAssertNil(row.unavailable, "it can still be picked, and opens")
    }

    func testADoneRefSaysItsDone() throws {
        let card = try Self.task(Typed.task(6, "Live agent sessions", ref: "VOICE-6",
                                            work: ["needs": [Typed.id("task", 12)]]),
                                 linked: Typed.linkedItems(tasks: [Typed.taskSummary(12, "Clients say what they are", "Done", "done",
                                                                                     ref: "AGC-12")]))
        let ref = try XCTUnwrap(TaskReferences.of(card).first)
        XCTAssertEqual(ref.standing, .done)
        XCTAssertEqual(ref.note, "Clients say what they are · Done")
        XCTAssertEqual(ref.url, Ref.item("AGC-12"))
    }

    /// Refs not loaded are fetched once: one core has comes in (as a task, the first level a ref is asked as), one it
    /// hasn't is missing, after the task's and the epic's calls both say so.
    func testLookUpTakesWhatCoreHasAndMarksTheRestMissing() async throws {
        let asked = Locked<[String]>([])
        let model = try await Self.model(answer: { path in
            asked.withLock { $0.append(path) }
            if path.components(separatedBy: "?")[0] == Typed.path("/tasks/AGC-69") {
                return (200, Typed.string(["task": Typed.task(69, "Live clients", ref: "AGC-69", project: 11), "linked": Self.voiceLinked]))
            }
            return nil
        })
        guard let api = model.api else { return XCTFail("an API") }
        await model.projects.lookUp(["AGC-69", "MB-999", "AGC-69"], api: api, ws: "ws_1")
        XCTAssertEqual(model.projects.item("AGC-69")?.title, "Live clients")
        XCTAssertEqual(model.projects.missing, ["MB-999"])
        await model.projects.lookUp(["AGC-69", "MB-999"], api: api, ws: "ws_1")
        let lookups = asked.withLock { $0 }.filter { $0.hasSuffix("/AGC-69") || $0.hasSuffix("/MB-999") }
        XCTAssertEqual(lookups.count, 3, "each looked up once: \(lookups)")
        XCTAssertEqual(Set(lookups), [Typed.path("/tasks/AGC-69"), Typed.path("/tasks/MB-999"), Typed.path("/epics/MB-999")])
    }

    // MARK: each field, from its id and the answer's summaries

    /// Every field that names something reads through its accessor as the views key on it: the handle, ref, id, key or
    /// name, from its typed id and the summaries its answer linked; a sprint's and a milestone's names from their lists.
    func testEachFieldReadsFromItsIdAndWhatItsAnswerLinked() throws {
        let item = try Self.full()
        XCTAssertEqual(item.ownerHandle, "loupe")
        XCTAssertEqual(item.doerHandles, ["boardsmith"])
        XCTAssertEqual(item.reviewerHandles, ["shipwright", "loupe"])
        XCTAssertEqual(item.workingHandles, ["boardsmith"])
        XCTAssertEqual(item.parentKey, "item_40")
        XCTAssertEqual(item.projectKey, "VOICE")
        XCTAssertEqual(item.milestoneName, "Beta")
        XCTAssertEqual(item.sprintName, "Sprint 41")
        XCTAssertEqual(item.needKeys, ["AGC-69", "item_999"])
        XCTAssertEqual(item.relateRefs.map(\.key), ["VOICE-7"])
        XCTAssertEqual(item.duplicateKeys, ["MB-3"])
        XCTAssertEqual(ProjectsModel.original(of: item), "MB-3")
        XCTAssertEqual(item.linkStrings, ["https://github.com/pointman-ai/pointman/pull/42"])
        XCTAssertEqual(item.labelNames, ["voice", "node"])
        XCTAssertEqual(item.channelKey, "ch_868")
        XCTAssertEqual(ProjectItemView.number(item.channelKey), 868)
        XCTAssertTrue(item.needRefs.allSatisfy(\.resolved))
        XCTAssertEqual(item.needRefs.map(\.state), [.done, .noAccess])
        XCTAssertTrue(item.waitingOnRefs.isEmpty, "typed /v1 has no waiting_on: its attention and needs say it")
        // a lead and a channel are a project's
        let project = try XCTUnwrap(BoardV1.Item(BoardV1.decode(Components.Schemas.Project.self, from: Typed.json(
            Typed.project(10, key: "VOICE", title: "Voice calls", work: ["channel": Typed.id("ch", 3)], extra: ["lead": Typed.id("mem", 1)]))),
                                                 linked: Linked(BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Self.voiceLinked)))))
        XCTAssertEqual(project.leadHandle, "james")
        XCTAssertEqual(project.channelKey, "ch_3")
        XCTAssertEqual(project.projectKey, nil, "a project isn't in one")
        XCTAssertEqual(project.ref, "VOICE")
    }

    /// Drawn from the typed answer: done looks closed, one that's not yours shows only its id (no title, no address,
    /// can't be picked), one not found still opens, a person and a link open where they say.
    func testRefsAreDrawnByTheirState() throws {
        let refs = TaskReferences.of(try Self.full(), missing: ["SEC-4"], keys: ["VOICE", "AGC", "MB", "SEC"])
        let needs = refs.filter { $0.role == "Needs" }
        XCTAssertEqual(needs.map(\.name), ["AGC-69", "item_999"])
        XCTAssertEqual(needs.map(\.standing), [.done, .noAccess])
        XCTAssertEqual(needs.map(\.closed), [true, true])
        XCTAssertEqual(needs[0].title, "Live clients")
        XCTAssertEqual(needs[0].note, "Live clients · Done")
        XCTAssertEqual(needs[0].column, .done)
        XCTAssertNil(needs[1].title, "never a title it isn't yours to see")
        XCTAssertNil(needs[1].url)
        XCTAssertEqual(needs[1].note, "Not yours to see")
        XCTAssertNotNil(ReferencePicker.row(needs[1]).unavailable)
        XCTAssertNil(ReferencePicker.row(needs[0]).unavailable)
        let gone = try XCTUnwrap(refs.first { $0.name == "SEC-4" })        // named in its words, and core said not found
        XCTAssertEqual(gone.standing, .missing)
        XCTAssertEqual(gone.note, TaskReference.notFound)
        XCTAssertEqual(gone.url, Ref.item("SEC-4"), "a missing one still opens, and its card says so")
        let under = try XCTUnwrap(refs.first { $0.role == "Under" })
        XCTAssertEqual(under.name, "VOICE-1")
        XCTAssertEqual(under.title, "Voice calls with agents")
        XCTAssertEqual(under.url, Ref.item("VOICE-1"))
        XCTAssertEqual(refs.filter { $0.kind == .person }.map(\.name), ["@loupe", "@boardsmith", "@shipwright"])
        XCTAssertEqual(refs.first { $0.kind == .person }?.url, Ref.member("loupe"))
        XCTAssertEqual(refs.first { $0.kind == .link }?.name, "pointman #42")
    }

    /// What it waits on, once the app has it, is what the status chip names and opens: a person it waits on, or a task
    /// it needs. (typed /v1 has no waiting_on, so the app sets these itself: TYPES-11.)
    func testTheStatusChipNamesWhatItWaitsOn() throws {
        var item = try Self.full()
        item.workingRefs = []                           // no one at work on it, which the chip would say first
        item.attention = ["waiting"]
        item.waitingOnRefs = [item.ownerRef].compactMap { $0 }
        XCTAssertEqual(CardStatus.of(item, me: "james")?.text, "Waiting on loupe")
        XCTAssertEqual(CardStatus.of(item, me: "james")?.link, Ref.member("loupe"))
        item.waitingOnRefs = [ItemRef(item: 69, ref: "AGC-69", title: "Live clients", category: "CATEGORY_TODO", linked: true)]
        item.attention = ["blocked"]
        XCTAssertEqual(CardStatus.of(item, me: "james")?.text, "Needs AGC-69")
        XCTAssertEqual(CardStatus.of(item, me: "james")?.link, Ref.item("AGC-69"))
    }

    /// An item comes back as it was through JSON.
    func testAnItemWithRefsRoundTrips() throws {
        let item = try Self.full()
        let again = try JSONDecoder().decode(BoardV1.Item.self, from: JSONEncoder().encode(item))
        XCTAssertEqual(again, item)
        XCTAssertEqual(again.needRefs, item.needRefs)
    }

    // MARK: the status chip

    func testTheStatusChipOpensWhatItNames() throws {
        let blocked = try Self.task(Typed.task(6, "t", ref: "VOICE-6", work: ["needs": [Typed.id("task", 69)],
                                                                             "attention": ["ATTENTION_BLOCKED"]]),
                                    linked: Self.voiceLinked)
        XCTAssertEqual(CardStatus.of(blocked, me: "james")?.text, "Needs AGC-69")
        XCTAssertEqual(CardStatus.of(blocked, me: "james")?.link, Ref.item("AGC-69"))
        let working = try Self.task(Typed.task(7, "t", ref: "VOICE-7", work: ["working": [Typed.id("mem", 5)]]), linked: Self.voiceLinked)
        XCTAssertEqual(CardStatus.of(working, me: "james")?.link, Ref.member("shipwright"))
        let waiting = try Self.task(Typed.task(8, "t", ref: "VOICE-8", work: ["reviewers": [Typed.id("mem", 3)],
                                                                             "attention": ["ATTENTION_WAITING"]]),
                                    linked: Self.voiceLinked)
        XCTAssertEqual(CardStatus.of(waiting, me: "james").map { StatusChip.named($0) }, "loupe's profile")
        let mine = try Self.task(Typed.task(9, "t", "In review", "review", ref: "VOICE-9", work: ["reviewers": [Typed.id("mem", 1)]]),
                                 linked: Self.voiceLinked)
        XCTAssertNil(CardStatus.of(mine, me: "james")?.link, "Waiting on you names nothing else to open")
    }

    func testOpenAReferenceIsAskedForTheTaskAndListsItsReferences() async throws {
        let model = try await Self.model(answer: { _ in nil })
        model.projects.took(try Self.task(Typed.task(6, "Live agent sessions", ref: "VOICE-6",
                                                     work: ["needs": [Typed.id("task", 69)], "owner": Typed.id("mem", 4)]),
                                          linked: Self.voiceLinked))
        XCTAssertEqual(model.references(of: "VOICE-6").map(\.name), ["AGC-69", "@boardsmith"])
        model.askReferences("VOICE-6")
        XCTAssertEqual(model.taskAsked?.kind, .references)
        XCTAssertEqual(model.taskAsked?.item, "item_6")
        XCTAssertEqual(model.taskAsked.map(ReferencePicker.title), "VOICE-6 refers to…")
    }

    // MARK: renders

    /// The iPhone's task card as in James's screenshot (channel 2141 [18715]), by day and by night: its Needs pill, its
    /// people, what it's under and each thing it needs as links, one done and one not found; its references' picker; and
    /// a board's cards with their faces and status chips.
    func testRenderTaskCard() async throws {
        guard let dir = ProcessInfo.processInfo.environment["REFCARDS_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("REFCARDS_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = try await Self.voiceBoard()
        try await shoot("card", in: dir, height: 1420) {         // the whole card, down to its Activity
            AnyView(NavigationStack { ProjectItemView(id: "VOICE-6") }.environment(model).environment(Self.tiles()).lookScheme())
        }
        try await shoot("card-references", in: dir, wait: 1.5) {
            let ask = TaskAsk(kind: .references, item: "item_6", ref: "VOICE-6", title: "Live agent sessions")
            return AnyView(ReferencePicker(ask: ask).environment(model).lookScheme())
        }
        for (scheme, name) in [(ColorScheme.light, "light"), (.dark, "dark")] {
            let cards = ["item_6", "item_7", "item_8"].compactMap { model.projects.items[$0] }
            let view = VStack(alignment: .leading, spacing: Space.s) { ForEach(cards, id: \.id) { ProjectCard(item: $0) } }
                .padding(Space.l)
                .frame(width: 330, alignment: .topLeading)
                .background(scheme == .dark ? Color.black : Color(white: 0.95))
                .environment(model)
                .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 3
            let url = dir.appendingPathComponent("iphone-board-cards-\(name).png")
            try XCTUnwrap(renderer.uiImage?.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 3, height: CGFloat? = nil,
                       _ screen: @escaping () async throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            if let height { window.frame = CGRect(x: 0, y: 0, width: window.frame.width, height: height) }
            window.rootViewController = UIHostingController(rootView: try await screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    private static func tiles() -> TouchTiles {
        let kept = UserDefaults(suiteName: "refcards-render") ?? .standard
        kept.removePersistentDomain(forName: "refcards-render")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    // MARK: a stand-in core

    /// VOICE's board as James's screenshot has it: VOICE-6 needs AGC-69 (open), AGC-12 (done) and item_999 (another
    /// workspace's), under VOICE-1, owned by boardsmith and reviewed by shipwright, moved to Todo by james; VOICE-7
    /// shipwright's at work on; VOICE-8 waits on loupe's review.
    private static func voiceBoard() async throws -> AppModel {
        let card = Typed.task(6, "Node: live agent sessions for the voice extension, shown as runs (\"in a call in #channel\")",
                              ref: "VOICE-6", project: 10, kind: "feature", work: [
                                "needs": [Typed.id("task", 69), Typed.id("task", 12), Typed.id("task", 999)],
                                "owner": Typed.id("mem", 4), "reviewers": [Typed.id("mem", 5)],
                                "body": "The node starts each agent's call session the way it starts every run: the same hooks, account, servers and identity, forked from its session. It's registered as a run, so it shows in the node's sessions and in Active Agents, and Stop ends it.\n\n**Done when:** a live session takes words mid-turn, streams text and stops on request, shows as a run, and is tested. Only clients flagged `live` (AGC-69) can join.\n\nMoved from MB-563.",
                                "attention": ["ATTENTION_BLOCKED"], "target": ["year": 2026, "month": 10, "day": 23], "labels": ["voice", "node"],
                                "doneWhen": ["pr.merged", "deploy.succeeded"], "createdAt": "2026-10-19T14:00:00Z", "updatedAt": "2026-10-21T14:00:00Z"],
                              extra: ["epic": Typed.id("epic", 40)])
        let others = [
            Typed.task(7, "Calls show who's speaking", "In progress", "active", ref: "VOICE-7", project: 10, kind: "feature",
                       work: ["owner": Typed.id("mem", 4), "reviewers": [Typed.id("mem", 5)], "working": [Typed.id("mem", 5)]]),
            Typed.task(8, "The huddle's transcript in its channel", "In review", "review", ref: "VOICE-8", project: 10,
                       work: ["owner": Typed.id("mem", 3), "reviewers": [Typed.id("mem", 3)], "attention": ["ATTENTION_WAITING"]]),
        ]
        let epic = Typed.epic(40, "Voice calls with agents: a huddle where you talk naturally with one or more of them", "In progress",
                              "active", ref: "VOICE-1", project: 10)
        let tasks = ["task_6": card, "VOICE-6": card, "task_7": others[0], "task_8": others[1],
                     "AGC-69": Typed.task(69, "Clients flagged live can join a call", ref: "AGC-69", project: 11),
                     "AGC-12": Typed.task(12, "Clients say what they are", "Done", "done", ref: "AGC-12", project: 11)]
        let ago = ISO8601DateFormatter().string(from: Date(timeIntervalSinceNow: -2 * 86_400))
        let moves = Typed.string(["moves": [Typed.move(1, task: 6, from: ("Backlog", "backlog"), to: ("Todo", "todo"), by: 1, at: ago)],
                                  "linked": voiceLinked])
        let taskList = Typed.string(["tasks": [card] + others, "linked": voiceLinked])
        let epicList = Typed.string(["epics": [epic], "linked": voiceLinked])
        let answers = tasks.mapValues { Typed.string(["task": $0, "linked": voiceLinked]) }
            .merging(["epic_40": Typed.string(["epic": epic, "linked": voiceLinked])]) { a, _ in a }
        let model = try await model(answer: { path in
            let bare = path.components(separatedBy: "?").first ?? path
            if bare == Typed.path("/moves") { return (200, moves) }
            if bare == Typed.path("/posts") { return (200, "{}") }
            if bare == Typed.path("/tasks") { return (200, taskList) }
            if bare == Typed.path("/epics") { return (200, epicList) }
            guard let last = bare.split(separator: "/").last.map(String.init), let answer = answers[last] else { return nil }
            return (200, answer)
        })
        model.members = try [("james", "James", "person"), ("boardsmith", "Boardsmith", "agent"), ("shipwright", "Shipwright", "agent"),
                             ("loupe", "Loupe", "agent")].enumerated().map { i, p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": i + 1, "handle": p.0, "name": p.1, "kind": p.2]))
        }
        model.me = model.members.first
        model.columns = false
        guard let api = model.api else { throw XCTSkip("no API") }
        await model.projects.loadBoard("VOICE", api: api, ws: "ws_1")
        return model
    }

    /// What VOICE's answers link: its people (james 1, loupe 3, boardsmith 4, shipwright 5), its projects, VOICE-1 and
    /// the tasks its cards name (AGC-69 open, AGC-12 done, VOICE-7, MB-3); not item_999, another workspace's.
    nonisolated private static var voiceLinked: [String: Any] { Typed.linkedItems(
        members: [Typed.james, Typed.member(3, "loupe"), Typed.member(4, "boardsmith"), Typed.member(5, "shipwright")],
        tasks: [Typed.taskSummary(69, "Live clients", ref: "AGC-69"), Typed.taskSummary(12, "Clients say what they are", "Done", "done", ref: "AGC-12"),
                Typed.taskSummary(7, "Who's speaking", ref: "VOICE-7"), Typed.taskSummary(3, "The first one", ref: "MB-3")],
        epics: [Typed.epicSummary(40, "Voice calls with agents", "In progress", "active", ref: "VOICE-1")],
        projects: [Typed.projectSummary(10, key: "VOICE", title: "Voice calls"), Typed.projectSummary(11, key: "AGC", title: "Agent clients")]) }

    /// A model on a stand-in core: you (james, an owner), the projects VOICE, AGC and MB, and `answer`'s answers (nil:
    /// 404). Nothing goes to a real board.
    private static func model(answer: @escaping @Sendable (String) -> (Int, String)?) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://refcards-\(UUID().uuidString).invalid")!, token: "mb_refcards")
        let me = #"{"me": {"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#
        let projects = Typed.string(["projects": ["VOICE", "AGC", "MB"].enumerated().map { i, key in
            Typed.project(10 + i, key: key, title: key)
        }])
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            let bare = path.components(separatedBy: "?").first ?? path
            if bare.hasSuffix("/me") { return (200, Data(me.utf8)) }
            if method == "GET", bare == Typed.path("/projects") { return (200, Data(projects.utf8)) }
            if method == "GET", let (status, body) = answer(path) {
                return (status, Data(body.utf8))
            }
            if bare.contains("/follows") || bare.hasSuffix("/sprints") || bare.hasSuffix("/milestones") { return (200, Data("{}".utf8)) }
            return (404, Data(#"{"error": {"code": "not_found", "message": "Not Found"}}"#.utf8))
        })
        let model = AppModel(api: api)
        let ws = try await model.workspaceID(BoardV1(api))
        XCTAssertEqual(ws, "ws_1")
        await model.projects.loadProjects(api, ws: "ws_1")
        return model
    }

    /// VOICE-6 with every field that names something: its people, under VOICE-1, in VOICE, in Sprint 41 toward Beta,
    /// needing AGC-69 (done) and item_999 (another workspace's), its words naming SEC-4, relating to VOICE-7, a duplicate
    /// of MB-3, with a link, labels and its channel.
    private static func full() throws -> BoardV1.Item {
        try task(Typed.task(6, "Live agent sessions", ref: "VOICE-6", project: 10, kind: "feature", work: [
            "owner": Typed.id("mem", 3), "doers": [Typed.id("mem", 4)], "reviewers": [Typed.id("mem", 5), Typed.id("mem", 3)],
            "working": [Typed.id("mem", 4)],
            "needs": [Typed.id("task", 69), Typed.id("task", 999)], "relates": [Typed.id("task", 7)],
            "links": ["https://github.com/pointman-ai/pointman/pull/42"], "labels": ["voice", "node"], "channel": Typed.id("ch", 868),
            "body": "Waits on SEC-4's keys too.", "attention": ["ATTENTION_BLOCKED"],
        ], extra: ["epic": Typed.id("epic", 40), "sprint": Typed.id("sprint", 41), "milestone": Typed.id("ms", 3),
                   "duplicateOf": Typed.id("task", 3)]),
                 linked: Typed.linkedItems(members: (voiceLinked["members"] as? [[String: Any]]) ?? [],
                                           tasks: [Typed.taskSummary(69, "Live clients", "Done", "done", ref: "AGC-69"),
                                                   Typed.taskSummary(7, "Who's speaking", ref: "VOICE-7"),
                                                   Typed.taskSummary(3, "The first one", "Done", "done", ref: "MB-3")],
                                           epics: (voiceLinked["epics"] as? [[String: Any]]) ?? [],
                                           projects: (voiceLinked["projects"] as? [[String: Any]]) ?? []),
                 plans: BoardV1.Plans(sprints: ["sprint_41": "Sprint 41"], milestones: ["ms_3": "Beta"]))
    }

    /// A task as typed /v1 answers it, read as the app keeps it, with what its answer linked.
    private static func task(_ task: [String: Any], linked: [String: Any] = [:], plans: BoardV1.Plans = .init()) throws -> BoardV1.Item {
        let t = try BoardV1.decode(Components.Schemas.Task.self, from: Typed.json(task))
        return try XCTUnwrap(BoardV1.Item(t, linked: Linked(BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(linked))),
                                          plans: plans))
    }

    private static func epic(_ epic: [String: Any], linked: [String: Any] = [:]) throws -> BoardV1.Item {
        let e = try BoardV1.decode(Components.Schemas.Epic.self, from: Typed.json(epic))
        return try XCTUnwrap(BoardV1.Item(e, linked: Linked(BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(linked)))))
    }
}
