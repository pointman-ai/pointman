import XCTest
@testable import MessageBoard

/// Workflows in the apps (FLOW-4, docs/dev/workflows.md): core's answers decoded, a file read into the editor and
/// written back as core reads it, conditions built by clicking an event's fields (above and below too), the `{{ }}`
/// picker from core's schema, an agent's draft beside the revision that runs, and names and steps shown so they
/// can't mention anyone or hide each other (patchbay's reviews, #security 18010 [18541], [18544]).
@MainActor
final class WorkflowsTests: XCTestCase {
    /// docs/dev/workflows.md's canary, as written there.
    static let canary = """
    name = "Canary fired"
    on = true

    [trigger]
    kind = "canary"                   # a Canarytokens webhook

    [[step]]
    id = "say"
    post = { channel = "#security", thread = "Canary", text = "Decoy {{ event.memo }} used from {{ event.src_ip }}" }

    [[step]]
    id = "check"
    wake = { agent = "shipwright", instructions = "A decoy fired. Check the machine its memo names, and report." }

    [[step]]
    id = "ask"
    ask = { person = "james", text = "Canary {{ event.memo }}: real or a test?", options = ["Real", "A test"] }

    [[step]]
    if = [{ field = "steps.ask.choice", is = 1 }]
    needs_you = { person = "james", title = "Rotate the keys {{ event.memo }} names" }
    """

    /// server/workflows.py's SCHEMA, the parts the picker reads, as GetWorkflowSchema answers it.
    static let schemaJSON = """
    {"workflowSchema": {
     "triggers": [{"kind": "WORKFLOW_TRIGGER_KIND_WEBHOOK", "fields": [{"name": "verify", "help": "how it's signed"},
                                                                     {"name": "header", "help": "hmac-sha256's header"}],
                   "gives": ["event (the request's JSON body)"]},
                  {"kind": "WORKFLOW_TRIGGER_KIND_CANARY", "gives": ["event.memo", "event.src_ip", "event.time"]},
                  {"kind": "WORKFLOW_TRIGGER_KIND_SCHEDULE", "fields": [{"name": "zone", "help": "an IANA time zone"},
                                                                      {"name": "cron", "help": "five fields"}], "gives": ["event.at"]},
                  {"kind": "WORKFLOW_TRIGGER_KIND_EVENT", "fields": [{"name": "event", "help": "one of the board's events"}],
                   "gives": ["event (the event)"]},
                  {"kind": "WORKFLOW_TRIGGER_KIND_TELEPATHY", "gives": ["event.thought"]}],
     "steps": [{"kind": "WORKFLOW_STEP_KIND_POST", "fields": [{"name": "text", "required": true, "help": "the post"},
                                                             {"name": "channel", "help": "#name"}, {"name": "thread", "help": "a title"},
                                                             {"name": "reply_to", "help": "steps.<id>.post"}], "gives": ["post"]},
               {"kind": "WORKFLOW_STEP_KIND_WAKE", "fields": [{"name": "agent", "required": true, "help": "a handle"},
                                                             {"name": "instructions", "required": true, "help": "what to do"},
                                                             {"name": "thread", "help": "steps.<id>.post"}], "gives": ["run", "post"]},
               {"kind": "WORKFLOW_STEP_KIND_ASK", "fields": [{"name": "person", "required": true, "help": "a handle"},
                                                            {"name": "text", "required": true, "help": "the question"},
                                                            {"name": "options", "required": true, "help": "2 to 6"}],
                "gives": ["choice", "answer", "by", "post"]},
               {"kind": "WORKFLOW_STEP_KIND_NEEDS_YOU", "fields": [{"name": "person", "required": true, "help": "a handle"},
                                                                  {"name": "title", "required": true, "help": "what's waiting"}]}],
     "tests": ["is", "is_not", "has", "exists", "above", "below"],
     "boardEvents": ["post.created", "item.moved"]}}
    """

    private func json(_ s: String) throws -> JSONValue { try JSONDecoder().decode(JSONValue.self, from: Data(s.utf8)) }

    // MARK: decoding core's answers

    /// A typed answer, as the client reads it.
    private func decode<T: Decodable>(_ type: T.Type, _ s: String) throws -> T { try BoardV1.protoDecoder.decode(T.self, from: Data(s.utf8)) }

