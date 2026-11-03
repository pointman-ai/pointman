"""Agents build workflows from text (docs/dev/workflow-graph.md, section 10; FLOW-11), through MCP alone: the schema's
working example for every node kind, validate_workflow on a step list, an old file or a graph (codes and fixes, nothing
saved), test_workflow's wires, an agent's save as a draft with its diff against what runs, a person turning a draft
down (RejectWorkflow), a step list saved as is, and one agent-built workflow per graph shape of the spec's (fixtures 1
to 5: a chain, a branch, a fork and join, a loop, a wait with a timeout), each switched on by a person's tap and run
end to end."""

import json

import pytest
from fastapi.testclient import TestClient

from messageboard.server import board, db, needs, workflow_runs
from messageboard.server import workflow_graph as graph
from messageboard.server import workflows as wf
from messageboard.server.app import create_app
from tests.test_board import call
from tests.test_server import make_token
from tests.test_workflow_graph import FIXTURES
from tests.test_workflows import CANARY

URL = "/v1/workspaces/ws_1/workflows"
AGENTS = ("shipwright", "triage", "oncall", "reviewer", "security")
CHANNELS = ("security", "eng", "alerts", "tasks", "deploys")


@pytest.fixture
def env(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    with TestClient(create_app(tmp_path)) as c:
        james = make_token(tmp_path, "james", "admin")
        scene = make_token(tmp_path, "scene", "member", "agent")
        for a in AGENTS:
            make_token(tmp_path, a, "member", "agent")
        conn = db.connect(tmp_path / "board.db")
        with db.transaction(conn):
            for ch in CHANNELS:
                board.create_channel(conn, ch, None, board.member_by_handle(conn, "james")["id"])
        yield {"c": c, "data": tmp_path, "james": james, "scene": scene, "conn": conn}
        conn.close()


def tool(env, name: str, **args) -> str:
    """An MCP tool, as the agent: its answer's text (an error fails the test)."""
    text, err = call(env["c"], env["scene"], name, **args)
    assert not err, text
    return text


def switched_on(env, name: str) -> None:
    """The agent proposes it (MCP), and the person's tap switches it on."""
    tool(env, "propose_workflow", workflow=name, person="james")
    card = env["conn"].execute("""SELECT id FROM messages WHERE meta LIKE '%workflow_enable%' ORDER BY id DESC
                                  LIMIT 1""").fetchone()[0]
    r = env["c"].post(f"/v1/workspaces/ws_1/decisions/post_{card}:answer", json={"choice": 1}, headers=env["james"])
    assert r.status_code == 200, r.text
    assert wf.get(env["conn"], 1, name)["enabled"]


def fire(env, name: str, event: dict) -> dict:
    conn = env["conn"]
    with db.transaction(conn):
        rid = wf.saw(conn, wf.get(conn, 1, name), event)
    workflow_runs.run_ready(conn)
    return run_of(env, rid)


def run_of(env, rid: int) -> dict:
    row = env["conn"].execute("SELECT * FROM workflow_runs WHERE id = ?", (rid,)).fetchone()
    return {**dict(row), **{k: json.loads(row[k]) for k in ("gave", "log", "wires", "nodes")}}


def outcomes(run: dict) -> list[tuple]:
    return [(n["node"], n["outcome"]) for n in run["nodes"]]


def wires_of(text: str, rename: dict | None = None) -> set[str]:
    """A graph file's wires (its edges and refs), node ids renamed as `rename` says."""
    rename = rename or {}
    one = lambda p: ".".join([rename.get(p.split(".")[0], p.split(".")[0]), p.split(".")[1]])   # noqa: E731
    return {f"{one(w['from'])} -> {one(w['to'])}" for w in graph.wires(graph.read(text).graph)}


def kept(env, name: str) -> str:
    return wf.get(env["conn"], 1, name)["text"]


# ------------------------------------------------------------------------------------------- the tools


def test_the_schema_has_a_working_example_for_every_node_kind(env):
    s = env["c"].get("/v1/workspaces/ws_1/workflowSchema", headers=env["scene"]).json()["workflowSchema"]
    assert [k["kind"] for k in s["nodes"]] == list(graph.CATALOG)
    for k in s["nodes"]:
        got = env["c"].post(f"{URL}:validate", headers=env["scene"], json={"text": k["example"]}).json()
        assert "problems" not in got, (k["kind"], got["problems"])
        assert k["kind"] in {n["kind"] for n in got["graph"]["nodes"]}
        flow = wf.parse(k["example"])
        from messageboard.server import workflow_engine
        ran = workflow_engine.dry_run(flow, workflow_runs.SAMPLES.get(flow.trigger["kind"]) or {"severity": "high"})
        assert not ran["ended"].startswith("failed"), (k["kind"], ran["ended"])
        assert all(p.get("help") for p in k["ports"] if not p.get("order")) and k["help"]
    text = tool(env, "get_workflow_schema")
    assert "kind: trigger.canary" in text and "literal_only: true" in text and "[[node]]" in text


def test_validate_takes_a_step_list_an_old_file_or_a_graph_and_saves_nothing(env):
    steps = {"name": "Morning", "trigger": {"kind": "schedule", "with": {"cron": "0 9 * * 1-5"}},
             "steps": [{"id": "say", "kind": "post", "with": {"channel": "#eng", "text": "Morning {{ t.at }}"}}]}
    text = tool(env, "validate_workflow", steps=steps)
    assert "problems" not in text and "[[node]]" in text and 'from = "t.fire"' in text
    assert "problems" not in tool(env, "validate_workflow", text=CANARY)               # the old step list
    typo = next(f for f in FIXTURES if f["name"] == "Typo in a port name")["graph"]
    text = tool(env, "validate_workflow", text=graph.dump("Typo", False, typo))
    assert "code: E_UNKNOWN_PORT" in text and "at: t.mems" in text and "fix: Did you mean memo?" in text
    assert "code: E_MISSING_INPUT" in text
    assert wf.listed(env["conn"], 1) == []


def test_an_agents_save_is_a_draft_with_its_diff_and_test_shows_each_wire(env):
    c, conn = env["c"], env["conn"]
    tool(env, "save_workflow", workflow="canary", text=CANARY)
    switched_on(env, "canary")
    text = tool(env, "test_workflow", workflow="canary")
    assert "from: t.memo\n      to: say.text\n    iteration: 1\n    value: \"aws keys on mac-m4\"" in text
    assert "outcome: ran" in text
    # the agent's change is a draft beside the revision that runs, diffed in the graph's own Node and Wire shapes:
    # check taken out, step4's title changed, a note added after it
    live = graph.read(kept(env, "canary")).graph
    draft = {"nodes": [n for n in live["nodes"] if n["id"] != "check"]
             + [{"id": "note", "kind": "post", "with": {"channel": "#eng", "text": "Canary {{ t.memo }}"}}],
             "edges": [e for e in live["edges"] if "check" not in e[0] + e[1]] + [["say.done", "ask.in"],
                                                                                 ["step4.done", "note.in"]]}
    step4 = next(n for n in draft["nodes"] if n["id"] == "step4")
    step4["with"] = {**step4["with"], "title": "Rotate them now"}
    text = tool(env, "save_workflow", workflow="canary", text=graph.dump("Canary fired", True, draft))
    assert "draft: true" in text and "against: 1" in text
    assert "nodes_added:\n    - id: note\n      kind: post" in text and "nodes_removed:\n    - id: check" in text
    got = c.get(f"{URL}/canary", headers=env["james"]).json()["diff"]
    assert got["against"] == 1
    assert got["nodesAdded"] == [{"id": "note", "kind": "post", "with": {"channel": "#eng", "text": "Canary {{ t.memo }}"}}]
    assert got["nodesRemoved"] == [{"id": "check", "kind": "wake", "with": {
        "agent": "shipwright", "instructions": "A decoy fired. Check the machine its memo names, and report."}}]
    assert got["nodesChanged"] == [{"id": "step4", "kind": "needs_you", "with": {"person": "james",
                                                                                 "title": "Rotate them now"}}]
    assert got["wiresAdded"] == [{"from": "say.done", "to": "ask.in"}, {"from": "step4.done", "to": "note.in"},
                                 {"from": "t.memo", "to": "note.text", "data": True, "derived": True}]
    assert got["wiresRemoved"] == [{"from": "say.done", "to": "check.in"}, {"from": "check.done", "to": "ask.in"},
                                   {"from": "t.memo", "to": "step4.title", "data": True, "derived": True}]  # its old ref
    assert "diff" not in c.get(f"{URL}/canary", headers=env["james"], params={"revision": 1}).json()
    assert needs.for_member(conn, board.member_by_handle(conn, "james")["id"], 1)[0]["id"] == "workflows/canary/draft"


def test_a_person_turns_a_draft_down_and_its_agent_is_told(env):
    c, conn = env["c"], env["conn"]
    tool(env, "save_workflow", workflow="canary", text=CANARY)
    switched_on(env, "canary")
    tool(env, "save_workflow", workflow="canary", text=CANARY.replace("Canary fired", "Canary!"))
    james = board.member_by_handle(conn, "james")["id"]
    assert [n["id"] for n in needs.for_member(conn, james, 1)] == ["workflows/canary/draft"]
    # an agent can't, nor a stale or running revision (the tap switched revision 1 on; 2 is the agent's draft)
    assert c.post(f"{URL}/canary:reject", headers=env["scene"], json={"revision": 2}).status_code == 403
    assert c.post(f"{URL}/canary:reject", headers=env["james"], json={"revision": 1}).status_code == 409
    r = c.post(f"{URL}/canary:reject", headers=env["james"], json={"revision": 2, "why": "keep the old name"})
    assert r.status_code == 200, r.text
    w = r.json()["workflow"]
    assert (w["revision"], w["liveRevision"], w["rejectedRevision"], w["on"]) == (2, 1, 2, True)
    assert needs.for_member(conn, james, 1) == []
    told = conn.execute("SELECT body FROM messages WHERE meta LIKE '%workflow_rejected%'").fetchone()[0]
    assert board.mentioned_handles(told) == {"scene"}
    assert "turned down your draft of workflow canary (revision 2); revision 1 still runs. Why: keep the old" in told
    # turned down again: nothing new; the revision stays, and a newer draft waits again
    assert c.post(f"{URL}/canary:reject", headers=env["james"], json={"revision": 2}).status_code == 200
    assert conn.execute("SELECT COUNT(*) FROM messages WHERE meta LIKE '%workflow_rejected%'").fetchone()[0] == 1
    assert c.get(f"{URL}/canary", headers=env["james"], params={"revision": 2}).status_code == 200
    tool(env, "save_workflow", workflow="canary", text=CANARY.replace("Canary fired", "Canary?"))
    w = c.get(f"{URL}/canary", headers=env["james"]).json()["workflow"]
    assert (w["revision"], w["rejectedRevision"]) == (3, 2) and needs.for_member(conn, james, 1)


def test_a_step_list_saves_as_the_graph_it_expands_to(env):
    steps = {"name": "Morning", "on": True, "trigger": {"kind": "schedule", "with": {"cron": "0 9 * * 1-5"}},
             "steps": [{"id": "say", "kind": "post", "with": {"channel": "#eng", "text": "Morning {{ t.at }}"}}]}
    r = env["c"].post(f"{URL}/morning:save", headers=env["james"], json={"steps": steps})
    assert r.status_code == 200 and r.json()["workflow"]["on"], r.text
    assert graph.read(kept(env, "morning")).graph == graph.read_steps(steps).graph
    bad = {**steps, "steps": [{"id": "say", "kind": "post", "with": {"channel": "#eng"}}]}
    r = env["c"].post(f"{URL}/morning:save", headers=env["james"], json={"steps": bad})
    assert r.status_code == 422 and r.json()["error"]["problems"][0]["code"] == "E_MISSING_INPUT"
    assert env["c"].post(f"{URL}/morning:save", headers=env["james"], json={}).status_code == 422
    r = env["c"].post(f"{URL}/morning:save", headers=env["james"], json={"steps": steps, "text": CANARY})
    assert r.status_code == 422


# ------------------------------------------------------------------------------------------- the five shapes


def target(n: int) -> str:
    """Fixture n of the spec's (1 to 5) as a graph file: the shape an agent's workflow must reach."""
    return graph.dump("target", True, FIXTURES[n - 1]["graph"])


def test_a_chain_from_a_step_list(env):
    steps = {"name": "Morning check", "on": True, "trigger": {"kind": "schedule", "with": {"cron": "0 9 * * 1-5"}},
             "steps": [{"id": "p", "kind": "post", "with": {"channel": "#eng", "text": "Daily check at {{ t.at }}"}},
                       {"id": "w", "kind": "wake", "with": {"agent": "triage", "instructions": "Look at open work.",
                                                            "thread": "{{ p.post }}"}}]}
    assert "problems" not in tool(env, "validate_workflow", steps=steps)
    assert "draft: true" in tool(env, "save_workflow", workflow="morning", steps=steps)
    assert wires_of(kept(env, "morning")) == wires_of(target(1))
    switched_on(env, "morning")
    run = fire(env, "morning", {"at": "2026-10-27T09:00:00+00:00"})
    assert run["state"] == "done" and outcomes(run) == [("t", "ran"), ("p", "ran"), ("w", "ran")]


def test_a_branch_from_a_step_list(env):
    steps = {"name": "Alert triage", "on": True, "trigger": {"kind": "webhook"},
             "steps": [{"id": "i", "kind": "if", "with": {"test": "is", "a": "{{ event.severity }}", "b": "high"}},
                       {"id": "w", "kind": "wake", "with": {"agent": "oncall", "instructions": "Handle this alert."}},
                       {"id": "p", "kind": "post", "after": "i.false",
                        "with": {"channel": "#alerts", "text": "Alert: {{ event.title }}"}}]}
    tool(env, "save_workflow", workflow="alerts", steps=steps)
    assert wires_of(kept(env, "alerts"), {"event_severity": "sev", "event_title": "ttl"}) == wires_of(target(2))
    switched_on(env, "alerts")
    high = fire(env, "alerts", {"severity": "high", "title": "Disk full"})
    assert ("w", "ran") in outcomes(high) and ("p", "skipped") in outcomes(high)
    low = fire(env, "alerts", {"severity": "low", "title": "Disk at 80%"})
    assert ("p", "ran") in outcomes(low) and ("w", "skipped") in outcomes(low)


def test_a_fork_and_join_as_a_graph(env):
    text = target(3).replace('name = "target"', 'name = "Two reviewers"')
    assert "problems" not in tool(env, "validate_workflow", text=text)
    tool(env, "save_workflow", workflow="reviewers", text=text)
    assert wires_of(kept(env, "reviewers")) == wires_of(target(3))
    switched_on(env, "reviewers")
    run = fire(env, "reviewers", {"title": "MB-1"})
    assert run["state"] == "done" and outcomes(run) == [("t", "ran"), ("r", "ran"), ("c", "ran"), ("j", "ran"),
                                                        ("p", "ran")]


def test_a_loop_as_a_graph(env):
    # a call node runs an extension's command, which no machine here has: the agent's loop takes its list from a const,
    # and the rest is fixture 4's
    text = target(4).replace('kind = "call"\n[node.with]\nkind = "tasks.stale"',
                             'kind = "const"\n[node.with]\nvalue = ["MB-1", "MB-2"]\ntype = "list"')
    text = text.replace('from = "t.fire"\nto = "g.in"', 'from = "t.fire"\nto = "f.in"').replace(
        '[[edge]]\nfrom = "g.done"\nto = "f.in"\n', "").replace('from = "g.items"', 'from = "g.value"')
    assert "problems" not in tool(env, "validate_workflow", text=text)
    tool(env, "save_workflow", workflow="nudge", text=text)
    assert wires_of(kept(env, "nudge")) == (wires_of(target(4)) - {"t.fire -> g.in", "g.done -> f.in",
                                                                    "g.items -> f.list"}) | {"t.fire -> f.in",
                                                                                             "g.value -> f.list"}
    switched_on(env, "nudge")
    run = fire(env, "nudge", {"at": "2026-10-27T09:00:00+00:00"})
    assert run["state"] == "done", run["error"]
    assert [o for o in outcomes(run) if o[0] in ("n", "s")] == [("n", "ran"), ("n", "ran"), ("s", "ran")]


def test_a_wait_with_a_timeout_as_a_graph(env):
    text = target(5).replace('name = "target"', 'name = "Approve a deploy"')
    tool(env, "save_workflow", workflow="deploy", text=text)
    assert wires_of(kept(env, "deploy")) == wires_of(target(5))
    switched_on(env, "deploy")
    run = fire(env, "deploy", {"version": "2.4.1"})
    assert run["state"] == "waiting"
    env["conn"].execute("UPDATE workflow_waits SET until = ? WHERE run_id = ?", (db.now() - 1, run["id"]))
    env["conn"].execute("UPDATE workflow_runs SET resume_at = ? WHERE id = ?", (db.now() - 1, run["id"]))
    workflow_runs.run_ready(env["conn"])
    run = run_of(env, run["id"])
    assert run["state"] == "done" and ("n", "ran") in outcomes(run) and ("d", "skipped") in outcomes(run)
    [card] = needs.for_member(env["conn"], board.member_by_handle(env["conn"], "james")["id"], 1)
    assert card["title"] == "Deploy ask unanswered"
