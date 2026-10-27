"""Workflow graphs (docs/dev/workflow-graph.md; FLOW-9): the spec's 20 fixtures each give exactly their codes, every
code in the spec is reachable and says how to fix it, a step list expands as the reference checker expands it, the
canary converts once and dry-runs as it did, and the calls: ValidateWorkflow, SaveWorkflow's errors and warnings,
GetWorkflow's parsed graph, the schema's node kinds, and the layout record.

The fixtures are the spec's own (tests/workflow_graph_fixtures.json, from FLOW-8's page beside validate.mjs)."""

import json
import re
import tomllib
from pathlib import Path

import pytest

from messageboard.server import db, workflow_runs
from messageboard.server import workflow_graph as graph
from messageboard.server import workflows as wf
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_workflows import CANARY

FIXTURES = json.loads((Path(__file__).parent / "workflow_graph_fixtures.json").read_text())
SPEC = Path(__file__).resolve().parents[1] / "docs" / "dev" / "workflow-graph.md"
NEXT = "/v1/workspaces/ws_1"
FLOWS = f"{NEXT}/workflows"


def codes(problems: list[dict], warnings: bool = False) -> list[str]:
    return sorted({p["code"] for p in problems if bool(p.get("warning")) == warnings})


def G(nodes, edges) -> dict:
    return {"nodes": [{"id": i, "kind": k, "with": w} for i, k, w in nodes], "edges": edges}


def same(a: dict, b: dict) -> bool:
    """Two graphs with the same nodes and edges, in any order."""
    def norm(g: dict) -> tuple:
        return (sorted(json.dumps({**n, "with": n.get("with") or {}}, sort_keys=True) for n in g["nodes"]),
                sorted(map(tuple, g["edges"])))
    return norm(a) == norm(b)


@pytest.mark.parametrize("fx", FIXTURES, ids=[f["name"] for f in FIXTURES])
def test_each_of_the_specs_fixtures_gives_exactly_its_codes(fx):
    got = graph.validate(fx["graph"])
    assert (codes(got), codes(got, warnings=True)) == (fx["errors"], fx["warnings"]), got
    assert all(p["message"] and p["fix"] for p in got)
    # and the same as a file: written out and read back, the same graph and the same codes
    back = graph.read(graph.dump("x", False, fx["graph"]))
    assert same(back.graph, fx["graph"])
    assert (codes(back.problems), codes(back.problems, warnings=True)) == (fx["errors"], fx["warnings"])


SCHEDULE, POST = ("t", "trigger.schedule", {"cron": "* * * * *"}), ("p", "post", {"text": "x"})
MORE = {    # the spec's codes no fixture gives
    "E_DUP_ID": G([SCHEDULE, POST, POST], [["t.fire", "p.in"]]),
    "E_UNKNOWN_KIND": G([SCHEDULE, ("p", "posst", {"text": "x"})], [["t.fire", "p.in"]]),
    "E_UNKNOWN_NODE": G([SCHEDULE, POST], [["t.fire", "p.in"], ["q.post", "p.reply_to"]]),
    "E_WIRE_KIND": G([SCHEDULE, POST], [["t.fire", "p.in"], ["t.fire", "p.text"]]),
    "E_NO_TRIGGER": G([POST], []),
}


def test_every_code_in_the_spec_is_given_with_its_fix():
    table = set(re.findall(r"^\| `([EW]_[A-Z_]+)`", SPEC.read_text(), re.M))
    assert len(table) == 18
    given = {c for fx in FIXTURES for c in fx["errors"] + fx["warnings"]}
    for code, g in MORE.items():
        got = graph.validate(g)
        assert code in codes(got), (code, got)
        assert all(p["fix"] for p in got)
        given.add(code)
    assert given == table
    assert graph.validate(MORE["E_UNKNOWN_KIND"])[0]["fix"] == "Did you mean post?"