    /// The list's rows (ListWorkflows): `liveRevision` is left out while it's off; a draft waits only when it's on and
    /// the newest revision isn't the one that runs; kinds and states read as words.
    func testListRowsDecodeAndSayWhenADraftWaits() throws {
        let rows = try decode(Components.Schemas.ListWorkflowsResponse.self, """
        {"workflows": [
          {"id": {"value": "flow_1"}, "name": "canary", "title": "Canary fired", "on": true, "trigger": "WORKFLOW_TRIGGER_KIND_CANARY",
           "revision": 3, "liveRevision": 2, "updatedAt": "2026-10-22T13:00:00Z", "lastRun": "STATE_DONE", "lastRunAt": "2026-10-22T12:58:00.500Z"},
          {"id": {"value": "flow_2"}, "name": "ci", "title": "CI failed", "on": true, "trigger": "WORKFLOW_TRIGGER_KIND_WEBHOOK", "revision": 4,
           "liveRevision": 4, "updatedAt": "2026-10-22T13:00:00Z", "hasSecret": true},
          {"id": {"value": "flow_3"}, "name": "nightly", "title": "Nightly", "trigger": "WORKFLOW_TRIGGER_KIND_SCHEDULE", "revision": 2,
           "updatedAt": "2026-10-22T13:00:00Z"}]}
        """).workflows?.map(BoardV1.WorkflowListed.init) ?? []
        XCTAssertEqual(rows.map(WorkflowList.draftWaiting), [true, false, false])
        XCTAssertEqual(WorkflowList.detail(rows[0]), "Canary · draft waiting")
        XCTAssertEqual(WorkflowList.detail(rows[2]), "Schedule")
        XCTAssertEqual(WorkflowList.lastRun(rows[2]), "Never run")
        XCTAssertTrue(WorkflowList.lastRun(rows[0]).hasPrefix("Done · "))
        XCTAssertEqual(rows[0].lastRunAt ?? 0, 1_792_673_880.5, accuracy: 0.001)
        XCTAssertEqual(rows.map(\.hasSecret), [false, true, false])
        XCTAssertFalse(rows[2].on, "left out: off")
        XCTAssertEqual(WorkflowList(rows: rows).summary, "3 workflows · 2 on · 1 draft waiting")
    }

