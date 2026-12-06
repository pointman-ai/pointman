"""Events through the typed routes (TYPES-6, docs/dev/types.md), agents, machines and what's yours: runs, agents'
settings, jobs, who's at work, nodes, extensions, approvals, panes' control and layouts. Each test makes the real change
and reads its event back through ListEvents, its payload holding step 2's resource, with the summaries of whom it
names. Each event has its resource as it is when read, so a test reads after each change it checks."""

import time

import pytest

from messageboard.server import db, names
from tests.conftest import put_in_catalogue
from tests.fake_waker import on_node, open_run
from tests.test_approvals import ASK
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_integrations import SHEEP
from tests.test_terminals import eventually, next_of, stream
from tests.test_typed_events import NEXT, cursor, new_channel, of, ok, since
from tests.test_typed_extensions import TERSE
from tests.test_video_panes import APP, NODE, URL, core, opened  # noqa: F401  (core is a fixture)

pytestmark = pytest.mark.both_cores     # ListEvents: the Rust core answers it too (events.rs)


def members(body) -> dict[str, str]:
    """Who the page's events name, by handle: their ids (convert.linked)."""
    return {m["handle"]: m["id"] for m in body.get("linked", {}).get("members", [])}


def test_a_runs_start_its_activity_and_its_stop(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    ch = new_channel(c, james, "Loft", "@scene relight the loft")
    cid, root = ch["id"], ch["lastPost"]["id"]
    start = cursor(c, james)
    rid = open_run(env["data"], "scene", int(root[5:]))
    r = c.patch(f"/api/runs/{rid}", json={"activity": "Rendering frame 12", "steps": 4}, headers=mac)
    assert r.status_code == 200, r.text
    page = since(c, james, start)
    runs = of(page, "runUpdated")
    assert len(runs) == 2 and all(e["channel"] == {"id": cid} and "inThread" not in e for e in runs)
    run = runs[-1]["runUpdated"]["run"]
    ids = members(page)
    assert run["id"] == f"run_{rid}" and run["agent"] == {"id": ids["scene"], "name": "scene"}
    assert (run["state"], run["channel"], run["trigger"]) == ("STATE_RUNNING", {"id": cid}, {"id": root})
    assert (run["activity"], run["steps"]) == ("Rendering frame 12", 4) and run["startedAt"].endswith("Z")
    assert "finishedAt" not in run
    # a person stops it (/next's door), and its node says it's ended
    ok(c.post(f"{NEXT}/runs/run_{rid}:stop", headers=james))
    stopping = since(c, james, page["next"])
    [e] = of(stopping, "runUpdated")
    assert e["runUpdated"]["run"]["state"] == "STATE_CANCELLING" and "finishedAt" not in e["runUpdated"]["run"]
    assert c.patch(f"/api/runs/{rid}", json={"status": "cancelled"}, headers=mac).status_code == 200
    later = since(c, james, stopping["next"])
    [e] = of(later, "runUpdated")
    assert e["runUpdated"]["run"]["state"] == "STATE_CANCELLED" and e["runUpdated"]["run"]["finishedAt"].endswith("Z")
    assert "scene" in members(later) and cid in {x["id"] for x in later["linked"]["channels"]}


def test_an_agents_settings(env):  # noqa: F811
    c, james = env["client"], env["james"]
    on_node(env["data"], "scene", "studio", "/Users/j/scene", model="opus")
    start = cursor(c, james)
    ok(c.patch(f"{NEXT}/agents/scene", headers=james, json={"changes": {
        "resident": True, "limits": {"maxDuration": "1800s"}, "voice": "af_heart", "voiceSpeed": 1.2}}))
    page = since(c, james, start)
    [e] = of(page, "agentUpdated")
    assert "channel" not in e and "inThread" not in e                     # the workspace's, not a channel's
    agent, ids = e["agentUpdated"]["agent"], members(page)
    assert agent["id"].startswith("mem_") and agent["handle"] == "scene"     # (its own id: not in linked)
    assert (agent["machine"]["name"], agent["folder"], agent["harness"], agent["model"]) == (
        "studio", "/Users/j/scene", {"id": "claude"}, "opus")
    assert agent["resident"] is True and agent["limits"] == {"maxDuration": "1800s"} and agent["wakes"] is True
    assert (agent["voice"], agent["voiceSpeed"]) == ("af_heart", 1.2)
    assert agent["source"] == "SOURCE_CORE" and agent["updatedBy"] == {"id": ids["james"], "name": "james"}
    assert agent["updatedAt"].endswith("Z")


def test_a_jobs_queue_progress_and_cancel(env):  # noqa: F811
    c, james, scene, mac = env["client"], env["james"], env["scene"], env["mac"]
    studio = {"id": f"machine_{names.machine_number(db.connect(env['data'] / 'board.db'), 'studio')}", "name": "studio"}
    start = cursor(c, james)

    def job(after: dict) -> tuple[dict, dict]:
        """The job as the one event since `after` has it, and the page."""
        page = since(c, james, after)
        [e] = of(page, "jobUpdated")
        assert "channel" not in e
        return e["jobUpdated"]["job"], page

    jid = ok(c.post(f"{NEXT}/jobs", headers=scene, json={"job": {
        "kind": "node_ping", "params": {"nodePing": {"delayMs": "1.500s"}}, "machine": {"name": "studio"}}}),
        201)["job"]["id"]
    asked, page = job(start)
    assert asked["id"] == jid and (asked["kind"], asked["state"]) == ("node_ping", "STATE_QUEUED")
    assert asked["params"] == {"nodePing": {"delayMs": "1.500s"}} and asked["machine"] == studio
    assert asked["requestedBy"] == {"id": members(page)["scene"], "name": "scene"} and "takenBy" not in asked
    assert asked["createdAt"].endswith("Z") and asked["updatedAt"].endswith("Z")
    # its node takes it, and says how far it's got
    assert c.post("/api/requests/claim", json={"kinds": ["node_ping"], "machine": "studio"}, headers=mac).json()["id"] \
        == int(jid[4:])
    taken, page = job(page["next"])
    assert taken["state"] == "STATE_RUNNING" and taken["takenBy"]["id"].startswith("node_")
    c.patch(f"/api/requests/{jid[4:]}", json={"progress": 50, "message": "half way"}, headers=mac)
    half, page = job(page["next"])
    assert (half["state"], half["progress"], half["message"]) == ("STATE_RUNNING", 50, "half way")
    # a person cancels it (/next's door)
    ok(c.post(f"{NEXT}/jobs/{jid}:cancel", headers=james))
    cancelled, page = job(page["next"])
    assert cancelled["id"] == jid and cancelled["state"] == "STATE_CANCELLED"
    assert cancelled["takenBy"] == taken["takenBy"] and cancelled["requestedBy"] == asked["requestedBy"]


@pytest.mark.both_cores
def test_who_is_at_work(env):  # noqa: F811
    c, james, mac = env["client"], env["james"], env["mac"]
    ok(c.post(f"{NEXT}/projects", headers=james, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}),
       201)
    ok(c.post(f"{NEXT}/tasks", headers=james, json={"project": {"name": "MB"}, "task": {"work": {"title": "At work"}}}),
       201)                                                                                             # MB-1
    ch = new_channel(c, james, "Work", "@scene MB-1 please")
    start = cursor(c, james)
    rid = open_run(env["data"], "scene", int(ch["lastPost"]["id"][5:]))
    page = since(c, james, start)
    [e] = of(page, "workUpdated")
    ids = members(page)
    said = e["workUpdated"]
    assert said["agent"] == {"id": ids["scene"], "name": "scene"}
    [row] = said["work"]
    assert (row["agent"], row["how"], row["state"], row["run"]) == (
        {"id": ids["scene"], "name": "scene"}, "HOW_RUN", "STATE_WORKING", {"id": f"run_{rid}"})
    assert row["channel"] == {"id": ch["id"]} and "thread" not in row and row["since"].endswith("Z")
    assert row["item"]["how"] == "HOW_MENTIONED"
    task = row["item"]["item"]["id"]
    assert [(t["id"], t["ref"]) for t in page["linked"]["tasks"]] == [(task, "MB-1")]
    # as ListAtWork shows it
    assert ok(c.get(f"{NEXT}/at-work/scene", headers=james))["atWork"] == row
    # it finishes: the agent, and nowhere at work (empty, so left out)
    assert c.patch(f"/api/runs/{rid}", json={"status": "done"}, headers=mac).status_code == 200
    later = since(c, james, page["next"])
    assert [x["workUpdated"] for x in of(later, "workUpdated")] == [{"agent": {"id": ids["scene"], "name": "scene"}}]


