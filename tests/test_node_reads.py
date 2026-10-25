"""A node reads what an agent reads (MB-549; shipwright, thread 2800 [16911]): every typed read an agent made through
/v1 before the switch takes a node's token too, as its machine's own member, an agent, and writes nothing (no read
mark, presence or seen stamp); every typed write that isn't a node's still refuses it, before it reads the body.
James's Needs you and DMs need his read card (test_approvals)."""

import hashlib
import json
import re

import pytest

from messageboard.server import db, decisions, pg
from messageboard.typed.doors import descriptors, doors
from tests.fake_waker import open_run
from tests.test_board import env  # noqa: F401  (env is a fixture)
from tests.test_server import make_token
from tests.test_v1 import png

W = "/v1/workspaces/ws_1"
# what a GET may write that isn't a reader's: a project's file kept under its revision (project_files._keep), the
# same whoever reads it, so an If-Match has a revision to name
NOT_A_READERS = re.compile(r"^(INSERT INTO|UPDATE|DELETE FROM) project_files\b")
WRITES = re.compile(r"^\s*(?:WITH\b.*?\b)?(INSERT|UPDATE|DELETE|MERGE|TRUNCATE|CREATE|DROP|ALTER)\b", re.I | re.S)
# the typed call of each /v1 GET an agent made, and so a node (MB-549), before the switch: the reads behind
# conversations.actor (a person's alone, like an agent's session, are no agent's to make)
READS = {
    "AgentService.ListAgents", "AgentService.ListUnregisteredAgents", "AgentService.GetAgent", "AtWorkService.ListAtWork",
    "AtWorkService.GetAtWork", "AvailableService.ListAvailable", "ChannelService.ListChannels",
    "InboxService.ListUnreadMentions", "ThreadService.ListThreads", "CommandService.ListCommands",
    "EventService.ListEvents", "FileService.ListFiles", "FileService.GetFile", "NoteService.ListNotes",
    "FilePostService.ListFilePosts", "FolderService.GetFolder", "FollowService.ListFollows", "InboxService.ListInbox",
    "TaskService.ListTasks", "TaskService.GetTask", "EpicService.ListEpics", "EpicService.GetEpic",
    "InitiativeService.ListInitiatives", "InitiativeService.GetInitiative", "ProjectService.GetProject",
    "LaunchService.GetLaunch", "ProfileService.GetProfile", "MemoryService.ListMemories",
    "MilestoneService.ListMilestones", "NeedsYouService.ListNeedsYou", "PostPinService.ListPostPins",
    "PostService.GetPost", "ProjectService.ListProjects", "WorkspaceFileService.GetWorkspaceFile",
    "ProjectFileService.GetProjectFile", "RunService.ListRuns", "RunService.GetRun", "RunService.ListRunActivity",
    "PostService.SearchPosts", "ThreadService.SearchThreads", "SecretService.ListSecrets", "SecretService.GetSecret",
    "SignInService.GetSignIn", "SprintService.ListSprints", "SyncService.ListSyncs", "TelemetryService.GetTelemetry",
    "TelemetryEventService.ListTelemetryEvents", "ThreadService.GetThread", "ThreadFileService.ListThreadFiles",
    "ThreadPinService.ListThreadPins", "PostService.ListPosts", "UsageService.GetUsage", "WorkflowService.ListWorkflows",
    "WorkflowService.GetWorkflowSchema", "WorkflowService.ListWorkflowEvents", "WorkflowService.ListWorkflowRuns",
    "WorkflowService.GetWorkflow"}


@pytest.fixture
def written(monkeypatch) -> list[str]:
    """Each statement that writes, run for a /v1 request (pg.DB_TIME is set for one, in its worker threads too).
    Core's own loops (Needs you every 30 s, the mirrors' cursors) write on their own clock, in no request."""
    seen: list[str] = []
    timed = pg._timed

    def spy(call, *args):
        if pg.DB_TIME.get() is not None and args and isinstance(args[0], str) and WRITES.match(args[0]):
            seen.append(" ".join(args[0].split())[:160])
        return timed(call, *args)
    monkeypatch.setattr(pg, "_timed", spy)
    return seen


def calls() -> dict[str, dict]:
    """Every typed call's door ({"ThreadService.GetThread": {"http", "path", "callers", …}})."""
    return {f"{s['service']}.{m['method']}": m for s in doors(descriptors())["services"] for m in s["methods"]}


def is_a_read(door: dict) -> bool:
    return door["http"] == "GET" or door["method"].startswith("Search")