def test_who_is_woken_or_asked_is_written_never_wired():
    # a webhook's body can't pick who's asked, by a wire or by a ref (section 3)
    for w in ({"person": "{{ t.memo }}", "text": "?", "options": ["a", "b"]},
              {"person": "james", "text": "?", "options": ["a", "b"], "minutes": "{{ t.memo }}"}):
        got = graph.validate(G([("t", "trigger.canary", {}), ("a", "ask", w)], [["t.fire", "a.in"]]))
        assert codes(got) == (["E_LITERAL_ONLY"] if w["person"] != "james" else ["E_TYPE"]), got
    # a wait's from: a literal, or an ask's by
    ok = G([("t", "trigger.canary", {}), ("a", "ask", {"person": "james", "text": "?", "options": ["a", "b"]}),
            ("w", "wait", {"for": "time", "minutes": 5})],
           [["t.fire", "a.in"], ["a.answered", "w.in"], ["a.by", "w.from"]])
    assert graph.validate(ok) == []
    ok["edges"][-1] = ["a.answer", "w.from"]
    assert codes(graph.validate(ok)) == ["E_LITERAL_ONLY"]


def test_a_calls_command_and_machine_are_written_and_its_answers_fields_are_outputs():
    # (CVE-14) a webhook's body can't pick the command that runs as the workflow's person, nor its machine
    def call(w, edges=()):
        return graph.validate(G([("t", "trigger.webhook", {}), ("scan", "call", {"kind": "cve.scan", **w}),
                                 ("say", "post", {"channel": "#security", "text": "{{ scan.new }} new"})],
                                [["t.fire", "scan.in"], ["scan.done", "say.in"], *edges]))
    assert call({}) == [] and call({"machine": "studio", "timeout_minutes": 30}) == []
    assert call({}, [["t.event", "scan.params"]]) == []                       # its params may come from the event
    assert codes(call({"kind": "{{ t.event }}"})) == ["E_LITERAL_ONLY"]
    assert codes(call({}, [["t.event", "scan.machine"]])) == ["E_LITERAL_ONLY"]
    assert codes(call({"kind": "scan"})) == ["E_LITERAL"] and codes(call({"timeout_minutes": 0})) == ["E_LITERAL"]
    # any top-level field of its answer is an output, read as any; its whole answer is a record, read by a field
    got = graph.validate(G([("t", "trigger.webhook", {}), ("scan", "call", {"kind": "cve.scan"}),
                            ("i", "if", {"test": "above", "b": 0}), ("say", "post", {"text": "{{ scan.answer }}"})],
                           [["t.fire", "scan.in"], ["scan.done", "i.in"], ["scan.new", "i.a"], ["i.true", "say.in"]]))
    assert [(p["code"], p["at"]) for p in got] == [("E_TYPE", "scan.answer -> say.text")]
    assert codes(call({}, [["scan.done", "scan.in"]])) == ["E_CYCLE"]                 # order ports stay its own


def test_refs_nested_in_a_record_or_list_are_checked_and_wired():
    """FLOW-30 (release-pointman's 08:00 run, flowrun_2): a {{ ref }} inside a call's params record was never checked
    nor wired, so a file with a ref to nothing saved and dry-ran clean."""
    def call(params, edges=()):
        g = G([("t", "trigger.webhook", {}), ("x", "field", {"path": "sha", "as": "text"}),
               ("scan", "call", {"kind": "cve.scan", "params": params})],
              [["t.fire", "scan.in"], ["t.event", "x.record"], *edges])
        return graph.validate(g), graph.wires(g)
    got, wires = call({"sha": "{{ x.value }}", "tags": ["release", "{{ x.value }}"], "event": "{{ t.event }}"})
    assert got == [], got                       # a whole ref to a record goes in as the record, not as text
    assert [(w["from"], w["to"]) for w in wires if w["derived"]] == [
        ("x.value", "scan.params"), ("x.value", "scan.params"), ("t.event", "scan.params")]
    got, _ = call({"sha": "{{ nothing.value }}", "at": "{{ t.event }} {{ x.nope }}", "n": ["{{ x }}"]})
    assert sorted((p["code"], p["at"]) for p in got) == [
        ("E_TYPE", "t.event -> scan.params"),                 # a record written into text
        ("E_UNKNOWN_NODE", "nothing.value -> scan.params"), ("E_UNKNOWN_NODE", "scan.params"),
        ("E_UNKNOWN_PORT", "x.nope -> scan.params")], got
    # a literal-only field takes no ref, however deep
    g = G([("t", "trigger.manual", {"inputs": [{"name": "sha", "help": "{{ t.by }}"}]})], [])
    assert codes(graph.validate(g)) == ["E_LITERAL_ONLY"]


