#if DEBUG
import Foundation

// The stand-in core's graphs (FLOW-12): FLOW-8's 20 fixtures as GetWorkflow's `graph` has them (data wires marked from
// their ports, a derived wire for each `{{ }}`), the schema's node kinds with their ports, each fixture's problems (as
// FLOW-9's validator gives them: checked against a scratch core, same codes and places), and a dry run of each one that
// saves: each wire's value, the nth time it carried one, and each node's outcome. For the tests, the renders and
// keys-smoke, which a scratch core can stand in for (WorkflowGraphLiveTests, KEYS_SMOKE_GRAPH_CORE); a Debug build's only.

enum WorkflowGraphStandIn {
    struct Fixture: Decodable {
        let name: String
        let graph: WorkflowGraph
        var problems: [WorkflowProblem] = []
        var dryRun: WorkflowGraphRun? = nil
    }

    /// An agent's draft of a fixture (`live`, a fixture's name's start), with core's diff against it.
    struct Draft: Decodable {
        let name: String
        let live: String
        let graph: WorkflowGraph
        let diff: WorkflowGraphDiff
    }

    private struct All: Decodable {
        let kinds: [WorkflowNodeKind]
        let graphs: [Fixture]
        var drafts: [Draft] = []
    }

    private static let all = try! JSONDecoder().decode(All.self, from: Data(json.utf8))

    /// the schema's node kinds
    static var kinds: WorkflowKinds { WorkflowKinds(all.kinds) }
    static var fixtures: [Fixture] { all.graphs }
    static var drafts: [Draft] { all.drafts }

    /// The fixture whose name starts with `prefix`: "Branch", "Loop", "A loop back".
    static func fixture(_ prefix: String) -> Fixture? { all.graphs.first { $0.name.hasPrefix(prefix) } }