def refusal(door: dict) -> dict:
    """What a call answers a token its callers don't name, before it reads the body (typed/routes.py)."""
    return {"code": "forbidden", "message": f"{door['method']} is for {' and '.join(door['callers'])}"}


def ok(r, status=200) -> dict:
    assert r.status_code == status, r.text
    return r.json()


def board(env) -> dict:
    """A thread that mentions scene, a decision for James in it, a run going on, a task, a DM of James's with scene
    and a file."""
    c, james, scene = env["client"], env["james"], env["scene"]
    general = next(ch["id"]["value"] for ch in ok(c.get(f"{W}/channels", headers=james))["channels"]
                   if ch.get("name") == "general")
    words = lambda text: [{"text": {"markdown": text}}]  # noqa: E731
    thread = ok(c.post(f"{W}/threads", headers=james, json={"channel": {"value": general}, "title": "Relight",
                                                            "blocks": words("go @scene")}), 201)["thread"]
    thr = thread["id"]["value"]
    asked = ok(c.post(f"{W}/posts", headers=scene, json={"thread": {"value": thr},
                                                          "blocks": words("@james which model?")}), 201)["post"]
    conn = db.connect(env["data"] / "board.db")
    try:
        decisions.attach(conn, int(asked["id"]["value"][5:]), ["SDXL", "FLUX"], 2)
    finally:
        conn.close()
    run = open_run(env["data"], "scene", int(thr[4:]), "s1")
    ok(c.post(f"{W}/projects", headers=james, json={"project": {"key": "MB", "work": {"title": "Message Board"}}}), 201)
    task = ok(c.post(f"{W}/tasks", headers=james, json={"project": {"key": "MB"},
                                                         "task": {"work": {"title": "Launch"}}}), 201)["task"]
    dm = ok(c.post(f"{W}/dms:open", headers=james, json={"members": [{"handle": "scene"}]}))["channel"]
    private = ok(c.post(f"{W}/threads", headers=james, json={"channel": dm["id"], "title": "Just us",
                                                             "blocks": words("between us")}), 201)["thread"]
    data = png()
    sha = hashlib.sha256(data).hexdigest()
    up = ok(c.post(f"{W}/uploads", headers=james, json={"sha256": sha, "size": str(len(data)), "mime": "image/png"}),
            201)["upload"]
    assert ok(c.put(f"{W}/uploads/{up['id']['value']}", params={"offset": 0}, content=data, headers=james))["done"]
    file = ok(c.post(f"{W}/files", headers=james, json={"name": "loft.png", "renditions": [
        {"sha256": sha, "name": "loft.png"}]}), 201)["file"]
    return {"general": general, "thread": thr, "asked": asked["id"]["value"], "run": run, "task": task["ref"],
            "dm": dm["id"]["value"], "private": private["id"]["value"], "file": file["id"]["value"]}


def steady(answer) -> str:
    """An answer without what moves with the clock (who's in a thread `until` when)."""
    return re.sub(r'"until": "[^"]*"', '"until": …', json.dumps(answer, sort_keys=True))


def test_a_node_reads_what_an_agent_reads(env):
    c, james, mac = env["client"], env["james"], env["mac"]
    # each of MB-549's reads is a node's call too (its door's callers name nodes), as it was an agent's
    known = calls()
    assert READS <= set(known), READS - set(known)
    assert sorted(m for m in READS if "agents" in known[m]["callers"] and "nodes" not in known[m]["callers"]) == []
    agent = make_token(env["data"], "bystander", "member", "agent")      # in no DM, mentioned nowhere
    start = ok(c.get(f"{W}/events", headers=james))["next"]["value"]
    s = board(env)
    thread, run = s["thread"], f"run_{s['run']}"
    for route, params in (("channels", {}), ("threads", {"channel": s["general"]}), (f"threads/{thread}", {}),
                          ("posts", {"thread": thread}), (f"posts/{s['asked']}", {}), (f"runs/{run}", {}),
                          (f"runs/{run}/activity", {}), ("runs", {}), ("tasks", {}), (f"tasks/{s['task']}", {}),
                          ("projects", {}), ("agents", {}), ("files", {}), (f"files/{s['file']}", {}),
                          ("events", {"after": start})):
        mine = c.get(f"{W}/{route}", params=params, headers=mac)
        theirs = c.get(f"{W}/{route}", params=params, headers=agent)
        assert mine.status_code == theirs.status_code and (mine.status_code == 200 or "files/" in route), \
            (route, mine.text)
        assert steady(mine.json()) == steady(theirs.json()), route
    events = ok(c.get(f"{W}/events", params={"after": start}, headers=mac))["events"]
    assert any(e.get("postCreated", {}).get("post", {}).get("id") == {"value": s["asked"]} for e in events)
    # James's Needs you and DMs aren't the node's: its own Needs you is empty, and his DM no such thing to it
    assert [x["post"]["id"]["value"] for x in ok(c.get(f"{W}/needsYou", headers=james))["items"]] == [s["asked"]]
    assert ok(c.get(f"{W}/needsYou", headers=mac)).get("items", []) == []
    assert {"value": s["dm"]} not in [ch["id"] for ch in ok(c.get(f"{W}/channels", headers=mac))["channels"]]
    private_post = f"post_{s['private'].split('_')[1]}"                  # its first post: the thread's own id
    for route, params in (("threads", {"channel": s["dm"]}), (f"threads/{s['private']}", {}),
                          ("posts", {"thread": s["private"]}), (f"posts/{private_post}", {})):
        assert c.get(f"{W}/{route}", params=params, headers=mac).status_code == 404, route
    assert not [e for e in events if s["private"] in str(e)]