def test_a_step_list_expands_as_the_reference_does():
    shorthand = {"name": "Canary fired", "trigger": {"id": "t", "kind": "trigger.canary"}, "steps": [
        {"id": "say", "kind": "post", "with": {"channel": "#security", "thread": "Canary",
                                               "text": "Decoy {{ t.memo }} used from {{ t.src_ip }}"}},
        {"id": "ask", "kind": "ask", "with": {"person": "james", "text": "Real or a test?",
                                              "options": ["Real", "A test"]}},
        {"id": "real", "kind": "if", "with": {"test": "is", "a": "{{ ask.choice }}", "b": 1}},
        {"id": "rotate", "kind": "needs_you", "after": "real.true", "with": {"person": "james",
                                                                            "title": "Rotate the keys"}}]}
    got = graph.read_steps(shorthand)
    want = next(f for f in FIXTURES if f["name"] == "Canary (expanded from the step list)")["graph"]
    assert got.problems == [] and same(got.graph, want)
    assert graph.read(got.text).graph == got.graph            # its graph file says the same


def test_an_old_files_refs_conditions_and_waits_expand():
    got = graph.read('''name = "CI"
[trigger]
kind = "webhook"
where = [{ field = "event.status", is = "failed" }]
[[step]]
id = "say"
post = { channel = "#ci", text = "{{ event.branch }} failed: {{ event.pull_request.title }}" }
[[step]]
id = "w"
wait = { for = "reply", in = "steps.say.post", minutes = 30 }
[[step]]
if = [{ field = "event.branch", is = "main" }, { field = "steps.w.post", exists = true }]
post = { reply_to = "steps.say.post", text = "Thanks" }
''')
    assert got.problems == [] and got.steps
    nodes = {n["id"]: n for n in got.graph["nodes"]}
    # the event's fields through field nodes, one per path; `in` is reply_in; a condition per if node
    assert nodes["say"]["with"]["text"] == "{{ event_branch.value }} failed: {{ event_pull_request_title.value }}"
    assert nodes["event_branch"] == {"id": "event_branch", "kind": "field", "with": {"path": "branch"}}
    assert nodes["t"]["with"] == {"where": [{"field": "event.status", "is": "failed"}]}
    assert [n["id"] for n in got.graph["nodes"] if n["kind"] == "if"] == ["if_step3", "if_step3_2"]
    edges = got.graph["edges"]
    assert ["say.post", "w.reply_in"] in edges and ["say.post", "step3.reply_to"] in edges
    # a wait goes on from both its exits, and each false goes on to the step after (none here)
    assert ["w.done", "if_step3.in"] in edges and ["w.timed_out", "if_step3.in"] in edges
    assert ["if_step3.true", "if_step3_2.in"] in edges and ["if_step3_2.true", "step3.in"] in edges
    # and back as the steps v1's runner runs
    c = graph.chain(got.graph)
    assert c.trigger == {"kind": "webhook"} and c.where == [{"field": "event.status", "is": "failed"}]
    assert c.steps[1]["args"] == {"for": "reply", "in": "steps.say.post", "minutes": 30}
    assert c.steps[2] == {"id": "step3", "kind": "post", "when": [{"field": "event.branch", "is": "main"},
                                                                  {"field": "steps.w.post", "exists": True}],
                          "args": {"reply_to": "steps.say.post", "text": "Thanks"}}


# what the canary's dry run said before graphs (workflow_runs.dry_run on today's file, 25 Oct 2026)
TODAY = [
    {"id": "say", "kind": "post",
     "would": "post in #security › Canary: Decoy aws keys on mac-m4 used from 203.0.113.7"},
    {"id": "check", "kind": "wake",
     "would": "wake @shipwright: A decoy fired. Check the machine its memo names, and report."},
    {"id": "ask", "kind": "ask", "would": "ask @james: Canary aws keys on mac-m4: real or a test? (Real / A test), "
                                          "then wait for the answer"},
    {"id": "step4", "kind": "needs_you", "would": "runs if steps.ask.choice hold(s), once known: put in @james's "
                                                  "Needs you: Rotate the keys aws keys on mac-m4 names"},
]


