"""Workflows switched on and off by people and agents, archived and restored, deleted by owners (FLOW-28; James,
#general 17856 [23723]). A run acts as whoever switched its revision on, pinned when it's queued, so an agent's switch-on
runs as that agent and never lends a person's authority; whoever it was on as hears when someone else switches it."""

import json

from messageboard.server import audit as _audit  # noqa: F401  (the audit table the calls write)
from messageboard.server import workflow_runs
from tests.test_board import call, env  # noqa: F401  (env: a fixture)
from tests.test_server import make_token
from tests.test_typed_workflows import FLOWS, conn, member_id, save  # noqa: F401  (conn: a fixture)
from tests.test_workflow_start import HOOK, RELEASE, ok, start


def switch(c, who, name="release", **body):
    return c.post(f"{FLOWS}/{name}:switch", headers=who, json=body)


def audited(conn, action: str) -> list[tuple]:  # noqa: F811
    return [(f"mem_{r['member_id']}", json.loads(r["detail"]) if r["detail"] else None)
            for r in conn.execute("SELECT member_id, detail FROM audit WHERE action = ? ORDER BY id", (action,))]


def told(conn, name: str) -> list[tuple]:  # noqa: F811
    return [(r["title"], json.loads(r["members"])) for r in conn.execute(
        "SELECT title, members FROM needs_records WHERE id = ?", (f"workflows/{name}/switched",))]