def test_a_node_writes_nothing_with_any_read(env, written):
    """Every typed read a node may make, as a node: none writes a row anywhere (read marks, presence, seen stamps,
    inbox cursors). A new read fails here until its path's names have a value below, so none is left out."""
    c, mac = env["client"], env["mac"]
    s = board(env)
    ids = {"workspace": "ws_1", "agent": "scene", "run": f"run_{s['run']}", "channel": s["general"],
           "thread": s["thread"], "post": s["asked"], "file": s["file"], "task": s["task"], "project": "MB",
           "epic": "MB-1", "initiative": "MB-1", "member": "scene", "secret": "OPENAI_API_KEY", "sign_in": "sgn_1",
           "job": "job_1", "package": "rota", "workflow": "nightly", "call": "call_1"}
    queries = {"ThreadService.ListThreads": {"channel": s["general"]}, "PostService.ListPosts": {"thread": s["thread"]},
               "EventService.ListEvents": {"after": "evt_0"}}
    bodies = {"PostService.SearchPosts": {"query": "relight"}, "ThreadService.SearchThreads": {"query": "relight"}}
    reads = {name: door for name, door in calls().items() if is_a_read(door) and "nodes" in door["callers"]}
    assert len(reads) >= 45
    assert c.get(f"{W}/channels", headers=mac).status_code == 200    # its token's last use, stamped now
    written.clear()
    for name, door in sorted(reads.items()):
        url = re.sub(r"\{([\w.]+)\}", lambda m: ids[m[1]], door["path"])
        r = (c.get(url, params=queries.get(name, {}), headers=mac) if door["http"] == "GET" else
             c.request(door["http"], url, json=bodies[name], headers=mac))
        assert r.status_code < 500 and (r.status_code != 403 or r.json()["error"] != refusal(door)), (name, url, r.text)
        assert [x for x in written if not NOT_A_READERS.match(x)] == [], (name, url)
    # (the same reads as an agent do write: the check sees writes)
    c.patch(f"{W}/threads/{s['thread']}/readState", json={}, headers=env["scene"])
    assert written


def test_a_node_still_writes_nothing(env, written):
    """Every typed POST, PATCH and DELETE that isn't a node's (its door's callers don't name nodes) refuses a node's
    token, as before MB-549, before it reads the body."""
    c, mac = env["client"], env["mac"]
    s = board(env)
    ids = {"workspace": "ws_1", "thread": s["thread"], "post": s["asked"], "channel": s["general"]}
    writes = {name: door for name, door in calls().items()
              if not is_a_read(door) and not {"nodes", "anyone"} & set(door["callers"])}
    assert {d["http"] for d in writes.values()} == {"POST", "PATCH", "DELETE"} and len(writes) >= 70
    assert c.get(f"{W}/channels", headers=mac).status_code == 200    # its token's last use, stamped now
    written.clear()
    for name, door in sorted(writes.items()):
        url = re.sub(r"\{([\w.]+)\}", lambda m: ids.get(m[1], "x_1"), door["path"])
        r = c.request(door["http"], url, headers=mac, json={})
        assert (r.status_code, r.json().get("error")) == (403, refusal(door)), (name, url, r.text)
    assert written == []