def test_the_canary_converts_once_validates_and_dry_runs_as_today():
    text = graph.converted(CANARY)
    assert text is not None and "[[node]]" in text and "[[step]]" not in text
    assert graph.read(text).problems == []
    flow = wf.parse(text)
    assert flow.chain and flow.steps == wf.parse(CANARY, sent=True).steps
    assert workflow_runs.dry_run(flow, workflow_runs.SAMPLES["canary"]) == TODAY
    assert graph.converted(text) is None                     # a graph file is never converted again
    # a step list's comments come along, at the top
    noted = graph.converted(CANARY.replace('kind = "canary"\n', 'kind = "canary"\n# a test alert isn\'t a decoy\n'))
    assert noted.startswith('name = "Canary fired"\non = true\n\n# a test alert isn\'t a decoy\n\n[[node]]\n')
    assert wf.parse(noted).steps == flow.steps
    # the derived wires come from its refs, and are never written as edges
    wires = graph.wires(graph.read(text).graph)
    assert {"from": "t.memo", "to": "say.text", "data": True, "derived": True} in wires
    assert {"from": "ask.choice", "to": "if_step4.a", "data": True, "derived": False} in wires
    assert {"from": "t.fire", "to": "say.in", "data": False, "derived": False} in wires
    assert "t.memo" not in "".join(line for line in text.splitlines() if line.startswith(("from", "to")))


# production's canary as it ran before graphs (revision 2, saved 22 Oct 2026), and its dry run then
LIVE_CANARY = '''name = "Canary fired"
on = true

[trigger]
kind = "canary"
# Canarytokens checks a new token's webhook with a test alert: it isn't a decoy being used
where = [{ field = "event.token", is_not = "a+test+token" }]

[[step]]
id = "say"
post = { channel = "#security", thread = "Canary", text = "Decoy used: {{ event.memo }}, from {{ event.src_ip }} at {{ event.time }} ({{ event.token_type }})." }

[[step]]
id = "check"
wake = { agent = "shipwright", thread = "steps.say.post", instructions = "A decoy fired. Check the machine and file its memo names: who or what read it, from where, and whether anything else was touched. Report here, and say whether it looks real or like a test." }

[[step]]
id = "ask"
ask = { person = "james", thread = "steps.say.post", text = "Canary {{ event.memo }}: real or a test?", options = ["Real", "A test"] }

[[step]]
if = [{ field = "steps.ask.choice", is = 1 }]
needs_you = { person = "james", title = "Rotate what {{ event.memo }} names, and check the machine" }
'''
LIVE_TODAY = [
    {"id": "say", "kind": "post", "would": "post in #security › Canary: Decoy used: aws keys on mac-m4, from 203.0.113.7 at 2026-10-22 06:00:00 (UTC) (aws_keys)."},
    {"id": "check", "kind": "wake", "would": "wake @shipwright: A decoy fired. Check the machine and file its memo names: who or what read it, from where, and whether anything else was touched. Report here, and say whether it looks real or like a test."},
    {"id": "ask", "kind": "ask", "would": "ask @james: Canary aws keys on mac-m4: real or a test? (Real / A test), then wait for the answer"},
    {"id": "step4", "kind": "needs_you", "would": "runs if steps.ask.choice hold(s), once known: put in @james's Needs you: Rotate what aws keys on mac-m4 names, and check the machine"},
]


def test_the_live_canary_converts_and_dry_runs_as_today():
    text = graph.converted(LIVE_CANARY)
    assert text is not None and graph.read(text).problems == []
    assert "# Canarytokens checks a new token's webhook" in text
    flow = wf.parse(text)
    assert flow.where == [{"field": "event.token", "is_not": "a+test+token"}]
    assert workflow_runs.dry_run(flow, workflow_runs.SAMPLES["canary"]) == LIVE_TODAY
    assert {(e[0], e[1]) for e in graph.read(text).graph["edges"]} >= {("say.post", "check.thread"),
                                                                        ("say.post", "ask.thread")}


