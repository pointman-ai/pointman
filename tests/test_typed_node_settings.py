"""Keep-awake's step 2 in core (MB-782, docs/dev/keep-awake.md): a machine's node.toml as its node reports it on the
stream (Node.settings, settings_version and awake, kept for when it's offline), changed by people with
UpdateNodeSettings and by agents with KeepAwakeSession, each through a node.settings.update job its node runs. A fake
node on the stream takes the jobs and answers them as the node does (proto/fixtures/jobs/node.settings.update.json)."""

import json
import threading
import time
from datetime import datetime
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from messageboard.server import db
from messageboard.server.app import create_app
from messageboard.typed import nodes as typed_nodes
from tests import sealing
from tests.test_board import call, mcp
from tests.test_server import make_token
from tests.test_terminals import eventually, next_of, rows, stream

W = "/v1/workspaces/ws_1"
KIND = "node.settings.update"
FIXTURE = json.loads((Path(__file__).parents[1] / "proto/fixtures/jobs/node.settings.update.json").read_text())
SETTINGS = {"keepAwake": {"mode": "MODE_WORKING", "linger": "600s"}}          # as the node reports them
AWAKE = {"mode": "MODE_WORKING", "why": "nothing running here"}      # (holding false: the JSON leaves it out)
NODE = {"t": "hello", "protocol": 2, "node": "studio-rs", "machine": "studio", "version": "0.4.8", "kinds": [KIND],
        "settings": SETTINGS, "settings_version": "v1", "awake": AWAKE}
APP = {"t": "hello", "protocol": 2, "kind": "app", "app": "iPhone", "version": "2.0"}
MODE = {"keepAwake": {"mode": "MODE_ALWAYS"}}


def sql(data, query, args=()):
    conn = db.connect(data / "board.db")
    try:
        conn.execute(query, args)
    finally:
        conn.close()


@pytest.fixture
def core(tmp_path, monkeypatch):
    monkeypatch.setenv("MB_STORAGE", "local")
    monkeypatch.setenv("MB_STREAM", "1")
    monkeypatch.setenv("MB_AGENT_REST", "1")        # scene calls the typed route itself; its MCP tool is below
    with TestClient(create_app(tmp_path)) as c:
        mac = make_token(tmp_path, "mac", "agent")                # studio's node
        james = make_token(tmp_path, "james", "admin")            # the first person: the workspace's owner
        olive = make_token(tmp_path, "olive", "member", "human")
        editor = make_token(tmp_path, "editor", "member", "human")
        scene = make_token(tmp_path, "scene", "member", "agent")
        sql(tmp_path, "UPDATE workspace_members SET role = 'admin' "
                      "WHERE member_id = (SELECT id FROM members WHERE handle = 'olive')")
        r = c.put("/api/agent/machine-key", headers=mac,
                  json={"machine": "studio", "public_key": sealing.public_key(sealing.new_key())})
        assert r.status_code < 300, r.text
        key = next(k for k in c.get(f"{W}/machines", headers=olive).json()["machines"] if k["name"] == "studio")
        r = c.post(f"{W}/machines/studio:approve", headers=olive, json={"fingerprint": key["fingerprint"]})
        assert r.status_code == 200, r.text                      # olive, an admin, approved studio's key
        yield {"c": c, "mac": mac, "james": james, "olive": olive, "editor": editor, "scene": scene, "data": tmp_path}


def update(core, who, settings, mask=None, version="v1", machine="studio"):
    body = {"settings": settings, "version": version}
    if mask is not None:
        body["updateMask"] = ",".join(mask)
    return core["c"].patch(f"{W}/node-settings/{machine}", headers=who, json=body)


def later(fn):
    """A call in a thread of its own, as the app waits on it while the node answers here."""
    out = {}
    t = threading.Thread(target=lambda: out.update(r=fn()), daemon=True)
    t.start()
    return t, out


def answered(t, out):
    t.join(30)
    assert "r" in out, "the call didn't answer"
    return out["r"]


def answer(core, cmd, status="done", **body):
    r = core["c"].patch(f"/api/requests/{cmd['id']}", headers=core["mac"], json={"status": status, **body})
    assert r.status_code == 200, r.text


