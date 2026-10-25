import AppKit
import SwiftUI

// Workflows by keys (FLOW-4; James, 5179 [5994]: everything by keyboard): ⇧⌘E opens the list in a panel beside the thread
// with the keys (FLOW-6), and again brings that panel forward; j/k move and Return opens a workflow's editor, a sheet; what's typed edits its file; ⌃⌘↩ is a dry run on Test,
// nothing saved; ⌃⌘O and ⌘↩ show every step first and Return switches it on, saved as you from the revision read;
// Space on a row that's off asks the same, and Esc leaves it off; an agent's draft opens beside the revision that runs,
// and ⌘↩ accepts its own text; d d deletes after asking. A stand-in core answers, counting what's asked.
// `KEYS_SMOKE_ONLY=workflows` runs just these; with KEYS_SMOKE_SHOTS set, each screen by day and by night as
// mac-workflows-*.png.

/// The stand-in core's raw calls (a save, a dry run, the vault's), which go on WorkflowCalls.wire, in the typed JSON. A
/// save's `ifMatch` is the revision it says it's from.
final class WorkflowSmoke: URLProtocol, @unchecked Sendable {
    static let asked = Locked<[String]>([])
    static let saved = Locked<[(path: String, ifMatch: String?, text: String)]>([])

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        let method = request.httpMethod ?? "GET"
        Self.asked.withLock { $0.append("\(method) \(url.path)") }
        var body = Data()
        if let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 65_536)
            while stream.hasBytesAvailable {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                body.append(buffer, count: n)
            }
            stream.close()
        } else if let b = request.httpBody {
            body = b
        }
        let sent = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:]
        var status = 404
        var answer: Any = ["error": ["code": "not_found", "message": "Not Found"]]
        // …/workflows/canary:save
        let name = url.path.split(separator: "/").last.flatMap { $0.split(separator: ":").first }.map(String.init) ?? ""
        if method == "POST", url.path.hasSuffix(":save") {
            let text = sent["text"] as? String ?? ""
            Self.saved.withLock { $0.append((url.path, (sent["revision"] as? Int).map(String.init), text)) }
            let on = text.contains("on = true")
            status = 200
            var workflow: [String: Any] = ["name": name, "revision": 9, "on": on]
            if on { workflow["liveRevision"] = 9 }
            answer = ["workflow": workflow, "saved": true]
        } else if method == "POST", url.path.hasSuffix(":test") {
            status = 200
            answer = ["event": ["action": "opened", "number": 42], "steps": [
                ["step": "review", "kind": "WORKFLOW_STEP_KIND_WAKE", "would": "wake @shipwright: Review it: https://github.com/acme/app/pull/42, “Add the canary webhook” by octocat."],
                ["step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "would": "post in #message-board › PR 42: " + String(repeating: "a long line of text ", count: 20)]]]
        }
        let data = (try? JSONSerialization.data(withJSONObject: answer)) ?? Data()
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

enum WorkflowFixtures {
    static let draft = """
    name = "Canary fired"
    on = true

    [trigger]
    kind = "canary"

    [[step]]
    id = "say"
    post = { channel = "#security", thread = "Canary", text = "Decoy {{ event.memo }} used from {{ event.src_ip }}" }

    [[step]]
    id = "check"
    wake = { agent = "shipwright", instructions = "Report." }
    """

    static let live = draft.replacingOccurrences(of: "instructions = \"Report.\"",
                                                 with: "instructions = \"A decoy fired. Check the machine its memo names, and report.\"")

    static let review = """
    name = "PR opened → review"
    on = false

    [trigger]
    kind = "webhook"
    verify = "github"
    where = [
      { field = "event.action", is = "opened" },
      { field = "event.pull_request.base.ref", is = "main" },
    ]

    [[step]]
    id = "review"
    wake = { agent = "shipwright", instructions = "Review it: {{ event.pull_request.html_url }}, “{{ event.pull_request.title }}” by {{ event.pull_request.user.login }}." }
    """

    static let github = #"{"action": "opened", "number": 42, "pull_request": {"title": "Add the canary webhook", "draft": false, "html_url": "https://github.com/acme/app/pull/42", "base": {"ref": "main"}, "user": {"login": "octocat"}}, "repository": {"full_name": "acme/app"}}"#

    static let schema = ##"{"workflowSchema": {"triggers": [{"kind": "WORKFLOW_TRIGGER_KIND_WEBHOOK", "fields": [{"name": "verify", "help": "how a delivery's signed"}, {"name": "header", "help": "hmac-sha256: the header"}], "gives": ["event (the request's JSON body)"]}, {"kind": "WORKFLOW_TRIGGER_KIND_CANARY", "gives": ["event.memo", "event.src_ip", "event.time", "event.channel", "event.token_type", "event.manage_url", "event.additional_data"]}, {"kind": "WORKFLOW_TRIGGER_KIND_SCHEDULE", "fields": [{"name": "cron", "help": "five fields: minute hour day month weekday"}, {"name": "zone", "help": "an IANA time zone"}], "gives": ["event.at"]}, {"kind": "WORKFLOW_TRIGGER_KIND_EVENT", "fields": [{"name": "event", "help": "one of the board's events"}], "gives": ["event (the event, as the apps get it)"]}], "steps": [{"kind": "WORKFLOW_STEP_KIND_POST", "fields": [{"name": "channel", "help": "#name"}, {"name": "thread", "help": "a thread's title in it, made if missing"}, {"name": "reply_to", "help": "steps.<id>.post: a reply to that post"}, {"name": "text", "required": true, "help": "the post, Markdown"}], "gives": ["post"]}, {"kind": "WORKFLOW_STEP_KIND_WAKE", "fields": [{"name": "agent", "required": true, "help": "a handle"}, {"name": "instructions", "required": true, "help": "what it's to do; the event goes in as data"}, {"name": "thread", "help": "steps.<id>.post: in that post's thread, else a new one"}], "gives": ["run", "post"]}, {"kind": "WORKFLOW_STEP_KIND_PANEL", "fields": [{"name": "person", "required": true, "help": "a handle"}, {"name": "device", "help": "which of their devices"}, {"name": "thread", "help": "a thread or steps.<id>.post"}, {"name": "project", "help": "a project's key"}, {"name": "page", "help": "an https link"}, {"name": "extension", "help": "an extension's pane: its id"}, {"name": "pane", "help": "which of its panes"}, {"name": "instructions", "help": "shown on top of the pane"}], "gives": ["pane"]}, {"kind": "WORKFLOW_STEP_KIND_NEEDS_YOU", "fields": [{"name": "person", "required": true, "help": "a handle"}, {"name": "title", "required": true, "help": "what's waiting on them"}, {"name": "text", "help": "more"}]}, {"kind": "WORKFLOW_STEP_KIND_ASK", "fields": [{"name": "person", "required": true, "help": "a handle"}, {"name": "text", "required": true, "help": "the question"}, {"name": "options", "required": true, "help": "2 to 6 answers"}, {"name": "thread", "help": "steps.<id>.post"}], "gives": ["choice", "answer", "by", "post"]}, {"kind": "WORKFLOW_STEP_KIND_WAIT", "fields": [{"name": "for", "required": true, "help": "reply | time"}, {"name": "in", "help": "reply: steps.<id>.post"}, {"name": "from", "help": "reply: a handle"}, {"name": "minutes", "help": "time: how long"}], "gives": ["timed_out", "post"]}, {"kind": "WORKFLOW_STEP_KIND_STOP", "fields": [{"name": "as", "help": "done | failed"}, {"name": "why", "help": "a line"}]}], "tests": ["is", "is_not", "has", "exists", "above", "below"], "boardEvents": ["post.created", "thread.created", "item.created", "item.updated", "item.moved", "run.updated", "job.updated", "node.updated", "needs_you.changed"]}}"##

    /// GetWorkflow's answer: the workflow, its file, and who saved it (`linked`)
    static func file(_ name: String, _ text: String, revision: Int, live: Int?, by: String, on: Bool) -> String {
        var workflow: [String: Any] = ["name": name, "revision": revision, "on": on, "hasSecret": true]
        if let live { workflow["liveRevision"] = live }
        let member = by == "james" ? "mem_9" : "mem_12"
        let json: [String: Any] = ["workflow": workflow, "file": ["revision": revision, "text": text, "savedBy": ["value": member]],
                                   "linked": ["members": [["id": ["value": member], "handle": by]]]]
        return String(decoding: (try? JSONSerialization.data(withJSONObject: json)) ?? Data(), as: UTF8.self)
    }

    static let list = #"""
    {"workflows": [
     {"id": {"value": "flow_1"}, "name": "canary", "title": "Canary fired", "on": true, "trigger": "WORKFLOW_TRIGGER_KIND_CANARY", "revision": 3, "liveRevision": 2, "updatedAt": "2026-10-22T13:00:00Z", "lastRun": "STATE_DONE", "lastRunAt": "2026-10-22T05:12:00Z"},
     {"id": {"value": "flow_2"}, "name": "pr-review", "title": "PR opened → review", "trigger": "WORKFLOW_TRIGGER_KIND_WEBHOOK", "revision": 1, "updatedAt": "2026-10-22T13:00:00Z"},
     {"id": {"value": "flow_3"}, "name": "releases", "title": "Releases at 09:00 @james\nnow", "on": true, "trigger": "WORKFLOW_TRIGGER_KIND_SCHEDULE", "revision": 2, "liveRevision": 2, "updatedAt": "2026-10-22T13:00:00Z", "lastRun": "STATE_FAILED", "lastRunAt": "2026-10-22T09:00:00Z"}]}
    """#

    static let runs = #"""
    {"runs": [
     {"id": {"value": "flowrun_12"}, "state": "STATE_DONE", "step": 2, "revision": 2, "startedAt": "2026-10-22T05:12:00Z", "updatedAt": "2026-10-22T05:12:04Z",
      "log": [{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "at": "2026-10-22T05:12:00Z", "did": "posted post 18640"}, {"step": "check", "kind": "WORKFLOW_STEP_KIND_WAKE", "at": "2026-10-22T05:12:01Z", "did": "woke @shipwright in post 18641"}],
      "event": {"memo": "aws keys on mac-m4", "src_ip": "203.0.113.7"}},
     {"id": {"value": "flowrun_11"}, "state": "STATE_FAILED", "step": 1, "revision": 2, "startedAt": "2026-10-21T18:40:00Z", "updatedAt": "2026-10-21T18:43:00Z",
      "error": "tried 3 times: @shipwright is busy in another session",
      "log": [{"step": "say", "kind": "WORKFLOW_STEP_KIND_POST", "at": "2026-10-21T18:40:00Z", "did": "posted post 18001"}, {"step": "check", "kind": "WORKFLOW_STEP_KIND_WAKE", "at": "2026-10-21T18:43:00Z", "error": "@shipwright is busy in another session"}],
      "event": {"memo": "a test token", "src_ip": "198.51.100.4"}}]}
    """#
}

@MainActor func workflowsChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("workflows: an API", false); return }
    let hits = Locked<[String]>([])
    WorkflowSmoke.asked.withLock { $0 = [] }
    WorkflowSmoke.saved.withLock { $0 = [] }
    let hold = Locked(false)
    BoardV1.answer(api, with: StubTransport { method, path, _ in
        hits.withLock { $0.append("\(method) \(path)") }
        let base = TypedJSON.path("/workflows")
        let route = String(path.split(separator: "?").first ?? "")
        func ok(_ s: String) -> (Int, Data) { (200, Data(s.utf8)) }
        if method == "GET", path == base { return ok(WorkflowFixtures.list) }
        if method == "GET", path == TypedJSON.path("/workflowSchema") { return ok(WorkflowFixtures.schema) }
        if method == "GET", route.hasSuffix("/events") {
            return ok(#"{"events": [{"id": {"value": "flowevt_2"}, "at": "2026-10-22T10:58:00Z", "matched": true, "run": {"value": "flowrun_7"}, "event": \#(WorkflowFixtures.github)}, {"id": {"value": "flowevt_1"}, "at": "2026-10-22T10:40:00Z", "event": {"action": "closed", "number": 41}}]}"#)
        }
        if method == "GET", route == base + "/canary/runs" { return ok(WorkflowFixtures.runs) }
        if method == "GET", route.hasSuffix("/runs") { return ok("{}") }
        if method == "GET", route == base + "/canary" {
            return path.contains("revision=2")
                ? ok(WorkflowFixtures.file("canary", WorkflowFixtures.live, revision: 2, live: 2, by: "james", on: true))
                : ok(WorkflowFixtures.file("canary", WorkflowFixtures.draft, revision: 3, live: 2, by: "pm-cli", on: true))
        }
        if method == "GET", route == base + "/pr-review" {
            return ok(WorkflowFixtures.file("pr-review", WorkflowFixtures.review, revision: 1, live: nil, by: "james", on: false))
        }
        if method == "DELETE", path.hasPrefix(base + "/") { return (200, Data("{}".utf8)) }
        return await projectAnswer(method, path, hold: hold)
    })
    let wireBefore = WorkflowCalls.wire
    WorkflowCalls.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [WorkflowSmoke.self] }
    _ = try? await model.workspaceID(BoardV1(api))
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    nav.panels.show(thread: 100)
    window.makeFirstResponder(nil)
    await settle(0.8)
    func asked(_ s: String) -> Int { hits.withLock { $0 }.filter { $0.contains(s) }.count }
    /// a workflow's file asked for (GetWorkflow), not its events or runs
    func file(_ name: String) -> Int {
        hits.withLock { $0 }.filter { $0.split(separator: "?").first?.hasSuffix("GET \(TypedJSON.path("/workflows/\(name)"))") == true }.count
    }
    func raw(_ s: String) -> Int { WorkflowSmoke.asked.withLock { $0 }.filter { $0.contains(s) }.count }
    func saves() -> [(path: String, ifMatch: String?, text: String)] { WorkflowSmoke.saved.withLock { $0 } }
    /// the Workflows panel, if one's open
    func panel() -> Panel? { nav.panels.tree.leaves.first { $0.content?.shownList == .workflows } }
    func said() -> String {
        "panels \(nav.panels.tree.leaves.map { $0.content?.label ?? "new" }), in front \(nav.panels.focusedPanel?.content?.label ?? "-"), "
            + "sidebar \(String(describing: nav.sidebar)), sheet \(window.attachedSheet != nil)\(window.attachedSheet?.attachedSheet != nil ? " + its sheet" : ""), "
            + "asked \(hits.withLock { $0 }.filter { $0.contains("workflows") }.suffix(6)), raw \(WorkflowSmoke.asked.withLock { $0 }.suffix(4)), saves \(saves().map { "\($0.path) If-Match \($0.ifMatch ?? "-")" }), "
            + "last saved \(saves().last.map { $0.text.split(separator: "\n").prefix(2).joined(separator: " / ") } ?? "-")"
    }
    @MainActor func waitSheet(_ on: Bool, in w: NSWindow? = nil) async {
        for _ in 0..<24 where ((w ?? window).attachedSheet != nil) != on { await settle(0.25) }
        await settle(0.6)
    }

    // ⇧⌘E: the list in a panel beside the thread, read from core, the keys in it; the middle column as it was
    await press("shift+cmd+e", window: window, gap: 0.8)
    for _ in 0..<20 where asked("GET \(TypedJSON.path("/workflows"))") == 0 { await settle(0.25) }
    await settle(0.8)
    check("⇧⌘E opens Workflows in a panel beside the thread, its list read from core, the middle column as it was",
          nav.panels.count == 2 && nav.panels.tree.leaves.first?.content?.isThread(100) == true
          && nav.panels.focusedPanel?.content == .list(.workflows) && nav.sidebar == .channel(3)
          && asked("GET \(TypedJSON.path("/workflows"))") >= 1, said())
    await shots("workflows-list", window)

    // the thread in front, then ⇧⌘E again: the panel there is, brought forward with the keys, no second one
    if let thread = nav.panels.tree.leaves.first { nav.panels.focus(thread.id) }
    await settle(0.4)
    await press("shift+cmd+e", window: window, gap: 0.8)
    check("⇧⌘E again brings that Workflows panel forward, no second one",
          nav.panels.count == 2 && nav.panels.focusedPanel?.content == .list(.workflows), said())

    // j, j and Return: the second row (PR opened → review) in its editor, a sheet, on Make
    await press("j", "j", window: window)
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    for _ in 0..<20 where file("pr-review") == 0 { await settle(0.25) }
    await settle(1.0)
    let openedReview = window.attachedSheet != nil && file("pr-review") >= 1 && asked("/pr-review/events") >= 1
    check("j, j and Return open the second workflow's editor as a sheet, its file and recent events read", openedReview, said())
    guard let sheet = window.attachedSheet else {
        WorkflowCalls.wire = wireBefore
        return
    }
    await shots("workflows-editor", sheet)

    // typing: the name field has the keys as the sheet opens; what's typed goes into the file
    for _ in 0..<16 where !(sheet.firstResponder is NSTextView) { await settle(0.25) }   // the name has the keys
    await press("cmd+right", window: sheet)                                  // past what's there: focusing it selects it all
    for c in " now" { await press(c == " " ? "space" : String(c), window: sheet, gap: 0.05) }
    await settle(0.4)

    // ⌃⌘↩: a dry run on Test, nothing saved
    let testsBefore = raw("/pr-review:test")
    await press("ctrl+cmd+enter", window: sheet, gap: 0.8)
    for _ in 0..<20 where raw("/pr-review:test") == testsBefore { await settle(0.25) }
    await settle(0.8)
    check("⌃⌘↩ in the editor is a dry run of the file as typed (core's test, on the Test page), and nothing's saved",
          raw("/pr-review:test") > testsBefore && saves().isEmpty, said())
    await shots("workflows-test", sheet)

    // ⌃⇥ to Log, ⌃⇥ to Make; ⌃⌘O on, then ⌘↩: every step first; Return switches it on as you, from revision 1
    await press("ctrl+tab", window: sheet, gap: 0.6)
    await press("ctrl+tab", window: sheet, gap: 0.6)
    await press("ctrl+cmd+o", window: sheet, gap: 0.4)
    let testsBeforeSave = raw("/pr-review:test")
    await press("cmd+enter", window: sheet, gap: 0.8)
    await waitSheet(true, in: sheet)
    let summaryUp = sheet.attachedSheet != nil && raw("/pr-review:test") > testsBeforeSave && saves().isEmpty
    if let summary = sheet.attachedSheet { await shots("workflows-switch-on", summary) }
    if let summary = sheet.attachedSheet { await press("enter", window: summary, gap: 1.0) }
    for _ in 0..<20 where saves().isEmpty { await settle(0.25) }
    await waitSheet(false)
    let save = saves().last
    check("⌃⌘O then ⌘↩: every step shows first; Return saves the file as typed, on, as you, from the revision read",
          summaryUp && save?.path.hasSuffix("/pr-review:save") == true && save?.ifMatch == "1"
          && save?.text.contains("name = \"PR opened → review now\"") == true && save?.text.contains("on = true") == true
          && window.attachedSheet == nil, said())

    // Space on the row that's off (core's list still has it off): every step first; Esc leaves it off
    let savesBefore = saves().count
    await press("space", window: window, gap: 0.6)
    await waitSheet(true)
    for _ in 0..<20 where raw("/pr-review:test") == testsBeforeSave + 1 { await settle(0.25) }
    await settle(0.6)
    let asking = window.attachedSheet != nil
    await press("escape", window: window.attachedSheet ?? window, gap: 0.6)
    await waitSheet(false)
    check("Space on a row that's off asks first, with every step, and Esc leaves it off", asking && window.attachedSheet == nil
          && saves().count == savesBefore, said())

    // k and Return on the canary: an agent's draft beside the revision that runs; ⌘↩ accepts its own text
    await press("k", window: window)
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    for _ in 0..<20 where asked("/workflows/canary?revision=2") == 0 { await settle(0.25) }
    await settle(1.0)
    let draftShown = window.attachedSheet != nil && asked("/workflows/canary?revision=2") >= 1
    if let s = window.attachedSheet { await shots("workflows-draft", s) }
    if let s = window.attachedSheet {
        await press("ctrl+tab", window: s, gap: 0.6)
        await press("ctrl+tab", window: s, gap: 1.0)
        await shots("workflows-log", s)
        await press("ctrl+tab", window: s, gap: 0.6)
        await press("cmd+enter", window: s, gap: 0.8)
        await waitSheet(true, in: s)
        if let summary = s.attachedSheet { await press("enter", window: summary, gap: 1.0) }
    }
    for _ in 0..<20 where saves().count == savesBefore { await settle(0.25) }
    await waitSheet(false)
    let accepted = saves().last
    check("An agent's draft opens beside the revision that runs (read with ?revision=), and ⌘↩ accepts the draft's own text, from revision 3",
          draftShown && accepted?.path.hasSuffix("/canary:save") == true && accepted?.ifMatch == "3"
          && accepted?.text == WorkflowFixtures.draft, said())

    // d d on a row asks; Return deletes it
    let deletesBefore = asked("DELETE")
    await press("d", "d", window: window, gap: 0.3)
    await waitSheet(true)
    let askedDelete = window.attachedSheet != nil
    await press("enter", window: window.attachedSheet ?? window, gap: 0.8)
    for _ in 0..<20 where asked("DELETE") == deletesBefore { await settle(0.25) }
    check("d d asks before deleting a workflow, and Return deletes it", askedDelete && asked("DELETE \(TypedJSON.path("/workflows/canary"))") > deletesBefore, said())

    WorkflowCalls.wire = wireBefore
    if let p = panel() { nav.panels.close(p.id) }
    nav.sidebar = .channel(3)
    await settle(0.4)
}