    /// A file (GetWorkflow) with who saved it (a member's id, named in `linked`) and whether it has a secret (core
    /// e97210a7, 1358da42).
    func testFileDecodesWithWhoSavedItAndItsSecret() throws {
        let got = try decode(Components.Schemas.GetWorkflowResponse.self, """
        {"workflow": {"id": {"value": "flow_1"}, "name": "canary", "title": "x", "on": true, "trigger": "WORKFLOW_TRIGGER_KIND_CANARY",
                      "revision": 3, "liveRevision": 2, "hasSecret": true},
         "file": {"revision": 3, "text": "name = \\"x\\"", "savedBy": {"value": "mem_12"}},
         "linked": {"members": [{"id": {"value": "mem_12"}, "handle": "pm-cli", "name": "PM CLI", "kind": "KIND_AGENT"}]}}
        """)
        let w = try XCTUnwrap(got.workflow), file = try XCTUnwrap(got.file)
        let f = BoardV1.WorkflowFileOut(name: w.name ?? "", revision: Int(file.revision ?? 0), text: file.text ?? "", on: w.on ?? false,
                                        liveRevision: w.liveRevision.map(Int.init), savedBy: Linked(got.linked).member(file.savedBy)?.handle,
                                        hasSecret: w.hasSecret)
        XCTAssertEqual(f.text, #"name = "x""#)
        let editor = WorkflowEditor(name: "canary", file: f)
        XCTAssertTrue(editor.draftWaiting)
        XCTAssertEqual(editor.savedBy, "pm-cli")
        XCTAssertTrue(editor.hasSecret)
        XCTAssertEqual(editor.addressWords, "New address · the old one stops working")
    }

    /// A run's log decodes step by step, each step's time a Timestamp and its kind a word, and a wait in words.
    func testRunsDecodeWithTheirLog() throws {
        let runs = try decode(Components.Schemas.ListWorkflowRunsResponse.self, """
        {"runs": [{"id": {"value": "flowrun_7"}, "state": "STATE_WAITING", "step": 2, "revision": 3, "startedAt": "2026-10-22T10:58:00Z",
                   "updatedAt": "2026-10-22T10:58:05Z", "skipped": 2, "waiting": {"ask": {"value": "post_901"}, "step": "ask"},
                   "log": [{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "at": "2026-10-22T10:58:00.500Z", "did": "posted post 900"},
                           {"step": "check", "kind": "WORKFLOW_STEP_KIND_WAKE", "at": "2026-10-22T10:58:01Z", "error": "@shipwright is busy"}],
                   "event": {"memo": "aws keys", "src_ip": "203.0.113.7"}}]}
        """).runs?.map(WorkflowRun.init) ?? []
        XCTAssertEqual(runs.count, 1)
        XCTAssertEqual(runs[0].id, 7)
        XCTAssertEqual(runs[0].state, "waiting")
        XCTAssertEqual(runs[0].log.map(\.step), ["say", "check"])
        XCTAssertEqual(runs[0].log.map(\.kind), ["post", "wake"])
        XCTAssertEqual(runs[0].log[0].did, "posted post 900")
        XCTAssertEqual(runs[0].log[1].error, "@shipwright is busy")
        XCTAssertEqual(runs[0].log[0].at ?? 0, 1_792_666_680.5, accuracy: 0.001)
        XCTAssertEqual(runs[0].waitingOn, "waits for an answer")
        XCTAssertEqual(runs[0].skipped, 2)
        XCTAssertEqual(runs[0].event.at("memo"), .string("aws keys"))
    }

    /// A trigger's events, matched or not, and a dry run's steps.
    func testEventsAndADryRunDecode() throws {
        let events = try decode(Components.Schemas.ListWorkflowEventsResponse.self, """
        {"events": [{"id": {"value": "flowevt_9"}, "at": "2026-10-22T10:58:00Z", "event": {"action": "closed"}},
                    {"id": {"value": "flowevt_8"}, "at": "2026-10-22T10:50:00Z", "matched": true, "run": {"value": "flowrun_6"},
                     "event": {"action": "opened", "number": 42}}]}
        """).events?.map(WorkflowEvent.init) ?? []
        XCTAssertEqual(events.map(\.matched), [false, true])
        XCTAssertEqual(events[1].run, 6)
        XCTAssertNil(events[0].run)
        XCTAssertEqual(events[1].event.at("number"), .number(42))

        let run = try WorkflowCalls.dryRun(Data("""
        {"event": {"memo": "x"}, "steps": [{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "would": "post in #security › Canary: Decoy x"},
                                           {"step": "ask", "kind": "WORKFLOW_STEP_KIND_ASK", "would": "ask @james: real?"}]}
        """.utf8))
        XCTAssertEqual(run.steps.map(\.id), ["say", "ask"])
        XCTAssertEqual(run.steps.map(\.kind), ["post", "ask"])
        XCTAssertEqual(run.event.at("memo"), .string("x"))
    }

    /// Core's refusals keep every problem with where it is, and a 409's revision.
    func testRefusalsKeepCoresProblems() {
        let r = WorkflowCalls.refused(422, Data("""
        {"error": {"code": "invalid_request", "message": "trigger.cron: five fields; step 2 (ask).options: 2 to 6",
                   "problems": [{"at": "trigger.cron", "message": "five fields"}, {"at": "step 2 (ask).options", "message": "2 to 6"}]}}
        """.utf8))
        XCTAssertEqual(r.problems.map(\.at), ["trigger.cron", "step 2 (ask).options"])
        let stale = WorkflowCalls.refused(409, Data(#"{"error": {"code": "conflict", "message": "changed", "revision": 4}}"#.utf8))
        XCTAssertEqual(stale.revision, 4)
        XCTAssertEqual(WorkflowCalls.refused(404, Data()).message, "That workflow isn't there.")
    }

    // MARK: the editor's model

    /// docs/dev/workflows.md's example reads into the model: the trigger, each step's id, kind and fields in the file's
    /// order, an `if`, and a step with no id named as core names it.
    func testTheSpecsExampleReads() throws {
        let f = try WorkflowFile(toml: Self.canary)
        XCTAssertEqual(f.name, "Canary fired")
        XCTAssertTrue(f.on)
        XCTAssertEqual(f.trigger.kind, "canary")
        XCTAssertEqual(f.steps.map(\.id), ["say", "check", "ask", "step4"])
        XCTAssertEqual(f.steps.map(\.kind), ["post", "wake", "ask", "needs_you"])
        XCTAssertEqual(f.steps[0].fields.order, ["channel", "thread", "text"])
        XCTAssertEqual(f.steps[2].fields["options"], .array([.string("Real"), .string("A test")]))
        XCTAssertEqual(f.steps[3].conditions, [Condition(field: "steps.ask.choice", test: .is, value: .int(1))])
    }

    /// Written back, it reads as the same workflow, and a second write is the same text (no drift on each save).
    func testItWritesBackAsTheSameWorkflow() throws {
        let f = try WorkflowFile(toml: Self.canary)
        let again = try WorkflowFile(toml: f.toml)
        XCTAssertEqual(again, f)
        XCTAssertEqual(again.toml, f.toml)
        XCTAssertTrue(f.toml.contains("if = [{ field = \"steps.ask.choice\", is = 1 }]"))
        XCTAssertTrue(f.toml.hasPrefix("name = \"Canary fired\"\non = true\n\n[trigger]\nkind = \"canary\"\n"))
    }

    /// Text with quotes, backslashes, new lines and control characters is escaped as TOML's basic strings, and comes
    /// back as written; numbers keep integer or float.
    func testTextIsEscapedAndNumbersKeepTheirKind() throws {
        var f = WorkflowFile(name: "Say \"hi\"\\ now", on: false, trigger: .init(kind: "schedule"))
        f.trigger.fields["cron"] = .string("0 9 * * 1-5")
        f.add("post", fields: .init([("channel", .string("#general")), ("text", .string("line one\nline two\t\u{1}end"))]))
        f.add("wait", fields: .init([("for", .string("time")), ("minutes", .int(30))]))
        f.trigger.conditions = [Condition(field: "event.score", test: .above, value: .float(0.5))]
        let back = try WorkflowFile(toml: f.toml)
        XCTAssertEqual(back.name, "Say \"hi\"\\ now")
        XCTAssertEqual(back.steps[0].fields.string("text"), "line one\nline two\t\u{1}end")
        XCTAssertEqual(back.steps[1].fields["minutes"], .int(30))
        XCTAssertEqual(back.trigger.conditions[0].value, .float(0.5))
        XCTAssertFalse(f.toml.contains("\u{1}"))
    }

    /// A field the editor has no row for (a newer core's) is kept through a save.
    func testFieldsTheEditorDoesntKnowAreKept() throws {
        let f = try WorkflowFile(toml: """
        name = "x"
        [trigger]
        kind = "webhook"
        verify = "github"
        later = { a = 1 }
        [[step]]
        id = "p"
        post = { channel = "#x", text = "y", colour = "green" }
        """)
        let back = try WorkflowFile(toml: f.toml)
        XCTAssertEqual(back.trigger.fields["later"], f.trigger.fields["later"])
        XCTAssertEqual(back.steps[0].fields.string("colour"), "green")
    }

    /// What the editor can't hold opens as text instead: an unknown top-level key, two kinds in a step, a condition
    /// with two tests.
    func testWhatItCantHoldOpensAsText() {
        XCTAssertThrowsError(try WorkflowFile(toml: "name = \"x\"\nextra = 1\n"))
        XCTAssertThrowsError(try WorkflowFile(toml: "[[step]]\npost = {text = \"a\"}\nwake = {agent = \"b\"}\n"))
        XCTAssertThrowsError(try WorkflowFile(toml: "[trigger]\nkind = \"webhook\"\nwhere = [{field = \"event.a\", is = 1, has = \"x\"}]\n"))
        let editor = WorkflowEditor(name: "odd", file: .init(name: "odd", on: false, revision: 1, text: "name = \"x\"\nextra = 1\n"))
        XCTAssertTrue(editor.asText)
        XCTAssertEqual(editor.unreadable, "extra: not a workflow's field")
    }

    /// New steps get ids no other step has, as core reads ids.
    func testNewStepsGetFreeIDs() {
        var f = WorkflowFile()
        XCTAssertEqual(f.add("post").id, "post")
        XCTAssertEqual(f.add("post").id, "post2")
        XCTAssertEqual(f.add("needs_you").id, "needs_you")
        XCTAssertEqual(f.freeID("Weird Name!"), "step")
        XCTAssertTrue(f.steps.allSatisfy { Workflows.validStepID($0.id) })
    }

    /// Switching on or off from the list writes `on` into a file shown as text: the line changed, else one added after
    /// the name, never under a table.
    func testOnIsSetInAFileShownAsText() throws {
        XCTAssertEqual(WorkflowFile.setting(on: true, in: "name = \"x\"\non = false # off\n[trigger]\nkind = \"canary\"\n"),
                       "name = \"x\"\non = true\n[trigger]\nkind = \"canary\"\n")
        XCTAssertEqual(WorkflowFile.setting(on: true, in: "name = \"x\"\n[trigger]\nkind = \"canary\"\non = false\n"),
                       "name = \"x\"\non = true\n[trigger]\nkind = \"canary\"\non = false\n")
        XCTAssertEqual(WorkflowFile.setting(on: false, in: "[trigger]\nkind = \"canary\""), "on = false\n[trigger]\nkind = \"canary\"")
        XCTAssertEqual(try TOML.parse(WorkflowFile.setting(on: true, in: Self.canary.replacingOccurrences(of: "on = true", with: "on = false")))["on"],
                       .bool(true))
    }

    /// Steps are changed, moved and taken out by their tag, so a row that outlives its step changes nothing.
    func testStepsChangeByTag() {
        var f = WorkflowFile()
        let a = f.add("post"), b = f.add("wake")
        f.update(b.tag) { $0.fields.set("agent", text: "shipwright") }
        XCTAssertEqual(f.step(b.tag)?.fields.string("agent"), "shipwright")
        f.move(b.tag, by: -1)
        XCTAssertEqual(f.steps.map(\.id), ["wake", "post"])
        f.move(b.tag, by: -1)                                   // already first: stays
        XCTAssertEqual(f.steps.map(\.id), ["wake", "post"])
        f.steps.removeAll { $0.tag == a.tag }
        f.update(a.tag) { $0.id = "gone" }                      // taken out: nothing changes
        XCTAssertEqual(f.steps.map(\.id), ["wake"])
        XCTAssertNil(f.step(a.tag))
    }

    /// A workflow's id from its title.
    func testIDsFromTitles() {
        XCTAssertEqual(Workflows.slug("PR opened → review"), "pr-opened-review")
        XCTAssertEqual(Workflows.slug("  9 o'clock releases "), "o-clock-releases")
        XCTAssertTrue(Workflows.validName(Workflows.slug("Canary fired")))
        XCTAssertFalse(Workflows.validName("Canary"))
    }

    /// The save button says what a person's save does: on, it runs as them (James's rule, workflows.md).
    func testTheSaveButtonSaysItRunsAsYou() throws {
        let off = WorkflowEditor(name: "x", file: .init(name: "x", on: false, revision: 1, text: "name = \"x\"\non = false\n"))
        XCTAssertEqual(off.saveWords, "Save, off")
        off.file.on = true
        XCTAssertEqual(off.saveWords, "Save and switch on · runs as you")
        let on = WorkflowEditor(name: "x", file: .init(liveRevision: 1, name: "x", on: true, revision: 1, text: "name = \"x\"\non = true\n"))
        XCTAssertEqual(on.saveWords, "Save · runs as you")
        on.file.on = false
        XCTAssertEqual(on.saveWords, "Save and switch off")
    }

    /// Fields and text switch both ways, keeping edits; text that doesn't read stays text, saying why.
    func testFieldsAndTextSwitch() throws {
        let e = WorkflowEditor(name: "canary", file: .init(liveRevision: 1, name: "canary", on: true, revision: 1, text: Self.canary))
        XCTAssertFalse(e.asText)
        e.file.name = "Canary used"
        e.toggleText()
        XCTAssertTrue(e.asText)
        XCTAssertTrue(e.text.contains("name = \"Canary used\""))
        e.text = e.text.replacingOccurrences(of: "Canary used", with: "Canary seen")
        e.toggleText()
        XCTAssertEqual(e.file.name, "Canary seen")
        e.toggleText()
        e.text = "nope = 1\n" + e.text                          // at the top: after [[step]] it'd be the last step's
        e.toggleText()
        XCTAssertTrue(e.asText)
        XCTAssertEqual(e.unreadable, "nope: not a workflow's field")
        XCTAssertTrue(e.changed)
    }

    // MARK: drafts

    /// An agent's draft shows beside the revision that runs, line by line; Accept says what it does.
    func testADraftShowsAsADiffBesideTheLiveRevision() throws {
        let live = Self.canary
        let draft = live.replacingOccurrences(of: "Check the machine its memo names, and report.", with: "Report.")
        let e = WorkflowEditor(name: "canary", file: .init(liveRevision: 2, name: "canary", on: true, revision: 3,
                                                           savedBy: "pm-cli", text: draft), live: live)
        let diff = try XCTUnwrap(e.diff)
        XCTAssertEqual(WorkflowDiff.counts(diff).added, 1)
        XCTAssertEqual(WorkflowDiff.counts(diff).removed, 1)
        XCTAssertEqual(diff.first { $0.change == .removed }?.text.contains("Check the machine"), true)
        XCTAssertEqual(diff.first { $0.change == .added }?.text.contains("Report."), true)
        XCTAssertEqual(diff.filter { $0.change == .same }.count, live.components(separatedBy: "\n").count - 1)
        XCTAssertEqual(e.acceptWords, "Accept · runs as you")
        // a draft that says off would switch it off
        let offDraft = WorkflowEditor(name: "canary", file: .init(liveRevision: 2, name: "canary", on: true, revision: 3,
                                                                  text: draft.replacingOccurrences(of: "on = true", with: "on = false")), live: live)
        XCTAssertEqual(offDraft.acceptWords, "Accept · switches it off")
    }

    /// The canary as it was on 22 Oct: its file says `on = true`, but shipwright (an agent) saved it, so it's off. The
    /// switch shows off, and says that saving switches it on, as you; never "it runs as you" as if it did now.
    func testAnAgentsOnTrueShowsOffWithWhatSavingDoes() {
        let e = WorkflowEditor(name: "canary", file: .init(hasSecret: true, liveRevision: nil, name: "canary", on: false, revision: 2,
                                                           savedBy: "shipwright", text: Self.canary))
        XCTAssertTrue(e.file.on, "the file says on = true")
        XCTAssertFalse(e.onShown, "it's off: the switch shows off")
        XCTAssertEqual(e.onWords, "Off now. Saving switches it on, and it runs as you.")
        XCTAssertEqual(e.saveWords, "Save and switch on · runs as you")
        XCTAssertFalse(e.draftWaiting)
        // switched off here, the switch shows what saving makes it, and the words say so
        e.setOn(false)
        XCTAssertFalse(e.onShown)
        XCTAssertEqual(e.onWords, "Off now, and saving keeps it off.")
        XCTAssertTrue(e.toml(contains: "on = false"))
        e.setOn(true)
        XCTAssertTrue(e.onShown)
        // one that's on, its file saying off (an agent's draft that would stop it)
        let stop = WorkflowEditor(name: "canary", file: .init(liveRevision: 2, name: "canary", on: true, revision: 3, savedBy: "shipwright",
                                                              text: Self.canary.replacingOccurrences(of: "on = true", with: "on = false")))
        XCTAssertTrue(stop.onShown)
        XCTAssertEqual(stop.onWords, "On now. Saving switches it off.")
    }

    /// A file just read isn't changed, however it was written (the fields write it back their own way), so an agent's
    /// draft opens as Accept; an edit to a field, or to the text, changes it.
    func testAFileJustReadIsntChanged() {
        let draft = Self.canary.replacingOccurrences(of: "on = true", with: "on = true   # as the agent wrote it")
        let e = WorkflowEditor(name: "canary", file: .init(liveRevision: 2, name: "canary", on: true, revision: 3, text: draft), live: Self.canary)
        XCTAssertNotEqual(e.file.toml, draft)
        XCTAssertFalse(e.changed)
        e.file.steps[0].fields.set("text", text: "Decoy used")
        XCTAssertTrue(e.changed)
        let t = WorkflowEditor(name: "odd", file: .init(name: "odd", on: false, revision: 1, text: "name = \"x\"\nextra = 1\n"))
        XCTAssertFalse(t.changed)
        t.text += "# more\n"
        XCTAssertTrue(t.changed)
    }

    /// No draft waits when the newest revision is the one that runs, or when it's off.
    func testNoDraftWhenTheNewestRuns() {
        XCTAssertNil(WorkflowEditor(name: "x", file: .init(liveRevision: 3, name: "x", on: true, revision: 3, text: Self.canary), live: Self.canary).diff)
        XCTAssertFalse(WorkflowEditor(name: "x", file: .init(name: "x", on: false, revision: 3, text: Self.canary)).draftWaiting)
    }

    /// The diff's order: what went, then what came, where they changed; lines added at the end come last.
    func testDiffOrder() {
        let lines = WorkflowDiff.lines(from: "a\nb\nc", to: "a\nB\nc\nd")
        XCTAssertEqual(lines, [.init(change: .same, text: "a"), .init(change: .removed, text: "b"), .init(change: .added, text: "B"),
                               .init(change: .same, text: "c"), .init(change: .added, text: "d")])
    }

    // MARK: building `if` by clicking

    static let github = """
    {"action": "opened", "number": 42, "pull_request": {"title": "Add the canary webhook", "draft": false,
     "base": {"ref": "main"}, "user": {"login": "octocat"}, "labels": [{"name": "ci"}], "merged_at": null},
     "x-hub-id": "abc", "score": 0.75}
    """

    /// The event's fields as rows, depth first; each click makes the condition the mock shows (action is opened),
    /// and a second click on the same field takes it out.
    func testClickingFieldsBuildsWhere() throws {
        let rows = EventField.rows(try json(Self.github))
        let ids = rows.map(\.id)
        XCTAssertEqual(ids.prefix(3), ["action", "number", "pull_request"])
        XCTAssertTrue(ids.contains("pull_request.base.ref"))
        XCTAssertTrue(ids.contains("pull_request.labels.0.name"))
        let ref = try XCTUnwrap(rows.first { $0.id == "pull_request.base.ref" })
        XCTAssertEqual(ref.depth, 2)
        XCTAssertEqual(ref.shownValue, "“main”")

        var f = WorkflowFile()
        for id in ["action", "pull_request.base.ref", "pull_request.draft", "number", "pull_request.merged_at", "pull_request.user"] {
            let row = try XCTUnwrap(rows.first { $0.id == id })
            f.toggle(Condition.picked(row.field, row.value))
        }
        XCTAssertEqual(f.trigger.conditions.map(\.words), ["action is opened", "pull_request.base.ref is main",
                                                           "pull_request.draft is false", "number is 42",
                                                           "pull_request.merged_at exists false", "pull_request.user exists true"])
        XCTAssertEqual(f.trigger.conditions[3].value, .int(42))
        XCTAssertTrue(f.filters("event.action"))
        f.toggle(Condition.picked("event.action", .string("opened")))
        XCTAssertFalse(f.filters("event.action"))
        XCTAssertTrue(f.toml.contains("where = [\n  { field = \"event.pull_request.base.ref\", is = \"main\" },\n"))
    }

    /// A key core can't read (a dash, nine deep) is shown but can't be a condition.
    func testFieldsCoreCantReadArentUsable() throws {
        let rows = EventField.rows(try json(Self.github))
        XCTAssertFalse(try XCTUnwrap(rows.first { $0.id == "x-hub-id" }).usable)
        XCTAssertTrue(try XCTUnwrap(rows.first { $0.id == "pull_request.labels.0.name" }).usable)
        XCTAssertFalse(Workflows.validField("event.a.b.c.d.e.f.g.h.i"))
    }

    /// The operators include above and below for numbers (shipwright's answer, MB-598), and every test holds as
    /// core's `holds` decides.
    func testOperatorsHoldAsCoresDo() throws {
        let ctx = JSONValue.object(["event": try json(Self.github)])
        XCTAssertEqual(Condition.Test.fitting(.int(1)), [.is, .isNot, .has, .exists, .above, .below])
        XCTAssertFalse(Condition.Test.fitting(.string("x")).contains(.above))
        let holds: [(Condition, Bool)] = [
            (Condition(field: "event.number", test: .above, value: .int(40)), true),
            (Condition(field: "event.number", test: .below, value: .int(40)), false),
            (Condition(field: "event.score", test: .below, value: .float(0.8)), true),
            (Condition(field: "event.action", test: .above, value: .int(1)), false),          // text isn't a number
            (Condition(field: "event.number", test: .is, value: .int(42)), true),
            (Condition(field: "event.number", test: .is, value: .string("42")), false),       // as Python: 42 != "42"
            (Condition(field: "event.action", test: .isNot, value: .string("closed")), true),
            (Condition(field: "event.pull_request.title", test: .has, value: .string("CANARY")), true),
            (Condition(field: "event.pull_request.labels", test: .has, value: .string("\"ci\"")), true),
            (Condition(field: "event.pull_request.merged_at", test: .exists, value: .bool(false)), true),
            (Condition(field: "event.nothing", test: .exists, value: .bool(true)), false),
            (Condition(field: "event.pull_request.draft", test: .is, value: .bool(false)), true),
        ]
        for (c, want) in holds { XCTAssertEqual(c.holds(in: ctx), want, c.words) }
        XCTAssertEqual(TOMLWrite.typed("40", for: .above), .int(40))
        XCTAssertEqual(TOMLWrite.typed("0.5", for: .below), .float(0.5))
        XCTAssertEqual(TOMLWrite.typed("false", for: .is), .bool(false))
        XCTAssertEqual(TOMLWrite.typed("main", for: .is), .string("main"))
    }

    // MARK: the {{ }} picker

    /// The picker lists the trigger's fields core names (a canary's), else the event's own (a webhook's, from its last
    /// event), then what each earlier step gives, never a later one's.
    func testThePickerReadsCoresSchema() throws {
        let schema = WorkflowSchema(try XCTUnwrap(try decode(Components.Schemas.GetWorkflowSchemaResponse.self, Self.schemaJSON).workflowSchema))
        XCTAssertEqual(schema.steps["post"]?.fields.map(\.name), ["channel", "thread", "reply_to", "text"])
        XCTAssertEqual(schema.triggers["telepathy"]?.gives, ["event.thought"], "a kind a newer core adds: its own word")
        XCTAssertEqual(schema.steps["post"]?.fields.last?.required, true)
        XCTAssertEqual(schema.triggers["schedule"]?.fields.map(\.name), ["cron", "zone"])
        XCTAssertEqual(schema.boardEvents, ["post.created", "item.moved"])

        let f = try WorkflowFile(toml: Self.canary)
        let canary = schema.picks(trigger: "canary", before: f.steps(before: f.steps[3].tag), sample: nil).map(\.field)
        XCTAssertEqual(canary, ["event.memo", "event.src_ip", "event.time", "steps.say.post", "steps.check.run",
                                "steps.check.post", "steps.ask.choice", "steps.ask.answer", "steps.ask.by", "steps.ask.post"])
        let first = schema.picks(trigger: "canary", before: f.steps(before: f.steps[0].tag), sample: nil).map(\.field)
        XCTAssertEqual(first, ["event.memo", "event.src_ip", "event.time"])

        let hook = schema.picks(trigger: "webhook", before: [], sample: try json(Self.github)).map(\.field)
        XCTAssertTrue(hook.contains("event.pull_request.base.ref"))
        XCTAssertFalse(hook.contains("event.pull_request"))          // what opens isn't a value to fill in
        XCTAssertFalse(hook.contains("event.x-hub-id"))              // core can't read it
    }

    /// A wake's text splits into what's written and its `{{ }}` fields, which the editor labels as data.
    func testAWakesFieldsAreData() {
        XCTAssertEqual(Workflows.pieces("Review it: {{ event.pull_request.html_url }}, “{{event.title}}”."),
                       [.text("Review it: "), .field("event.pull_request.html_url"), .text(", “"), .field("event.title"), .text("”.")])
        XCTAssertEqual(Workflows.pieces("no fields"), [.text("no fields")])
    }

    // MARK: names and steps, neutralised

    /// A name an agent wrote can't mention anyone or add lines: each @ gets a word joiner, whitespace collapses.
    func testNamesCantMentionOrAddLines() {
        XCTAssertEqual(Workflows.name("Ping @shipwright\n\n# Urgent  now"), "Ping @\u{2060}shipwright # Urgent now")
        let e = WorkflowEditor(name: "x", file: .init(name: "x", on: false, revision: 1, text: "name = \"@james deploy\\nnow\"\n"))
        XCTAssertEqual(e.title, "@\u{2060}james deploy now")
        XCTAssertFalse(e.title.contains("@j"))
    }

    /// Each step's line is cut at 200 characters, marked "(cut short)" as core's card is, on one line, so one long
    /// step can't hide or fake the others.
    func testStepsAreCutShortAndCantHideOthers() {
        let long = String(repeating: "x", count: 500)
        let cut = Workflows.stepLine(long)
        XCTAssertEqual(cut.count, 199 + "… (cut short)".count)
        XCTAssertTrue(cut.hasSuffix("… (cut short)"))
        XCTAssertEqual(Workflows.stepLine(String(repeating: "y", count: 200)), String(repeating: "y", count: 200))
        XCTAssertEqual(Workflows.stepLine("post: hi\n2. wake @x: steal"), "post: hi 2. wake @\u{2060}x: steal")
    }

    /// Before a save that leaves it on, every step shows in the summary, each on one line and cut, however many and
    /// however long they are.
    func testTheSummaryShowsEveryStep() {
        let steps = (1...12).map { WorkflowCalls.DryRun.Step(id: "s\($0)", kind: "post", would: String(repeating: "\($0) ", count: 150)) }
        let e = WorkflowEditor(name: "x", file: .init(name: "x", on: false, revision: 1, text: Self.canary),
                               dryRun: .init(event: .object([:]), steps: steps))
        XCTAssertTrue(e.savesOn)
        XCTAssertEqual(e.stepLines.count, 12)
        XCTAssertTrue(e.stepLines.allSatisfy { $0.count <= 199 + "… (cut short)".count && $0.hasSuffix("(cut short)") })
        XCTAssertTrue(e.stepLines[11].hasPrefix("12 12"))
    }
}

private extension WorkflowEditor {
    func toml(contains s: String) -> Bool { currentText.contains(s) }
}
