"""Workflows' calls from workflows_service.proto (TYPES-5, docs/dev/types.md) through /next: a workflow by its id or
name, its file saved (a person's switches it on, an agent's is a draft), tried, proposed to a person, rekeyed, given a
sender's key and deleted, what its trigger saw and its runs as typed messages, paged; and what they refuse."""

import pytest

from messageboard.server import db, workflow_runs
from messageboard.server import workflows as wf
from tests.test_board import env  # noqa: F401  (a fixture)
from tests.test_workflows import CANARY, made_channels

NEXT = "/v1/workspaces/ws_1"
FLOWS = f"{NEXT}/workflows"
CI = '''name = "CI"
on = true
[trigger]
kind = "webhook"
verify = "secret-url"
where = [{ field = "event.status", is = "failed" }]
[[step]]
id = "say"
post = { channel = "ch_9102", text = "CI failed on {{ event.branch }}" }
[[step]]
id = "ask"
ask = { person = "james", text = "Rerun {{ event.branch }}?", options = ["Yes", "No"] }
'''
REPLY = '''name = "Reply"
on = true
[trigger]
kind = "webhook"
[[step]]
id = "say"
post = { channel = "ch_9102", text = "Reply to this" }
[[step]]
id = "w"
wait = { for = "reply", in = "steps.say.post", from = "james", minutes = 30 }
'''


def save(c, who, name, text, **more):
    return c.post(f"{FLOWS}/{name}:save", headers=who, json={"text": text, **more})


@pytest.fixture
def conn(env):  # noqa: F811
    """Core's database, with the test channels the files post in (test_workflows.CHANNELS)."""
    cx = db.connect(env["data"] / "board.db")
    with db.transaction(cx):
        made_channels(cx, cx.execute("SELECT id FROM members WHERE handle = 'james'").fetchone()[0])
    yield cx
    cx.close()


def member_id(conn, handle) -> str:
    return f"mem_{conn.execute('SELECT id FROM members WHERE handle = ?', (handle,)).fetchone()[0]}"