def test_a_graph_that_isnt_a_chain_dry_runs_by_its_nodes():
    branch = next(f for f in FIXTURES if f["name"] == "Branch: alert triage")["graph"]
    flow = wf.parse(graph.dump("Alerts", True, branch))
    assert not flow.chain and flow.steps == [] and flow.trigger == {"kind": "webhook"}
    # what each action it reaches would do (the graph runner's dry run, FLOW-10)
    assert workflow_runs.dry_run(flow, {"severity": "high"}) == [
        {"id": "w", "kind": "wake", "would": "wake @oncall: Handle this alert."}]


def test_the_stored_canary_converts_in_place(env):  # noqa: F811
    """Production's canary as a core from before graphs kept it: revision 1 (claude's) and revision 2 (shipwright's,
    the live one, switched on by james). The migration rewrites each text as its graph and nothing else."""
    c, james = env["client"], env["james"]
    live1 = LIVE_CANARY.replace("({{ event.token_type }}).", "({{ event.token_type }}). Manage it: "
                                                              "{{ event.manage_url }}")
    for _ in range(2):
        assert c.post(f"{FLOWS}/canary:save", headers=james, json={"text": CANARY}).status_code == 200
    assert c.post(f"{FLOWS}/odd:save", headers=james, json={"text": CANARY}).status_code == 200
    conn = db.connect(env["data"] / "board.db")
    try:
        odd = CANARY.replace('id = "say"', 'id = "say-it"')       # v1 let an id have a -: not the same steps
        scene = conn.execute("SELECT id FROM members WHERE handle = 'scene'").fetchone()[0]
        with db.transaction(conn):    # as a core from before graphs kept them
            conn.execute("UPDATE workflows SET text = ? WHERE name = 'canary'", (LIVE_CANARY,))
            conn.execute("""UPDATE workflow_revisions SET text = ?, saved_by = ? WHERE revision = 1 AND workflow_id =
                            (SELECT id FROM workflows WHERE name = 'canary')""", (live1, scene))
            conn.execute("""UPDATE workflow_revisions SET text = ? WHERE revision = 2 AND workflow_id =
                            (SELECT id FROM workflows WHERE name = 'canary')""", (LIVE_CANARY,))
            conn.execute("UPDATE workflows SET text = ? WHERE name = 'odd'", (odd,))
            conn.execute("UPDATE workflow_revisions SET text = ? WHERE workflow_id = (SELECT id FROM workflows "
                         "WHERE name = 'odd')", (odd,))
            # a kept step list doesn't read any more: core reads graph files only
            with pytest.raises(wf.Problems) as e:
                wf.parse(LIVE_CANARY)
            assert e.value.problems[0]["code"] == "E_PARSE"
        before = [dict(r) for r in conn.execute("""SELECT workflow_id, revision, saved_by, saved_at FROM
                                                   workflow_revisions ORDER BY workflow_id, revision""")]
        row0 = dict(conn.execute("SELECT * FROM workflows WHERE name = 'canary'").fetchone())
        with db.transaction(conn):
            assert wf.convert_stored(conn) == 5                    # canary's file and 2 revisions, odd's and 1
        row = dict(conn.execute("SELECT * FROM workflows WHERE name = 'canary'").fetchone())
        assert row["text"] == graph.converted(LIVE_CANARY)
        assert {k: v for k, v in row.items() if k != "text"} == {k: v for k, v in row0.items() if k != "text"}
        assert (row["revision"], row["live_revision"], row["enabled"]) == (2, 2, 1)
        texts = [r[0] for r in conn.execute("SELECT text FROM workflow_revisions WHERE workflow_id = ? ORDER BY "
                                            "revision", (row["id"],))]
        assert texts == [graph.converted(live1), graph.converted(LIVE_CANARY)]
        assert [dict(r) for r in conn.execute("""SELECT workflow_id, revision, saved_by, saved_at FROM
                                                 workflow_revisions ORDER BY workflow_id, revision""")] == before
        assert wf.parse(texts[1]).steps and workflow_runs.dry_run(wf.parse(texts[1]),
                                                                  workflow_runs.SAMPLES["canary"]) == LIVE_TODAY
        # odd's ids changed (say-it is say_it), so it's kept as its graph and logged
        got = conn.execute("SELECT text FROM workflows WHERE name = 'odd'").fetchone()[0]
        assert got == graph.read(odd).text and [s.id for s in wf.parse(got).steps][0] == "say_it"
        with db.transaction(conn):
            assert wf.convert_stored(conn) == 0                    # once
        got = c.get(f"{FLOWS}/canary", headers=james).json()
        assert got["file"]["text"] == row["text"] and got["workflow"]["on"] is True
        assert "# Canarytokens checks" in got["file"]["text"]
    finally:
        conn.close()


