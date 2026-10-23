import AppKit
import SwiftUI

// Workflows by keys (FLOW-4; James, 5179 [5994]: everything by keyboard): ⇧⌘E puts the list in the middle column with
// the keys; j/k move and Return opens a workflow's editor, a sheet; what's typed edits its file; ⌃⌘↩ is a dry run on Test,
// nothing saved; ⌃⌘O and ⌘↩ show every step first and Return switches it on, saved as you from the revision read;
// Space on a row that's off asks the same, and Esc leaves it off; an agent's draft opens beside the revision that runs,
// and ⌘↩ accepts its own text; d d deletes after asking. A stand-in core answers, counting what's asked.
// `KEYS_SMOKE_ONLY=workflows` runs just these; with KEYS_SMOKE_SHOTS set, each screen by day and by night as
// mac-workflows-*.png.

/// The stand-in core's raw calls (a save, a dry run, the vault's), which go on WorkflowCalls.wire.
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
        let name = url.path.split(separator: "/").dropLast().last.map(String.init) ?? ""
        if method == "PUT", url.path.hasSuffix("/toml") {
            let text = sent["text"] as? String ?? ""
            Self.saved.withLock { $0.append((url.path, request.value(forHTTPHeaderField: "If-Match"), text)) }
            let on = text.contains("on = true")
            status = 200
            answer = ["name": name, "revision": 9, "on": on, "draft": false, "live_revision": on ? 9 : NSNull(), "saved": true]
        } else if method == "POST", url.path.hasSuffix("/test") {
            status = 200
            answer = ["event": ["action": "opened", "number": 42], "steps": [
                ["id": "review", "kind": "wake", "would": "wake @shipwright: Review it: https://github.com/acme/app/pull/42, “Add the canary webhook” by octocat."],
                ["id": "say", "kind": "post", "would": "post in #message-board › PR 42: " + String(repeating: "a long line of text ", count: 20)]]]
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

    static let schema = ##"{"triggers": {"webhook": {"fields": {"verify": "how a delivery's signed", "header": "hmac-sha256: the header"}, "gives": ["event (the request's JSON body)"]}, "canary": {"fields": {}, "gives": ["event.memo", "event.src_ip", "event.time", "event.channel", "event.token_type", "event.manage_url", "event.additional_data"]}, "schedule": {"fields": {"cron": "five fields: minute hour day month weekday", "zone": "an IANA time zone"}, "gives": ["event.at"]}, "event": {"fields": {"event": "one of the board's events"}, "gives": ["event (the event, as the apps get it)"]}}, "steps": {"post": {"fields": {"channel": "#name", "thread": "a thread's title in it, made if missing", "reply_to": "steps.<id>.post: a reply to that post", "text*": "the post, Markdown"}, "gives": ["post"]}, "wake": {"fields": {"agent*": "a handle", "instructions*": "what it's to do; the event goes in as data", "thread": "steps.<id>.post: in that post's thread, else a new one"}, "gives": ["run", "post"]}, "panel": {"fields": {"person*": "a handle", "device": "which of their devices", "thread": "a thread or steps.<id>.post", "project": "a project's key", "page": "an https link", "extension": "an extension's pane: its id", "pane": "which of its panes", "instructions": "shown on top of the pane"}, "gives": ["pane"]}, "needs_you": {"fields": {"person*": "a handle", "title*": "what's waiting on them", "text": "more"}, "gives": []}, "ask": {"fields": {"person*": "a handle", "text*": "the question", "options*": "2 to 6 answers", "thread": "steps.<id>.post"}, "gives": ["choice", "answer", "by", "post"]}, "wait": {"fields": {"for*": "reply | time", "in": "reply: steps.<id>.post", "from": "reply: a handle", "minutes": "time: how long"}, "gives": ["timed_out", "post"]}, "stop": {"fields": {"as": "done | failed", "why": "a line"}, "gives": []}}, "tests": ["is", "is_not", "has", "exists", "above", "below"], "board_events": ["post.created", "thread.created", "item.created", "item.updated", "item.moved", "run.updated", "job.updated", "node.updated", "needs_you.changed"]}"##

    static func file(_ name: String, _ text: String, revision: Int, live: Int?, by: String, on: Bool) -> String {
        let json: [String: Any] = ["name": name, "revision": revision, "text": text, "on": on, "live_revision": live ?? NSNull(),
                                   "saved_by": by, "has_secret": true]
        return String(decoding: (try? JSONSerialization.data(withJSONObject: json)) ?? Data(), as: UTF8.self)
    }

    static let list = #"""
    [{"name": "canary", "title": "Canary fired", "on": true, "trigger": "canary", "revision": 3, "live_revision": 2, "updated_at": "2026-10-22T13:00:00Z", "last_run": "done", "last_run_at": "2026-10-22T05:12:00Z"},
     {"name": "pr-review", "title": "PR opened → review", "on": false, "trigger": "webhook", "revision": 1, "live_revision": null, "updated_at": "2026-10-22T13:00:00Z", "last_run": null},
     {"name": "releases", "title": "Releases at 09:00 @james\nnow", "on": true, "trigger": "schedule", "revision": 2, "live_revision": 2, "updated_at": "2026-10-22T13:00:00Z", "last_run": "failed", "last_run_at": "2026-10-22T09:00:00Z"}]
    """#

    static let runs = #"""
    [{"id": 12, "state": "done", "step": 2, "revision": 2, "started_at": "2026-10-22T05:12:00Z", "updated_at": "2026-10-22T05:12:04Z", "skipped": 0,
      "log": [{"id": "say", "kind": "post", "at": 1792646720.0, "did": "posted post 18640"}, {"id": "check", "kind": "wake", "at": 1792646721.0, "did": "woke @shipwright in post 18641"}],
      "event": {"memo": "aws keys on mac-m4", "src_ip": "203.0.113.7"}},
     {"id": 11, "state": "failed", "step": 1, "revision": 2, "started_at": "2026-10-21T18:40:00Z", "updated_at": "2026-10-21T18:43:00Z", "skipped": 0,
      "error": "tried 3 times: @shipwright is busy in another session",
      "log": [{"id": "say", "kind": "post", "at": 1792608000.0, "did": "posted post 18001"}, {"id": "check", "kind": "wake", "at": 1792608180.0, "error": "@shipwright is busy in another session"}],
      "event": {"memo": "a test token", "src_ip": "198.51.100.4"}}]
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
        let base = "/v1/workspaces/ws_1/workflows"
        func ok(_ s: String) -> (Int, Data) { (200, Data(s.utf8)) }
        if method == "GET", path == base { return ok(WorkflowFixtures.list) }
        if method == "GET", path == base + "/schema" { return ok(WorkflowFixtures.schema) }
        if method == "GET", path.hasPrefix(base + "/canary/toml") {
            return path.contains("revision=2")
                ? ok(WorkflowFixtures.file("canary", WorkflowFixtures.live, revision: 2, live: 2, by: "james", on: true))
                : ok(WorkflowFixtures.file("canary", WorkflowFixtures.draft, revision: 3, live: 2, by: "pm-cli", on: true))
        }
        if method == "GET", path.hasPrefix(base + "/pr-review/toml") {
            return ok(WorkflowFixtures.file("pr-review", WorkflowFixtures.review, revision: 1, live: nil, by: "james", on: false))
        }
        if method == "GET", path.hasSuffix("/events") {
            return ok(#"[{"at": "2026-10-22T10:58:00Z", "matched": true, "run": 7, "event": \#(WorkflowFixtures.github)}, {"at": "2026-10-22T10:40:00Z", "matched": false, "run": null, "event": {"action": "closed", "number": 41}}]"#)
        }
        if method == "GET", path.hasPrefix(base + "/canary/runs") { return ok(WorkflowFixtures.runs) }
        if method == "GET", path.contains("/runs") { return ok("[]") }
        if method == "DELETE", path.hasPrefix(base + "/") { return (204, Data()) }
        return await projectAnswer(method, path, hold: hold)
    })
    let wireBefore = WorkflowCalls.wire
    WorkflowCalls.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [WorkflowSmoke.self] }
    _ = try? await model.workspaceID(BoardV1(api))
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    window.makeFirstResponder(nil)
    await settle(0.8)
    func asked(_ s: String) -> Int { hits.withLock { $0 }.filter { $0.contains(s) }.count }
    func raw(_ s: String) -> Int { WorkflowSmoke.asked.withLock { $0 }.filter { $0.contains(s) }.count }
    func saves() -> [(path: String, ifMatch: String?, text: String)] { WorkflowSmoke.saved.withLock { $0 } }
    func said() -> String {
        "sidebar \(String(describing: nav.sidebar)), sheet \(window.attachedSheet != nil)\(window.attachedSheet?.attachedSheet != nil ? " + its sheet" : ""), "
            + "asked \(hits.withLock { $0 }.filter { $0.contains("workflows") }.suffix(6)), raw \(WorkflowSmoke.asked.withLock { $0 }.suffix(4)), saves \(saves().map { "\($0.path) If-Match \($0.ifMatch ?? "-")" }), "
            + "last saved \(saves().last.map { $0.text.split(separator: "\n").prefix(2).joined(separator: " / ") } ?? "-")"
    }
    @MainActor func waitSheet(_ on: Bool, in w: NSWindow? = nil) async {
        for _ in 0..<24 where ((w ?? window).attachedSheet != nil) != on { await settle(0.25) }
        await settle(0.6)
    }

    // ⇧⌘E: the list in the middle column, read from core, the keys in it
    await press("shift+cmd+e", window: window, gap: 0.8)
    for _ in 0..<20 where asked("GET /v1/workspaces/ws_1/workflows") == 0 { await settle(0.25) }
    await settle(0.8)
    check("⇧⌘E puts Workflows in the middle column, its list read from core", nav.sidebar == .workflows
          && asked("GET /v1/workspaces/ws_1/workflows") >= 1, said())
    await shots("workflows-list", window)

    // j, j and Return: the second row (PR opened → review) in its editor, a sheet, on Make
    await press("j", "j", window: window)
    await press("enter", window: window, gap: 0.5)
    await waitSheet(true)
    for _ in 0..<20 where asked("/pr-review/toml") == 0 { await settle(0.25) }
    await settle(1.0)
    let openedReview = window.attachedSheet != nil && asked("/pr-review/toml") >= 1 && asked("/pr-review/events") >= 1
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
    let testsBefore = raw("/pr-review/test")
    await press("ctrl+cmd+enter", window: sheet, gap: 0.8)
    for _ in 0..<20 where raw("/pr-review/test") == testsBefore { await settle(0.25) }
    await settle(0.8)
    check("⌃⌘↩ in the editor is a dry run of the file as typed (core's test, on the Test page), and nothing's saved",
          raw("/pr-review/test") > testsBefore && saves().isEmpty, said())
    await shots("workflows-test", sheet)

    // ⌃⇥ to Log, ⌃⇥ to Make; ⌃⌘O on, then ⌘↩: every step first; Return switches it on as you, from revision 1
    await press("ctrl+tab", window: sheet, gap: 0.6)
    await press("ctrl+tab", window: sheet, gap: 0.6)
    await press("ctrl+cmd+o", window: sheet, gap: 0.4)
    let testsBeforeSave = raw("/pr-review/test")
    await press("cmd+enter", window: sheet, gap: 0.8)
    await waitSheet(true, in: sheet)
    let summaryUp = sheet.attachedSheet != nil && raw("/pr-review/test") > testsBeforeSave && saves().isEmpty
    if let summary = sheet.attachedSheet { await shots("workflows-switch-on", summary) }
    if let summary = sheet.attachedSheet { await press("enter", window: summary, gap: 1.0) }
    for _ in 0..<20 where saves().isEmpty { await settle(0.25) }
    await waitSheet(false)
    let save = saves().last
    check("⌃⌘O then ⌘↩: every step shows first; Return saves the file as typed, on, as you, from the revision read",
          summaryUp && save?.path.hasSuffix("/pr-review/toml") == true && save?.ifMatch == "1"
          && save?.text.contains("name = \"PR opened → review now\"") == true && save?.text.contains("on = true") == true
          && window.attachedSheet == nil, said())

    // Space on the row that's off (core's list still has it off): every step first; Esc leaves it off
    let savesBefore = saves().count
    await press("space", window: window, gap: 0.6)
    await waitSheet(true)
    for _ in 0..<20 where raw("/pr-review/test") == testsBeforeSave + 1 { await settle(0.25) }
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
    for _ in 0..<20 where asked("/canary/toml?revision=2") == 0 { await settle(0.25) }
    await settle(1.0)
    let draftShown = window.attachedSheet != nil && asked("/canary/toml?revision=2") >= 1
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
          draftShown && accepted?.path.hasSuffix("/canary/toml") == true && accepted?.ifMatch == "3"
          && accepted?.text == WorkflowFixtures.draft, said())

    // d d on a row asks; Return deletes it
    let deletesBefore = asked("DELETE")
    await press("d", "d", window: window, gap: 0.3)
    await waitSheet(true)
    let askedDelete = window.attachedSheet != nil
    await press("enter", window: window.attachedSheet ?? window, gap: 0.8)
    for _ in 0..<20 where asked("DELETE") == deletesBefore { await settle(0.25) }
    check("d d asks before deleting a workflow, and Return deletes it", askedDelete && asked("DELETE /v1/workspaces/ws_1/workflows/canary") > deletesBefore, said())

    WorkflowCalls.wire = wireBefore
    nav.sidebar = .channel(3)
    await settle(0.4)
}
