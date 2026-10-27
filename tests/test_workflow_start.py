"""A workflow started by hand (FLOW-22; James, #general 17856 [23670]): its `trigger.manual` declares its inputs and
who may start it, and StartWorkflow starts it, as one of those starters or the workspace's owners and admins, with
its inputs checked. No shared secret: each start is audited with who and with what, and its run's event names them."""

import json

from messageboard.server import audit as _audit  # noqa: F401  (the audit table the start writes)
from messageboard.server import db, workflow_runs
from messageboard.server import workflows as wf
from tests.test_board import call, env  # noqa: F401  (env: a fixture)
from tests.test_server import make_token
from tests.test_typed_workflows import FLOWS, conn, member_id, save  # noqa: F401  (conn: a fixture)

RELEASE = '''name = "Release"
on = true

[[node]]
id = "start"
kind = "trigger.manual"
[node.with]
inputs = [
  { name = "sha", type = "text", required = true, help = "the commit" },
  { name = "ask", type = "bool", help = "wait for a go" },
  { name = "count", type = "number" },
]
starters = ["scene", "@rose"]

[[node]]
id = "say"
kind = "post"
[node.with]
channel = "#general"
text = "{{ start.by }} started it at {{ start.sha }}, ask {{ start.ask }}"

[[edge]]
from = "start.fire"
to = "say.in"
'''
HOOK = '''name = "Hook"
on = true
[trigger]
kind = "webhook"
verify = "secret-url"
[[step]]
id = "say"
post = { channel = "#general", text = "Came" }
'''


def start(c, who, name="release", **body):
    return c.post(f"{FLOWS}/{name}:start", headers=who, json=body)


def ok(r) -> dict:
    assert r.status_code == 200, r.text
    return r.json()