    /// The schema's node kinds as GetWorkflowSchema's `nodes`, and each fixture's parts, in the proto's JSON.
    static let json = #"""
    {"kinds": [
      {"kind": "trigger.webhook", "ports": [{"name": "verify", "type": "text"}, {"name": "header", "type": "text"}, {"name": "fire", "out": true, "order": true}, {"name": "event", "out": true, "type": "record"}], "help": "Starts on a request to its address."},
      {"kind": "trigger.canary", "ports": [{"name": "fire", "out": true, "order": true}, {"name": "memo", "out": true, "type": "text"}, {"name": "src_ip", "out": true, "type": "text"}, {"name": "time", "out": true, "type": "time"}, {"name": "event", "out": true, "type": "record"}], "help": "Starts when a canary token is used."},
      {"kind": "trigger.schedule", "ports": [{"name": "cron", "type": "text", "required": true}, {"name": "zone", "type": "text"}, {"name": "fire", "out": true, "order": true}, {"name": "at", "out": true, "type": "time"}], "help": "Starts at the times its cron says."},
      {"kind": "trigger.event", "ports": [{"name": "event", "type": "text", "required": true}, {"name": "fire", "out": true, "order": true}, {"name": "event", "out": true, "type": "record"}], "help": "Starts on a board event."},
      {"kind": "post", "ports": [{"name": "in", "order": true, "required": true}, {"name": "channel", "type": "text"}, {"name": "thread", "type": "text"}, {"name": "reply_to", "type": "post"}, {"name": "text", "type": "text", "required": true}, {"name": "done", "out": true, "order": true}, {"name": "post", "out": true, "type": "post"}, {"name": "failed", "out": true, "order": true}], "help": "Posts in a channel or a thread."},
      {"kind": "wake", "ports": [{"name": "in", "order": true, "required": true}, {"name": "agent", "type": "handle", "required": true, "literalOnly": true}, {"name": "instructions", "type": "text", "required": true}, {"name": "thread", "type": "post"}, {"name": "done", "out": true, "order": true}, {"name": "run", "out": true, "type": "text"}, {"name": "post", "out": true, "type": "post"}, {"name": "failed", "out": true, "order": true}], "help": "Wakes an agent with instructions."},
      {"kind": "panel", "ports": [{"name": "in", "order": true, "required": true}, {"name": "person", "type": "handle", "required": true, "literalOnly": true}, {"name": "device", "type": "text"}, {"name": "thread", "type": "text"}, {"name": "project", "type": "text"}, {"name": "page", "type": "text"}, {"name": "extension", "type": "text"}, {"name": "pane", "type": "text"}, {"name": "instructions", "type": "text"}, {"name": "done", "out": true, "order": true}, {"name": "failed", "out": true, "order": true}], "help": "Opens a panel on a person's device."},
      {"kind": "needs_you", "ports": [{"name": "in", "order": true, "required": true}, {"name": "person", "type": "handle", "required": true, "literalOnly": true}, {"name": "title", "type": "text", "required": true}, {"name": "text", "type": "text"}, {"name": "done", "out": true, "order": true}, {"name": "failed", "out": true, "order": true}], "help": "Puts it in a person's Needs you."},
      {"kind": "ask", "ports": [{"name": "in", "order": true, "required": true}, {"name": "person", "type": "handle", "required": true, "literalOnly": true}, {"name": "text", "type": "text", "required": true}, {"name": "options", "type": "list", "required": true}, {"name": "thread", "type": "post"}, {"name": "minutes", "type": "number"}, {"name": "answered", "out": true, "order": true}, {"name": "timed_out", "out": true, "order": true}, {"name": "choice", "out": true, "type": "number"}, {"name": "answer", "out": true, "type": "text"}, {"name": "by", "out": true, "type": "handle"}, {"name": "post", "out": true, "type": "post"}, {"name": "failed", "out": true, "order": true}], "help": "Asks a person, and waits for the answer."},
      {"kind": "wait", "ports": [{"name": "in", "order": true, "required": true}, {"name": "for", "type": "text", "required": true}, {"name": "reply_in", "type": "post"}, {"name": "from", "type": "handle", "literalOnly": true}, {"name": "minutes", "type": "number"}, {"name": "done", "out": true, "order": true}, {"name": "timed_out", "out": true, "order": true}, {"name": "post", "out": true, "type": "post"}, {"name": "failed", "out": true, "order": true}], "help": "Waits for a reply or a time."},
      {"kind": "stop", "ports": [{"name": "in", "order": true, "required": true}, {"name": "as", "type": "text"}, {"name": "why", "type": "text"}], "help": "Ends the run."},
      {"kind": "if", "ports": [{"name": "in", "order": true, "required": true}, {"name": "a", "type": "any", "required": true}, {"name": "test", "type": "text"}, {"name": "b", "type": "any"}, {"name": "true", "out": true, "order": true}, {"name": "false", "out": true, "order": true}], "help": "Goes one way or the other."},
      {"kind": "join", "ports": [{"name": "a", "order": true, "required": true}, {"name": "b", "order": true, "required": true}, {"name": "x", "type": "text", "required": true}, {"name": "y", "type": "text", "required": true}, {"name": "done", "out": true, "order": true}, {"name": "merged", "out": true, "type": "text"}], "help": "Waits for both inputs, then goes on."},
      {"kind": "foreach", "ports": [{"name": "in", "order": true, "required": true}, {"name": "next", "order": true}, {"name": "list", "type": "list", "required": true}, {"name": "each", "out": true, "order": true}, {"name": "finished", "out": true, "order": true}, {"name": "item", "out": true, "type": "text"}, {"name": "index", "out": true, "type": "number"}], "help": "Runs its body once for each item."},
      {"kind": "call", "ports": [{"name": "in", "order": true, "required": true}, {"name": "done", "out": true, "order": true}, {"name": "failed", "out": true, "order": true}, {"name": "items", "out": true, "type": "list"}], "help": "Runs a command."},
      {"kind": "field", "ports": [{"name": "record", "type": "record", "required": true}, {"name": "path", "type": "text", "required": true}, {"name": "value", "out": true, "type": "any"}], "help": "Reads one field of a record.", "pure": true},
      {"kind": "const", "ports": [{"name": "value", "out": true, "type": "any"}], "help": "A value.", "pure": true},
      {"kind": "template", "ports": [{"name": "text", "out": true, "type": "text"}], "help": "Text with {name} filled in.", "pure": true}
    ], "graphs": [
      {"name": "Chain: morning check", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "0 9 * * 1-5"}}, {"id": "p", "kind": "post", "with": {"channel": "#eng", "text": "Daily check at {{ t.at }}"}}, {"id": "w", "kind": "wake", "with": {"agent": "triage", "instructions": "Look at open work."}}], "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "p.done", "to": "w.in"}, {"from": "p.post", "to": "w.thread", "data": true}, {"from": "t.at", "to": "p.text", "data": true, "derived": true}]}, "problems": [], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "p.in"}, "iteration": 1}, {"wire": {"from": "t.at", "to": "p.text"}, "iteration": 1, "value": "2026-10-27T09:00:00Z"}, {"wire": {"from": "p.done", "to": "w.in"}, "iteration": 1}, {"wire": {"from": "p.post", "to": "w.thread"}, "iteration": 1, "value": "post_21401"}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "p", "iteration": 1, "outcome": "ran"}, {"node": "w", "iteration": 1, "outcome": "ran"}]}},
      {"name": "Branch: alert triage", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "sev", "kind": "field", "with": {"path": "severity"}}, {"id": "ttl", "kind": "field", "with": {"path": "title"}}, {"id": "i", "kind": "if", "with": {"test": "is", "b": "high"}}, {"id": "w", "kind": "wake", "with": {"agent": "oncall", "instructions": "Handle this alert."}}, {"id": "p", "kind": "post", "with": {"channel": "#alerts", "text": "Alert: {{ ttl.value }}"}}], "wires": [{"from": "t.fire", "to": "i.in"}, {"from": "t.event", "to": "sev.record", "data": true}, {"from": "t.event", "to": "ttl.record", "data": true}, {"from": "sev.value", "to": "i.a", "data": true}, {"from": "i.true", "to": "w.in"}, {"from": "i.false", "to": "p.in"}, {"from": "ttl.value", "to": "p.text", "data": true, "derived": true}]}, "problems": [], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "i.in"}, "iteration": 1}, {"wire": {"from": "t.event", "to": "sev.record"}, "iteration": 1, "value": {"severity": "high", "title": "Disk full on db-2", "version": "2.4.1", "s": "x"}}, {"wire": {"from": "sev.value", "to": "i.a"}, "iteration": 1, "value": "high"}, {"wire": {"from": "i.true", "to": "w.in"}, "iteration": 1}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "sev", "iteration": 1, "outcome": "ran"}, {"node": "i", "iteration": 1, "outcome": "ran"}, {"node": "w", "iteration": 1, "outcome": "ran"}, {"node": "p", "iteration": 1, "outcome": "skipped"}]}},
      {"name": "Parallel: two reviewers", "graph": {"nodes": [{"id": "t", "kind": "trigger.event", "with": {"event": "item.created"}}, {"id": "r", "kind": "wake", "with": {"agent": "reviewer", "instructions": "Review it."}}, {"id": "c", "kind": "wake", "with": {"agent": "security", "instructions": "Check it."}}, {"id": "j", "kind": "join"}, {"id": "p", "kind": "post", "with": {"channel": "#eng"}}], "wires": [{"from": "t.fire", "to": "r.in"}, {"from": "t.fire", "to": "c.in"}, {"from": "r.done", "to": "j.a"}, {"from": "c.done", "to": "j.b"}, {"from": "r.run", "to": "j.x", "data": true}, {"from": "c.run", "to": "j.y", "data": true}, {"from": "j.done", "to": "p.in"}, {"from": "j.merged", "to": "p.text", "data": true}]}, "problems": [], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "r.in"}, "iteration": 1}, {"wire": {"from": "t.fire", "to": "c.in"}, "iteration": 1}, {"wire": {"from": "r.done", "to": "j.a"}, "iteration": 1}, {"wire": {"from": "c.done", "to": "j.b"}, "iteration": 1}, {"wire": {"from": "r.run", "to": "j.x"}, "iteration": 1, "value": "run_813"}, {"wire": {"from": "c.run", "to": "j.y"}, "iteration": 1, "value": "run_814"}, {"wire": {"from": "j.done", "to": "p.in"}, "iteration": 1}, {"wire": {"from": "j.merged", "to": "p.text"}, "iteration": 1, "value": "run_813\nrun_814"}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "r", "iteration": 1, "outcome": "ran"}, {"node": "c", "iteration": 1, "outcome": "ran"}, {"node": "j", "iteration": 1, "outcome": "ran"}, {"node": "p", "iteration": 1, "outcome": "ran"}]}},
      {"name": "Loop: nudge stale tasks", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "0 9 * * 1"}}, {"id": "g", "kind": "call"}, {"id": "f", "kind": "foreach"}, {"id": "n", "kind": "post", "with": {"channel": "#tasks", "text": "Stale: {{ f.item }}"}}, {"id": "s", "kind": "post", "with": {"channel": "#tasks", "text": "Nudged {{ f.index }} tasks."}}], "wires": [{"from": "t.fire", "to": "g.in"}, {"from": "g.done", "to": "f.in"}, {"from": "g.items", "to": "f.list", "data": true}, {"from": "f.each", "to": "n.in"}, {"from": "n.done", "to": "f.next"}, {"from": "f.finished", "to": "s.in"}, {"from": "f.item", "to": "n.text", "data": true, "derived": true}, {"from": "f.index", "to": "s.text", "data": true, "derived": true}]}, "problems": [], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "g.in"}, "iteration": 1}, {"wire": {"from": "g.done", "to": "f.in"}, "iteration": 1}, {"wire": {"from": "g.items", "to": "f.list"}, "iteration": 1, "value": ["MB-12 Fix the build", "MB-31 Write the docs", "MB-40 Retry the deploy"]}, {"wire": {"from": "f.each", "to": "n.in"}, "iteration": 1}, {"wire": {"from": "f.item", "to": "n.text"}, "iteration": 1, "value": "MB-12 Fix the build"}, {"wire": {"from": "n.done", "to": "f.next"}, "iteration": 1}, {"wire": {"from": "f.each", "to": "n.in"}, "iteration": 2}, {"wire": {"from": "f.item", "to": "n.text"}, "iteration": 2, "value": "MB-31 Write the docs"}, {"wire": {"from": "n.done", "to": "f.next"}, "iteration": 2}, {"wire": {"from": "f.each", "to": "n.in"}, "iteration": 3}, {"wire": {"from": "f.item", "to": "n.text"}, "iteration": 3, "value": "MB-40 Retry the deploy"}, {"wire": {"from": "n.done", "to": "f.next"}, "iteration": 3}, {"wire": {"from": "f.finished", "to": "s.in"}, "iteration": 1}, {"wire": {"from": "f.index", "to": "s.text"}, "iteration": 1, "value": 3}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "g", "iteration": 1, "outcome": "ran"}, {"node": "f", "iteration": 1, "outcome": "ran"}, {"node": "n", "iteration": 1, "outcome": "ran"}, {"node": "f", "iteration": 2, "outcome": "ran"}, {"node": "n", "iteration": 2, "outcome": "ran"}, {"node": "f", "iteration": 3, "outcome": "ran"}, {"node": "n", "iteration": 3, "outcome": "ran"}, {"node": "f", "iteration": 4, "outcome": "ran"}, {"node": "s", "iteration": 1, "outcome": "ran"}]}},
      {"name": "Wait: approve a deploy", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "ttl", "kind": "field", "with": {"path": "version"}}, {"id": "a", "kind": "ask", "with": {"person": "james", "text": "Deploy {{ ttl.value }}?", "options": ["Approve", "Reject"], "minutes": 60}}, {"id": "i", "kind": "if", "with": {"test": "is", "b": 1}}, {"id": "d", "kind": "post", "with": {"channel": "#deploys", "text": "Approved."}}, {"id": "s", "kind": "stop"}, {"id": "n", "kind": "needs_you", "with": {"person": "james", "title": "Deploy ask unanswered"}}], "wires": [{"from": "t.fire", "to": "a.in"}, {"from": "t.event", "to": "ttl.record", "data": true}, {"from": "a.answered", "to": "i.in"}, {"from": "a.choice", "to": "i.a", "data": true}, {"from": "i.true", "to": "d.in"}, {"from": "i.false", "to": "s.in"}, {"from": "a.timed_out", "to": "n.in"}, {"from": "ttl.value", "to": "a.text", "data": true, "derived": true}]}, "problems": [], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "a.in"}, "iteration": 1}, {"wire": {"from": "t.event", "to": "ttl.record"}, "iteration": 1, "value": {"severity": "high", "title": "Disk full on db-2", "version": "2.4.1", "s": "x"}}, {"wire": {"from": "ttl.value", "to": "a.text"}, "iteration": 1, "value": "2.4.1"}, {"wire": {"from": "a.answered", "to": "i.in"}, "iteration": 1}, {"wire": {"from": "a.choice", "to": "i.a"}, "iteration": 1, "value": 1}, {"wire": {"from": "i.true", "to": "d.in"}, "iteration": 1}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "ttl", "iteration": 1, "outcome": "ran"}, {"node": "a", "iteration": 1, "outcome": "ran"}, {"node": "i", "iteration": 1, "outcome": "ran"}, {"node": "d", "iteration": 1, "outcome": "ran"}, {"node": "s", "iteration": 1, "outcome": "skipped"}, {"node": "n", "iteration": 1, "outcome": "skipped"}]}},
      {"name": "Canary (expanded from the step list)", "graph": {"nodes": [{"id": "t", "kind": "trigger.canary"}, {"id": "say", "kind": "post", "with": {"channel": "#security", "thread": "Canary", "text": "Decoy {{ t.memo }} used from {{ t.src_ip }}"}}, {"id": "ask", "kind": "ask", "with": {"person": "james", "text": "Real or a test?", "options": ["Real", "A test"]}}, {"id": "real", "kind": "if", "with": {"test": "is", "b": 1}}, {"id": "rotate", "kind": "needs_you", "with": {"person": "james", "title": "Rotate the keys"}}], "wires": [{"from": "t.fire", "to": "say.in"}, {"from": "say.done", "to": "ask.in"}, {"from": "ask.choice", "to": "real.a", "data": true}, {"from": "ask.answered", "to": "real.in"}, {"from": "real.true", "to": "rotate.in"}, {"from": "t.memo", "to": "say.text", "data": true, "derived": true}, {"from": "t.src_ip", "to": "say.text", "data": true, "derived": true}]}, "problems": [], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "say.in"}, "iteration": 1}, {"wire": {"from": "t.memo", "to": "say.text"}, "iteration": 1, "value": "AWS keys in ~/.aws"}, {"wire": {"from": "t.src_ip", "to": "say.text"}, "iteration": 1, "value": "203.0.113.7"}, {"wire": {"from": "say.done", "to": "ask.in"}, "iteration": 1}, {"wire": {"from": "ask.answered", "to": "real.in"}, "iteration": 1}, {"wire": {"from": "ask.choice", "to": "real.a"}, "iteration": 1, "value": 1}, {"wire": {"from": "real.true", "to": "rotate.in"}, "iteration": 1}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "say", "iteration": 1, "outcome": "ran"}, {"node": "ask", "iteration": 1, "outcome": "ran"}, {"node": "real", "iteration": 1, "outcome": "ran"}, {"node": "rotate", "iteration": 1, "outcome": "ran"}]}},
      {"name": "Reads a step that may have been skipped", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "sev", "kind": "field", "with": {"path": "severity"}}, {"id": "i", "kind": "if", "with": {"test": "is", "b": "high"}}, {"id": "c", "kind": "post", "with": {"text": "x"}}, {"id": "p", "kind": "post", "with": {"text": "y"}}], "wires": [{"from": "t.fire", "to": "i.in"}, {"from": "t.event", "to": "sev.record", "data": true}, {"from": "sev.value", "to": "i.a", "data": true}, {"from": "i.true", "to": "c.in"}, {"from": "c.done", "to": "p.in"}, {"from": "i.false", "to": "p.in"}, {"from": "c.post", "to": "p.reply_to", "data": true}]}, "problems": [{"code": "E_NOT_AVAILABLE", "at": "c.post -> p.reply_to", "message": "c may not have run before p reads it.", "fix": "Move p after c on every path, or read from a node that always runs."}]},
      {"name": "Reads a loop's step after it may not have run", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "g", "kind": "call"}, {"id": "f", "kind": "foreach"}, {"id": "n", "kind": "post", "with": {"text": "x"}}, {"id": "s", "kind": "post", "with": {"text": "y"}}], "wires": [{"from": "t.fire", "to": "g.in"}, {"from": "g.done", "to": "f.in"}, {"from": "g.items", "to": "f.list", "data": true}, {"from": "f.each", "to": "n.in"}, {"from": "n.done", "to": "f.next"}, {"from": "f.finished", "to": "s.in"}, {"from": "n.post", "to": "s.reply_to", "data": true}]}, "problems": [{"code": "E_NOT_AVAILABLE", "at": "n.post -> s.reply_to", "message": "n may not have run before s reads it.", "fix": "Move s after n on every path, or read from a node that always runs."}]},
      {"name": "Typo in a port name", "graph": {"nodes": [{"id": "t", "kind": "trigger.canary"}, {"id": "p", "kind": "post"}], "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "t.mems", "to": "p.text"}]}, "problems": [{"code": "E_UNKNOWN_PORT", "at": "t.mems", "message": "trigger.canary has no output mems.", "fix": "Did you mean memo? Outputs: fire, memo, src_ip, time, event."}, {"code": "E_MISSING_INPUT", "at": "p.text", "message": "Required text input text on p has no value.", "fix": "Fill it or wire it."}]},
      {"name": "A record wired into text", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "p", "kind": "post"}], "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "t.event", "to": "p.text", "data": true}]}, "problems": [{"code": "E_TYPE", "at": "t.event -> p.text", "message": "record to text needs a helper node.", "fix": "Insert a field node."}]},
      {"name": "A wire into a who-port", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "ttl", "kind": "field", "with": {"path": "who"}}, {"id": "w", "kind": "wake", "with": {"instructions": "Hi."}}], "wires": [{"from": "t.fire", "to": "w.in"}, {"from": "t.event", "to": "ttl.record", "data": true}, {"from": "ttl.value", "to": "w.agent", "data": true}]}, "problems": [{"code": "E_LITERAL_ONLY", "at": "ttl.value -> w.agent", "message": "agent takes a literal, never a wire.", "fix": "Write it as plain text in the node's fields."}]},
      {"name": "A {{ }} in a who-field", "graph": {"nodes": [{"id": "t", "kind": "trigger.canary"}, {"id": "n", "kind": "needs_you", "with": {"person": "{{ t.memo }}", "title": "Look"}}], "wires": [{"from": "t.fire", "to": "n.in"}, {"from": "t.memo", "to": "n.person", "data": true, "derived": true}]}, "problems": [{"code": "E_LITERAL_ONLY", "at": "n.person", "message": "person must be a literal handle, not {{ }}.", "fix": "Write the handle as plain text."}]},
      {"name": "A step nothing leads to", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "p", "kind": "post", "with": {"text": "x"}}, {"id": "q", "kind": "post", "with": {"text": "y"}}], "wires": [{"from": "t.fire", "to": "p.in"}]}, "problems": [{"code": "E_UNWIRED_ORDER", "at": "q.in", "message": "Run-order input in on q has no wire.", "fix": "Wire it."}, {"code": "E_UNREACHABLE", "at": "q", "message": "q is never reached by a run-order wire.", "fix": "Wire an order input to it or delete it."}]},
      {"name": "Order loops with no foreach", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "p", "kind": "post", "with": {"text": "x"}}, {"id": "q", "kind": "post", "with": {"text": "y"}}], "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "p.done", "to": "q.in"}, {"from": "q.done", "to": "p.in"}]}, "problems": [{"code": "E_CYCLE", "at": "p -> q -> p", "message": "Run order loops back without a foreach next.", "fix": "Wire the loop back into the foreach node's next input."}]},
      {"name": "A loop back into in, not next", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "g", "kind": "call"}, {"id": "f", "kind": "foreach"}, {"id": "n", "kind": "post", "with": {"text": "x"}}], "wires": [{"from": "t.fire", "to": "g.in"}, {"from": "g.done", "to": "f.in"}, {"from": "g.items", "to": "f.list", "data": true}, {"from": "f.each", "to": "n.in"}, {"from": "n.done", "to": "f.in"}]}, "problems": [{"code": "E_CYCLE", "at": "f -> n -> f", "message": "Run order loops back without a foreach next.", "fix": "Wire the loop back into the foreach node's next input."}]},
      {"name": "Two wires into one input", "graph": {"nodes": [{"id": "t", "kind": "trigger.canary"}, {"id": "p", "kind": "post"}], "wires": [{"from": "t.fire", "to": "p.in"}, {"from": "t.memo", "to": "p.text", "data": true}, {"from": "t.src_ip", "to": "p.text", "data": true}]}, "problems": [{"code": "E_FAN_IN", "at": "p.text", "message": "Input text on p has two data wires.", "fix": "Keep one, or merge the values in a text field with {{ }}."}]},
      {"name": "An unknown field", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "p", "kind": "post", "with": {"chanel": "#x", "text": "x"}}], "wires": [{"from": "t.fire", "to": "p.in"}]}, "problems": [{"code": "E_FIELD", "at": "p.chanel", "message": "post has no field chanel.", "fix": "Did you mean channel?"}]},
      {"name": "A literal of the wrong type", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "a", "kind": "ask", "with": {"person": "james", "text": "ok?", "options": ["Y", "N"], "minutes": "soon"}}], "wires": [{"from": "t.fire", "to": "a.in"}]}, "problems": [{"code": "E_LITERAL", "at": "a.minutes", "message": "\"soon\" is not a number.", "fix": "Give minutes a number."}]},
      {"name": "Too many nodes", "graph": {"nodes": [{"id": "t", "kind": "trigger.schedule", "with": {"cron": "* * * * *"}}, {"id": "p0", "kind": "post", "with": {"text": "x"}}, {"id": "p1", "kind": "post", "with": {"text": "x"}}, {"id": "p2", "kind": "post", "with": {"text": "x"}}, {"id": "p3", "kind": "post", "with": {"text": "x"}}, {"id": "p4", "kind": "post", "with": {"text": "x"}}, {"id": "p5", "kind": "post", "with": {"text": "x"}}, {"id": "p6", "kind": "post", "with": {"text": "x"}}, {"id": "p7", "kind": "post", "with": {"text": "x"}}, {"id": "p8", "kind": "post", "with": {"text": "x"}}, {"id": "p9", "kind": "post", "with": {"text": "x"}}, {"id": "p10", "kind": "post", "with": {"text": "x"}}, {"id": "p11", "kind": "post", "with": {"text": "x"}}, {"id": "p12", "kind": "post", "with": {"text": "x"}}, {"id": "p13", "kind": "post", "with": {"text": "x"}}, {"id": "p14", "kind": "post", "with": {"text": "x"}}, {"id": "p15", "kind": "post", "with": {"text": "x"}}, {"id": "p16", "kind": "post", "with": {"text": "x"}}, {"id": "p17", "kind": "post", "with": {"text": "x"}}, {"id": "p18", "kind": "post", "with": {"text": "x"}}, {"id": "p19", "kind": "post", "with": {"text": "x"}}, {"id": "p20", "kind": "post", "with": {"text": "x"}}, {"id": "p21", "kind": "post", "with": {"text": "x"}}, {"id": "p22", "kind": "post", "with": {"text": "x"}}, {"id": "p23", "kind": "post", "with": {"text": "x"}}, {"id": "p24", "kind": "post", "with": {"text": "x"}}, {"id": "p25", "kind": "post", "with": {"text": "x"}}, {"id": "p26", "kind": "post", "with": {"text": "x"}}, {"id": "p27", "kind": "post", "with": {"text": "x"}}, {"id": "p28", "kind": "post", "with": {"text": "x"}}, {"id": "p29", "kind": "post", "with": {"text": "x"}}, {"id": "p30", "kind": "post", "with": {"text": "x"}}, {"id": "p31", "kind": "post", "with": {"text": "x"}}, {"id": "p32", "kind": "post", "with": {"text": "x"}}, {"id": "p33", "kind": "post", "with": {"text": "x"}}, {"id": "p34", "kind": "post", "with": {"text": "x"}}, {"id": "p35", "kind": "post", "with": {"text": "x"}}, {"id": "p36", "kind": "post", "with": {"text": "x"}}, {"id": "p37", "kind": "post", "with": {"text": "x"}}, {"id": "p38", "kind": "post", "with": {"text": "x"}}, {"id": "p39", "kind": "post", "with": {"text": "x"}}, {"id": "p40", "kind": "post", "with": {"text": "x"}}, {"id": "p41", "kind": "post", "with": {"text": "x"}}, {"id": "p42", "kind": "post", "with": {"text": "x"}}, {"id": "p43", "kind": "post", "with": {"text": "x"}}, {"id": "p44", "kind": "post", "with": {"text": "x"}}, {"id": "p45", "kind": "post", "with": {"text": "x"}}, {"id": "p46", "kind": "post", "with": {"text": "x"}}, {"id": "p47", "kind": "post", "with": {"text": "x"}}, {"id": "p48", "kind": "post", "with": {"text": "x"}}, {"id": "p49", "kind": "post", "with": {"text": "x"}}, {"id": "p50", "kind": "post", "with": {"text": "x"}}], "wires": [{"from": "t.fire", "to": "p0.in"}, {"from": "p0.done", "to": "p1.in"}, {"from": "p1.done", "to": "p2.in"}, {"from": "p2.done", "to": "p3.in"}, {"from": "p3.done", "to": "p4.in"}, {"from": "p4.done", "to": "p5.in"}, {"from": "p5.done", "to": "p6.in"}, {"from": "p6.done", "to": "p7.in"}, {"from": "p7.done", "to": "p8.in"}, {"from": "p8.done", "to": "p9.in"}, {"from": "p9.done", "to": "p10.in"}, {"from": "p10.done", "to": "p11.in"}, {"from": "p11.done", "to": "p12.in"}, {"from": "p12.done", "to": "p13.in"}, {"from": "p13.done", "to": "p14.in"}, {"from": "p14.done", "to": "p15.in"}, {"from": "p15.done", "to": "p16.in"}, {"from": "p16.done", "to": "p17.in"}, {"from": "p17.done", "to": "p18.in"}, {"from": "p18.done", "to": "p19.in"}, {"from": "p19.done", "to": "p20.in"}, {"from": "p20.done", "to": "p21.in"}, {"from": "p21.done", "to": "p22.in"}, {"from": "p22.done", "to": "p23.in"}, {"from": "p23.done", "to": "p24.in"}, {"from": "p24.done", "to": "p25.in"}, {"from": "p25.done", "to": "p26.in"}, {"from": "p26.done", "to": "p27.in"}, {"from": "p27.done", "to": "p28.in"}, {"from": "p28.done", "to": "p29.in"}, {"from": "p29.done", "to": "p30.in"}, {"from": "p30.done", "to": "p31.in"}, {"from": "p31.done", "to": "p32.in"}, {"from": "p32.done", "to": "p33.in"}, {"from": "p33.done", "to": "p34.in"}, {"from": "p34.done", "to": "p35.in"}, {"from": "p35.done", "to": "p36.in"}, {"from": "p36.done", "to": "p37.in"}, {"from": "p37.done", "to": "p38.in"}, {"from": "p38.done", "to": "p39.in"}, {"from": "p39.done", "to": "p40.in"}, {"from": "p40.done", "to": "p41.in"}, {"from": "p41.done", "to": "p42.in"}, {"from": "p42.done", "to": "p43.in"}, {"from": "p43.done", "to": "p44.in"}, {"from": "p44.done", "to": "p45.in"}, {"from": "p45.done", "to": "p46.in"}, {"from": "p46.done", "to": "p47.in"}, {"from": "p47.done", "to": "p48.in"}, {"from": "p48.done", "to": "p49.in"}, {"from": "p49.done", "to": "p50.in"}]}, "problems": [{"code": "E_LIMIT", "message": "52 nodes; the limit is 50.", "fix": "Split the workflow in two."}]},
      {"name": "A join over both exits of one if", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "sev", "kind": "field", "with": {"path": "s"}}, {"id": "i", "kind": "if"}, {"id": "x", "kind": "post", "with": {"text": "x"}}, {"id": "y", "kind": "post", "with": {"text": "y"}}, {"id": "j", "kind": "join"}, {"id": "p", "kind": "post", "with": {"text": "z"}}], "wires": [{"from": "t.fire", "to": "i.in"}, {"from": "t.event", "to": "sev.record", "data": true}, {"from": "sev.value", "to": "i.a", "data": true}, {"from": "i.true", "to": "x.in"}, {"from": "i.false", "to": "y.in"}, {"from": "x.done", "to": "j.a"}, {"from": "y.done", "to": "j.b"}, {"from": "x.post", "to": "j.x", "data": true}, {"from": "y.post", "to": "j.y", "data": true}, {"from": "j.done", "to": "p.in"}]}, "problems": [{"code": "W_JOIN_EXITS", "at": "j", "message": "Join j waits for both exits of i; only one ever fires.", "fix": "Merge the branches into an ordinary input instead.", "warning": true}], "dryRun": {"wires": [{"wire": {"from": "t.fire", "to": "i.in"}, "iteration": 1}, {"wire": {"from": "t.event", "to": "sev.record"}, "iteration": 1, "value": {"severity": "high", "title": "Disk full on db-2", "version": "2.4.1", "s": "x"}}, {"wire": {"from": "sev.value", "to": "i.a"}, "iteration": 1, "value": "x"}, {"wire": {"from": "i.false", "to": "y.in"}, "iteration": 1}, {"wire": {"from": "y.done", "to": "j.b"}, "iteration": 1}], "nodes": [{"node": "t", "iteration": 1, "outcome": "ran"}, {"node": "sev", "iteration": 1, "outcome": "ran"}, {"node": "i", "iteration": 1, "outcome": "ran"}, {"node": "y", "iteration": 1, "outcome": "ran"}, {"node": "x", "iteration": 1, "outcome": "skipped"}, {"node": "j", "iteration": 1, "outcome": "skipped"}, {"node": "p", "iteration": 1, "outcome": "skipped"}]}}
    ], "drafts": [
      {"name": "Draft: alert triage, as an agent changed it", "live": "Branch", "graph": {"nodes": [{"id": "t", "kind": "trigger.webhook"}, {"id": "sev", "kind": "field", "with": {"path": "severity"}}, {"id": "ttl", "kind": "field", "with": {"path": "title"}}, {"id": "i", "kind": "if", "with": {"test": "is", "b": "high"}}, {"id": "p", "kind": "post", "with": {"channel": "#alerts", "text": "Low alert: {{ ttl.value }}"}}, {"id": "n", "kind": "needs_you", "with": {"person": "james", "title": "High alert: {{ ttl.value }}"}}], "wires": [{"from": "t.fire", "to": "i.in"}, {"from": "t.event", "to": "sev.record", "data": true}, {"from": "t.event", "to": "ttl.record", "data": true}, {"from": "sev.value", "to": "i.a", "data": true}, {"from": "i.true", "to": "n.in"}, {"from": "i.false", "to": "p.in"}, {"from": "ttl.value", "to": "p.text", "data": true, "derived": true}, {"from": "ttl.value", "to": "n.title", "data": true, "derived": true}]}, "diff": {"against": 3, "nodesAdded": [{"id": "n", "kind": "needs_you", "with": {"person": "james", "title": "High alert: {{ ttl.value }}"}}], "nodesRemoved": [{"id": "w", "kind": "wake", "with": {"agent": "oncall", "instructions": "Handle this alert."}}], "nodesChanged": [{"id": "p", "kind": "post", "with": {"channel": "#alerts", "text": "Low alert: {{ ttl.value }}"}}], "wiresAdded": [{"from": "i.true", "to": "n.in"}, {"from": "ttl.value", "to": "n.title", "data": true, "derived": true}], "wiresRemoved": [{"from": "i.true", "to": "w.in"}]}}
    ]}
    """#
}
/// The stand-in core's answers, in the proto's JSON, for the workflows named after fixtures: GetWorkflow with its graph
/// and its file as a graph file, the schema's node kinds, an empty layout, a run that went as the dry run did, and a
/// dry run with each wire's value. The tests' and keys-smoke's stand-ins ask it first.
extension WorkflowGraphStandIn {
    /// each workflow's name, and the fixture it is
    static let workflows: [(name: String, fixture: String)] = [
        ("alert-triage", "Branch"), ("stale-tasks", "Loop"), ("loop-back", "A loop back"), ("deploy-ask", "Wait"),
        ("two-reviewers", "Parallel"), ("canary-graph", "Canary"), ("morning", "Chain"),
    ]

    /// the workflow with an agent's draft waiting (revision 4) beside the revision that runs (3, its fixture)
    static let draftName = "alert-draft"

    /// drafts a Reject turned down, as core keeps them (`rejected_revision`)
    nonisolated(unsafe) static var rejected = Set<String>()

    private static let raw = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] ?? [:]

    private static func rawDraft() -> [String: Any]? { (raw["drafts"] as? [[String: Any]])?.first }

    private static func rawFixture(_ name: String) -> [String: Any]? {
        if name == draftName, let d = rawDraft() {
            return (raw["graphs"] as? [[String: Any]])?.first { ($0["name"] as? String)?.hasPrefix(d["live"] as? String ?? "") == true }
        }
        guard let prefix = workflows.first(where: { $0.name == name })?.fixture else { return nil }
        return (raw["graphs"] as? [[String: Any]])?.first { ($0["name"] as? String)?.hasPrefix(prefix) == true }
    }

    /// The list's rows (ListWorkflows' `workflows`) for these, the draft's last.
    static var rows: [[String: Any]] {
        var draft: [[String: Any]] = []
        if let f = rawFixture(draftName) {
            var row: [String: Any] = ["name": draftName, "title": "Alert triage, drafted", "on": true, "revision": 4, "liveRevision": 3,
                                      "trigger": "WORKFLOW_TRIGGER_KIND_" + trigger(f).uppercased()]
            if rejected.contains(draftName) { row["rejectedRevision"] = 4 }
            draft = [row]
        }
        return workflows.compactMap { w in
            guard let f = rawFixture(w.name) else { return nil }
            return ["name": w.name, "title": f["name"] as? String ?? w.name, "on": true, "revision": 3, "liveRevision": 3,
                    "trigger": "WORKFLOW_TRIGGER_KIND_" + trigger(f).uppercased(), "lastRun": "STATE_DONE", "lastRunAt": "2026-10-25T09:00:00Z"] as [String: Any]
        } + draft
    }

    /// The answer to `method` `path` (with its query) if it's about one of these, or the schema; nil for anything else.
    static func answer(_ method: String, _ fullPath: String) -> (Int, Data)? {
        let path = String(fullPath.split(separator: "?", maxSplits: 1).first ?? "")
        func query(_ p: String) -> String { String(fullPath.split(separator: "?", maxSplits: 1).dropFirst().first ?? "") }
        func ok(_ o: [String: Any]) -> (Int, Data) { (200, (try? JSONSerialization.data(withJSONObject: o)) ?? Data()) }
        if method == "GET", path.hasSuffix("/workflowSchema") {
            return ok(["workflowSchema": ["triggers": [Any](), "steps": [Any](), "nodes": raw["kinds"] ?? [Any]()] as [String: Any]])
        }
        guard let at = path.range(of: "/workflows/") else { return nil }
        let rest = path[at.upperBound...]
        let name = String(rest.prefix { $0 != "/" && $0 != ":" })
        guard let f = rawFixture(name), let graph = f["graph"] as? [String: Any] else { return nil }
        let dry = f["dryRun"] as? [String: Any]
        if name == draftName, let d = rawDraft(), let draftGraph = d["graph"] as? [String: Any] {
            switch (method, String(rest.dropFirst(name.count))) {
            case ("GET", ""):
                // the newest is the agent's draft (4) with core's diff, unless a Reject turned it down; ?revision=3 runs
                var workflow: [String: Any] = ["name": name, "title": "Alert triage, drafted", "on": true, "revision": 4, "liveRevision": 3,
                                               "hasSecret": false]
                if rejected.contains(name) { workflow["rejectedRevision"] = 4 }
                let linked: [String: Any] = ["members": [["id": ["value": "mem_12"], "handle": "graph-builer"] as [String: Any]]]
                if query(path).contains("revision=3") {
                    return ok(["workflow": workflow, "file": ["revision": 3, "text": file(f)] as [String: Any], "graph": graph])
                }
                let draftFile: [String: Any] = ["name": d["name"] ?? "", "graph": ["nodes": draftGraph["nodes"] ?? [], "wires": draftGraph["wires"] ?? []]]
                return ok(["workflow": workflow, "file": ["revision": 4, "text": file(draftFile), "savedBy": ["value": "mem_12"]] as [String: Any],
                           "graph": draftGraph, "diff": d["diff"] ?? [:], "linked": linked])
            case ("POST", ":reject"):
                rejected.insert(name)
                return ok(["workflow": ["name": name, "revision": 4, "liveRevision": 3, "rejectedRevision": 4] as [String: Any]])
            case ("GET", "/layout"): return ok(["layout": ["nodes": [String: Any]()]])
            case ("GET", "/events"), ("GET", "/runs"): return ok([:])
            default: return nil
            }
        }
        switch (method, String(rest.dropFirst(name.count))) {
        case ("GET", ""):
            return ok(["workflow": ["name": name, "title": f["name"] ?? name, "on": true, "revision": 3, "liveRevision": 3, "hasSecret": false] as [String: Any],
                       "file": ["revision": 3, "text": file(f)] as [String: Any], "graph": graph])
        case ("GET", "/layout"): return ok(["layout": ["nodes": [String: Any]()]])
        case ("GET", "/events"): return ok(["events": [Any]()])
        case ("GET", "/runs"):
            guard let dry else { return ok(["runs": [Any]()]) }
            var run: [String: Any] = ["id": ["value": "flowrun_7"], "state": "STATE_DONE", "revision": 3, "step": 0,
                                      "startedAt": "2026-10-25T09:00:00Z", "updatedAt": "2026-10-25T09:00:04Z", "log": log(f, dry)]
            run["wires"] = dry["wires"]
            run["nodes"] = dry["nodes"]
            return ok(["runs": [run]])
        case ("POST", ":test"):
            var out: [String: Any] = ["event": ["severity": "high", "title": "Disk full on db-2"] as [String: Any], "steps": log(f, dry ?? [:])]
            out["wires"] = dry?["wires"]
            out["nodes"] = dry?["nodes"]
            return ok(out)
        default: return nil
        }
    }

    /// GetWorkflowSchema's answer `schema` (a stand-in's own triggers and steps) with the node kinds added.
    static func schema(_ schema: String) -> Data {
        guard var o = (try? JSONSerialization.jsonObject(with: Data(schema.utf8))) as? [String: Any] else { return Data(schema.utf8) }
        var inner = o["workflowSchema"] as? [String: Any] ?? [:]
        inner["nodes"] = raw["kinds"]
        o["workflowSchema"] = inner
        return (try? JSONSerialization.data(withJSONObject: o)) ?? Data(schema.utf8)
    }

    /// Its trigger's kind as the list's words have it: `webhook`, `schedule`.
    private static func trigger(_ f: [String: Any]) -> String {
        let nodes = (f["graph"] as? [String: Any])?["nodes"] as? [[String: Any]] ?? []
        let kind = nodes.compactMap { $0["kind"] as? String }.first { $0.hasPrefix("trigger.") } ?? "trigger.webhook"
        return String(kind.dropFirst("trigger.".count))
    }

    /// What each step did, a line each, for the runs' log and a dry run's steps.
    private static func log(_ f: [String: Any], _ dry: [String: Any]) -> [[String: Any]] {
        let nodes = (f["graph"] as? [String: Any])?["nodes"] as? [[String: Any]] ?? []
        let ran = (dry["nodes"] as? [[String: Any]] ?? []).filter { $0["outcome"] as? String == "ran" }.compactMap { $0["node"] as? String }
        var seen = Set<String>()
        return ran.filter { seen.insert($0).inserted }.compactMap { id in
            guard let kind = nodes.first(where: { $0["id"] as? String == id })?["kind"] as? String, Workflows.stepKinds.contains(kind) else { return nil }
            let line = "\(Workflows.stepName(kind)): as the dry run did"
            return ["step": id, "kind": "WORKFLOW_STEP_KIND_" + kind.uppercased(), "did": line, "would": line, "at": "2026-10-25T09:00:02Z"] as [String: Any]
        }
    }

    /// The fixture as a graph file (FLOW-8, section 8): its nodes, then the wires the file holds (`{{ }}` made the rest).
    static func file(_ f: [String: Any]) -> String {
        var out = "name = \(TOMLWrite.string(f["name"] as? String ?? ""))\non = true\n"
        let graph = f["graph"] as? [String: Any] ?? [:]
        for n in graph["nodes"] as? [[String: Any]] ?? [] {
            out += "\n[[node]]\nid = \(TOMLWrite.string(n["id"] as? String ?? ""))\nkind = \(TOMLWrite.string(n["kind"] as? String ?? ""))\n"
            if let with = n["with"] as? [String: Any], !with.isEmpty {
                out += "[node.with]\n" + with.keys.sorted().map { "\(TOMLWrite.key($0)) = \(toml(with[$0]!))" }.joined(separator: "\n") + "\n"
            }
        }
        for w in graph["wires"] as? [[String: Any]] ?? [] where w["derived"] as? Bool != true {
            out += "\n[[edge]]\nfrom = \(TOMLWrite.string(w["from"] as? String ?? ""))\nto = \(TOMLWrite.string(w["to"] as? String ?? ""))\n"
        }
        return out
    }

    private static func toml(_ v: Any) -> String {
        switch v {
        case let s as String: return TOMLWrite.string(s)
        case let n as NSNumber where CFGetTypeID(n) == CFBooleanGetTypeID(): return n.boolValue ? "true" : "false"
        case let n as NSNumber: return TOMLWrite.value(TOMLWrite.number(n.doubleValue))
        case let a as [Any]: return "[" + a.map(toml).joined(separator: ", ") + "]"
        case let o as [String: Any]: return "{ " + o.keys.sorted().map { "\(TOMLWrite.key($0)) = \(toml(o[$0]!))" }.joined(separator: ", ") + " }"
        default: return "\"\""
        }
    }
}

#endif