def listed(core):
    r = core["c"].get(f"{W}/nodes", headers=core["james"])
    assert r.status_code == 200, r.text
    (n,) = [n for n in r.json()["nodes"] if n.get("machine", {}).get("name") == "studio"]
    return n


def jobs(core):
    return [json.loads(r["params"]) for r in rows(core, "SELECT params FROM requests WHERE kind = ? ORDER BY id", (KIND,))]


def statuses(core):
    return rows(core, "SELECT status FROM requests WHERE kind = ? ORDER BY id", (KIND,))


def node_updated(app, check, limit=300):
    """The next node.updated whose Node (`now`) passes `check`."""
    for _ in range(limit):
        m = app.receive_json()
        if m["t"] == "event" and m["type"] == "node.updated" and check(m["event"]["nodeUpdated"].get("now", {})):
            return m
    raise AssertionError("no such node.updated")


def test_the_nodes_report_is_its_node_and_outlives_its_stream(core):
    c = core["c"]
    with stream(c, core["james"], APP) as app:
        with stream(c, core["mac"], NODE) as node:
            n = listed(core)
            assert n["via"] == "VIA_STREAM" and n["settings"] == SETTINGS and n["settingsVersion"] == "v1"
            assert n["awake"] == AWAKE
            # its keep-awake changed alone: the rest as it was, and the apps hear of it
            node.send_json({"t": "update", "kinds": [KIND], "awake": {**AWAKE, "holding": True, "why": "1 agent run"}})
            node_updated(app, lambda now: now.get("awake", {}).get("why") == "1 agent run")
            n = listed(core)
            assert n["awake"]["holding"] and n["settings"] == SETTINGS and n["settingsVersion"] == "v1"
            # an update from a node before MB-782 says none of the three: all three stay
            node.send_json({"t": "update", "kinds": [KIND, "node_ping"]})
            eventually(lambda: "node_ping" in listed(core)["kinds"])
            n = listed(core)
            assert n["settings"] == SETTINGS and n["settingsVersion"] == "v1" and n["awake"]["why"] == "1 agent run"
    # gone: its Node still has them, for its page read-only
    eventually(lambda: listed(core)["via"] == "VIA_HTTP")
    n = listed(core)
    assert n["settings"] == SETTINGS and n["settingsVersion"] == "v1" and n["awake"]["why"] == "1 agent run"


def test_the_owner_and_the_approver_may_change_them_and_no_one_else(core):
    for who in ("james", "olive"):                 # the owner, and olive who approved its key (studio is offline)
        r = update(core, core[who], MODE, ["keepAwake.mode"])
        assert r.status_code == 200, r.text
        assert r.json()["job"]["kind"] == KIND and r.json()["job"]["state"] == "STATE_QUEUED"
    r = update(core, core["editor"], MODE, ["keepAwake.mode"])
    assert r.status_code == 403 and "@olive, who approved its key, and the workspace's owners" in r.text, r.text
    for who in ("scene", "mac"):                   # an agent, a node: people's alone
        r = update(core, core[who], MODE, ["keepAwake.mode"])
        assert r.status_code == 403 and "people" in r.text, r.text
    assert update(core, core["james"], MODE, ["keepAwake.mode"], machine="elsewhere").status_code == 404
    made = rows(core, "SELECT created_by, member_id FROM requests WHERE kind = ? ORDER BY id", (KIND,))
    assert [r["created_by"] for r in made] == ["james", "olive"]
    assert [r["action"] for r in rows(core, "SELECT action FROM audit WHERE action = ?", (KIND,))] == [KIND, KIND]