def test_its_starters_start_it_with_its_inputs_and_its_run_names_them(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(save(c, james, "release", RELEASE))
    got = ok(c.get(f"{FLOWS}/release", headers=scene))["workflow"]
    assert got["trigger"] == "WORKFLOW_TRIGGER_KIND_MANUAL"
    m = got["manual"]
    assert [(i["name"], i["type"], i.get("required", False), i.get("help")) for i in m["inputs"]] == [
        ("sha", "TYPE_TEXT", True, "the commit"), ("ask", "TYPE_BOOL", False, "wait for a go"),
        ("count", "TYPE_NUMBER", False, None)]
    assert m["starters"] == [{"value": member_id(conn, "scene")}] and m["canStart"] is True     # rose isn't here yet
    assert ok(c.get(f"{FLOWS}/release", headers=env["editor"]))["workflow"]["manual"].get("canStart", False) is False
    run = ok(start(c, scene, inputs={"sha": "abc1234", "ask": True}))["run"]
    assert run["state"] == "STATE_QUEUED" and run["event"] == {"sha": "abc1234", "ask": True, "by": "scene"}
    rid = int(run["id"]["value"].removeprefix("flowrun_"))
    workflow_runs.run_ready(conn)
    said = conn.execute("SELECT body FROM messages WHERE body LIKE '%started it at%'").fetchone()[0]
    assert said.startswith("scene started it at abc1234, ask True")
    row = conn.execute("SELECT member_id, target, detail FROM audit WHERE action = 'workflow.start'").fetchone()
    assert (f"mem_{row['member_id']}", row["target"]) == (member_id(conn, "scene"), got["id"]["value"])
    assert json.loads(row["detail"]) == {"run": f"flowrun_{rid}", "inputs": {"sha": "abc1234", "ask": True}}
    assert conn.execute("SELECT started_by FROM workflow_runs WHERE id = ?", (rid,)).fetchone()[0] == \
        int(member_id(conn, "scene").removeprefix("mem_"))
    # james owns the workspace: he may, though he isn't listed; a number comes back a number
    assert ok(start(c, james, inputs={"sha": "def5678", "count": 3}))["run"]["event"] == {
        "sha": "def5678", "count": 3, "by": "james"}


def test_a_retry_with_its_request_id_answers_the_first_run(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(save(c, james, "release", RELEASE))
    first = ok(start(c, scene, inputs={"sha": "abc"}, request_id="rel-1"))["run"]["id"]
    assert ok(start(c, scene, inputs={"sha": "abc"}, request_id="rel-1"))["run"]["id"] == first
    assert ok(start(c, scene, inputs={"sha": "abc"}, request_id="rel-2"))["run"]["id"] != first
    assert conn.execute("SELECT COUNT(*) FROM audit WHERE action = 'workflow.start'").fetchone()[0] == 2


def test_who_may_start_it_and_what_it_takes(env, conn):  # noqa: F811
    c, james, scene, editor = env["client"], env["james"], env["scene"], env["editor"]
    rose = make_token(env["data"], "rose", "member", "human")
    ok(save(c, james, "release", RELEASE))
    refused = start(c, editor, inputs={"sha": "abc"})
    assert refused.status_code == 403 and "@scene, @rose" in refused.json()["error"]["message"]
    assert ok(start(c, rose, inputs={"sha": "abc"}))["run"]["event"]["by"] == "rose"     # listed as @rose
    for inputs, says in (({}, "inputs.sha: sha is required"), ({"sha": 7}, "inputs.sha: sha is a text"),
                         ({"sha": "x" * 1001}, "1000 characters"), ({"sha": "a", "count": "3"}, "count is a number"),
                         ({"sha": "a", "ask": "yes"}, "ask is a bool"),
                         ({"sha": "a", "colour": "red"}, "inputs.colour: it takes no input colour")):
        r = start(c, scene, inputs=inputs)
        assert r.status_code == 422 and says in r.json()["error"]["message"], (inputs, r.text)
    assert start(c, scene, name="nothing", inputs={"sha": "a"}).status_code == 404
    # only one that's on, and whose trigger is manual
    ok(save(c, james, "hook", HOOK))
    assert "its trigger isn't manual" in start(c, james, name="hook").json()["error"]["message"]
    ok(save(c, james, "release", RELEASE.replace("on = true", "on = false")))
    off = start(c, scene, inputs={"sha": "abc"})
    assert off.status_code == 409 and "it's off" in off.json()["error"]["message"]
    assert conn.execute("SELECT COUNT(*) FROM workflow_runs").fetchone()[0] == 1          # rose's


def test_more_than_five_a_minute_is_refused_not_skipped(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(save(c, james, "release", RELEASE))
    for n in range(wf.RUNS_PER_MINUTE):
        ok(start(c, scene, inputs={"sha": f"s{n}"}))
    busy = start(c, scene, inputs={"sha": "one too many"})
    assert busy.status_code == 429 and "5 runs this minute" in busy.json()["error"]["message"]
    assert conn.execute("SELECT MAX(skipped) FROM workflow_runs").fetchone()[0] == 0


def test_an_agent_starts_it_with_the_mcp_tool(env, conn):  # noqa: F811
    """FLOW-22's done-when: a run started with start_workflow by an agent on the list; one not on it is refused."""
    c, james = env["client"], env["james"]
    ok(save(c, james, "release", RELEASE))
    text, failed = call(c, env["scene"], "start_workflow", workflow="release", inputs={"sha": "abc", "ask": False})
    assert not failed and "flowrun_" in text, text
    text, failed = call(c, env["editor"], "start_workflow", workflow="release", inputs={"sha": "abc"})
    assert failed and "can't start release" in text, text
    assert [json.loads(r[0]) for r in conn.execute("SELECT event FROM workflow_runs")] == [
        {"sha": "abc", "ask": False, "by": "scene"}]


def test_its_dry_run_fills_in_a_sample_of_each_input(env):  # noqa: F811
    c, james = env["client"], env["james"]
    ok(save(c, james, "release", RELEASE))
    tried = ok(c.post(f"{FLOWS}/release:test", headers=james, json={}))
    assert tried["event"] == {"sha": "sample", "ask": True, "count": 1, "by": "james"}


def test_the_file_says_what_is_wrong_with_its_inputs_and_starters(env):  # noqa: F811
    c, james = env["client"], env["james"]
    bad = RELEASE.replace('{ name = "count", type = "number" },',
                          '{ name = "by", type = "number" }, { name = "sha", type = "colour" }, { name = "x", sort = 1 },')
    bad = bad.replace('starters = ["scene", "@rose"]', 'starters = ["scene", "two words"]')
    r = c.post(f"{FLOWS}:validate", headers=james, json={"text": bad})
    assert r.status_code == 200, r.text
    said = {(p["at"], p["message"]) for p in r.json()["problems"]}
    for at, words in (("start.inputs", "by is the trigger's own output"), ("start.inputs", "Two inputs are called sha"),
                      ("start.inputs", "type 'colour' isn't one"), ("start.inputs", "has no field sort"),
                      ("start.starters", "'two words' isn't a handle")):
        assert any(a == at and words in m for a, m in said), (at, words, said)
    wired = RELEASE.replace('text = "{{ start.by }}', 'text = "{{ start.colour }} {{ start.by }}')
    problems = c.post(f"{FLOWS}:validate", headers=james, json={"text": wired}).json()["problems"]
    assert any("colour" in p["message"] for p in problems), problems      # only its declared inputs are outputs


def test_a_workflow_whose_trigger_isnt_a_webhook_refuses_deliveries(env, conn):  # noqa: F811
    """Its secret address stops working once its live revision is manual (boardsmith, 17856 [23699])."""
    c, james = env["client"], env["james"]
    ok(save(c, james, "release", HOOK))
    url = ok(c.post(f"{FLOWS}/release:rekey", headers=james, json={}))["workflowSecret"]["url"]
    hook = url[url.index("/v1/hooks/"):]
    assert c.post(hook, json={"sha": "abc"}).status_code == 202
    ok(save(c, james, "release", RELEASE))
    assert c.post(hook, json={"sha": "abc"}).status_code == 404
    assert conn.execute("SELECT COUNT(*) FROM workflow_runs").fetchone()[0] == 1