def test_an_agents_switch_on_runs_as_that_agent_and_a_queued_run_keeps_who_it_acts_as(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    draft = ok(save(c, scene, "release", RELEASE.replace('starters = ["scene", "@rose"]', 'starters = ["scene"]')))
    assert draft["draft"] is True and draft["workflow"].get("on", False) is False      # an agent's save: a draft
    text, failed = call(c, scene, "switch_workflow", workflow="release", on=True)
    assert not failed, text
    got = ok(c.get(f"{FLOWS}/release", headers=james))["workflow"]
    assert (got["on"], got["liveRevision"], got["switchedOnBy"]["value"]) == (True, 1, member_id(conn, "scene"))
    assert audited(conn, "workflow.switch_on") == [(member_id(conn, "scene"), {"revision": 1})]
    assert told(conn, "release") == []                                    # it was off: no one to tell
    first = ok(start(c, scene, inputs={"sha": "abc"}))["run"]
    assert first["actsAs"]["value"] == member_id(conn, "scene")
    # James switches it on as himself while scene's run waits in the queue: that run still acts as scene
    ok(switch(c, james, on=True))
    second = ok(start(c, scene, inputs={"sha": "def"}))["run"]
    assert second["actsAs"]["value"] == member_id(conn, "james")
    runs = {r["id"]["value"]: r for r in ok(c.get(f"{FLOWS}/release/runs", headers=james))["runs"]}
    assert runs[first["id"]["value"]]["actsAs"]["value"] == member_id(conn, "scene")
    workflow_runs.run_ready(conn)
    assert conn.execute("SELECT COUNT(*) FROM workflow_runs WHERE state = 'done'").fetchone()[0] == 2
    # the same switch again changes nothing and isn't audited twice
    ok(switch(c, james, on=True))
    assert len(audited(conn, "workflow.switch_on")) == 2


def test_an_agent_switching_off_a_persons_workflow_tells_them(env, conn):  # noqa: F811
    c, james, editor = env["client"], env["james"], env["editor"]
    ok(save(c, james, "release", RELEASE))
    off = ok(switch(c, editor, on=False))["workflow"]
    assert off.get("on", False) is False and "switchedOnBy" not in off and "liveRevision" not in off
    assert told(conn, "release") == [("Workflow release: @editor switched it off", [
        int(member_id(conn, "james").removeprefix("mem_"))])]
    assert audited(conn, "workflow.switch_off") == [(member_id(conn, "editor"), {"revision": 1})]
    ok(switch(c, editor, on=False))                                       # off already: nothing to audit
    assert len(audited(conn, "workflow.switch_off")) == 1
    refused = start(c, james, inputs={"sha": "abc"})
    assert refused.status_code == 409 and "it's off" in refused.json()["error"]["message"]


def test_switch_on_takes_a_revision_never_one_turned_down(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(save(c, james, "release", RELEASE.replace("on = true", "on = false")))           # revision 1, off
    ok(save(c, scene, "release", RELEASE.replace("#general", "#random")))              # 2: scene's draft
    ok(c.post(f"{FLOWS}/release:reject", headers=james, json={"revision": 2, "why": "not #random"}))
    no = switch(c, scene, on=True)
    assert no.status_code == 409 and "turned revision 2 down" in no.json()["error"]["message"]
    missing = switch(c, scene, on=True, revision=7)
    assert missing.status_code == 422 and "no revision 7" in missing.json()["error"]["message"]
    # revision 1's file says `on = false`: the switch doesn't read it, that's a person's save's
    got = ok(switch(c, scene, on=True, revision=1))["workflow"]
    assert (got["on"], got["liveRevision"], got["revision"]) == (True, 1, 2)
    assert ok(c.get(f"{FLOWS}/release", headers=james))["workflow"]["switchedOnBy"]["value"] == \
        member_id(conn, "scene")


def test_an_agent_archives_and_restores_it(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    ok(save(c, james, "release", RELEASE))
    ok(save(c, james, "hook", HOOK))
    url = ok(c.post(f"{FLOWS}/hook:rekey", headers=james, json={}))["workflowSecret"]["url"]
    hook = url[url.index("/v1/hooks/"):]
    text, failed = call(c, scene, "archive_workflow", workflow="release")
    assert not failed, text
    got = ok(c.get(f"{FLOWS}/release", headers=james))["workflow"]
    assert got.get("on", False) is False and "archivedAt" in got
    assert [w["name"] for w in ok(c.get(FLOWS, headers=james))["workflows"]] == ["hook"]
    assert [w["name"] for w in ok(c.get(FLOWS, headers=james, params={"archived": "true"}))["workflows"]] == ["release"]
    assert told(conn, "release") == [("Workflow release: @scene switched it off: archived", [
        int(member_id(conn, "james").removeprefix("mem_"))])]
    for r, says in ((switch(c, scene, on=True), "archived: restore it first"),
                    (save(c, james, "release", RELEASE), "archived: restore it first"),
                    (save(c, scene, "release", RELEASE), "archived: restore it first"),
                    (c.post(f"{FLOWS}/release:propose", headers=scene, json={"person": {"handle": "james"}}),
                     "archived: restore it first"),
                    (start(c, james, inputs={"sha": "abc"}), "it's archived")):
        assert r.status_code == 409 and says in r.json()["error"]["message"], r.text
    ok(c.post(f"{FLOWS}/hook:archive", headers=scene, json={}))
    assert c.post(hook, json={"x": 1}).status_code == 404                # its address starts nothing
    text, failed = call(c, scene, "restore_workflow", workflow="release")
    assert not failed, text
    back = ok(c.get(f"{FLOWS}/release", headers=james))["workflow"]
    assert "archivedAt" not in back and back.get("on", False) is False  # back, still off
    assert [w["name"] for w in ok(c.get(FLOWS, headers=james))["workflows"]] == ["release"]
    ok(switch(c, scene, on=True))
    assert [a for a, _ in audited(conn, "workflow.archive")] == [member_id(conn, "scene")] * 2
    assert [a for a, _ in audited(conn, "workflow.restore")] == [member_id(conn, "scene")]


def test_only_the_workspaces_owners_delete_one_and_only_once_its_archived(env, conn):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    rose = make_token(env["data"], "rose", "member", "human")
    ok(save(c, james, "release", RELEASE))
    for who in (rose, scene):
        assert c.delete(f"{FLOWS}/release", headers=who).status_code == 403
    unarchived = c.delete(f"{FLOWS}/release", headers=james)
    assert unarchived.status_code == 409 and "archive it first" in unarchived.json()["error"]["message"]
    ok(start(c, james, inputs={"sha": "abc"}))                         # a run queued
    ok(c.post(f"{FLOWS}/release:archive", headers=scene, json={}))
    going = c.delete(f"{FLOWS}/release", headers=james)
    assert going.status_code == 409 and "still going" in going.json()["error"]["message"]
    workflow_runs.run_ready(conn)                                       # it hadn't started, so it doesn't
    assert tuple(conn.execute("SELECT state, error FROM workflow_runs").fetchone()) == (
        "failed", "the workflow was switched off before it started")
    assert c.delete(f"{FLOWS}/release", headers=rose).status_code == 403
    assert c.delete(f"{FLOWS}/release", headers=james).status_code in (200, 204)
    assert c.get(f"{FLOWS}/release", headers=james).status_code == 404
    assert audited(conn, "workflow.delete")[0][0] == member_id(conn, "james")