def test_the_mask_names_node_tomls_settings(core):
    james = core["james"]
    for mask, bad in ((["keepAwake.nope"], "keep_awake.nope"), (["keepAwake.mode.x"], "keep_awake.mode.x"),
                      (["keepAwake.windows.days"], "keep_awake.windows.days"), (["machine"], "machine"),
                      (["keepAwake.session.by.name"], "keep_awake.session.by.name")):
        r = update(core, james, MODE, mask)
        assert r.status_code == 400 and f"update_mask: {bad} isn't" in r.text, r.text
    r = update(core, james, {})                    # no mask, and nothing given
    assert r.status_code == 400 and "say which settings" in r.text, r.text
    assert update(core, james, MODE, ["keepAwake.mode"], version="").status_code == 422    # the version read
    assert jobs(core) == []
    # only what the mask names goes to the node; a session is its writer's, whoever it says
    session = {"awake": True, "why": "a render", "by": {"name": "james"}}
    r = update(core, core["olive"], {"keepAwake": {"mode": "MODE_ALWAYS", "linger": "60s", "session": session},
                                     "diskWarnGb": 9}, ["keepAwake.mode", "keepAwake.session"])
    assert r.status_code == 200, r.text
    assert jobs(core)[-1] == {"settings": {"keep_awake": {"mode": "always",
                                                          "session": {"awake": True, "by": "olive", "why": "a render"}}},
                              "update_mask": ["keep_awake.mode", "keep_awake.session"], "version": "v1"}
    # a path inside the session: its writer goes with it
    r = update(core, james, {"keepAwake": {"session": {"why": "still rendering"}}}, ["keepAwake.session.why"])
    assert r.status_code == 200, r.text
    assert jobs(core)[-1]["update_mask"] == ["keep_awake.session.why", "keep_awake.session.by"]
    assert jobs(core)[-1]["settings"]["keep_awake"]["session"] == {"by": "james", "why": "still rendering"}
    # a path given with nothing at it takes it off the file: sent as named, with no value (and no version: studio is
    # offline with earlier changes waiting, test_offline_a_change_after_one_waiting_goes_over_it)
    r = update(core, james, {}, ["keepAwake.session"])
    assert r.status_code == 200 and jobs(core)[-1] == {"update_mask": ["keep_awake.session"]}


def test_the_slash_twin_sends_no_mask_so_the_settings_given_are_it(core):
    """`/node-settings update` (and `pointman node-settings update`) has no mask flag: the keys given within
    [keep_awake] are what changes, not the whole table."""
    args = "update --machine studio --version v7 --keep-awake '{\"mode\": \"MODE_OFF\", \"display\": true}'"
    r = core["c"].post(f"{W}/commands/node-settings:run", headers=core["james"], json={"args": args})
    assert r.status_code == 200, r.text
    # waiting on its node, and only what it asked for (MB-959)
    said = r.json()["reply"]   # its node isn't connected here, so it says when (MB-959)
    assert said.startswith("**studio: queued.** studio applies it when it's back online (job_") and "STATE_" not in said, said
    assert jobs(core)[-1] == {"settings": {"keep_awake": {"mode": "off", "display": True}},
                              "update_mask": ["keep_awake.mode", "keep_awake.display"], "version": "v7"}


def test_done_answers_with_the_settings_as_written(core):
    c, james = core["c"], core["james"]
    typed = FIXTURE["typed"]["nodeSettingsUpdate"]
    mask = ["keepAwake.mode", "keepAwake.windows", "keepAwake.linger", "keepAwake.session"]
    with stream(c, core["mac"], NODE) as node:
        t, out = later(lambda: update(core, james, typed["settings"], mask, version=typed["version"]))
        cmd = next_of(node, "command")
        assert cmd["kind"] == KIND and cmd["machine"] == "studio" and cmd["params"] == FIXTURE["params"]
        answer(core, cmd, result=FIXTURE["result"])
        r = answered(t, out)
        assert r.status_code == 200, r.text
        written = FIXTURE["typedResult"]["nodeSettingsUpdate"]
        got = r.json()
        assert got["job"]["state"] == "STATE_DONE"
        assert got["node"]["settingsVersion"] == written["version"] and got["node"]["awake"] == written["awake"]
        assert got["node"]["settings"]["keepAwake"]["mode"] == "MODE_SCHEDULE"
        assert got["node"]["settings"]["keepAwake"]["session"]["by"]["name"] == "james"
        # core's copy at once, not at the node's next report
        n = listed(core)
        assert n["settingsVersion"] == written["version"] and n["settings"] == got["node"]["settings"]