def test_validate_checks_a_file_or_a_step_list_and_saves_nothing(env):  # noqa: F811
    c, scene = env["client"], env["scene"]
    r = c.post(f"{FLOWS}:validate", headers=scene, json={"text": CANARY})
    assert r.status_code == 200, r.text
    out = r.json()
    assert "problems" not in out and out["text"] == graph.converted(CANARY)
    assert [n["id"] for n in out["graph"]["nodes"]] == ["t", "say", "check", "ask", "if_step4", "step4"]
    assert {"from": "t.memo", "to": "say.text", "data": True, "derived": True} in out["graph"]["wires"]
    typo = next(f for f in FIXTURES if f["name"] == "Typo in a port name")["graph"]
    out = c.post(f"{FLOWS}:validate", headers=scene, json={"text": graph.dump("Typo", False, typo)}).json()
    assert {(p["code"], p["at"]) for p in out["problems"]} == {("E_UNKNOWN_PORT", "t.mems"),
                                                              ("E_MISSING_INPUT", "p.text")}
    assert next(p for p in out["problems"] if p["code"] == "E_UNKNOWN_PORT")["fix"].startswith("Did you mean memo?")
    steps = {"name": "Nudge", "trigger": {"kind": "schedule", "with": {"cron": "0 9 * * 1"}}, "steps": [
        {"id": "say", "kind": "post", "with": {"channel": "#eng", "text": "Morning, {{ t.at }}"}},
        {"id": "wait", "kind": "wait", "with": {"for": "time", "minutes": 30}}]}
    out = c.post(f"{FLOWS}:validate", headers=scene, json={"steps": steps}).json()
    assert "problems" not in out, out
    assert tomllib.loads(out["text"])["node"][2] == {"id": "wait", "kind": "wait",
                                                    "with": {"for": "time", "minutes": 30}}   # 30, not 30.0
    assert c.get(FLOWS, headers=scene).json().get("workflows", []) == []
    assert c.post(f"{FLOWS}:validate", headers=scene, json={}).status_code == 422       # one of them


def test_a_save_with_errors_is_refused_and_one_with_warnings_saves(env):  # noqa: F811
    c, james = env["client"], env["james"]
    loop = next(f for f in FIXTURES if f["name"] == "Order loops with no foreach")["graph"]
    r = c.post(f"{FLOWS}/loop:save", headers=james, json={"text": graph.dump("Loop", False, loop)})
    assert r.status_code == 422
    assert [(p["code"], p["at"]) for p in r.json()["error"]["problems"]] == [("E_CYCLE", "p -> q -> p")]
    joined = next(f for f in FIXTURES if f["name"] == "A join over both exits of one if")["graph"]
    r = c.post(f"{FLOWS}/joined:save", headers=james, json={"text": graph.dump("Joined", False, joined)})
    assert r.status_code == 200, r.text
    assert [(p["code"], p["at"], p["warning"]) for p in r.json()["warnings"]] == [("W_JOIN_EXITS", "j", True)]
    got = c.get(f"{FLOWS}/joined", headers=james).json()
    assert len(got["graph"]["nodes"]) == 7 and not any(w.get("derived") for w in got["graph"]["wires"])
    assert {"from": "x.post", "to": "j.x", "data": True} in got["graph"]["wires"]
    assert {"from": "i.true", "to": "x.in"} in got["graph"]["wires"]
    # any valid graph dry-runs, switches on and is proposed, now the graph runner runs it (FLOW-10)
    r = c.post(f"{FLOWS}/joined:test", headers=james, json={"event": {"s": "x"}})
    assert r.status_code == 200 and {"node": "j", "iteration": 1, "outcome": "skipped"} in r.json()["nodes"]
    on = graph.dump("Joined", True, joined)
    r = c.post(f"{FLOWS}/joined:save", headers=env["scene"], json={"text": on})
    assert r.status_code == 200 and r.json()["draft"] is True and not r.json()["workflow"].get("on")
    r = c.post(f"{FLOWS}/joined:propose", headers=env["scene"], json={"person": {"handle": "james"}})
    assert r.status_code == 200, r.text
    r = c.post(f"{FLOWS}/joined:save", headers=james, json={"text": on})
    assert r.status_code == 200 and r.json()["workflow"]["on"] is True