def test_a_node_coming_and_going(core):  # noqa: F811
    c, james = core["c"], core["james"]
    start = cursor(c, james)

    def studio(after: dict) -> list[dict]:
        """The studio node's events since `after` (core's clock may say others' too)."""
        return [e["nodeUpdated"] for e in of(since(c, james, after), "nodeUpdated")
                if e["nodeUpdated"].get("now", {}).get("machine", {}).get("name") == "studio"]

    with stream(c, core["mac"], NODE):
        eventually(lambda: [n for n in studio(start) if n["now"].get("online")])
        said = [n for n in studio(start) if n["now"].get("online")][-1]
        n = said["now"]                         # (NodeUpdated: the node it's about, and the node as it is now)
        assert said["node"] == {"id": n["id"]} and n["id"].startswith("node_") and n["name"]
        assert (n["version"], n["via"], n["kinds"]) == ("0.1.0", "VIA_STREAM", ["pane.open"])
        assert n["extensions"] == [{"id": "cam", "version": "0.1.0", "state": "running"},
                                   {"id": "github", "version": "0.1.0", "state": "running"}]
        assert n["lastSeenAt"].endswith("Z")
        listed = ok(c.get(f"{NEXT}/nodes", headers=james))["nodes"]
        assert [x for x in listed if x["id"] == n["id"]] == [n]           # as the workspace's list has it
        after = cursor(c, james)
    # it left: offline (false, so left out), as the list has it now (by its token: no machine)
    left = lambda: [e["nodeUpdated"] for e in of(since(c, james, after), "nodeUpdated")  # noqa: E731
                    if e["nodeUpdated"]["node"] == said["node"]]
    eventually(left)
    gone = left()[-1]
    assert gone["now"]["id"] == said["node"]["id"] and "online" not in gone["now"] and gone["now"]["via"] == "VIA_HTTP"