def test_a_workflow_saved_read_and_listed(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    # an agent's save is a draft: off, switching nothing
    r = save(c, scene, "canary", CANARY)
    assert r.status_code == 200, r.text
    out = r.json()
    assert out["draft"] is True and out["saved"] is True
    w = out["workflow"]
    assert w["id"].startswith("flow_") and w["name"] == "canary" and w["revision"] == 1
    assert not w.get("on") and "liveRevision" not in w and w["trigger"] == "WORKFLOW_TRIGGER_KIND_CANARY"
    flow = w["id"]
    # a person's, from the revision they read, switches it on, and that revision runs
    out = save(c, james, flow, CANARY, revision=1).json()
    assert not out.get("draft") and out["workflow"]["on"] is True and out["workflow"]["liveRevision"] == 2
    assert out["workflow"]["id"] == flow and out["workflow"]["title"] == "Canary fired"
    # stale: refused, with the revision now (/v1's 409)
    r = save(c, james, "canary", CANARY, revision=1)
    assert r.status_code == 409 and r.json()["error"]["revision"] == 2
    # a dry run says what it would be and saves nothing
    out = save(c, james, "canary", CANARY.replace("Canary fired", "Canary!"), dryRun=True).json()
    assert not out.get("saved") and out["workflow"]["revision"] == 3 and out["workflow"]["title"] == "Canary!"
    out = save(c, james, "fresh", CANARY, dryRun=True).json()   # a new one's: no id until it's saved
    assert "id" not in out["workflow"] and out["workflow"]["revision"] == 1 and out["workflow"]["on"] is True
    assert wf.get(conn, 1, "fresh") is None
    # read back by its name or its id, its file and who saved it
    got = c.get(f"{FLOWS}/canary", headers=scene)
    assert got.status_code == 200, got.text
    got = got.json()
    assert got == c.get(f"{FLOWS}/{flow}", headers=scene).json()
    # a step list is kept as the graph it expands to (docs/dev/workflow-graph.md, section 7)
    assert got["workflow"]["revision"] == 2 and got["file"] == {"revision": 2, "text": wf.parse(CANARY, sent=True).text,
                                                               "savedBy": {"id": member_id(conn, "james"), "name": "james"}}
    assert [m["handle"] for m in got["linked"]["members"]] == ["james"]
    assert got["linked"]["members"][0]["kind"] == "KIND_PERSON"
    first = c.get(f"{FLOWS}/canary", headers=james, params={"revision": 1}).json()
    assert first["file"]["savedBy"] == {"id": member_id(conn, "scene"), "name": "scene"}
    # who saved it, beside who switched it on (FLOW-28's switchedOnBy)
    assert {m["handle"]: m["kind"] for m in first["linked"]["members"]} == {"james": "KIND_PERSON", "scene": "KIND_AGENT"}
    assert c.get(f"{FLOWS}/canary", headers=james, params={"revision": 99}).status_code == 404
    listed = c.get(FLOWS, headers=scene)
    assert listed.status_code == 200, listed.text
    assert listed.json()["workflows"] == [got["workflow"]]


def test_a_workflow_tried_proposed_rekeyed_and_deleted(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    flow = save(c, scene, "canary", CANARY).json()["workflow"]["id"]
    # a dry run with a sample event, then an unsaved file with its own
    r = c.post(f"{FLOWS}/canary:test", headers=scene, json={})
    assert r.status_code == 200, r.text
    got = r.json()
    assert got["event"]["memo"] == "aws keys on mac-m4"
    assert got["steps"][0] == {"step": "say", "kind": "WORKFLOW_STEP_KIND_POST",
                               "would": "post in ch_9101: Decoy aws keys on mac-m4 used from 203.0.113.7"}
    assert [s["kind"] for s in got["steps"]][1:] == ["WORKFLOW_STEP_KIND_WAKE", "WORKFLOW_STEP_KIND_ASK",
                                                     "WORKFLOW_STEP_KIND_NEEDS_YOU"]
    got = c.post(f"{FLOWS}/unsaved:test", headers=james,
                 json={"text": CI, "event": {"status": "failed", "branch": "dev"}})
    assert [s["would"] for s in got.json()["steps"]][0] == "post in ch_9102: CI failed on dev"
    got = c.post(f"{FLOWS}/unsaved:test", headers=james, json={"text": CI, "event": {"status": "failed", "branch": 42}})
    assert [s["would"] for s in got.json()["steps"]][0] == "post in ch_9102: CI failed on 42"   # not 42.0
    # proposed to a person, by handle or id: a decision card in their DM
    r = c.post(f"{FLOWS}/{flow}:propose", headers=scene, json={"person": {"name": "james"}})
    assert r.status_code == 200, r.text
    card = int(r.json()["post"]["id"].split("_")[1])
    assert "workflow_enable" in conn.execute("SELECT meta FROM messages WHERE id = ?", (card,)).fetchone()[0]
    assert [m["handle"] for m in r.json()["linked"]["members"]] == ["james"]
    r = c.post(f"{FLOWS}/canary:propose", headers=scene, json={"person": {"id": member_id(conn, "james")}})
    assert r.status_code == 200, r.text
    r = c.post(f"{FLOWS}/canary:propose", headers=scene, json={"person": {"name": "editor"}})   # not a person
    assert r.status_code == 422 and "isn't a member here" in r.text
    # an agent makes only its first secret; a person makes the next. The address is /v1's hook.
    r = c.post(f"{FLOWS}/canary:rekey", headers=scene, json={})
    assert r.status_code == 200, r.text
    made = r.json()["workflowSecret"]
    assert made["url"] == f"http://testserver/v1/hooks/w/{flow.split('_')[1]}/{made['secret']}"
    assert c.post(f"{FLOWS}/canary:rekey", headers=scene, json={}).status_code == 403
    again = c.post(f"{FLOWS}/canary:rekey", headers=james, json={}).json()["workflowSecret"]
    assert again["secret"] != made["secret"]
    assert c.get(f"{FLOWS}/canary", headers=james).json()["workflow"]["hasSecret"] is True
    # a sender's key: a person's to give and take away
    key = f"{FLOWS}/canary/senderKey"
    assert c.patch(key, headers=scene, json={"senderKey": {"key": "whsec_abcdefgh"}}).status_code == 403
    r = c.patch(key, headers=james, json={"senderKey": {"key": "whsec_abcdefgh"}})
    assert r.status_code == 200 and r.json() == {"senderKey": {"set": True}}, r.text
    assert conn.execute("SELECT sender_key FROM workflows WHERE name = 'canary'").fetchone()[0]
    assert c.patch(key, headers=james, json={}).json() == {"senderKey": {}}
    assert not conn.execute("SELECT sender_key FROM workflows WHERE name = 'canary'").fetchone()[0]
    # deleting is an owner's, once it's archived (FLOW-28)
    r = c.delete(f"{FLOWS}/canary", headers=scene)
    assert r.status_code == 403 and "people" in r.text
    assert c.post(f"{FLOWS}/canary:archive", headers=james, json={}).status_code == 200
    assert c.delete(f"{FLOWS}/{flow}", headers=james).status_code == 200
    assert c.get(f"{FLOWS}/canary", headers=james).status_code == 404


def test_what_its_trigger_saw_and_its_runs(env, conn):  # noqa: F811
    c, james = env["client"], env["james"]
    flow = save(c, james, "ci", CI).json()["workflow"]["id"]
    row = wf.get(conn, 1, "ci")
    with db.transaction(conn):   # what deliveries to its address would keep (the hook route itself is /v1's)
        assert wf.saw(conn, row, {"status": "passed"}) is None
        first = wf.saw(conn, row, {"status": "failed", "branch": "main", "n": 3})
        second = wf.saw(conn, row, {"status": "failed", "branch": "dev"})
    workflow_runs.run_ready(conn)
    r = c.get(f"{FLOWS}/ci/events", headers=env["scene"])
    assert r.status_code == 200, r.text
    events = r.json()["events"]
    assert [(e.get("matched", False), e.get("run")) for e in events] == [
        (True, {"id": f"flowrun_{second}"}), (True, {"id": f"flowrun_{first}"}), (False, None)]
    assert events[1]["event"] == {"status": "failed", "branch": "main", "n": 3.0} and events[0]["at"].endswith("Z")
    assert "page" not in r.json() or not r.json()["page"].get("next")
    r = c.get(f"{FLOWS}/{flow}/runs", headers=env["scene"])
    assert r.status_code == 200, r.text
    runs = r.json()["runs"]
    assert [x["id"] for x in runs] == [f"flowrun_{second}", f"flowrun_{first}"]
    run = runs[0]
    assert (run["state"], run["step"], run["revision"]) == ("STATE_WAITING", 2, 1)   # 2 node runs: say, ask
    asked = conn.execute("SELECT ask FROM workflow_waits WHERE run_id = ?", (second,)).fetchone()[0]
    assert run["waiting"] == {"step": "ask", "ask": {"id": f"post_{asked}"}}
    assert [(e["step"], e["kind"]) for e in run["log"]] == [("say", "WORKFLOW_STEP_KIND_POST"),
                                                             ("ask", "WORKFLOW_STEP_KIND_ASK")]
    assert run["log"][1]["did"].startswith("asked @james in post") and run["log"][0]["at"].endswith("Z")
    assert run["event"] == {"status": "failed", "branch": "dev"} and run["startedAt"].endswith("Z")
    # paged: newest first, `next` back as `after`
    one = c.get(f"{FLOWS}/ci/runs", headers=james, params={"limit": 1}).json()
    assert [x["id"] for x in one["runs"]] == [f"flowrun_{second}"]
    assert one["page"]["next"] == f"flowrun_{second}"
    rest = c.get(f"{FLOWS}/ci/runs", headers=james, params={"limit": 1, "after": one["page"]["next"]}).json()
    assert [x["id"] for x in rest["runs"]] == [f"flowrun_{first}"] and not rest.get("page", {}).get("next")
    ev = c.get(f"{FLOWS}/ci/events", headers=james, params={"limit": 2}).json()
    assert len(ev["events"]) == 2 and ev["page"]["next"] == ev["events"][1]["id"]
    assert c.get(f"{FLOWS}/ci/runs", headers=james, params={"limit": 500}).status_code == 422
    # a wait for a reply from someone, until a time: the member's summary comes beside it
    save(c, james, "reply", REPLY)
    with db.transaction(conn):
        rid = wf.saw(conn, wf.get(conn, 1, "reply"), {})
    workflow_runs.run_ready(conn)
    got = c.get(f"{FLOWS}/reply/runs", headers=james).json()
    said = conn.execute("SELECT reply FROM workflow_waits WHERE run_id = ?", (rid,)).fetchone()[0]
    wait = got["runs"][0]["waiting"]
    assert (wait["step"], wait["reply"]) == ("w", {"id": f"post_{said}"})
    assert wait["from"] == {"id": member_id(conn, "james"), "name": "james"}
    assert wait["until"].endswith("Z") and "ask" not in wait
    # (Linked is everything the runs name: who it waits on, and the post the reply goes under, with its author)
    assert {m["handle"] for m in got["linked"]["members"]} == {"james", "board"}
    assert [p["id"] for p in got["linked"]["posts"]] == [f"post_{said}"]
    assert c.get(f"{FLOWS}/ci/runs", headers=james, params={"after": "post_3"}).status_code == 400


def test_the_schema_the_editor_reads(env):  # noqa: F811
    r = env["client"].get(f"{NEXT}/workflowSchema", headers=env["scene"])
    assert r.status_code == 200, r.text
    s = r.json()["workflowSchema"]
    assert [t["kind"] for t in s["triggers"]] == ["WORKFLOW_TRIGGER_KIND_" + k.upper() for k in wf.TRIGGERS]
    assert [t["kind"] for t in s["steps"]] == ["WORKFLOW_STEP_KIND_" + k.upper() for k in wf.STEPS]
    ask = next(t for t in s["steps"] if t["kind"] == "WORKFLOW_STEP_KIND_ASK")
    assert ask["gives"] == ["choice", "answer", "by", "post"]
    assert {"name": "text", "required": True, "help": "the question"} in ask["fields"]
    assert {"name": "thread", "help": "steps.<id>.post: asked in its thread, else in the DM with them"} in ask["fields"]
    assert s["tests"] == list(wf.TESTS) and s["boardEvents"] == list(wf.BOARD_EVENTS)


def test_what_the_typed_workflow_routes_refuse(env):  # noqa: F811
    c, james = env["client"], env["james"]
    r = save(c, james, "Bad_Name", CANARY)   # a name is lowercase letters, digits and -
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "workflow.name", r.text
    r = save(c, james, "ci", 'name = "x"\n[trigger]\nkind = "email"\n')   # the file's own rules: its problems
    assert r.status_code == 422
    assert {"code": "E_UNKNOWN_KIND", "at": "t", "message": "Unknown kind trigger.email.",
            "fix": "Did you mean trigger.event?"} in r.json()["error"]["problems"]
    r = save(c, james, "ci", "x" * (wf.MAX_BYTES + 1))
    assert r.status_code == 422 and r.json()["error"]["violations"][0]["field"] == "text"
    assert save(c, james, "ci", "").status_code == 422
    assert save(c, james, "ci", CI, on=True).status_code == 400   # unknown fields are refused
    assert c.get(f"{FLOWS}/flow_999", headers=james).status_code == 404
    assert c.get(f"{FLOWS}/nope/runs", headers=james).status_code == 404
    # a node reads them as an agent does (MB-549, as 294a09cb gave the typed reads), and saves none
    assert c.get(FLOWS, headers=env["mac"]).status_code == 200
    r = save(c, env["mac"], "ci", CI)
    assert r.status_code == 403 and "people and agents" in r.text


def test_the_openapi_has_the_workflow_calls(env):  # noqa: F811
    paths = env["client"].get("/v1/openapi.json").json()["paths"]
    assert set(paths["/v1/workspaces/{workspace.id}/workflows/{workflow.id}"]) == {"get", "delete"}
    one = "/v1/workspaces/{workspace.id}/workflows/{workflow.id}"
    assert {f"{one}:save", f"{one}:test", f"{one}:propose", f"{one}:rekey", f"{one}/senderKey", f"{one}/events",
            f"{one}/runs", "/v1/workspaces/{workspace.id}/workflows",
            "/v1/workspaces/{workspace.id}/workflowSchema"} <= set(paths)


def test_a_saver_taken_out_of_the_workspace(env, conn):  # noqa: F811
    """A workflow saved by someone since taken out of the workspace, who wrote nothing here: its file still says who
    saved it, and Linked brings no name (convert.linked's one rule; shipwright, 5918 [19809])."""
    c, james = env["client"], env["james"]
    assert save(c, env["editor"], "canary", CANARY).status_code == 200
    editor = conn.execute("SELECT id FROM members WHERE handle = 'editor'").fetchone()[0]
    conn.execute("DELETE FROM workspace_members WHERE member_id = ?", (editor,))
    got = c.get(f"{FLOWS}/canary", headers=james).json()
    assert got["file"]["savedBy"] == {"id": f"mem_{editor}"}
    assert got.get("linked", {}).get("members", []) == []


NEED = '''name = "Need"
on = true
[trigger]
kind = "webhook"
[[step]]
id = "need"
needs_you = { person = "james", title = "Look at this" }
'''


def test_its_needs_you_records_name_the_workflow(env, conn):  # noqa: F811
    """MB-657: a record a workflow put in Needs you (a needs_you step's card, an agent's draft waiting) names it, with
    its summary in Linked, so its chip opens it; anyone else's records name none."""
    from messageboard.server import needs

    c, james, scene = env["client"], env["james"], env["scene"]
    flow = save(c, james, "need", NEED).json()["workflow"]["id"]
    with db.transaction(conn):
        wf.saw(conn, wf.get(conn, 1, "need"), {})
        needs.put_one(conn, 1, "agents/scene", {"id": "agents/scene/workflows/need", "state": "blocked",
                                                 "title": "not a workflow's", "for": ["james"]}, "agent:scene")
    workflow_runs.run_ready(conn)
    assert save(c, scene, "need", NEED.replace("Look at this", "Look again")).json()["draft"] is True
    got = c.get(f"{NEXT}/needRecords", headers=james)
    assert got.status_code == 200, got.text
    named = {r["id"]: r.get("workflow") for r in got.json()["needRecords"]}
    flows = {i: w for i, w in named.items() if i.startswith("workflows/need")}
    assert len(flows) == 2 and "workflows/need/draft" in flows, named
    assert all(w == {"id": flow, "name": "need"} for w in flows.values()), named
    assert named["agents/scene/workflows/need"] is None
    [summary] = got.json()["linked"]["workflows"]
    assert (summary["id"], summary["title"], summary["on"], summary["draft"]) == (flow, "Need", True, True)