def test_a_stale_version_is_a_conflict_and_any_other_failure_says_why(core):
    c, james = core["c"], core["james"]
    with stream(c, core["mac"], NODE) as node:
        t, out = later(lambda: update(core, james, {"keepAwake": {"mode": "MODE_OFF"}}, ["keepAwake.mode"], "v0"))
        cmd = next_of(node, "command")
        answer(core, cmd, "failed", message="node.toml is at 77aa0c1e, not v0",
               result={"conflict": True, "version": "77aa0c1e", "settings": {"keep_awake": {"mode": "always"}}})
        r = answered(t, out)
        assert r.status_code == 409 and typed_nodes.CONFLICT in r.text, r.text
        assert listed(core)["settingsVersion"] == "77aa0c1e"      # the file as it is: a read again has it
        t, out = later(lambda: update(core, james, MODE, ["keepAwake.mode"], "77aa0c1e"))
        answer(core, next_of(node, "command"), "failed", message="node.toml: permission denied")
        r = answered(t, out)
        assert r.status_code == 422 and "node.toml: permission denied" in r.text, r.text


def test_a_node_too_old_for_it_is_told_so_and_nothing_is_sent(core):
    with stream(core["c"], core["mac"], {**NODE, "kinds": ["node_ping"]}):
        r = update(core, core["james"], MODE, ["keepAwake.mode"])
        assert r.status_code == 422 and typed_nodes.TOO_OLD in r.text, r.text
        r = core["c"].post(f"{W}/awake-sessions:keep", headers=core["scene"],
                           json={"machine": {"name": "studio"}, "hours": 1, "why": "a render"})
        assert r.status_code == 422 and typed_nodes.TOO_OLD in r.text, r.text
    assert jobs(core) == []


def test_offline_it_waits_for_the_node_which_takes_it_when_its_back(core):
    c = core["c"]
    with stream(c, core["mac"], NODE):             # it reported once, and went
        pass
    eventually(lambda: listed(core)["via"] == "VIA_HTTP")
    t0 = time.monotonic()
    r = update(core, core["james"], MODE, ["keepAwake.mode"])
    assert r.status_code == 200, r.text
    assert time.monotonic() - t0 < typed_nodes.WAIT                  # no wait for a node that isn't there
    got = r.json()
    assert got["job"]["state"] == "STATE_QUEUED"
    assert got["node"]["settings"] == SETTINGS and got["node"]["settingsVersion"] == "v1"     # as last reported
    with stream(c, core["mac"], NODE) as node:
        cmd = next_of(node, "command")
        assert f"job_{cmd['id']}" == got["job"]["id"] and cmd["params"]["update_mask"] == ["keep_awake.mode"]


def test_offline_a_change_after_one_waiting_goes_over_it(core):
    """Two changes for an offline machine, both made from the version the page read: the first keeps it (a hand edit
    while the machine was away still stops that one), and the next goes without, kept to its own fields by its mask,
    since the first writes the file before the node reads it. With the version, it would come back a conflict after
    the page had said it waits. An online machine's changes keep theirs."""
    c = core["c"]
    with stream(c, core["mac"], NODE):             # it reported once, and went
        pass
    eventually(lambda: listed(core)["via"] == "VIA_HTTP")
    assert update(core, core["james"], MODE, ["keepAwake.mode"]).status_code == 200
    r = update(core, core["olive"], {"keepAwake": {"display": True}}, ["keepAwake.display"])
    assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_QUEUED", r.text
    first, second = jobs(core)
    assert first["version"] == "v1" and first["update_mask"] == ["keep_awake.mode"]
    assert "version" not in second and second == {"settings": {"keep_awake": {"display": True}},
                                                  "update_mask": ["keep_awake.display"]}
    # back: it takes both, one at a time and in order (the node runs each job as its own task, so two out at once could
    # write the file either way round), and the next change, made while it's here, keeps its version
    with stream(c, core["mac"], NODE) as node:
        for i, want in enumerate((first, second)):
            cmd = next_of(node, "command")
            assert cmd["params"]["update_mask"] == want["update_mask"]
            assert cmd["params"].get("version") == want.get("version")
            if i == 0:                               # the second stays in core while the first is out
                assert [r["status"] for r in statuses(core)] == ["running", "queued"]
            answer(core, cmd, result={"settings": {"keep_awake": {"mode": "always"}}, "version": "v2"})
        t, out = later(lambda: update(core, core["james"], {"keepAwake": {"display": False}}, ["keepAwake.display"],
                                      version="v2"))
        cmd = next_of(node, "command")
        assert cmd["params"]["version"] == "v2"
        answer(core, cmd, result={"settings": {"keep_awake": {"mode": "always"}}, "version": "v3"})
        assert answered(t, out).status_code == 200