def test_an_extension_installed_and_granted(env):  # noqa: F811
    c, james, scene = env["client"], env["james"], env["scene"]
    put_in_catalogue(env["data"] / "board.db", {"extension.toml": SHEEP})
    put_in_catalogue(env["data"] / "board.db", {"SKILL.md": "Say less.\n", "extension.toml": TERSE})
    start = cursor(c, james)
    ok(c.post(f"{NEXT}/extensions/sheep:install", headers=scene, json={}))           # an agent installs it
    ok(c.post(f"{NEXT}/agents/scene/extensions:grant", headers=james, json={"name": "terse"}))
    ok(c.post(f"{NEXT}/extensions/sheep:uninstall", headers=james, json={}))
    page = since(c, james, start)
    ids = members(page)
    said = [e["extensionUpdated"] for e in of(page, "extensionUpdated")]
    assert said == [
        {"extension": {"id": "sheep"}, "change": "CHANGE_INSTALLED", "by": {"id": ids["scene"], "name": "scene"}},
        {"extension": {"id": "terse"}, "change": "CHANGE_GRANTED"},             # nobody installed it: no by
        {"extension": {"id": "sheep"}, "change": "CHANGE_UNINSTALLED", "by": {"id": ids["james"], "name": "james"}}]
    assert all("channel" not in e for e in of(page, "extensionUpdated"))