def test_the_schema_has_every_node_kind_with_its_ports(env):  # noqa: F811
    s = env["client"].get(f"{NEXT}/workflowSchema", headers=env["scene"]).json()["workflowSchema"]
    kinds = {k["kind"]: k for k in s["nodes"]}
    assert list(kinds) == list(graph.CATALOG)
    ask = {p["name"]: p for p in kinds["ask"]["ports"]}
    assert ask["person"] == {"name": "person", "type": "handle", "required": True, "literalOnly": True,
                             "help": "who decides: a handle, written in the file"}
    assert ask["in"]["order"] and ask["in"].get("type", "") == ""
    assert ask["choice"]["out"] and ask["choice"]["type"] == "number" and ask["timed_out"]["order"]
    assert kinds["field"]["pure"] and not kinds["post"].get("pure")
    call = {p["name"]: p for p in kinds["call"]["ports"]}
    assert [n for n, p in call.items() if p.get("out")] == ["done", "items", "answer", "why", "failed"]
    assert call["kind"]["required"] and call["kind"]["literalOnly"] and call["machine"]["literalOnly"]
    assert call["params"]["type"] == "record" and call["timeout_minutes"]["type"] == "number"
    for k in kinds.values():      # each example is a graph file using its kind, with no problems (FLOW-11)
        nodes = tomllib.loads(k["example"])["node"]
        assert k["kind"] in {n["kind"] for n in nodes} and k["help"]
        assert graph.read(k["example"]).problems == [], k["kind"]


def test_the_layout_is_a_record_of_its_own(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    assert c.post(f"{FLOWS}/canary:save", headers=james, json={"text": CANARY}).status_code == 200
    got = c.get(f"{FLOWS}/canary/layout", headers=scene)
    assert got.status_code == 200 and got.json()["layout"] == {}, got.text
    # an agent moves two nodes, then a person one of them: only what moved is sent
    r = c.patch(f"{FLOWS}/canary/layout", headers=scene,
                json={"layout": {"nodes": {"say": {"x": 10, "y": 20}, "ask": {"x": 300.5, "y": 20}}}})
    assert r.status_code == 200, r.text
    r = c.patch(f"{FLOWS}/canary/layout", headers=james, json={"layout": {"nodes": {"ask": {"x": 280, "y": 40}}}})
    layout = r.json()["layout"]
    assert layout["nodes"] == {"say": {"x": 10, "y": 20}, "ask": {"x": 280, "y": 40}}
    assert layout["updatedBy"]["value"].startswith("mem_") and layout["updatedAt"]
    assert [m["handle"] for m in r.json()["linked"]["members"]] == ["james"]
    assert c.get(f"{FLOWS}/canary/layout", headers=env["mac"]).json()["layout"]["nodes"] == layout["nodes"]
    # no revision, no draft: the file is as it was
    w = c.get(f"{FLOWS}/canary", headers=james).json()["workflow"]
    assert w["revision"] == 1 and w["liveRevision"] == 1
    # node ids as a file's; a guest reads but doesn't move
    assert c.patch(f"{FLOWS}/canary/layout", headers=scene,
                   json={"layout": {"nodes": {"Say!": {"x": 1, "y": 1}}}}).status_code == 422
    conn = db.connect(env["data"] / "board.db")
    try:
        conn.execute("UPDATE workspace_members SET role = 'guest' WHERE member_id = "
                     "(SELECT id FROM members WHERE handle = 'editor')")
    finally:
        conn.close()
    assert c.patch(f"{FLOWS}/canary/layout", headers=env["editor"],
                   json={"layout": {"nodes": {"say": {"x": 1, "y": 1}}}}).status_code == 403
    assert c.get(f"{FLOWS}/canary/layout", headers=env["editor"]).status_code == 200
    assert c.get(f"{FLOWS}/nope/layout", headers=james).status_code == 404