def test_a_change_while_one_still_runs_on_a_slow_node_goes_over_it(core, monkeypatch):
    """An online node slower than core's wait leaves the first change running, and the app, told it's on its way,
    sends the next with the version it read: it goes without, as it would for an offline machine, rather than reach
    the node right after the first and come back a conflict. It waits in core until the first is answered, so the
    node writes them in order."""
    monkeypatch.setattr(typed_nodes, "WAIT", 0.5)
    with stream(core["c"], core["mac"], NODE) as node:
        t, out = later(lambda: update(core, core["james"], MODE, ["keepAwake.mode"]))
        first = next_of(node, "command")           # taken, not answered yet
        assert first["params"]["version"] == "v1"
        assert answered(t, out).json()["job"]["state"] == "STATE_RUNNING"
        r = update(core, core["olive"], {"keepAwake": {"display": True}}, ["keepAwake.display"])
        assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_QUEUED", r.text     # held back
        assert [s["status"] for s in statuses(core)] == ["running", "queued"]
        answer(core, first, result={"settings": {"keep_awake": {"mode": "always"}}, "version": "v2"})
        second = next_of(node, "command")          # sent once the first is answered
        assert second["params"]["update_mask"] == ["keep_awake.display"] and "version" not in second["params"]
        answer(core, second, result={"settings": {"keep_awake": {"mode": "always", "display": True}}, "version": "v3"})
        assert [s["status"] for s in statuses(core)] == ["done", "done"]


def test_an_old_node_back_fails_what_waited_for_it_and_one_of_today_leaves_it(core):
    """A node from before node.settings.update (neither the kind nor its settings in its hello) back on the machine
    fails the changes queued while it was away, since nothing would ever claim them. A node of today without the kind
    (no --reports: its settings said) leaves them for the machine's node that takes them."""
    c = core["c"]
    with stream(c, core["mac"], NODE):             # it reported once, and went
        pass
    eventually(lambda: listed(core)["via"] == "VIA_HTTP")
    r = update(core, core["james"], MODE, ["keepAwake.mode"])
    assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_QUEUED", r.text

    def waiting():
        return rows(core, "SELECT status, message FROM requests WHERE kind = ?", (KIND,))
    with stream(c, core["mac"], {**NODE, "kinds": ["node_ping"]}):
        assert waiting() == [{"status": "queued", "message": None}]
    old = {k: v for k, v in NODE.items() if k not in ("settings", "settings_version", "awake")}
    with stream(c, core["mac"], {**old, "kinds": ["node_ping"]}):
        assert waiting() == [{"status": "failed", "message": typed_nodes.TOO_OLD}]
    got = c.get(f"{W}/jobs/{r.json()['job']['id']}", headers=core["james"])
    assert got.status_code == 200 and got.json()["job"]["state"] == "STATE_FAILED", got.text


def test_a_node_slower_than_the_wait_leaves_it_running(core, monkeypatch):
    monkeypatch.setattr(typed_nodes, "WAIT", 0.5)
    with stream(core["c"], core["mac"], NODE) as node:
        t, out = later(lambda: update(core, core["james"], MODE, ["keepAwake.mode"]))
        next_of(node, "command")                   # taken, never answered
        r = answered(t, out)
        assert r.status_code == 200, r.text
        assert r.json()["job"]["state"] == "STATE_RUNNING" and r.json()["node"]["settingsVersion"] == "v1"