def test_an_approval_asked_and_denied(env):  # noqa: F811
    c, james, mac, editor = env["client"], env["james"], env["mac"], env["editor"]
    start = cursor(c, james)
    r = c.post("/v1/node/approvals", headers=mac, json=ASK)
    assert r.status_code == 201, r.text
    aid = r.json()["id"]
    page = since(c, james, start)
    [e] = of(page, "approvalCreated")
    a, ids = e["approvalCreated"]["approval"], members(page)
    assert a["id"] == aid and (a["kind"], a["state"]) == ("KIND_COMMAND", "STATE_PENDING")
    assert a["person"] == {"id": ids["james"], "name": "james"}
    assert ([m["name"] for m in a["machines"]], a["command"], a["limit"]) == (["studio"], ASK["command"], 2)
    assert a["routes"] == ASK["routes"] and a["summary"] == ASK["summary"] and a["askedBy"] == "mac"
    assert len(a["requestSha256"]) == 64 and a["createdAt"].endswith("Z") and a["expiresAt"].endswith("Z")
    assert not of(since(c, editor, start), "approvalCreated")             # his card alone
    # denied from his app: the card as it is now
    ok(c.post(f"{NEXT}/approvals/{aid}:deny", headers=james, json={}))
    later = since(c, james, page["next"])
    updated = [e["approvalUpdated"]["approval"] for e in of(later, "approvalUpdated")]
    assert updated and all(x["id"] == aid and x["state"] == "STATE_DENIED" for x in updated)
    assert updated[-1]["person"] == {"id": members(later)["james"], "name": "james"}
    assert updated[-1]["requestSha256"] == a["requestSha256"]


def test_who_controls_a_pane(core):  # noqa: F811
    c, james = core["c"], core["james"]
    by = {"person": "james", "device": "iPhone"}
    with stream(c, core["mac"], NODE) as node, stream(c, james, APP) as app:
        pid = opened(core, node, app)
        start = cursor(c, james)
        until = int(time.time()) + 600
        node.send_json({"t": "pane_ctl", "id": pid, "op": "controlled", "until": until, "by": by})
        next_of(app, "pane_ctl")
        eventually(lambda: of(since(c, james, start), "paneControlled"))
        page = since(c, james, start)
        [e] = of(page, "paneControlled")
        said = e["paneControlled"]
        assert (said["pane"], said["machine"], said["extension"]) == (
            {"id": pid}, core["studio"], {"id": "cam"})
        assert said["by"] == {"id": members(page)["james"], "name": "james"} and said["device"] == core["iphone"]
        assert said["until"] == time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(until)) and "reason" not in said
        # it closes: nobody controls it now, and why
        assert ok(c.delete(f"{URL}/{pid}", headers=james)) == {}
        eventually(lambda: of(since(c, james, page["next"]), "paneControlled"))
        [e] = of(since(c, james, page["next"]), "paneControlled")
        said = e["paneControlled"]
        assert (said["pane"], said["machine"], said["reason"]) == (
            {"id": pid}, core["studio"], "the pane closed")
        assert "until" not in said and "by" not in said


def test_a_layout_saved(env):  # noqa: F811
    c, james, editor = env["client"], env["james"], env["editor"]
    root = {"split": {"axis": "AXIS_H", "ratio": 0.6, "children": [
        {"pane": {"kind": "channel", "channel": "ch_4815"}},
        {"pane": {"kind": "project", "project": "MB"}}]}}
    start = cursor(c, james)
    windows = [{"tabs": [{"title": "Loft", "root": root}], "tab": 0}]
    ok(c.patch(f"{NEXT}/layout", headers=james, json={"version": 0, "windows": windows}))
    page = since(c, james, start)
    [e] = of(page, "layoutUpdated")
    layout = e["layoutUpdated"]["layout"]
    assert layout["version"] == 1 and layout["updatedBy"] == {"id": members(page)["james"], "name": "james"}
    assert layout["updatedAt"].endswith("Z") and "device" not in layout             # no device: the shared one
    [tab] = layout["windows"][0]["tabs"]
    assert tab["title"] == "Loft" and "tab" not in layout["windows"][0]           # (0 left out)
    split = tab["root"]["split"]
    assert (split["axis"], split["ratio"]) == ("AXIS_H", 0.6)
    assert split["children"] == root["split"]["children"]
    assert layout == ok(c.get(f"{NEXT}/layout", headers=james))["layout"]          # as GetLayout has it
    assert not of(since(c, editor, start), "layoutUpdated")                         # his alone