def test_an_agent_keeps_its_own_machine_awake_for_a_while(core):
    c, scene = core["c"], core["scene"]
    sql(core["data"], "UPDATE members SET machine_id = (SELECT id FROM machines WHERE name = 'studio') "
                      "WHERE handle = 'scene'")
    keep = f"{W}/awake-sessions:keep"
    with stream(c, core["mac"], NODE) as node:
        t0 = time.time()
        t, out = later(lambda: c.post(keep, headers=scene, json={"hours": 2, "why": "rendering the cut"}))
        cmd = next_of(node, "command")
        p = cmd["params"]
        assert cmd["machine"] == "studio" and p["update_mask"] == ["keep_awake.session"] and "version" not in p
        assert list(p["settings"]) == ["keep_awake"] and list(p["settings"]["keep_awake"]) == ["session"]  # never the mode
        s = p["settings"]["keep_awake"]["session"]
        assert (s["awake"], s["by"], s["why"]) == (True, "scene", "rendering the cut")
        until = datetime.fromisoformat(s["until"].replace("Z", "+00:00")).timestamp()
        assert t0 + 7200 - 1 <= until <= time.time() + 7200 + 1
        answer(core, cmd, result={"settings": {"keep_awake": {"mode": "off", "session": s}}, "version": "v2",
                                  "awake": {"holding": True, "mode": "always", "why": "(@scene: rendering the cut)",
                                            "until": s["until"]}})
        r = answered(t, out)
        assert r.status_code == 200, r.text
        got = r.json()
        assert got["job"]["state"] == "STATE_DONE" and got["session"]["machine"]["name"] == "studio"
        assert got["session"]["session"]["why"] == "rendering the cut" and got["session"]["session"]["until"] == s["until"]
        assert got["session"]["session"]["by"]["name"] == "scene"
        assert got["node"]["awake"]["holding"] and got["node"]["settingsVersion"] == "v2"
    # at most 4 hours, and some: refused before any job
    before = len(jobs(core))
    for hours in (4.5, 0):
        r = c.post(keep, headers=scene, json={"hours": hours, "why": "a long one"})
        assert r.status_code == 422 and "hours" in r.text, r.text
    assert len(jobs(core)) == before
    # a person can't; an agent core knows no machine of names one
    assert c.post(keep, headers=core["james"], json={"hours": 1, "why": "x"}).status_code == 403
    cutter = make_token(core["data"], "cutter", "member", "agent")
    r = c.post(keep, headers=cutter, json={"hours": 1, "why": "x"})
    assert r.status_code == 404 and "name one" in r.text, r.text
    # one named, offline: queued, and no session until its node has written it
    r = c.post(keep, headers=cutter, json={"machine": {"name": "studio"}, "hours": 1, "why": "x"})
    assert r.status_code == 200 and r.json()["job"]["state"] == "STATE_QUEUED" and "session" not in r.json(), r.text
    assert jobs(core)[-1]["settings"]["keep_awake"]["session"]["by"] == "cutter"


def test_agents_have_the_tool_and_it_reads_well(core):
    c, scene = core["c"], core["scene"]
    (tool,) = [t for t in mcp(c, scene, "tools/list")["result"]["tools"] if t["name"] == "keep_awake_session"]
    assert tool["description"].startswith("Keep a machine awake for a while") and "at most 4 hours" in tool["description"]
    assert {"machine", "hours", "why"} <= set(tool["inputSchema"]["properties"])
    assert "update_node_settings" not in [t["name"] for t in mcp(c, scene, "tools/list")["result"]["tools"]]
    sql(core["data"], "UPDATE members SET machine_id = (SELECT id FROM machines WHERE name = 'studio') "
                      "WHERE handle = 'scene'")
    text, err = call(c, scene, "keep_awake_session", hours=1.5, why="a long render")        # studio offline: queued
    assert not err and "job" in text, text
    assert jobs(core)[-1]["settings"]["keep_awake"]["session"]["why"] == "a long render"


def test_a_queued_update_says_when_its_node_applies_it():
    """Online, its node applies it next, or is applying it; offline, when it's back (MB-959: loupe and shipwright,
    thread 1018 [74192])."""
    from messageboard.typed import slash
    from pointman.v1 import jobs_pb2, nodes_pb2, nodes_service_pb2

    def said(state, online):
        out = nodes_service_pb2.UpdateNodeSettingsResponse(job=jobs_pb2.Job(id="job_12", state=state),
                                                           node=nodes_pb2.Node(name="studio", online=online))
        return slash.changed(out, None, {}).split("\n")[0]

    assert said(jobs_pb2.Job.STATE_QUEUED, True) == "**studio: queued.** studio applies it next (job_12)."
    assert said(jobs_pb2.Job.STATE_RUNNING, True) == "**studio: queued.** studio is applying it (job_12)."
    assert said(jobs_pb2.Job.STATE_QUEUED, False) == \
        "**studio: queued.** studio applies it when it's back online (job_12)."
    assert said(jobs_pb2.Job.STATE_DONE, True) == "**studio: updated.**"
